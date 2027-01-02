//! Recording sound, and hearing yourself while you do.
//!
//! A [`RecordNode`] stands between a track's clips and the rest of the track. It decides on
//! each sample who is heard, the clips or the input, and it passes the input on to whoever
//! writes it down, through a [`RecordFeed`].
//!
//! It passes on everything that comes in while the track is armed, whether the song plays or
//! not. What was played when is told by [`Mark`]s beside the sound, each on its exact sample.
//! So the audio thread decides nothing that cannot be changed later: where a recording is cut,
//! and whether it is kept at all, is up to the reader.
//!
//! # Two ways to count
//!
//! Both count the engine's samples. The `at` of most marks is the sample on which something
//! was **heard**. Each sample of the sound has a **place**: the sample that was heard when it
//! was captured. Someone who plays along with what was heard at `at` is therefore in the sound
//! at the place `at`, and only as much later as the devices take to play and to listen.
//! [`input`](crate::input) explains more.

use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::conductor::{Beat, ConductorControls, Course, Span};
use crate::input::{Arrival, InputNode};
use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};
use crate::player::PlayerBusy;
use crate::sound_ring::{SoundReader, SoundWriter, sound_ring};
use crate::spsc::{Consumer, Producer, channel};

const MESSAGE_QUEUE: usize = 64;
/// Enough for every jump of the shortest sensible loop while the reader is held up.
const MARK_QUEUE: usize = 4_096;
/// How long the reader may be held up, for example by a slow disk.
const QUEUE_SECONDS: f64 = 10.0;
/// How long it takes to change between the clips and the input.
const FADE_SECONDS: f64 = 0.005;
/// How long sound is still passed on after the end of a recording if the track is disarmed at
/// once. The input is late, so the last of it is still on its way.
const LINGER_SECONDS: f64 = 0.5;

/// When someone hears the input of a track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listen {
    /// While the track is armed, unless its clips play. They stop where it records.
    #[default]
    Auto,
    /// At all times, beside the clips.
    Always,
    /// Never, for an audio interface that lets the singer hear themselves.
    Off,
}

/// Where a recording is wanted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Window {
    /// From where the song starts, or from now if it plays already.
    Everything,
    /// Only this part of the song, in ticks.
    Part(Range<i64>),
}

/// Something that happened to the song or the sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// Sound follows. `at` is the place of its first sample. Here and below, `delay` is by how
    /// many samples the input is late, or 0 if there is none yet.
    Begin { delay: i64 },
    /// The track is no longer armed, so no more sound comes. What came before is over.
    End,
    /// The song started here, or the track was armed while it played. It waits for `count` samples before it plays from `tick`.
    Play { tick: i64, count: u64, delay: i64 },
    /// It went back from the end of its loop to the start.
    Jump { from: i64, to: i64 },
    /// It stopped, or came to its end.
    Stop { tick: i64 },
    /// From here on, the sound is wanted. `pass` counts the jumps since Play.
    In { tick: i64, pass: i64, delay: i64 },
    /// Up to here.
    Out { tick: i64 },
    /// The sound goes on this much later, because it was lost on the way. `at` is the place of
    /// the first sample that is missing.
    Missing { frames: u64 },
    /// The device lost some input. This many samples from the place `at` are silent instead.
    /// Others were left out just before it, because the output lost as much.
    Lost { silent: u64, cut: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marked {
    pub at: i64,
    pub mark: Mark,
}

/// Where to start the song so that it plays for `length` ticks before `tick`. Returns the tick
/// to start from, and how many ticks to wait before that, for
/// [`count_in`](ConductorControls::count_in). Near the start of the song, the wait makes up for
/// what does not fit.
pub fn run_up(tick: i64, length: i64) -> (i64, i64) {
    let (tick, length) = (tick.max(0), length.max(0));
    let from = tick.saturating_sub(length).max(0);
    (from, length.saturating_sub(tick).max(0))
}

enum Message {
    Arm(bool),
    Listen(Listen),
    Mute(bool),
    Record(Option<Window>),
}

/// Controls a [`RecordNode`] from another thread. Everything takes effect with the next
/// [`commit`](ConductorControls::commit), together with the song.
pub struct RecordControls {
    /// Each with the commit it belongs to.
    messages: Producer<(u64, Message)>,
    beat: Arc<Beat>,
}

impl RecordControls {
    /// Whether the input is passed on.
    pub fn arm(&mut self, armed: bool) -> Result<(), PlayerBusy> {
        self.send(Message::Arm(armed))
    }

    /// Who is heard.
    pub fn listen(&mut self, listen: Listen) -> Result<(), PlayerBusy> {
        self.send(Message::Listen(listen))
    }

    /// Never lets the input be heard, whatever [`listen`](Self::listen) says. For loudspeakers,
    /// which would howl.
    pub fn mute(&mut self, muted: bool) -> Result<(), PlayerBusy> {
        self.send(Message::Mute(muted))
    }

    /// Which part of the song to record while the track is armed. `None` records nothing.
    pub fn record(&mut self, window: Option<Window>) -> Result<(), PlayerBusy> {
        self.send(Message::Record(window))
    }

    fn send(&mut self, message: Message) -> Result<(), PlayerBusy> {
        let message = (self.beat.next_commit(), message);
        self.messages.push(message).map_err(|_| PlayerBusy)
    }
}

/// The input's sound, for one thread that may wait.
pub struct RecordFeed {
    marks: Consumer<(u64, Marked)>,
    /// A mark that comes after some of the sound.
    waiting: VecDeque<(u64, Marked)>,
    sound: SoundReader,
    lost_marks: Arc<AtomicBool>,
}

/// What comes next in a [`RecordFeed`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    Mark(Marked),
    /// This many frames, which [`take`](RecordFeed::take) hands over.
    Sound(usize),
}

impl RecordFeed {
    /// What comes next, or `None` if there is nothing yet. Gives the same sound again until
    /// some of it is taken.
    // It waits for nobody, so it is no iterator, which would be over after `None`.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Piece> {
        // The sound first: a mark is always sent before the sound that follows it.
        let held = self.sound.held();
        if self.waiting.is_empty()
            && let Some(mark) = self.marks.pop()
        {
            self.waiting.push_back(mark);
        }
        let mut end = held.end;
        if let Some((before, mark)) = self.waiting.front().copied() {
            if before <= held.start {
                self.waiting.pop_front();
                return Some(Piece::Mark(mark));
            }
            end = end.min(before);
        }
        let frames = end.saturating_sub(held.start) as usize;
        (frames > 0).then_some(Piece::Sound(frames))
    }

    /// Takes as many frames as fit here. The channels take turns. There must be as many as
    /// [`next`](Self::next) said.
    pub fn take(&mut self, samples: &mut [f32]) {
        let first = self.sound.held().start;
        let channels = self.sound.channels();
        let frames = samples.chunks_exact_mut(channels);
        let taken = frames.len() as u64;
        for (frame, samples) in (first..).zip(frames) {
            for (side, sample) in samples.iter_mut().enumerate() {
                *sample = self.sound.sample(frame, side);
            }
        }
        self.sound.let_go(first.saturating_add(taken));
    }

    pub fn channels(&self) -> usize {
        self.sound.channels()
    }

    /// Whether the engine has gone, so that nothing more will come after what is there now.
    pub fn is_over(&self) -> bool {
        self.sound.is_over()
    }

    /// Whether marks were lost because nobody read them for very long. What is recorded may
    /// then be cut in the wrong places.
    pub fn lost_marks(&self) -> bool {
        // Relaxed: this value stands alone.
        self.lost_marks.load(Ordering::Relaxed)
    }
}

/// Plays a track's clips or its input, and passes the input on. Its inputs in the graph are
/// the [`Conductor`](crate::conductor::Conductor), the sound to record, and the track's clips,
/// in this order. The clips can be missing. The sound to record comes straight from the
/// [`InputNode`], or from there through effects, which are then part of the recording.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct RecordNode {
    messages: Consumer<(u64, Message)>,
    /// A message that belongs to a later commit.
    waiting: Option<(u64, Message)>,
    beat: Arc<Beat>,
    arrival: Arc<Arrival>,
    /// How much later the effects before this make the input.
    effects_delay: i64,
    armed: bool,
    listen: Listen,
    muted: bool,
    window: Option<Window>,
    /// The Play that the last block belonged to. `None` while stopped.
    play: Option<u64>,
    /// Where the song was at the end of the last block.
    tick: i64,
    recording: bool,
    /// The last sample on which it recorded.
    last_recorded: Option<i64>,
    live: Fade,
    clips: Fade,
    sound: SoundWriter,
    marks: Producer<(u64, Marked)>,
    lost_marks: Arc<AtomicBool>,
    /// How many frames were passed on.
    passed: u64,
    /// The place after the last one that was passed on, while sound is passed on.
    next_place: Option<i64>,
    sample_rate: f64,
}

impl RecordNode {
    /// Records 1 or 2 channels. `effects_delay` is how many samples late the effects between
    /// the input and this node are.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    pub fn new(
        sample_rate: f64,
        channels: usize,
        effects_delay: u32,
        input: &InputNode,
        conductor: &ConductorControls,
    ) -> (Self, RecordControls, RecordFeed) {
        check_sample_rate(sample_rate);
        let (messages_in, messages) = channel(MESSAGE_QUEUE);
        let (marks, marks_out) = channel(MARK_QUEUE);
        let (sound, sound_out) = sound_ring(channels, (sample_rate * QUEUE_SECONDS) as usize);
        let lost_marks = Arc::new(AtomicBool::new(false));
        let controls = RecordControls {
            messages: messages_in,
            beat: Arc::clone(conductor.beat()),
        };
        let feed = RecordFeed {
            marks: marks_out,
            waiting: VecDeque::new(),
            sound: sound_out,
            lost_marks: Arc::clone(&lost_marks),
        };
        let step = (1.0 / (sample_rate * FADE_SECONDS)).min(1.0) as f32;
        let node = Self {
            messages,
            waiting: None,
            beat: Arc::clone(conductor.beat()),
            arrival: Arc::clone(input.arrival()),
            effects_delay: effects_delay.into(),
            armed: false,
            listen: Listen::default(),
            muted: false,
            window: None,
            play: None,
            tick: 0,
            recording: false,
            last_recorded: None,
            live: Fade { level: 0.0, step },
            clips: Fade { level: 1.0, step },
            sound,
            marks,
            lost_marks,
            passed: 0,
            next_place: None,
            sample_rate,
        };
        (node, controls, feed)
    }

    fn read_messages(&mut self, counted: u64) {
        // The limit stops a busy sender from holding up the sound. One may be waiting.
        for _ in 0..=MESSAGE_QUEUE {
            let Some((commit, message)) = self.waiting.take().or_else(|| self.messages.pop())
            else {
                return;
            };
            if commit > counted {
                self.waiting = Some((commit, message));
                return;
            }
            match message {
                Message::Arm(armed) => self.armed = armed,
                Message::Listen(listen) => self.listen = listen,
                Message::Mute(muted) => self.muted = muted,
                Message::Record(window) => self.window = window,
            }
        }
    }

    fn mark(&mut self, at: i64, mark: Mark) {
        if self.marks.push((self.passed, Marked { at, mark })).is_err() {
            // Relaxed: this value stands alone.
            self.lost_marks.store(true, Ordering::Relaxed);
        }
    }

    /// Something that happened to the song. Nobody needs to know while no sound is passed on.
    fn mark_song(&mut self, at: i64, mark: Mark) {
        if self.armed {
            self.mark(at, mark);
        }
    }

    fn stop_recording(&mut self, at: i64, tick: i64) {
        if self.recording {
            self.recording = false;
            self.last_recorded = Some(at);
            self.mark(at, Mark::Out { tick });
        }
    }

    /// Whether the track records here, and for how many more samples that stays the same.
    fn wanted(&self, course: &Course) -> (bool, usize) {
        match &self.window {
            _ if !self.armed => (false, usize::MAX),
            None => (false, usize::MAX),
            Some(Window::Everything) => (true, usize::MAX),
            Some(Window::Part(part)) => match (course.wait(part.start), course.wait(part.end)) {
                (_, 0) => (false, usize::MAX),
                (0, left) => (true, left),
                (left, _) => (false, left),
            },
        }
    }

    /// The tick on this sample. Places that the song reaches on this very sample come first,
    /// because rounding may have moved them by a little.
    fn tick_here(&self, course: &Course, span: &Span) -> i64 {
        let part = match &self.window {
            Some(Window::Part(part)) => Some(part),
            _ => None,
        };
        let repeat = span.repeat();
        let exact = [
            part.map(|part| part.start),
            part.map(|part| part.end),
            repeat.map(|repeat| repeat.start),
            Some(course.from()),
        ];
        let here = |tick: &i64| course.wait(*tick) == 0 && !course.is_past(*tick);
        let exact = exact.into_iter().flatten().find(here);
        exact.unwrap_or_else(|| course.position(span))
    }

    /// Sends marks for what the song does in this block, and mixes what is heard.
    fn follow_song(
        &mut self,
        first: i64,
        delay: i64,
        live: Stereo<'_>,
        clips: Option<Stereo<'_>>,
        output: &mut StereoMut<'_>,
    ) {
        let frames = output.len();
        let span = self.beat.span();
        let mut course = self.beat.course();
        let play = course.as_ref().map(Course::play);
        if play != self.play {
            let tick = self.tick;
            self.stop_recording(first, tick);
            if self.play.is_some() {
                self.mark_song(first, Mark::Stop { tick });
            }
            if let Some(course) = &course {
                let count = course.count_left() as u64;
                // It may have begun before the track was armed.
                let has_begun = course.total() > 0.0;
                let tick = if has_begun {
                    course.position(&span)
                } else {
                    course.from()
                };
                self.mark_song(first, Mark::Play { tick, count, delay });
            }
            self.play = play;
        }
        let mut at = 0;
        // A loop lasts at least one sample, so this limit is never reached.
        for _ in 0..=frames.saturating_mul(4) {
            if at >= frames {
                break;
            }
            let here = first.saturating_add_unsigned(at as u64);
            let (mut recording, mut counting, mut left) = (false, false, usize::MAX);
            if let Some(now) = &mut course {
                let edge = now.edge(&span);
                if now.count_left() > 0 {
                    counting = true;
                    left = now.count_left();
                } else if now.wait(edge) == 0 {
                    self.stop_recording(here, edge);
                    if now.pass_edge(&span) {
                        let to = span.repeat().map_or(0, |repeat| repeat.start);
                        self.mark_song(here, Mark::Jump { from: edge, to });
                    } else {
                        self.mark_song(here, Mark::Stop { tick: edge });
                        self.play = None;
                        course = None;
                    }
                    continue;
                } else {
                    (recording, left) = self.wanted(now);
                    left = left.min(now.wait(edge));
                }
                if recording != self.recording {
                    let tick = self.tick_here(now, &span);
                    self.stop_recording(here, tick);
                    if recording {
                        self.recording = true;
                        let pass = now.pass();
                        self.mark(here, Mark::In { tick, pass, delay });
                    }
                }
            }
            let length = left.min(frames.saturating_sub(at));
            let is_heard = !self.muted
                && match self.listen {
                    Listen::Auto => self.armed && (course.is_none() || counting || recording),
                    Listen::Always => true,
                    Listen::Off => false,
                };
            let waits = self.listen == Listen::Auto && self.armed;
            let clips_are_heard = !(recording || waits && (course.is_none() || counting));
            self.mix(
                at..at + length,
                is_heard,
                clips_are_heard,
                live,
                clips,
                output,
            );
            if let Some(course) = &mut course {
                course.advance(length);
            }
            at += length;
        }
        if let Some(course) = &course {
            self.tick = course.position(&span);
        }
        if self.recording {
            self.last_recorded = Some(first.saturating_add_unsigned(frames as u64));
        }
    }

    fn mix(
        &mut self,
        part: Range<usize>,
        live_is_heard: bool,
        clips_are_heard: bool,
        live: Stereo<'_>,
        clips: Option<Stereo<'_>>,
        output: &mut StereoMut<'_>,
    ) {
        for frame in part {
            let (live_level, clips_level) = (
                self.live.next(live_is_heard),
                self.clips.next(clips_are_heard),
            );
            let mix = |live: &[f32], clips: Option<&[f32]>| {
                let sample = |sound: &[f32]| sound.get(frame).copied().unwrap_or(0.0);
                let clips = clips.map_or(0.0, sample);
                // Without this, a level of 0 would still pass on what is not a number.
                let part = |sample: f32, level: f32| if level > 0.0 { sample * level } else { 0.0 };
                part(sample(live), live_level) + part(clips, clips_level)
            };
            if let Some(left) = output.left.get_mut(frame) {
                *left = mix(live.left, clips.map(|clips| clips.left));
            }
            if let Some(right) = output.right.get_mut(frame) {
                *right = mix(live.right, clips.map(|clips| clips.right));
            }
        }
    }

    /// Whether the end of a recording is still on its way through the input.
    fn lingers(&self, place: Option<i64>, now: i64) -> bool {
        let Some(recorded) = self.last_recorded else {
            return false;
        };
        let most = (LINGER_SECONDS * self.sample_rate) as i64;
        // Without input there is nothing to wait for, but it may only be late.
        let reached = place.unwrap_or(now.saturating_sub(most));
        reached < recorded.saturating_add(most)
    }

    /// Passes the block on. Its first sample has this place, or there is no input.
    fn pass_on(&mut self, first: i64, place: Option<i64>, live: Stereo<'_>) {
        let now = self.arrival.now();
        let wanted = self.armed || self.next_place.is_some() && self.lingers(place, first);
        if !wanted {
            if self.next_place.take().is_some() {
                self.mark(first, Mark::End);
                self.last_recorded = None;
            }
            return;
        }
        let Some(place) = place else {
            return;
        };
        let Some(next) = self.next_place else {
            return;
        };
        // Some of it may have been passed on before, if the input began again.
        let skip = next.saturating_sub(place).max(0) as usize;
        let frames = live.left.len().min(live.right.len());
        if skip >= frames || self.sound.room() < frames {
            // Without room, the place stays where it is, so the gap shows later.
            return;
        }
        let missing = place.saturating_sub(next).max(0) as u64;
        if missing > 0 {
            self.mark(next, Mark::Missing { frames: missing });
        }
        let (at, silent) = now.silenced;
        if silent > 0 || now.cut > 0 {
            let at = if silent > 0 {
                at - self.effects_delay
            } else {
                place
            };
            let cut = now.cut;
            self.mark(at, Mark::Lost { silent, cut });
        }
        let sides = [live.left, live.right].map(|side| side.get(skip..frames).unwrap_or_default());
        self.sound.write(sides);
        self.passed = self.passed.saturating_add((frames - skip) as u64);
        self.next_place = Some(place.saturating_add_unsigned(frames as u64));
    }
}

impl Node for RecordNode {
    fn process(&mut self, inputs: &[Stereo<'_>], mut output: StereoMut<'_>) {
        // The graph makes sure that these nodes ran before this one.
        let was_armed = self.armed;
        self.read_messages(self.beat.counted());
        let now = self.arrival.now();
        let place = now
            .place
            .map(|place| place.saturating_sub(self.effects_delay));
        let silence = Stereo {
            left: &[],
            right: &[],
        };
        let live = inputs.get(1).copied().unwrap_or(silence);
        let clips = inputs.get(2).copied();
        let delay = place.map_or(0, |place| now.start.saturating_sub(place));
        if self.armed && !was_armed {
            // The end of an earlier recording may still be on its way.
            if self.next_place.is_some() {
                self.mark(now.start, Mark::End);
            }
            self.last_recorded = None;
            // Input that is not there yet will be late.
            let late = (self.sample_rate / 10.0) as i64;
            let first = place.unwrap_or(now.start.saturating_sub(late));
            self.next_place = Some(first);
            self.mark(first, Mark::Begin { delay });
            // Whoever reads this has not heard that the song plays already.
            self.play = None;
        } else if was_armed && !self.armed {
            let tick = self.tick;
            self.stop_recording(now.start, tick);
        }
        self.follow_song(now.start, delay, live, clips, &mut output);
        self.pass_on(now.start, place, live);
    }
}

/// Makes a sound louder or quieter without a click.
struct Fade {
    /// From 0 to 1.
    level: f32,
    step: f32,
}

impl Fade {
    /// Moves one sample closer to full level or to silence. Halfway, two sounds that change
    /// places are together as loud as each one alone.
    fn next(&mut self, is_heard: bool) -> f32 {
        let step = if is_heard { self.step } else { -self.step };
        self.level = (self.level + step).clamp(0.0, 1.0);
        if self.level == 0.0 || self.level == 1.0 {
            self.level
        } else {
            (self.level * FRAC_PI_2).sin()
        }
    }
}

#[cfg(test)]
mod tests;
