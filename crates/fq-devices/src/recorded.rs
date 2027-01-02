//! Plays an instrument made of many recordings, such as a piano.
//!
//! Each note takes the recording nearest to its key, a soft or a loud one, and reads it a
//! little faster or slower. A long sound goes round its loop until the key comes up.
//!
//! The recordings stay in 16 bits, because an instrument can have 50 MB of them. Every 16
//! samples, a note copies the few that it needs, and reads those as the sampler does.
//! [`prepare`] blends the end of a loop into its start, so here a loop only has to go back.
//!
//! The pitch wheel moves in steps of 16 samples, as in the sampler. They count from `prepare`
//! or `reset`, so that the sound does not depend on the size of a block.

use std::f32::consts::TAU;
use std::sync::Arc;

use fq_dsp::resample::{Reader, halve, level};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, NoteControl, NoteKey,
    ParameterDescriptor, ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail,
    TimedEvent,
};
use fq_engine::sample::{Recording, Recordings, SmallLevel, SmallSound};

use crate::level::{SILENT_DB, amplitude, from_db};
use crate::lines::{self, Line, Lines, Pressed, towards};
use crate::synth::{STEP, WHEEL_SECONDS};
use crate::voices::{Change, PLACES, Voices};

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.recorded";

/// Larger samples than this are damage. They could add up to infinity.
const LOUDEST: f32 = 1e30;
/// How much of the end of a loop blends into what comes before its start.
const BLEND_SECONDS: f64 = 0.01;
/// The shortest loop, in samples. Shorter ones count as none.
const SHORTEST_LOOP: usize = 64;
/// More than [`halve`] looks at on each side of a sample.
const AROUND: usize = 200;

/// Gets a recording ready, which takes a while, so call it in the background. `repeat` is its
/// loop: the first sample, and the first one after it. What comes after a loop is never heard,
/// so it is left out.
///
/// `None` if the sound is empty, the rate is 0, or the sides are not equally long. Samples that
/// are not finite become silent.
pub fn prepare(
    sample_rate: u32,
    left: Vec<f32>,
    right: Option<Vec<f32>>,
    repeat: Option<(usize, usize)>,
) -> Option<SmallSound> {
    let frames = left.len();
    if sample_rate == 0 || frames == 0 || right.as_ref().is_some_and(|r| r.len() != frames) {
        return None;
    }
    let repeat = repeat.and_then(|(start, end)| {
        let end = end.min(frames);
        (end.checked_sub(start)? >= SHORTEST_LOOP).then_some((start, end))
    });
    let blend = (BLEND_SECONDS * f64::from(sample_rate)) as usize;
    let sides: Vec<_> = [Some(left), right]
        .into_iter()
        .flatten()
        .map(|side| clean(side, repeat, blend))
        .collect();
    let whole = SmallLevel {
        repeat_from: repeat.map(|(start, _)| start),
        ..pack(&sides)
    };
    let mut levels = vec![whole];
    if frames > 1 {
        // Half of an odd number of samples is no whole number, so then its copy holds two
        // rounds of the loop.
        let (from, length) = match repeat {
            Some((start, end)) => {
                let length = end - start;
                let rounds = 1 + length % 2;
                let from = start.div_ceil(2);
                (Some(from), from + length * rounds / 2)
            }
            None => (None, frames.div_ceil(2)),
        };
        let half = sides.iter().map(|side| {
            let mut side = side.clone();
            if let Some((start, end)) = repeat {
                // Its filter has to see what comes after the end.
                let more = (length * 2 + AROUND).saturating_sub(end);
                let round = side[start..].to_vec();
                side.extend(round.iter().cycle().take(more));
            }
            let mut half = halve(&side);
            half.truncate(length);
            half
        });
        let half: Vec<_> = half.collect();
        levels.push(SmallLevel {
            repeat_from: from,
            ..pack(&half)
        });
    }
    SmallSound::new(sample_rate, levels)
}

/// Without damage, and without a step from the end of the loop to its start.
fn clean(mut side: Vec<f32>, repeat: Option<(usize, usize)>, blend: usize) -> Vec<f32> {
    for sample in &mut side {
        if sample.is_nan() || sample.abs() > LOUDEST {
            *sample = 0.0;
        }
    }
    let Some((start, end)) = repeat else {
        return side;
    };
    side.truncate(end);
    let length = end - start;
    let blend = blend.clamp(1, length / 2);
    for i in 0..blend {
        let at = end - blend + i;
        // There is silence before the sound. Whatever this reads has not been changed yet,
        // because a loop is at least twice as long as its blend.
        let earlier = at.checked_sub(length).map_or(0.0, |at| side[at]);
        let share = i as f32 / blend as f32;
        side[at] += (earlier - side[at]) * share;
    }
    side
}

/// Turns one or two sides into 16 bits, at the most exact scale.
fn pack(sides: &[Vec<f32>]) -> SmallLevel {
    let peak = (sides.iter().flatten()).fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
    let scale = peak / f32::from(i16::MAX);
    let pack = |side: &Vec<f32>| -> Box<[i16]> {
        // The cast cannot overflow: it stops at the largest and the smallest `i16`, and makes 0
        // of what is not a number, as in silence.
        let pack = |sample: &f32| (sample / scale).round() as i16;
        side.iter().map(pack).collect()
    };
    SmallLevel {
        left: sides.first().map(pack).unwrap_or_default(),
        right: sides.get(1).map(pack),
        scale,
        repeat_from: None,
    }
}

/// Where the tone control is open and changes nothing, in hertz.
const OPEN: f32 = 20_000.0;
/// From this velocity on, a note takes a loud recording.
const LOUD: u8 = 79;
/// Soft recordings are kept about this much quieter than the loud ones, in decibels. An
/// instrument that has only soft ones plays them louder by as much.
const SOFT_DB: f32 = 8.0;
/// How much more or less than that a soft recording can be made louder, so that it is as loud as
/// the loud one that takes over from it.
const MOST_MATCH_DB: f32 = 15.0;
/// A soft recording that is this many keys further away than the loud one is not used. Some
/// instruments have soft ones for a few keys only, and far from its key a recording sounds wrong.
const TOO_FAR: u8 = 6;
/// How far the pitch wheel bends, in semitones. It is what the sampler starts with.
const BEND_RANGE: f32 = 2.0;
/// The vibrato of pressing a key as hard as possible, in semitones, and its speed in hertz. That
/// is as much as the modulation wheel of a new synth gives.
const PRESSURE_VIBRATO: f32 = 0.5;
const VIBRATO_HERTZ: f64 = 5.0;
/// For a new volume, another copy of a sound, and instruments that go away.
const FADE_SECONDS: f64 = 0.005;
const TONE_SECONDS: f32 = 0.02;
/// How long a recording that plays on can go on after its key came up, and how much of that is
/// a fade. This is the same as for the sampler.
const ON_SECONDS: f64 = 10.0;
const ON_FADE_SECONDS: f64 = 1.0;
/// How much a released note falls until its end, as a power of e. It is 48 dB, and a straight
/// fade does the rest.
const FALL: f32 = 5.5;
/// How long the tone control can still give a little sound.
const TONE_TAIL_SECONDS: f64 = 0.05;
/// Anything quieter is silence, which costs no time.
const QUIET: f32 = 1e-12;

/// What each control is set to.
#[derive(Clone, Copy, Default)]
struct Values {
    volume: f32,
    attack: f32,
    release: f32,
    tone: f32,
}

impl Values {
    /// Ids are permanent.
    fn place(&mut self, ParameterId(id): ParameterId) -> Option<&mut f32> {
        Some(match id {
            1 => &mut self.volume,
            2 => &mut self.attack,
            3 => &mut self.release,
            4 => &mut self.tone,
            _ => return None,
        })
    }

    fn gain(&self) -> f32 {
        amplitude(self.volume)
    }

    /// How far the sound goes towards the next sample each time. 1 changes nothing.
    fn openness(&self, rate: f64) -> f32 {
        if self.tone >= OPEN {
            1.0
        } else {
            1.0 - (-TAU * self.tone / rate as f32).exp()
        }
    }
}

/// Plays an instrument made of many recordings, up to 16 notes at once.
pub struct Recorded {
    descriptor: Arc<DeviceDescriptor>,
    values: Values,
    /// Where the pitch wheel is, from -1 to 1.
    bend: f32,
    /// How hard the whole keyboard is pressed, from 0 to 1.
    pressure: f32,
    voices: Voices,
    recordings: Option<Recordings>,
    /// Made by `prepare`.
    playing: Option<Box<Playing>>,
}

impl Default for Recorded {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorded {
    /// Every control starts at its default. There are no recordings yet.
    pub fn new() -> Self {
        let descriptor = descriptor();
        let mut values = Values::default();
        for parameter in &descriptor.parameters {
            if let Some(place) = values.place(parameter.id) {
                *place = parameter.default_value();
            }
        }
        Self {
            descriptor: Arc::new(descriptor),
            values,
            bend: 0.0,
            pressure: 0.0,
            voices: Voices::new(),
            recordings: None,
            playing: None,
        }
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        let mut parameters = self.descriptor.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id == id);
        let value = parameter.and_then(|parameter| parameter.limit(value));
        let (Some(place), Some(value)) = (self.values.place(id), value) else {
            return;
        };
        *place = value;
        if let Some(playing) = &mut self.playing {
            playing.follow(&self.values);
        }
    }

    fn handle(&mut self, event: DeviceEvent) {
        match event {
            DeviceEvent::SetParameter { id, value } => self.set(id, value),
            DeviceEvent::Bend { amount } if amount.is_finite() => {
                self.bend = amount.clamp(-1.0, 1.0);
                if let Some(playing) = &mut self.playing {
                    playing.set_bend(self.bend * BEND_RANGE);
                }
            }
            DeviceEvent::Pressure { amount } if amount.is_finite() => {
                self.pressure = amount.clamp(0.0, 1.0);
                if let Some(playing) = &mut self.playing {
                    playing.pressure = self.pressure;
                }
            }
            // There is no vibrato for the modulation wheel to add to.
            DeviceEvent::Bend { .. }
            | DeviceEvent::Wheel { .. }
            | DeviceEvent::Pressure { .. }
            | DeviceEvent::Join { .. }
            | DeviceEvent::LetGoKept => {}
            DeviceEvent::MoveNote {
                key,
                control,
                from,
                to,
                samples,
            } => {
                if let Some(playing) = &mut self.playing
                    && self.voices.is_down(key)
                    && let Some(line) = Line::new(control, from, to, samples, playing.clock)
                {
                    playing.move_note(key, control, line);
                }
            }
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => self.start(key, pitch, velocity),
            DeviceEvent::NoteOff { key } => {
                let (playing, values) = (&mut self.playing, &self.values);
                self.voices.note_off(key, |change| {
                    if let (Change::Release { place }, Some(playing)) = (change, playing.as_mut()) {
                        playing.release(place, values);
                    }
                });
            }
            DeviceEvent::Cut => {
                if let Some(playing) = &mut self.playing {
                    playing.free_silent(&mut self.voices);
                    // It only asks for cuts.
                    self.voices.cut_all(|change| match change {
                        Change::Cut { place } => playing.cut(place),
                        _ => false,
                    });
                }
            }
        }
    }

    fn start(&mut self, key: NoteKey, pitch: u8, velocity: u8) {
        let (Some(playing), Some(recordings)) = (&mut self.playing, &self.recordings) else {
            return;
        };
        let Some((chosen, gain)) = choose(recordings.all(), pitch, velocity) else {
            return;
        };
        playing.free_silent(&mut self.voices);
        let (values, bend) = (&self.values, self.bend * BEND_RANGE);
        let loudness = playing.loudness();
        self.voices
            .note_on(key, pitch, velocity, &loudness, |change| match change {
                Change::Start { place, .. } => {
                    let recording = &recordings.all()[chosen];
                    let gain = gain * touch(velocity);
                    let note = Note::new(key, pitch, gain, recording, values, playing.rate);
                    playing.start(place, note, values, bend);
                    false
                }
                Change::Cut { place } => playing.cut(place),
                // There is no gliding between notes, and only `note_off` releases them.
                Change::Move { .. } | Change::Release { .. } => false,
            });
    }
}

/// The place of the recording that a note plays, so that an app can show which keys each one
/// covers. It is `None` if none may play that key. Real-time safe.
pub fn chosen(all: &[Recording], pitch: u8, velocity: u8) -> Option<usize> {
    choose(all, pitch, velocity).map(|(place, _)| place)
}

/// The recording that a note plays, and how loud, before its velocity counts. Real-time safe.
fn choose(all: &[Recording], pitch: u8, velocity: u8) -> Option<(usize, f32)> {
    let gain = |place: usize| all[place].gain;
    let away = |place: usize| all[place].key.abs_diff(pitch);
    let is_too_far = |soft, loud| away(soft) >= away(loud).saturating_add(TOO_FAR);
    Some(
        match (nearest(all, pitch, true), nearest(all, pitch, false)) {
            (Some(soft), Some(loud)) if velocity < LOUD && !is_too_far(soft, loud) => {
                // Recordings are never equally loud, so make the soft one fit. Then nothing jumps
                // where the loud one takes over.
                let level = |place: usize| gain(place) * all[place].sound.loudness();
                let usual = from_db(SOFT_DB);
                let match_up = level(loud) / (level(soft) * usual);
                let most = from_db(MOST_MATCH_DB);
                // One of them may be silent.
                let match_up = if match_up.is_finite() {
                    match_up.clamp(1.0 / most, most)
                } else {
                    1.0
                };
                (soft, gain(soft) * usual * match_up)
            }
            // With only one strength near the key, it is always that.
            (_, Some(loud)) => (loud, gain(loud)),
            (Some(soft), None) => (soft, gain(soft) * from_db(SOFT_DB)),
            (None, None) => return None,
        },
    )
}

/// The place of the soft or loud recording that is nearest to a key. If two are equally near,
/// it is the higher one.
fn nearest(all: &[Recording], pitch: u8, soft: bool) -> Option<usize> {
    let fits = all.iter().enumerate().filter(|(_, recording)| {
        let (low, high) = recording.keys;
        recording.soft == soft && (low..=high).contains(&pitch)
    });
    let nearest = fits.min_by_key(|(_, r)| (r.key.abs_diff(pitch), r.key < pitch));
    nearest.map(|(place, _)| place)
}

impl Device for Recorded {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.voices.reset();
        let bend = self.bend * BEND_RANGE;
        let mut playing = Playing::new(config.sample_rate, &self.values, bend);
        playing.pressure = self.pressure;
        self.playing = Some(Box::new(playing));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (left, right) = (context.output.left, context.output.right);
        left.fill(0.0);
        right.fill(0.0);
        let frames = left.len().min(right.len());
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            let frame = (*frame).clamp(done, frames);
            if let Some(playing) = &mut self.playing {
                playing.render(&mut left[done..frame], &mut right[done..frame]);
            }
            done = frame;
            self.handle(*event);
        }
        if let Some(playing) = &mut self.playing {
            playing.render(&mut left[done..frames], &mut right[done..frames]);
            playing.free_silent(&mut self.voices);
        }
    }

    fn reset(&mut self) {
        self.voices.reset();
        if let Some(playing) = &mut self.playing {
            playing.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let all = self.recordings.as_ref().map_or(&[][..], Recordings::all);
        let plays_on = all.iter().any(|recording| recording.plays_on);
        let playing = self.playing.as_ref();
        Tail::Samples(playing.map_or(0, |playing| playing.tail(&self.values, plays_on)))
    }

    fn set_recordings(&mut self, recordings: Option<Recordings>) {
        // This may drop the device's hold on the old ones. That frees nothing, because the
        // list in `fq_engine::sample` holds them too.
        self.recordings = recordings;
        if let Some(playing) = &mut self.playing {
            let all = self.recordings.as_ref().map_or(&[][..], Recordings::all);
            playing.keep_only(all);
        }
    }
}

/// How many samples a note copies at once at most. A step of 16 samples that goes as far as
/// this takes more than one copy.
const PIECE: usize = 192;
/// How many samples a [`Reader`] looks at before a place, and from it on, at most.
const BEFORE: i64 = 31;
const AFTER: i64 = 33;

/// Where a note is in its recording.
#[derive(Clone, Copy)]
struct Walk {
    /// In samples of the whole recording.
    place: f64,
    /// It has gone back to the start of its loop.
    went_round: bool,
    /// It has done so an odd number of times.
    is_odd: bool,
}

impl Walk {
    /// Goes this far on, and back to the start of the loop after its end.
    fn step(&mut self, speed: f64, repeat: Option<(f64, f64)>) {
        self.place += speed;
        if let Some((end, length)) = repeat
            && self.place >= end
        {
            let past = self.place - end;
            let rounds = (past / length).floor();
            self.place = end - length + (past - rounds * length);
            self.went_round = true;
            // It has gone round once more than that.
            self.is_odd ^= rounds % 2.0 == 0.0;
        }
    }
}

/// How a copy of a recording goes on after its last sample.
#[derive(Clone, Copy)]
struct Copied<'a> {
    level: &'a SmallLevel,
    /// How many of its samples there are for each one of the whole recording.
    scale: f64,
    /// How much further it is in every other round.
    second_round: f64,
}

impl<'a> Copied<'a> {
    fn new(sound: &'a SmallSound, level: usize) -> Option<Self> {
        let first = sound.levels().first()?;
        let copy = sound.levels().get(level)?;
        let length = |level: &SmallLevel| {
            let from = level.repeat_from.unwrap_or(0);
            level.left.len() - from
        };
        // There are at most two.
        let scale = if level == 0 { 1.0 } else { 0.5 };
        let holds_two = level > 0 && copy.repeat_from.is_some() && length(copy) == length(first);
        Some(Self {
            level: copy,
            scale,
            second_round: if holds_two {
                length(first) as f64 * scale
            } else {
                0.0
            },
        })
    }

    fn place(&self, walk: &Walk) -> f64 {
        let more = if walk.is_odd { self.second_round } else { 0.0 };
        walk.place * self.scale + more
    }

    /// At this speed and place, samples are copied and nothing is read between them.
    fn is_exact(&self, speed: f64, walk: &Walk) -> bool {
        speed * self.scale == 1.0 && self.place(walk).fract() == 0.0
    }

    /// Copies what lies from `first` on. Before and after the sound, there is silence or the
    /// rest of its loop.
    fn copy(&self, side: &[i16], first: i64, went_round: bool, to: &mut [f32]) {
        let start = match self.level.repeat_from {
            Some(from) if went_round => from,
            _ => 0,
        };
        let inside = usize::try_from(first).ok().filter(|first| *first >= start);
        let inside = inside.and_then(|first| side.get(first..first.checked_add(to.len())?));
        if let Some(inside) = inside {
            for (to, sample) in to.iter_mut().zip(inside) {
                *to = f32::from(*sample);
            }
            return;
        }
        for (i, to) in (first..).zip(to) {
            let at = match self.level.repeat_from {
                Some(from) if i >= side.len() as i64 || (went_round && i < from as i64) => {
                    // `SmallSound::new` checked that the loop is not empty.
                    let (from, end) = (from as i64, side.len() as i64);
                    from + (i - from).rem_euclid(end - from)
                }
                _ => i,
            };
            let sample = usize::try_from(at).ok().and_then(|at| side.get(at));
            *to = sample.copied().map_or(0.0, f32::from);
        }
    }

    /// The sound at each of these places.
    fn read(
        &self,
        reader: &Reader,
        speed: f64,
        walks: &[Walk],
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let stretch = Reader::stretch(speed * self.scale);
        let scale = self.level.scale;
        let mut done = 0;
        while let Some(walk) = walks.get(done) {
            // Places are never below 0, so the cast rounds down.
            let whole = |walk: &Walk| self.place(walk) as i64;
            let start = whole(walk);
            let first = start - BEFORE;
            let most = first + PIECE as i64 - AFTER;
            // The place goes up, except where the note goes back to the start of its loop.
            let mut last = start;
            let mut count = 1;
            for next in &walks[done + 1..] {
                let place = whole(next);
                let same_round = (next.went_round, next.is_odd) == (walk.went_round, walk.is_odd);
                if !same_round || place < last || place > most {
                    break;
                }
                last = place;
                count += 1;
            }
            let length = ((last + AFTER - first) as usize).min(PIECE);
            let mut pieces = [[0.0_f32; PIECE]; 2];
            let [one, two] = &mut pieces;
            self.copy(&self.level.left, first, walk.went_round, &mut one[..length]);
            let other = self.level.right.as_ref().map(|right| {
                self.copy(right, first, walk.went_round, &mut two[..length]);
                &two[..length]
            });
            let to = left[done..].iter_mut().zip(&mut right[done..]);
            for (walk, (left, right)) in walks[done..done + count].iter().zip(to) {
                let place = self.place(walk) - first as f64;
                let (l, r) = reader.read(stretch, &one[..length], other, place);
                (*left, *right) = (l * scale, r * scale);
            }
            done += count;
        }
    }
}

/// The end of a note whose key came up.
#[derive(Clone, Copy)]
struct Release {
    /// Samples until it is silent.
    left: u64,
    /// How many of the last ones fade in a straight line.
    fade: u64,
    /// This falls as well, by the same share with each sample.
    gain: f32,
    fall: f32,
}

impl Release {
    fn gain(&self) -> f32 {
        // `fade` is never 0.
        self.gain * (self.left as f32 / self.fade as f32).min(1.0)
    }

    fn next(&mut self) {
        self.left = self.left.saturating_sub(1);
        self.gain *= self.fall;
    }
}

/// A note that sounds.
struct Note {
    key: NoteKey,
    /// The note keeps its own, because the device may be given others.
    sound: SmallSound,
    plays_on: bool,
    /// How many samples of the recording go by in each sample that is played, without a bend.
    usual_speed: f64,
    speed: f64,
    /// What it was when the note was last bent, which says how to read the sound. A slide
    /// changes the speed with every sample, but this only with every step. It leaves out the
    /// vibrato, because reading in another way changes the level a little each time.
    reading_speed: f64,
    /// How far it is bent, in semitones.
    bend: f32,
    walk: Walk,
    /// The first sample after the loop, and how long that is.
    repeat: Option<(f64, f64)>,
    /// The sound is over here.
    end: f64,
    /// Which copy it reads.
    level: usize,
    /// The copy that it read before, and how many samples it can still be heard.
    before: Option<(usize, u32)>,
    /// Where and how fast that goes on as if the note had not been bent, if it copied samples.
    /// What is read between samples is slightly louder or softer, so a vibrato must not begin with that at once.
    straight: Option<(Walk, f64)>,
    /// How long it takes to move to another copy.
    moving: u32,
    /// From the velocity and the recording.
    gain: f32,
    /// How many samples it has played, until the attack is over.
    age: u64,
    attack: u64,
    release: Option<Release>,
    /// How it moves by itself.
    lines: Lines,
    /// Whether it ever did.
    has_moved: bool,
    /// How far the wheel bends it, in semitones, with the vibrato of its pressure.
    wheel: f32,
    /// How many times as fast the vibrato makes it now.
    vibrato: f64,
    /// The vibrato that pressing its key harder gives it now, in semitones.
    pressed: Pressed<1>,
    /// Where the vibrato is in its cycle, from 0 to 1, and how far it goes in each step.
    cycle: f64,
    cycle_step: f64,
    /// How loud it is by itself, as in `NoteControl`.
    loudness: f32,
    /// How far that may go in one sample.
    most_move: f32,
    /// Nothing of it was heard yet.
    is_new: bool,
    /// Falls from 1 to 0 when something else needs this note to go.
    fade: f32,
    /// How much it falls with each sample, or 0.
    fade_step: f32,
}

impl Note {
    fn new(
        key: NoteKey,
        pitch: u8,
        gain: f32,
        recording: &Recording,
        values: &Values,
        rate: f64,
    ) -> Self {
        let sound = recording.sound.clone();
        let semitones = f64::from(pitch) - f64::from(recording.key);
        let semitones = semitones - f64::from(recording.cents) / 100.0;
        let usual_speed = (semitones / 12.0).exp2() * f64::from(sound.sample_rate()) / rate;
        let frames = sound.frames();
        let from = sound.levels().first().and_then(|level| level.repeat_from);
        Self {
            key,
            plays_on: recording.plays_on,
            usual_speed,
            speed: usual_speed,
            reading_speed: usual_speed,
            bend: 0.0,
            walk: Walk {
                place: 0.0,
                went_round: false,
                is_odd: false,
            },
            repeat: from.map(|from| (frames as f64, (frames - from) as f64)),
            // The filter still gives a little sound after the last sample.
            end: frames as f64 + 2.0 * AFTER as f64,
            level: level(usual_speed, sound.levels().len()),
            sound,
            before: None,
            straight: None,
            moving: samples(FADE_SECONDS, rate).max(1) as u32,
            gain,
            age: 0,
            attack: samples(f64::from(values.attack) / 1_000.0, rate),
            release: None,
            lines: Lines::default(),
            has_moved: false,
            wheel: 0.0,
            vibrato: 1.0,
            pressed: Pressed::new(rate as f32 / STEP as f32),
            cycle: 0.0,
            cycle_step: VIBRATO_HERTZ * STEP as f64 / rate,
            loudness: 0.0,
            most_move: 1.0 / (lines::LEAST_SECONDS * rate as f32),
            is_new: true,
            fade: 1.0,
            fade_step: 0.0,
        }
    }

    /// Fades out over this many samples, or sooner if it already was.
    fn fade_out(&mut self, samples: u64) {
        self.fade_step = self.fade_step.max(1.0 / samples.max(1) as f32);
    }

    /// How loud it is, without the attack.
    fn level_now(&self) -> f32 {
        let release = self.release.map_or(1.0, |release| release.gain());
        self.gain * release * self.fade * lines::gain(self.loudness)
    }

    fn is_over(&self) -> bool {
        self.fade <= 0.0
            || self.release.is_some_and(|release| release.left == 0)
            || (self.repeat.is_none() && self.walk.place >= self.end)
    }

    /// Bends it this far from now on.
    fn bend_to(&mut self, semitones: f32) {
        // Along a line, the speed changes with every sample.
        if self.bend != semitones || self.has_moved {
            self.bend = semitones;
            self.reading_speed = self.usual_speed * (f64::from(semitones) / 12.0).exp2();
            self.speed = self.reading_speed * self.vibrato;
        }
    }

    /// How far it is bent now, in semitones.
    fn semitones(&self, now: u64) -> f32 {
        if self.has_moved {
            self.wheel + self.lines.pitch.at(now)
        } else {
            self.wheel
        }
    }

    /// Bends it as far as it should be now. Call this once for each step, and when it is told
    /// to move in another way.
    fn follow_bend(&mut self, now: u64) {
        self.bend_to(self.semitones(now));
        let level = level(self.reading_speed, self.sound.levels().len());
        if self.is_new {
            self.level = level;
        } else if self.before.is_none() && self.level != level {
            self.before = Some((self.level, self.moving));
            self.level = level;
        }
    }

    /// The vibrato for the next step, in semitones. `keyboard` is how hard all of it is pressed.
    /// Once the key is up, the note keeps what it had.
    fn next_vibrato(&mut self, keyboard: f32, now: u64) -> f32 {
        // What was struck or plucked rings by itself, so its player could not do this either.
        if self.repeat.is_none() {
            return 0.0;
        }
        if self.release.is_none() {
            let pressure = keyboard.max(self.lines.pressure.at(now));
            let to = [pressure * PRESSURE_VIBRATO];
            if self.is_new {
                self.pressed.jump(to);
            } else {
                self.pressed.go_to(to);
            }
        }
        let [most] = self.pressed.next_step();
        let place = self.cycle;
        self.cycle = (self.cycle + self.cycle_step).fract();
        if most == 0.0 {
            return 0.0;
        }
        most * (place * std::f64::consts::TAU).sin() as f32
    }

    /// Bends it as far as the wheel and the pressure say for the next step.
    fn follow(&mut self, wheel: f32, keyboard: f32, now: u64) {
        let (level, speed) = (self.level, self.speed);
        let was_moving = self.before.is_some();
        let semitones = self.next_vibrato(keyboard, now);
        self.wheel = wheel;
        self.follow_bend(now);
        let vibrato = match semitones {
            0.0 => 1.0,
            _ => (f64::from(semitones) / 12.0).exp2(),
        };
        if self.vibrato != vibrato {
            self.vibrato = vibrato;
            self.speed = self.reading_speed * vibrato;
        }
        if vibrato == 1.0 || self.speed == speed || self.is_new || was_moving {
            return;
        }
        let copied = Copied::new(&self.sound, level);
        if copied.is_some_and(|copied| copied.is_exact(speed, &self.walk)) {
            self.before = Some((level, self.moving));
            self.straight = Some((self.walk, speed));
        }
    }

    /// Moves along a line from now on.
    fn move_along(&mut self, control: NoteControl, line: Line, now: u64) {
        self.lines.set(control, line);
        if control == NoteControl::Pressure {
            // The next step follows it.
            return;
        }
        self.has_moved = true;
        if self.is_new {
            self.loudness = self.lines.loudness.at(now);
        }
        self.follow_bend(now);
    }

    /// Stops moving by itself, because its key came up.
    fn let_go(&mut self, now: u64, values: &Values, rate: f64) {
        if self.has_moved {
            self.lines.stop(now);
            self.bend_to(self.semitones(now));
        }
        self.release = Some(if self.plays_on {
            Release {
                left: samples(ON_SECONDS, rate).max(1),
                fade: samples(ON_FADE_SECONDS, rate).max(1),
                gain: 1.0,
                fall: 1.0,
            }
        } else {
            let left = release_samples(values, rate);
            Release {
                left,
                fade: left,
                gain: 1.0,
                fall: (-FALL / left as f32).exp(),
            }
        });
    }

    /// Goes one sample on.
    fn step(&mut self) {
        self.walk.step(self.speed, self.repeat);
    }

    /// Adds the next samples, at most [`STEP`].
    fn render(&mut self, reader: &Reader, left: &mut [f32], right: &mut [f32], now: u64) {
        self.is_new = false;
        // How many samples the note still slides for. The same step in pitch is the same ratio
        // in speed.
        let mut sliding = self.lines.pitch.left(now);
        let ratio = (f64::from(self.lines.pitch.slope()) / 12.0).exp2();
        let reading_speed = self.reading_speed;
        // Moving to another copy begins only between two calls.
        let old = self.before.map(|(level, _)| level);
        let mut walks = [self.walk; STEP];
        let straight_speed = self.straight.map(|(_, speed)| speed);
        let mut straight = [self.walk; STEP];
        let mut gains = [[0.0_f32; 2]; STEP];
        let mut count = 0;
        for (now, ((walk, straight), gain)) in (now..)
            .zip(walks.iter_mut().zip(&mut straight).zip(&mut gains))
            .take(left.len())
        {
            if self.is_over() {
                break;
            }
            count += 1;
            *walk = self.walk;
            if let Some((on, speed)) = &mut self.straight {
                *straight = *on;
                on.step(*speed, self.repeat);
            }
            if self.has_moved {
                let to = self.lines.loudness.at(now);
                self.loudness = towards(self.loudness, to, self.most_move);
            }
            let mut all = self.level_now();
            if self.age < self.attack {
                all *= self.age as f32 / self.attack as f32;
                self.age += 1;
            }
            let mut share = 0.0;
            if let Some((_, left)) = &mut self.before {
                share = *left as f32 / self.moving as f32;
                *left -= 1;
                if *left == 0 {
                    (self.before, self.straight) = (None, None);
                }
            }
            *gain = [all * (1.0 - share), all * share];
            if let Some(release) = &mut self.release {
                release.next();
            }
            self.fade -= self.fade_step;
            if self.fade < self.fade_step * 0.5 {
                // The steps do not add up to exactly 1.
                self.fade = 0.0;
            }
            self.step();
            if sliding > 0 {
                sliding -= 1;
                self.speed *= ratio;
                if sliding == 0 {
                    // Exactly where the line ends.
                    self.bend_to(self.semitones(now + 1));
                }
            }
        }
        let new = (Some(self.level), reading_speed, &walks);
        let old = match straight_speed {
            Some(speed) => (old, speed, &straight),
            None => (old, reading_speed, &walks),
        };
        for (which, (level, speed, walks)) in [new, old].into_iter().enumerate() {
            let copied = level.and_then(|level| Copied::new(&self.sound, level));
            let Some(copied) = copied else { continue };
            let mut sides = [[0.0_f32; STEP]; 2];
            let [one, two] = &mut sides;
            copied.read(reader, speed, &walks[..count], one, two);
            let out = left.iter_mut().zip(right.iter_mut());
            for (((left, right), gain), (l, r)) in
                out.zip(&gains[..count]).zip(one.iter().zip(two.iter()))
            {
                *left += l * gain[which];
                *right += r * gain[which];
            }
        }
    }
}

/// How loud a velocity is. It is smooth, so that nothing jumps where the loud recordings take
/// over.
fn touch(velocity: u8) -> f32 {
    match velocity {
        0 => 0.0,
        _ => (0.35 + 0.65 * f32::from(velocity.min(127)) / 127.0).powf(1.6),
    }
}

fn release_samples(values: &Values, rate: f64) -> u64 {
    samples(f64::from(values.release) / 1_000.0, rate).max(1)
}

/// A length of time as a whole number of samples.
fn samples(seconds: f64, rate: f64) -> u64 {
    // The cast cannot overflow: it stops at the largest `u64`.
    (seconds * rate).round() as u64
}

/// One place in `Voices`.
#[derive(Default)]
struct Voice {
    note: Option<Note>,
    /// The note that ended here, until `Voices` knows.
    ended: Option<NoteKey>,
}

/// Everything that `prepare` makes.
struct Playing {
    rate: f64,
    reader: &'static Reader,
    volume: Smoother,
    /// As [`Values::openness`].
    tone: Smoother,
    /// Where the tone control has got to, on each side.
    toned: [f32; 2],
    /// How far notes are bent, in semitones. Moves on once for each step.
    bend: Smoother,
    /// Where that is now.
    bend_now: f32,
    /// How hard the whole keyboard is pressed, from 0 to 1.
    pressure: f32,
    /// The sample within the current step.
    sample: usize,
    /// How many samples there have been, for `Line`.
    clock: u64,
    /// One for each place in `Voices`.
    voices: Vec<Voice>,
}

impl Playing {
    fn new(rate: f64, values: &Values, bend: f32) -> Self {
        let step_rate = rate as f32 / STEP as f32;
        Self {
            rate,
            reader: Reader::shared(),
            volume: Smoother::new(rate as f32, FADE_SECONDS as f32, values.gain()),
            tone: Smoother::new(rate as f32, TONE_SECONDS, values.openness(rate)),
            toned: [0.0; 2],
            bend: Smoother::new(step_rate, WHEEL_SECONDS, bend),
            bend_now: bend,
            pressure: 0.0,
            sample: 0,
            clock: 0,
            voices: (0..PLACES).map(|_| Voice::default()).collect(),
        }
    }

    fn reset(&mut self) {
        self.sample = 0;
        self.toned = [0.0; 2];
        for voice in &mut self.voices {
            // This frees nothing. See `fq_engine::sample`.
            *voice = Voice::default();
        }
    }

    fn notes(&mut self) -> impl Iterator<Item = &mut Note> {
        self.voices.iter_mut().filter_map(|v| v.note.as_mut())
    }

    fn is_quiet(&self) -> bool {
        self.voices.iter().all(|voice| voice.note.is_none())
    }

    /// Goes to new values of the controls. Without notes, it is there at once.
    fn follow(&mut self, values: &Values) {
        let (gain, openness) = (values.gain(), values.openness(self.rate));
        if self.is_quiet() {
            self.volume.jump(gain);
            self.tone.jump(openness);
        } else {
            self.volume.set_target(gain);
            self.tone.set_target(openness);
        }
    }

    fn set_bend(&mut self, semitones: f32) {
        // The next note goes there at once.
        if !self.is_quiet() {
            self.bend.set_target(semitones);
        }
    }

    /// Fades out every note whose sound is not one of these.
    fn keep_only(&mut self, all: &[Recording]) {
        let fade = samples(FADE_SECONDS, self.rate);
        for note in self.notes() {
            if !all.iter().any(|r| r.sound.is_same(&note.sound)) {
                note.fade_out(fade);
            }
        }
    }

    /// `bend` is where the wheel is, in semitones.
    fn start(&mut self, place: usize, mut note: Note, values: &Values, bend: f32) {
        if let Some(voice) = self.voices.get_mut(place) {
            // Something quiet may still have been fading here.
            *voice = Voice::default();
        }
        if self.is_quiet() {
            self.follow(values);
            self.bend.jump(bend);
            self.bend_now = bend;
        }
        note.follow(self.bend_now, self.pressure, self.clock);
        if let Some(voice) = self.voices.get_mut(place) {
            voice.note = Some(note);
        }
    }

    /// Moves the note of a key that is down.
    fn move_note(&mut self, key: NoteKey, control: NoteControl, line: Line) {
        let now = self.clock;
        if let Some(note) = self.notes().find(|note| note.key == key) {
            note.move_along(control, line, now);
        }
    }

    fn release(&mut self, place: usize, values: &Values) {
        let (rate, now) = (self.rate, self.clock);
        let voice = self.voices.get_mut(place);
        if let Some(note) = voice.and_then(|voice| voice.note.as_mut()) {
            note.let_go(now, values, rate);
        }
    }

    /// Makes way for another note. Returns whether the voice is already silent.
    fn cut(&mut self, place: usize) -> bool {
        let fade = samples(FADE_SECONDS, self.rate);
        let voice = self.voices.get_mut(place);
        let Some(note) = voice.and_then(|voice| voice.note.as_mut()) else {
            return true;
        };
        note.fade_out(fade);
        false
    }

    /// Tells `Voices` which places are free.
    fn free_silent(&mut self, voices: &mut Voices) {
        for (place, voice) in self.voices.iter_mut().enumerate() {
            if let Some(key) = voice.ended.take() {
                // A sound can end while its key is still down.
                voices.note_off(key, |_| {});
            }
            if voice.note.is_none() {
                voices.finished(place);
            }
        }
    }

    /// How loud each place is. A note in its attack counts at its full level.
    fn loudness(&self) -> [f32; PLACES] {
        let mut loudness = [0.0; PLACES];
        for (loudness, voice) in loudness.iter_mut().zip(&self.voices) {
            if let Some(note) = &voice.note {
                // One that is on its way out goes before any other.
                let going = if note.fade_step > 0.0 { 0.001 } else { 1.0 };
                *loudness = note.level_now() * going;
            }
        }
        loudness
    }

    /// Adds the sound to two blocks of the same length, which must be silent.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut rest = (left, right);
        while !rest.0.is_empty() {
            if self.is_quiet() && self.toned == [0.0; 2] {
                self.sample = (self.sample + rest.0.len()) % STEP;
                self.clock += rest.0.len() as u64;
                return;
            }
            if self.sample == 0 {
                self.next_step();
            }
            let frames = rest.0.len().min(STEP - self.sample);
            let (left, right) = rest;
            let (left, more_left) = left.split_at_mut(frames);
            let (right, more_right) = right.split_at_mut(frames);
            self.render_within_step(left, right);
            rest = (more_left, more_right);
            self.sample = (self.sample + frames) % STEP;
            self.clock += frames as u64;
        }
    }

    /// Bends every note as far as it should be in the next 16 samples.
    fn next_step(&mut self) {
        self.bend_now = self.bend.next_sample();
        let (bend, pressure, now) = (self.bend_now, self.pressure, self.clock);
        for note in self.notes() {
            note.follow(bend, pressure, now);
        }
    }

    fn render_within_step(&mut self, left: &mut [f32], right: &mut [f32]) {
        for voice in &mut self.voices {
            let Some(note) = &mut voice.note else {
                continue;
            };
            note.render(self.reader, left, right, self.clock);
            if note.is_over() {
                voice.ended = Some(note.key);
                // This frees nothing. See `fq_engine::sample`.
                voice.note = None;
            }
        }
        for (left, right) in left.iter_mut().zip(right) {
            let (volume, open) = (self.volume.next_sample(), self.tone.next_sample());
            for (sample, toned) in [left, right].into_iter().zip(&mut self.toned) {
                let sound = *sample * volume;
                *toned = if open >= 1.0 {
                    sound
                } else {
                    *toned + (sound - *toned) * open
                };
                if toned.abs() < QUIET {
                    *toned = 0.0;
                }
                *sample = *toned;
            }
        }
    }

    /// How many samples until everything is silent, once every key is up. `plays_on` says
    /// whether a note that starts later can play on.
    fn tail(&self, values: &Values, plays_on: bool) -> u64 {
        let released = |plays_on| match plays_on {
            true => samples(ON_SECONDS, self.rate),
            false => release_samples(values, self.rate),
        };
        let notes = self.voices.iter().filter_map(|voice| voice.note.as_ref());
        let left = notes.map(|note| match note.release {
            Some(release) => release.left,
            None => released(note.plays_on),
        });
        left.fold(released(plays_on), u64::max) + samples(TONE_TAIL_SECONDS, self.rate)
    }
}

fn descriptor() -> DeviceDescriptor {
    use Curve::{Exponential, Linear};
    let describe = |id, name: &'static str, help: &'static str, unit: &'static str, numbers| {
        let ((min, max), default, curve, smoothing_ms) = numbers;
        ParameterDescriptor {
            id: ParameterId(id),
            name: name.into(),
            group: "Sound".into(),
            main: true,
            help: Some(help.into()),
            kind: ParameterKind::Number {
                unit: unit.into(),
                min,
                max,
                default,
                curve,
                smoothing_ms,
            },
        }
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Recorded instrument".into(),
        kind: DeviceKind::Instrument,
        parameters: vec![
            describe(
                1,
                "Volume",
                "How loud the instrument is. The lowest setting is silent.",
                "dB",
                ((SILENT_DB, 6.0), 0.0, Linear, 5.0),
            ),
            describe(
                2,
                "Attack",
                "How long each note takes to reach its full loudness.",
                "ms",
                ((0.0, 2_000.0), 0.0, Linear, 0.0),
            ),
            describe(
                3,
                "Release",
                "How long a note takes to fade after you let go of the key. Short sounds and \
                 bells play to their end.",
                "ms",
                ((5.0, 5_000.0), 350.0, Exponential, 0.0),
            ),
            describe(
                4,
                "Tone",
                "Makes the sound softer and darker. The highest setting changes nothing.",
                "Hz",
                ((200.0, OPEN), OPEN, Exponential, 20.0),
            ),
        ],
    }
}
