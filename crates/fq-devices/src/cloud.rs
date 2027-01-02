//! An effect that scatters the last moments of a sound into many tiny overlapping pieces.
//!
//! Each piece is a short part of what was just heard. It fades in and out, and can play an
//! octave higher or lower, backwards, or nearer to one speaker. Where each one comes from is
//! random, but the numbers always follow the same order, so a song sounds the same each time.

use std::hint::black_box;
use std::sync::Arc;

use fq_dsp::noise::Noise;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::meter::{Piece, Reading, Readings};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::narrowed;

/// Permanent, because songs store it.
pub const ID: &str = "freequency.cloud";

pub const SIZE: ParameterId = ParameterId(1);
pub const REACH: ParameterId = ParameterId(2);
pub const AMOUNT: ParameterId = ParameterId(3);
pub const OCTAVES: ParameterId = ParameterId(4);
pub const BACKWARDS: ParameterId = ParameterId(5);
pub const WIDTH: ParameterId = ParameterId(6);
pub const MIX: ParameterId = ParameterId(7);

const CONTROLS: usize = 7;
const LONGEST_MS: f32 = 400.0;
pub const LONGEST_REACH_SECONDS: f32 = 2.0;
/// The most pieces that play at once. One that would be too many is left out.
pub const MOST_PIECES: usize = 32;
/// The sound is worked out in parts of at most this many samples.
const PART: usize = 64;
/// How many samples around its place a piece may need.
const AROUND: usize = 4;
/// How much of a piece each of its fades takes: when pieces are far apart, and when they
/// overlap a lot.
const SHORT_FADE: f32 = 0.1;
const LONG_FADE: f32 = 0.5;
/// How many pieces overlap on average where each of those begins.
const APART: f32 = 0.3;
const TOGETHER: f32 = 1.5;
/// The energy that is left of a fade, as a part of what it would be without one.
const FADE_ENERGY: f32 = 13.0 / 35.0;
/// The most that the energy of a piece is raised where pieces are far apart. Without a limit,
/// a few short ones would be far louder than the sound that they come from.
const MOST_RAISED: f32 = 4.4;
/// Any fixed number will do.
const SEED: u32 = 418;
/// Far louder than any music. It keeps the sums finite.
const LOUDEST: f32 = 1e6;

/// Scatters the last moments of a sound into tiny pieces.
pub struct Cloud {
    controls: Controls<CONTROLS>,
    playing: bool,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl Cloud {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and
    /// ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            playing: false,
            sound: None,
            readings: Arc::default(),
        }
    }
}

impl Default for Cloud {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Cloud {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate as f32, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self {
            controls,
            playing,
            sound,
            readings,
        } = self;
        let was_playing = std::mem::replace(playing, context.transport.playing);
        if was_playing
            && !*playing
            && let Some(sound) = sound
        {
            sound.stop();
        }
        if !was_playing
            && *playing
            && let Some(sound) = sound
        {
            sound.restart();
        }
        let watching = readings.is_watched().then_some(&**readings);
        let mut level = 0.0;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    if watching.is_some() {
                        let samples = left.iter().chain(right.iter());
                        level = samples.fold(level, |most: f32, sample| most.max(sample.abs()));
                    }
                    sound.render(left, right, watching);
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
        if let Some(readings) = watching {
            readings.note(Reading {
                level,
                ..Reading::default()
            });
        }
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }

    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// How fast a piece goes through the sound.
#[derive(Clone, Copy, PartialEq)]
enum Speed {
    Half,
    Same,
    Double,
}

/// A piece that is playing.
#[derive(Clone, Copy)]
struct Grain {
    /// Where it starts in the memory, counted as [`Memory`] does.
    start: usize,
    speed: Speed,
    backwards: bool,
    /// How many samples it has played, and how many it has. They are the same once it is over.
    done: usize,
    length: usize,
    /// 1 divided by how many samples each fade takes.
    fade: f32,
    /// How much of the left and the right goes to the left, and then to the right.
    gains: [[f32; 2]; 2],
}

/// Tells a sound that dies away after Stop, which is to end, from somebody who plays on.
///
/// It compares the loudest moment of each half second with that of the one before. A sound
/// that dies away only gets quieter.
struct AfterStop {
    /// Everything since Stop has been dying away.
    waits: bool,
    /// This is the half second right after Stop. It starts as loud as the song was, so it says
    /// nothing about what follows.
    first: bool,
    before: f32,
    now: f32,
    /// How many samples of this half second are over, and how many it has.
    done: usize,
    length: usize,
}

impl AfterStop {
    /// A moment this many times as loud as the half second before is a new note.
    const NEW: f32 = 1.5;
    /// A half second that is at least this loud, next to the one before, does not die away.
    const STEADY: f32 = 0.9;

    fn new(rate: f32) -> Self {
        Self {
            waits: false,
            first: false,
            before: 0.0,
            now: 0.0,
            done: 0,
            length: ((rate / 2.0) as usize).max(1),
        }
    }

    fn stop(&mut self) {
        self.waits = true;
        self.first = true;
        // So that the last moments of the song do not count as a new note.
        self.before = self.before.max(self.now);
        self.now = 0.0;
        self.done = 0;
    }

    fn forget(&mut self) {
        self.waits = false;
        self.before = 0.0;
        self.now = 0.0;
        self.done = 0;
    }

    /// Takes the next sample.
    #[inline]
    fn only_dies_away(&mut self, [left, right]: [f32; 2]) -> bool {
        self.now = self.now.max(left.abs()).max(right.abs());
        if self.now > self.before * Self::NEW {
            self.waits = false;
        }
        self.done += 1;
        if self.done == self.length {
            if !self.first && self.now >= self.before * Self::STEADY {
                self.waits = false;
            }
            self.first = false;
            self.before = self.now;
            self.now = 0.0;
            self.done = 0;
        }
        self.waits
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    values: [f32; CONTROLS],
    memory: Memory,
    /// How many of the latest samples new pieces may use. Stop starts it again from 0, so that
    /// only the pieces that have started are still heard.
    usable: usize,
    after_stop: AfterStop,
    grains: [Grain; MOST_PIECES],
    random: Noise,
    /// How many samples there are until the next piece starts.
    wait: usize,
    mix: Smoother,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let longest = LONGEST_MS / 1_000.0;
        // A piece that plays backwards at double speed moves away from the present three
        // times as fast as it plays.
        let memory = LONGEST_REACH_SECONDS.max(longest) + 3.0 * longest;
        let over = Grain {
            start: 0,
            speed: Speed::Same,
            backwards: false,
            done: 0,
            length: 0,
            fade: 1.0,
            gains: [[0.0; 2]; 2],
        };
        let mut sound = Self {
            rate,
            values,
            memory: Memory::new((memory * rate) as usize + PART + 4 * AROUND),
            usable: 0,
            after_stop: AfterStop::new(rate),
            grains: [over; MOST_PIECES],
            random: Noise::new(SEED),
            wait: 0,
            mix: Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0),
            fresh: true,
        };
        sound.reset(values);
        sound
    }

    fn follow(&mut self, values: [f32; CONTROLS]) {
        self.values = values;
        let [.., mix] = values;
        if self.fresh {
            self.mix.jump(mix / 100.0);
        } else {
            self.mix.set_target(mix / 100.0);
        }
    }

    /// New pieces only use what somebody plays from now on.
    fn stop(&mut self) {
        self.usable = 0;
        self.after_stop.stop();
    }

    /// Starts again with no sound to take from and the first random number, so that a song
    /// sounds the same each time, once the pieces that still play are over.
    fn restart(&mut self) {
        // What is in the memory can stay, because nothing may use it.
        self.usable = 0;
        self.after_stop.forget();
        self.random.reset();
        self.wait = 0;
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        for grain in &mut self.grains {
            grain.done = grain.length;
        }
        self.restart();
        self.fresh = true;
        self.follow(values);
    }

    /// From 0 to 1.
    fn chance(&mut self) -> f32 {
        (self.random.next_sample() + 1.0) / 2.0
    }

    /// Starts a piece with the sample that was written last, and works out when the next one
    /// comes.
    fn start_piece(&mut self, readings: Option<&Readings>) {
        let [size, reach, amount, octaves, backwards, width, _] = self.values;
        // Always as many numbers, whatever they are used for.
        let [apart, back, octave, up, turned, place] = [(); 6].map(|()| self.chance());
        // Not evenly, which would buzz.
        self.wait = ((self.rate / amount * (0.5 + apart)) as usize).max(1);

        let seconds = size / 1_000.0;
        let length = ((seconds * self.rate) as usize).max(2);
        let speed = match octave * 100.0 < octaves {
            true if up < 0.5 => Speed::Double,
            true => Speed::Half,
            false => Speed::Same,
        };
        let backwards = turned * 100.0 < backwards;
        // How many samples of the memory it goes through.
        let through = match speed {
            Speed::Half => length / 2,
            Speed::Same => length,
            Speed::Double => 2 * length,
        };
        // It never gets to a sample that is still to come, and never needs one that is not
        // there. Both are how many samples before the latest one it starts.
        let (nearest, needed) = match (speed, backwards) {
            (_, true) => (AROUND, through + AROUND),
            (Speed::Double, false) => (length + AROUND, AROUND),
            (_, false) => (AROUND, AROUND),
        };
        let Some(furthest) = self.usable.checked_sub(needed + 1) else {
            return;
        };
        if furthest < nearest {
            return;
        }
        let wanted = ((reach * self.rate) as usize).clamp(nearest, furthest);
        let back = nearest + (back * (wanted - nearest) as f32) as usize;
        let Some(free) = self.grains.iter_mut().find(|it| it.done >= it.length) else {
            return;
        };

        let overlap = seconds * amount;
        let crowded = ((overlap - APART) / (TOGETHER - APART)).clamp(0.0, 1.0);
        let fade = SHORT_FADE + (LONG_FADE - SHORT_FADE) * crowded;
        let energy = overlap * (1.0 - 2.0 * fade * (1.0 - FADE_ENERGY));
        let gain = (1.0 / energy).min(MOST_RAISED).sqrt();
        // At Width 0, each side stays where it is. At 100%, both go to one place together.
        let width = width / 100.0;
        let pan = (2.0 * place - 1.0) * width;
        let (right, left) = (std::f32::consts::FRAC_PI_4 * (1.0 + pan)).sin_cos();
        let both = [left, right].map(|side| width * side * std::f32::consts::FRAC_1_SQRT_2);
        let own = 1.0 - width;
        *free = Grain {
            start: self.memory.latest().wrapping_sub(back),
            speed,
            backwards,
            done: 0,
            length,
            fade: 1.0 / (fade * length as f32),
            gains: [[own + both[0], both[0]], [both[1], own + both[1]]]
                .map(|it| it.map(|g| g * gain)),
        };
        if let Some(readings) = readings {
            readings.note_piece(Piece {
                back: back as f32 / self.rate,
                length: seconds,
                octave: match speed {
                    Speed::Half => -1,
                    Speed::Same => 0,
                    Speed::Double => 1,
                },
                backwards,
                pan,
            });
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32], readings: Option<&Readings>) {
        let frames = left.len().min(right.len());
        let mut done = 0;
        while done < frames {
            self.fresh = false;
            // A piece only ever starts at the first sample of a part, which has then been
            // written. So the size of a block changes nothing.
            let starts = self.wait == 0;
            let count = if starts {
                1
            } else {
                PART.min(frames - done).min(self.wait)
            };
            // `done + count` is at most `frames`.
            let left = &mut left[done..done + count];
            let right = &mut right[done..done + count];
            for (left, right) in left.iter().zip(right.iter()) {
                let sample = [*left, *right].map(|it| if it.is_finite() { it } else { 0.0 });
                let sample = sample.map(|it| it.clamp(-LOUDEST, LOUDEST));
                self.memory.write(sample);
                self.usable = if self.after_stop.only_dies_away(sample) {
                    0
                } else {
                    self.usable + 1
                };
            }
            self.usable = self.usable.min(self.memory.most());
            if starts {
                self.start_piece(readings);
            }
            // The piece that has just started counts this sample too.
            self.wait = self.wait.saturating_sub(count);
            self.mix_part(left, right);
            done += count;
        }
    }

    /// Replaces these samples, which the memory has already, with what is heard.
    fn mix_part(&mut self, left: &mut [f32], right: &mut [f32]) {
        let count = left.len().min(PART);
        let mut wet = [[0.0; 2]; PART];
        // `count` is at most `PART`.
        let wet = &mut wet[..count];
        for grain in &mut self.grains {
            if grain.done < grain.length {
                grain.add(&self.memory, wet);
            }
        }
        if !self.mix.is_moving() && self.values[CONTROLS - 1] == 0.0 {
            // The sums could change the last bit. Only what is not a number becomes silence.
            for sample in left.iter_mut().chain(right) {
                *sample = if sample.is_finite() { *sample } else { 0.0 };
            }
            return;
        }
        for ((left, right), wet) in left.iter_mut().zip(right).zip(wet) {
            let mix = self.mix.next_sample();
            for (sample, wet) in [left, right].into_iter().zip(wet) {
                let dry = if sample.is_finite() { *sample } else { 0.0 };
                *sample = narrowed(f64::from(dry) * f64::from(1.0 - mix) + f64::from(*wet * mix));
            }
        }
    }

    /// The last piece can start with the oldest sound that Reach allows.
    fn tail(&self) -> u64 {
        let [size, reach, .., mix] = self.values;
        if mix == 0.0 && !self.mix.is_moving() {
            return 0;
        }
        let playing = self.grains.iter().map(|grain| grain.length - grain.done);
        let size = size / 1_000.0;
        let next = ((reach.max(size) + size) * self.rate) as usize + AROUND;
        playing.fold(next, usize::max) as u64
    }
}

impl Grain {
    /// Adds the next samples of the piece, until it is over.
    fn add(&mut self, memory: &Memory, wet: &mut [[f32; 2]]) {
        let read = |place: usize| memory.read(place);
        let at = |i: usize| {
            if self.backwards {
                self.start.wrapping_sub(i)
            } else {
                self.start.wrapping_add(i)
            }
        };
        self.done = match self.speed {
            Speed::Same => self.add_from(wet, |i| read(at(i))),
            // Every second sample is between two.
            Speed::Half => self.add_from(wet, |i| {
                let place = at(i / 2);
                if i.is_multiple_of(2) {
                    return read(place);
                }
                let first = if self.backwards {
                    place.wrapping_sub(2)
                } else {
                    place.wrapping_sub(1)
                };
                let [a, b, c, d] = [0, 1, 2, 3].map(|i| read(first.wrapping_add(i)));
                [0, 1].map(|side| (9.0 * (b[side] + c[side]) - a[side] - d[side]) / 16.0)
            }),
            // Takes out most of what would be too high, or it would come back as false tones.
            Speed::Double => self.add_from(wet, |i| {
                let place = at(2 * i);
                let middle = read(place);
                let pair = |far: usize| {
                    let (a, b) = (read(place.wrapping_sub(far)), read(place.wrapping_add(far)));
                    [a[0] + b[0], a[1] + b[1]]
                };
                let (near, far) = (pair(1), pair(3));
                [0, 1].map(|side| (16.0 * middle[side] + 9.0 * near[side] - far[side]) / 32.0)
            }),
        };
    }

    /// Returns how many samples have been played by then.
    #[inline]
    fn add_from(&self, wet: &mut [[f32; 2]], read: impl Fn(usize) -> [f32; 2]) -> usize {
        let count = wet.len().min(self.length - self.done);
        for (i, wet) in (self.done..).zip(wet.iter_mut().take(count)) {
            // It starts and ends at silence, and turns gently in between.
            let edge = i.min(self.length - i) as f32;
            let rise = (edge * self.fade).min(1.0);
            let level = rise * rise * (3.0 - 2.0 * rise);
            let [left, right] = read(i).map(|sample| sample * level);
            for (wet, gains) in wet.iter_mut().zip(&self.gains) {
                *wet += left * gains[0] + right * gains[1];
            }
        }
        self.done + count
    }
}

/// The latest sound, on the left and right. The oldest is replaced first.
struct Memory {
    /// Its length is a power of 2, so that every place is quick to find.
    sound: Vec<[f32; 2]>,
    /// How many samples have been written. It may start again from 0.
    written: usize,
}

impl Memory {
    fn new(length: usize) -> Self {
        let mut sound = vec![[0.0; 2]; length.next_power_of_two()];
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here, and not on the audio thread. `black_box` stops the compiler
        // from leaving this out.
        black_box(sound.as_mut_slice()).fill([0.0; 2]);
        Self { sound, written: 0 }
    }

    /// How many samples a new piece can use. The others make room for what is written while it
    /// plays.
    fn most(&self) -> usize {
        self.sound.len() - PART
    }

    /// The place of the latest sample.
    fn latest(&self) -> usize {
        self.written.wrapping_sub(1)
    }

    #[inline]
    fn read(&self, place: usize) -> [f32; 2] {
        let sample = self.sound.get(place & (self.sound.len() - 1));
        sample.copied().unwrap_or_default()
    }

    fn write(&mut self, sample: [f32; 2]) {
        let place = self.written & (self.sound.len() - 1);
        if let Some(place) = self.sound.get_mut(place) {
            *place = sample;
        }
        self.written = self.written.wrapping_add(1);
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id,
                   name: &'static str,
                   (unit, min, max, default): (&'static str, _, _, _),
                   curve,
                   help: &'static str| {
        ParameterDescriptor {
            id,
            name: name.into(),
            group: "Cloud".into(),
            main: true,
            help: Some(help.into()),
            kind: ParameterKind::Number {
                unit: unit.into(),
                min,
                max,
                default,
                curve,
                smoothing_ms: GLIDE_MS,
            },
        }
    };
    use Curve::{Exponential, Linear};
    DeviceDescriptor {
        id: ID.into(),
        name: "Cloud".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                SIZE,
                "Size",
                ("ms", 30.0, LONGEST_MS, 180.0),
                Exponential,
                "How long each piece of the sound is.",
            ),
            control(
                REACH,
                "Reach",
                ("s", 0.05, LONGEST_REACH_SECONDS, 1.0),
                Exponential,
                "How far back the pieces are taken from.",
            ),
            control(
                AMOUNT,
                "Amount",
                ("a second", 5.0, 60.0, 40.0),
                Linear,
                "How many pieces start each second. More is smoother, and about as loud.",
            ),
            control(
                OCTAVES,
                "Octaves",
                ("%", 0.0, 100.0, 30.0),
                Linear,
                "How many of the pieces play an octave higher or lower.",
            ),
            control(
                BACKWARDS,
                "Backwards",
                ("%", 0.0, 100.0, 10.0),
                Linear,
                "How many of the pieces play backwards.",
            ),
            control(
                WIDTH,
                "Width",
                ("%", 0.0, 100.0, 80.0),
                Linear,
                "How far the pieces spread between the speakers.",
            ),
            control(
                MIX,
                "Mix",
                ("%", 0.0, 100.0, 60.0),
                Linear,
                "How much of the cloud is heard. At 0 the sound stays as it is, and at 100% only the cloud is left.",
            ),
        ],
    }
}
