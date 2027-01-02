//! Sound from a microphone or another input, brought into time with the engine.
//!
//! The input device calls an audio thread of its own, which may keep another time than the
//! output: a built-in microphone and the speakers are often two devices, each with its own
//! clock. So the input's thread only puts its sound in a queue, with [`InputSender`]. The
//! [`InputNode`] takes it out again inside the engine, and is the only place that deals with
//! two clocks. Everything after it, such as recording, counts in the engine's samples.
//!
//! # Delay
//!
//! Each block of input says when it was captured, and each block of output when it will be
//! heard. The node keeps the time between the two fixed, at a whole number of the engine's
//! samples: its [`delay`](InputMeter::delay). On one clock, this hands on every sample
//! exactly as it came. On two, it resamples by the small difference between them, which it
//! follows slowly.
//!
//! So each sample of input has a **place**: the sample of the engine that was heard when it
//! was captured. Recordings use that place, so the delay itself never moves them. Only what
//! the devices add before and after those times is left to correct.

use std::f64::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};

use crate::conductor::ConductorControls;
use crate::meter::{Meter, Peak};
use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};
use crate::sound_ring::{SoundReader, SoundWriter, sound_ring};
use crate::spsc::{Consumer, Producer, channel};

/// How many frames the queue holds. That is over a third of a second at the highest rate.
const QUEUE_FRAMES: usize = 1 << 16;
const QUEUE_PACKETS: usize = 4_096;
/// An input that misses more than this starts afresh, rather than fill the queue with silence.
const MOST_MISSING: i64 = QUEUE_FRAMES as i64 / 4;
/// How much the node holds on to while it waits to begin again.
const KEPT: u64 = QUEUE_FRAMES as u64 / 2;
/// An input that sent nothing for this long is not there.
const SILENT_NANOS: f64 = 5e8;
/// On one clock, times this many samples apart are only noise.
const NOISE_FRAMES: i64 = 8;
/// On two clocks, a difference this long, in seconds, is no drift but a jump.
const JUMP_SECONDS: f64 = 0.005;
/// The input can have at most this many times as many samples a second as the engine.
const MOST_RATIO: f64 = 5.0;

/// How the input's clock relates to the output's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputClock {
    /// One device does both.
    SameDevice,
    /// Two devices follow one clock.
    Shared,
    /// Each has its own, so they drift apart.
    Separate,
}

/// One run of an input device, from when it starts until it stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStream {
    /// Another one each time that a device starts.
    pub number: u32,
    pub sample_rate: u32,
    pub clock: InputClock,
}

/// What an input device hands over at once.
#[derive(Clone, Copy, Debug)]
pub struct InputBlock<'a> {
    /// The left and right, or the same sound twice.
    pub sides: [&'a [f32]; 2],
    /// When the first sample was captured, on the clock that
    /// [`BlockClock`](crate::player::BlockClock) uses.
    pub nanos: u64,
    /// The number of the first sample, which shows how many the device skipped. `None` if
    /// nobody knows.
    pub position: Option<i64>,
    pub stream: InputStream,
}

/// A queue for an input with 1 or 2 channels. An engine needs a new one each time it is made.
pub fn input_queue(channels: usize) -> (InputSender, InputReceiver) {
    let (sound, sound_out) = sound_ring(channels, QUEUE_FRAMES);
    let (packets, packets_out) = channel(QUEUE_PACKETS);
    let sender = InputSender {
        sound,
        packets,
        written: 0,
        run: 0,
        stream: None,
        next: None,
        dropped: 0,
    };
    let receiver = InputReceiver {
        sound: sound_out,
        packets: packets_out,
    };
    (sender, receiver)
}

/// What the node needs to know about a block in the queue.
#[derive(Clone, Copy)]
struct Packet {
    /// Blocks of one run follow each other without a gap in the queue.
    run: u32,
    stream: InputStream,
    /// The number in the queue of its first frame.
    start: u64,
    frames: usize,
    /// How many frames of silence are before it, for what the device skipped.
    silent: u64,
    nanos: u64,
}

/// For the input's audio thread, which **must not drop it**.
pub struct InputSender {
    sound: SoundWriter,
    packets: Producer<Packet>,
    written: u64,
    run: u32,
    stream: Option<InputStream>,
    /// The device's number for the sample after the last one that was queued.
    next: Option<i64>,
    /// Frames that found no room since then.
    dropped: i64,
}

impl InputSender {
    /// Queues a block. If there is no room, it is left out, and silence takes its place once
    /// there is. Real-time safe.
    pub fn send(&mut self, block: InputBlock<'_>) {
        let frames = block.sides[0].len().min(block.sides[1].len());
        let mut missing = match (block.position, self.next) {
            (Some(position), Some(next)) => position.saturating_sub(next),
            _ => self.dropped,
        };
        let goes_on = self.stream == Some(block.stream);
        if !goes_on || !(0..=MOST_MISSING).contains(&missing) {
            self.stream = Some(block.stream);
            self.run = self.run.wrapping_add(1);
            self.next = None;
            self.dropped = 0;
            missing = 0;
        }
        let silent = missing as usize;
        if self.sound.room() < silent.saturating_add(frames) || !self.packets.has_room(1) {
            self.dropped = self.dropped.saturating_add_unsigned(frames as u64);
            if self.next.is_none() {
                // Without a number to compare with, count from the block that was left out.
                self.next = block.position;
            }
            return;
        }
        let [left, right] = block.sides;
        // There is room, so neither fails.
        self.sound.write_silence(silent);
        self.sound
            .write([left, right].map(|side| side.get(..frames).unwrap_or_default()));
        let start = self.written.saturating_add(silent as u64);
        self.written = start.saturating_add(frames as u64);
        let _ = self.packets.push(Packet {
            run: self.run,
            stream: block.stream,
            start,
            frames,
            silent: silent as u64,
            nanos: block.nanos,
        });
        self.dropped = 0;
        let after = |position: i64| position.saturating_add_unsigned(frames as u64);
        self.next = block.position.map(after);
    }
}

/// The other end, for an [`InputNode`].
pub struct InputReceiver {
    sound: SoundReader,
    packets: Consumer<Packet>,
}

/// Where the input's sound in this block belongs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ArrivalNow {
    /// The number of the block's first sample, counted since the node was made.
    pub(crate) start: i64,
    /// The sample that was heard when the first one here was captured. `None` if there is no
    /// input in this block.
    pub(crate) place: Option<i64>,
    /// A place in this block, and how many samples from there on are silent because they were
    /// lost.
    pub(crate) silenced: (i64, u64),
    /// How many samples were left out just before this block, to keep time.
    pub(crate) cut: u64,
}

/// What the node writes, and nodes after it read in the same block.
#[derive(Default)]
pub(crate) struct Arrival([AtomicI64; 6]);

impl Arrival {
    fn set(&self, now: ArrivalNow) {
        let words = [
            now.start,
            i64::from(now.place.is_some()),
            now.place.unwrap_or(0),
            now.silenced.0,
            now.silenced.1 as i64,
            now.cut as i64,
        ];
        for (shared, word) in self.0.iter().zip(words) {
            // Relaxed: the graph makes sure that the nodes that read these run later.
            shared.store(word, Ordering::Relaxed);
        }
    }

    /// Real-time safe.
    pub(crate) fn now(&self) -> ArrivalNow {
        // Relaxed: as in `set`.
        let words = self.0.each_ref().map(|word| word.load(Ordering::Relaxed));
        let [start, has_place, place, silent_at, silent, cut] = words;
        ArrivalNow {
            start,
            place: (has_place != 0).then_some(place),
            silenced: (silent_at, silent as u64),
            cut: cut as u64,
        }
    }
}

/// For any thread that wants to know how the input does.
pub struct InputMeter(Arc<Shown>);

#[derive(Default)]
struct Shown {
    peak: Meter,
    /// One more than the delay, or 0 if there is none.
    delay: AtomicU32,
    lost: AtomicU64,
}

impl InputMeter {
    /// The highest level since the last call, before anything changes the sound.
    pub fn take(&self) -> Peak {
        self.0.peak.take()
    }

    /// How many samples pass between capturing a sound and hearing it, without what the
    /// devices themselves add. `None` while there is no input.
    pub fn delay(&self) -> Option<u32> {
        // Relaxed: this value stands alone.
        self.0.delay.load(Ordering::Relaxed).checked_sub(1)
    }

    /// How many samples of input were lost so far.
    pub fn lost(&self) -> u64 {
        // Relaxed: this value stands alone.
        self.0.lost.load(Ordering::Relaxed)
    }
}

/// Plays what comes from an input device. Silent while there is none. It needs the time of
/// each block, so it reads from the [`Conductor`](crate::conductor::Conductor) only to run
/// after it.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct InputNode {
    input: InputReceiver,
    sample_rate: f64,
    /// See [`BlockClock`](crate::player::BlockClock).
    block_nanos: Arc<AtomicU64>,
    /// The last time that was told, and the time of the next sample if no other is.
    told: (u64, f64),
    /// The number of the next sample to play.
    now: i64,
    /// The latest block of the device that runs now.
    latest: Option<Packet>,
    /// Where this run begins in the queue.
    began: u64,
    largest: usize,
    /// More frames to keep in hand, because input came late.
    spare: f64,
    reading: Option<Reading>,
    /// The place that comes next, if this run has been heard.
    next_place: Option<i64>,
    /// Silence in the queue that was not reached yet: where it starts, and how long it is.
    gaps: [(u64, u64); 16],
    filter: Filter,
    arrival: Arc<Arrival>,
    shown: Arc<Shown>,
}

/// While there is input.
#[derive(Clone, Copy)]
struct Reading {
    /// The frame in the queue that comes next.
    at: f64,
    /// In the engine's samples.
    delay: i64,
    /// How much faster the input's clock runs than it says.
    drift: f64,
    /// How many samples were played since it began.
    age: f64,
}

impl InputNode {
    /// For blocks of up to `max_frames` samples.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    pub fn new(
        sample_rate: f64,
        max_frames: usize,
        input: InputReceiver,
        conductor: &ConductorControls,
    ) -> (Self, InputMeter) {
        check_sample_rate(sample_rate);
        let shown = Arc::<Shown>::default();
        let node = Self {
            filter: Filter::new(max_frames, input.sound.channels()),
            input,
            sample_rate,
            block_nanos: Arc::clone(conductor.beat().nanos()),
            told: (0, 0.0),
            now: 0,
            latest: None,
            began: 0,
            largest: 0,
            spare: 0.0,
            reading: None,
            next_place: None,
            gaps: [(0, 0); 16],
            arrival: Arc::default(),
            shown: Arc::clone(&shown),
        };
        (node, InputMeter(shown))
    }

    pub(crate) fn arrival(&self) -> &Arc<Arrival> {
        &self.arrival
    }

    fn read_packets(&mut self) {
        // The limit stops a busy input from holding up the sound.
        for _ in 0..QUEUE_PACKETS {
            let Some(packet) = self.input.packets.pop() else {
                return;
            };
            if self.latest.is_none_or(|latest| latest.run != packet.run) {
                self.began = packet.start;
                self.largest = 0;
                self.spare = 0.0;
                self.reading = None;
                self.next_place = None;
                self.gaps = [(0, 0); 16];
            }
            self.largest = self.largest.max(packet.frames);
            if packet.silent > 0 {
                let gap = (packet.start.saturating_sub(packet.silent), packet.silent);
                match self.gaps.iter_mut().find(|gap| gap.1 == 0) {
                    Some(free) => *free = gap,
                    // So many at once become one.
                    None => self.gaps[15].1 = self.gaps[15].1.saturating_add(gap.1),
                }
            }
            self.latest = Some(packet);
        }
    }

    /// When the first sample of this block will be heard. `None` if nobody knows.
    fn heard(&mut self, frames: usize) -> Option<f64> {
        // Relaxed: this value stands alone.
        let told = self.block_nanos.load(Ordering::Relaxed);
        // An engine that is asked for a lot renders several blocks, but hears only one time.
        let time = if told == self.told.0 {
            self.told.1
        } else {
            told as f64
        };
        self.told = (told, time + frames as f64 * 1e9 / self.sample_rate);
        (told != 0).then_some(time)
    }

    /// How many frames of input one sample of output takes, if the clocks agree.
    fn ratio(&self, stream: InputStream) -> f64 {
        f64::from(stream.sample_rate) / self.sample_rate
    }

    /// Chooses the delay, and with it what to read first.
    fn begin(&mut self, heard: f64, frames: usize) -> Option<Reading> {
        let latest = self.latest?;
        let rate = f64::from(latest.stream.sample_rate);
        let ratio = self.ratio(latest.stream);
        if !(ratio > 0.0 && ratio <= MOST_RATIO) {
            return None;
        }
        let behind = self.next_place.map(|next| self.now.saturating_sub(next));
        // Silence that stands for what the device skipped. Hearing it would only make
        // everything after it late, so go on from as close to its end as possible.
        let silence_end = behind.and_then(|behind| self.silence_after(latest, heard, behind));
        if silence_end.is_some() {
            // It was not the input's fault that it came late.
            self.spare = (self.spare - self.largest as f64).max(0.0);
        }
        // How many frames to keep in hand, because the two devices take turns. On one device
        // with blocks of one size, they always do so in the same order.
        let same = latest.stream.clock == InputClock::SameDevice && self.largest == frames;
        let in_hand = if same { 0.0 } else { self.largest as f64 };
        let ahead = self.ahead(latest.stream);
        let held = self.input.sound.held();
        let last = held.end as f64 - frames as f64 * ratio - ahead - in_hand - self.spare;
        // The shortest delay with which the block can begin at or before this frame.
        let delay_at = |frame: f64| {
            let captured = latest.nanos as f64 + (frame - latest.start as f64) * 1e9 / rate;
            let samples = (heard - captured) * self.sample_rate / 1e9;
            // A time that is a hair after a whole sample must not cost another one.
            (samples - 0.02).ceil() as i64
        };
        let mut delay = delay_at(last);
        let most = (KEPT as f64 / ratio) as i64;
        if let Some(behind) = behind {
            let soonest = silence_end.map_or(behind, |end| delay_at(end as f64).max(delay));
            if behind > most {
                self.next_place = None;
            } else if behind < delay {
                // Wait, rather than play anything twice.
                return None;
            } else {
                // Nothing but silence is left out.
                delay = soonest.min(behind);
                let skipped = behind.saturating_sub(delay) as u64;
                // Relaxed: this value stands alone.
                self.shown.lost.fetch_add(skipped, Ordering::Relaxed);
            }
        }
        let mut at = self.wanted(latest, heard, delay);
        if self.is_exact(latest.stream) {
            at = at.round();
        }
        // Silence that was left out is not in this block.
        for gap in &mut self.gaps {
            let end = gap.0.saturating_add(gap.1);
            let first = gap.0.max(at as u64).min(end);
            *gap = (first, end - first);
        }
        let first = self.began.max(held.start) as f64;
        let is_there = (at >= first) && delay >= 0 && delay <= most;
        is_there.then_some(Reading {
            at,
            delay,
            drift: 0.0,
            age: 0.0,
        })
    }

    /// Where the silence ends that the frame of this delay is in, if it is in any.
    fn silence_after(&self, latest: Packet, heard: f64, delay: i64) -> Option<u64> {
        let at = self.wanted(latest, heard, delay);
        let ends = self.gaps.iter().filter(|gap| gap.1 > 0);
        let ends = ends.map(|gap| gap.0.saturating_add(gap.1));
        // Sound that comes before that silence must be heard first.
        let first = self.gaps.iter().filter(|gap| gap.1 > 0);
        let is_next = first.map(|gap| gap.0 as f64).fold(f64::MAX, f64::min) <= at + 1.0;
        ends.filter(|end| is_next && *end as f64 > at).min()
    }

    /// The frame that was captured this many samples before the time.
    fn wanted(&self, latest: Packet, heard: f64, delay: i64) -> f64 {
        let captured = heard - latest.nanos as f64 - delay as f64 * 1e9 / self.sample_rate;
        latest.start as f64 + captured * f64::from(latest.stream.sample_rate) / 1e9
    }

    /// Whether every sample can be handed on as it is.
    fn is_exact(&self, stream: InputStream) -> bool {
        stream.clock != InputClock::Separate && self.ratio(stream) == 1.0
    }

    /// How many frames after the one it is at the filter needs.
    fn ahead(&self, stream: InputStream) -> f64 {
        if self.is_exact(stream) {
            0.0
        } else {
            (HALF as f64 * self.ratio(stream).max(1.0) * 1.01).ceil() + 1.0
        }
    }

    /// Fills the block if there is input for all of it. Returns its place, and how many
    /// samples were left out before it.
    fn read(&mut self, heard: f64, output: &mut StereoMut<'_>) -> Option<(i64, u64)> {
        let latest = self.latest?;
        let frames = output.len();
        let stream = latest.stream;
        if heard - latest.nanos as f64 > SILENT_NANOS + 1e9 * KEPT as f64 / self.sample_rate {
            self.reading = None;
        }
        let mut reading = match self.reading {
            Some(reading) => reading,
            None => self.begin(heard, frames)?,
        };
        let rate = f64::from(stream.sample_rate);
        let ratio = self.ratio(stream);
        let exact = self.is_exact(stream);
        let error = self.wanted(latest, heard, reading.delay) - reading.at;
        let most = if exact {
            NOISE_FRAMES as f64
        } else {
            JUMP_SECONDS * rate
        };
        let mut cut = 0;
        let mut step = ratio;
        if error > most {
            // The output moved on without asking, so this much of the input has no place.
            let jump = if exact { error.round() } else { error };
            reading.at += jump;
            cut = (jump / ratio).round() as u64;
        } else if error < -most {
            // The clock went back. Begin again with the next block.
            self.reading = None;
            return None;
        } else if !exact {
            // Follow the other clock: quickly at first, then so slowly that nobody hears it.
            let hertz = if reading.age < 4.0 * self.sample_rate {
                0.5
            } else {
                0.05
            };
            let speed = hertz * 2.0 * PI / self.sample_rate;
            let drift = reading.drift + speed * speed * error * frames as f64;
            reading.drift = drift.clamp(-0.002 * ratio, 0.002 * ratio);
            let pull = (1.5 * speed * error).clamp(-0.005 * ratio, 0.005 * ratio);
            step = ratio + reading.drift + pull;
        }
        let end = reading.at + step * frames as f64;
        if end + self.ahead(stream) > self.input.sound.held().end as f64 {
            // It came late. Keep more in hand from now on, and go on from here.
            if self.reading.take().is_some() {
                let most = QUEUE_FRAMES as f64 / 8.0;
                self.spare = (self.spare + self.largest as f64).min(most);
            }
            return None;
        }
        if exact {
            let first = reading.at as u64;
            let sides = [&mut *output.left, &mut *output.right];
            for (side, samples) in sides.into_iter().enumerate() {
                let side = side.min(self.input.sound.channels() - 1);
                for (sample, frame) in samples.iter_mut().zip(first..) {
                    *sample = self.input.sound.sample(frame, side);
                }
            }
        } else {
            let filter = &mut self.filter;
            filter.read(&self.input.sound, self.began, reading.at, step, output);
        }
        reading.at = end;
        reading.age += frames as f64;
        self.reading = Some(reading);
        Some((self.now.saturating_sub(reading.delay), cut))
    }

    /// The silence in the queue that this block reached: its place, and how long it is.
    fn silenced(&mut self, place: i64, frames: usize) -> (i64, u64) {
        let (Some(reading), Some(latest)) = (self.reading, self.latest) else {
            return (0, 0);
        };
        let ratio = self.ratio(latest.stream);
        let mut found = (0, 0);
        for gap in &mut self.gaps {
            if gap.1 == 0 || gap.0 as f64 >= reading.at {
                continue;
            }
            // Counted back from the end of the block.
            let back = (reading.at - gap.0 as f64) / ratio;
            let end = place.saturating_add_unsigned(frames as u64);
            let at = end.saturating_sub(back.round() as i64).max(place);
            let frames = (gap.1 as f64 / ratio).round() as u64;
            found = if found.1 == 0 {
                (at, frames)
            } else {
                (at.min(found.0), frames.saturating_add(found.1))
            };
            *gap = (0, 0);
        }
        found
    }

    /// Lets the input write over what will not be needed again.
    fn let_go(&mut self) {
        let held = self.input.sound.held();
        let before = match (self.reading, self.latest) {
            (Some(reading), Some(latest)) => {
                let behind = self.ahead(latest.stream);
                (reading.at - behind).max(0.0) as u64
            }
            _ => 0,
        };
        // What came long ago is of no use to anyone.
        let before = before.max(held.end.saturating_sub(KEPT));
        self.input.sound.let_go(before);
    }
}

impl Node for InputNode {
    fn process(&mut self, _: &[Stereo<'_>], mut output: StereoMut<'_>) {
        let frames = output.len();
        self.read_packets();
        let heard = self.heard(frames);
        let read = heard.and_then(|heard| self.read(heard, &mut output));
        let mut now = ArrivalNow {
            start: self.now,
            ..ArrivalNow::default()
        };
        if let Some((place, cut)) = read {
            now.place = Some(place);
            now.cut = cut;
            now.silenced = self.silenced(place, frames);
            self.next_place = Some(place.saturating_add_unsigned(frames as u64));
            self.shown.peak.note(Peak::of(output.left, output.right));
            // Relaxed: this value stands alone.
            let lost = cut.saturating_add(now.silenced.1);
            self.shown.lost.fetch_add(lost, Ordering::Relaxed);
        } else {
            output.left.fill(0.0);
            output.right.fill(0.0);
        }
        self.let_go();
        self.arrival.set(now);
        let delay = self.reading.map_or(0, |reading| reading.delay + 1);
        // Relaxed: this value stands alone.
        self.shown.delay.store(delay as u32, Ordering::Relaxed);
        self.now = self.now.saturating_add_unsigned(frames as u64);
    }
}

/// How many samples on each side of a place count towards the sound there.
const HALF: usize = 32;
/// How many steps of the table there are for each sample.
const STEPS: usize = 256;

/// Finds the sound between two samples, as a weighted sum of those around it.
struct Filter {
    /// One side of the weights, which are the same on both. It ends with zeros.
    weights: Box<[f32]>,
    /// The frames that a block needs, for each side.
    near: [Box<[f32]>; 2],
}

impl Filter {
    fn new(max_frames: usize, channels: usize) -> Self {
        // A wave fades in and out with this window, which decides how sharp the filter is.
        let bessel = |x: f64| {
            let mut term = 1.0;
            let mut sum = 1.0;
            for k in 1..40 {
                term *= (x / 2.0 / f64::from(k)).powi(2);
                sum += term;
            }
            sum
        };
        let weight = |step: usize| {
            let x = step as f64 / STEPS as f64;
            let edge = x / HALF as f64;
            if edge >= 1.0 {
                return 0.0;
            }
            // Just below the highest sound that the samples can hold.
            let wave = 0.95 * PI * x;
            let sinc = if step == 0 { 1.0 } else { wave.sin() / wave };
            0.95 * sinc * bessel(8.6 * (1.0 - edge * edge).sqrt()) / bessel(8.6)
        };
        let near = (max_frames as f64 * MOST_RATIO * 1.01) as usize;
        let near = near + 2 * (HALF as f64 * MOST_RATIO * 1.01) as usize + 8;
        let side = |is_used: bool| vec![0.0; if is_used { near } else { 0 }].into();
        Self {
            weights: (0..=HALF * STEPS + 1).map(|s| weight(s) as f32).collect(),
            near: [side(true), side(channels > 1)],
        }
    }

    /// Plays from a place in the queue, this many frames at a time. Nothing before `began`
    /// counts. Real-time safe.
    fn read(&mut self, sound: &SoundReader, began: u64, at: f64, step: f64, out: &mut StereoMut) {
        // Fewer samples a second can hold less, so the weights spread over more frames.
        let spread = step.max(1.0);
        let reach = (HALF as f64 * spread).floor() as i64;
        let first = at.floor() as i64 - reach;
        let last = (at + step * out.len() as f64).floor() as i64 + reach + 1;
        let channels = sound.channels();
        for (side, near) in self.near.iter_mut().enumerate().take(channels) {
            for (near, frame) in near.iter_mut().zip(first..=last) {
                let is_there = frame >= began as i64;
                *near = if is_there {
                    sound.sample(frame as u64, side)
                } else {
                    0.0
                };
            }
        }
        let steps = STEPS as f64 / spread;
        for index in 0..out.len() {
            let place = at - first as f64 + step * index as f64;
            let middle = place.floor() as i64;
            let mut sums = [0.0_f32; 2];
            for frame in (middle - reach).max(0)..=middle + reach {
                let away = (frame as f64 - place).abs() * steps;
                let whole = away as usize;
                let part = (away - whole as f64) as f32;
                let (Some(here), Some(next)) =
                    (self.weights.get(whole), self.weights.get(whole + 1))
                else {
                    continue;
                };
                let weight = here + (next - here) * part;
                for (sum, near) in sums.iter_mut().zip(&self.near) {
                    *sum += near.get(frame as usize).copied().unwrap_or(0.0) * weight;
                }
            }
            let level = (1.0 / spread) as f32;
            if let (Some(left), Some(right)) = (out.left.get_mut(index), out.right.get_mut(index)) {
                *left = sums[0] * level;
                *right = sums[channels - 1] * level;
            }
        }
    }
}

#[cfg(test)]
mod tests;
