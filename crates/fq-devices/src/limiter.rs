//! An effect that makes a sound louder while no peak passes a ceiling.
//!
//! ```text
//!                ┌─ peaks ─ how far to turn it down ─┐
//! in ── louder ──┤                                   ├── out
//!                └─ wait ────────────────────────────┘
//! ```
//!
//! The sound waits for a moment, so that it is already turned down when a peak comes out.

use std::f64::consts::LN_10;
use std::sync::Arc;

use fq_dsp::loudness::PeakFinder;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::meter::{Reading, Readings};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::from_db;

/// Permanent, because songs store it.
pub const ID: &str = "freequency.limiter";

pub const LOUDER: ParameterId = ParameterId(1);
pub const CEILING: ParameterId = ParameterId(2);
pub const RECOVER: ParameterId = ParameterId(3);
pub const AUTO_RECOVER: ParameterId = ParameterId(4);

const CONTROLS: usize = 4;

/// How long it takes to turn a peak down. The sound waits for a little longer than this.
const AHEAD_SECONDS: f64 = 0.0015;
/// It aims this far below the ceiling, in dB, for the small errors that are left between
/// samples.
const MARGIN_DB: f32 = 0.1;
/// The highest level it counts, far above any real sound. It leaves room for the peaks between
/// such samples, which a number could not hold otherwise.
const MOST: f64 = 1e30;
/// How fast Auto recover lets go of a short peak.
const QUICK_SECONDS: f64 = 0.08;
/// How long a sound must be loud before Auto recover counts it as a long loud part, and how
/// slowly it lets go of one.
const SLOW_RISE_SECONDS: f64 = 0.3;
const SLOW_FALL_SECONDS: f64 = 1.5;
/// Turning the sound down by less than this, in dB, is nothing. Numbers extremely close to 0
/// can slow the processor down.
const NOTHING_DB: f64 = 1e-6;

/// Turns a sound up, and turns it down again just before each peak that would pass the
/// ceiling. The left and the right are always turned down alike, so that the sound does not
/// wander from side to side.
pub struct Limiter {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl Limiter {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and ignores
    /// controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            sound: None,
            readings: Arc::default(),
        }
    }
}

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Limiter {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate as f32, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self {
            controls,
            sound,
            readings,
        } = self;
        let mut reading = readings.is_watched().then(Reading::default);
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    sound.render(left, right, reading.as_mut());
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
        if let Some(reading) = reading {
            readings.note(reading);
        }
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        self.sound.as_ref().map_or(0, Sound::latency)
    }

    /// Only what is still waiting.
    fn tail(&self) -> Tail {
        Tail::Samples(self.latency_samples().into())
    }

    /// `level` is the highest peak after Louder. The energies stay 0, because nothing here
    /// needs them.
    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// Everything that `prepare` makes.
struct Sound {
    /// How many times louder the sound gets.
    louder: Smoother,
    /// Where it aims, as a level where 1 is full.
    aim: Smoother,
    finder: PeakFinder,
    turn: Turn,
    /// The sound after Louder, until it comes out. Never empty.
    waiting: Box<[[f32; 2]]>,
    /// Where the oldest of `waiting` is. Always inside.
    at: usize,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let ahead = ((AHEAD_SECONDS * f64::from(rate)).round() as usize).max(1);
        let mut sound = Self {
            louder: glide(),
            aim: glide(),
            finder: PeakFinder::new(),
            turn: Turn::new(rate.into(), ahead),
            // A peak is found this much later, and the turn for it is whole after the last of
            // the `ahead` samples that its mean covers.
            waiting: vec![[0.0; 2]; PeakFinder::DELAY + ahead - 1].into(),
            at: 0,
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn latency(&self) -> u32 {
        self.waiting.len() as u32
    }

    /// Takes the values in the order of the descriptor.
    fn follow(&mut self, values: [f32; CONTROLS]) {
        let [louder, ceiling, recover, auto_recover] = values;
        // These only change how fast it lets go, so they need no glide.
        self.turn.set(recover, auto_recover >= 0.5);
        for (control, value) in [
            (&mut self.louder, from_db(louder)),
            (&mut self.aim, from_db(ceiling - MARGIN_DB)),
        ] {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        // This much silence leaves nothing of the old sound in it.
        for _ in 0..2 * PeakFinder::DELAY {
            self.finder.next(0.0, 0.0);
        }
        self.turn.reset();
        self.waiting.fill([0.0; 2]);
        self.at = 0;
        self.fresh = true;
        self.follow(values);
    }

    /// Adds what it does to the reading, if there is one.
    fn render(&mut self, left: &mut [f32], right: &mut [f32], mut reading: Option<&mut Reading>) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            let louder = f64::from(self.louder.next_sample());
            let loud = [*left, *right].map(|side| {
                let side = if side.is_finite() { side } else { 0.0 };
                (f64::from(side) * louder).clamp(-MOST, MOST) as f32
            });
            let peak = self.finder.next(loud[0], loud[1]);
            let aim = self.aim.next_sample();
            let over = if peak > aim {
                20.0 * (f64::from(peak) / f64::from(aim)).log10()
            } else {
                0.0
            };
            let down = self.turn.next(over);
            if let Some(reading) = &mut reading {
                reading.level = reading.level.max(peak);
                reading.down_db = reading.down_db.max(down as f32);
            }

            // Exactly 1 if there is nothing to turn down.
            let gain = (down * (-LN_10 / 20.0)).exp();
            let out = std::mem::replace(&mut self.waiting[self.at], loud);
            self.at = after(self.at, self.waiting.len());
            [*left, *right] = out.map(|side| (f64::from(side) * gain) as f32);
        }
    }
}

/// The next place in a ring of this length.
fn after(at: usize, length: usize) -> usize {
    if at + 1 < length { at + 1 } else { 0 }
}

/// How far the sound is turned down from one sample to the next. Everything here is in dB.
struct Turn {
    rate: f64,
    /// How much of `peak` is left after each sample, from Recover.
    fall: f64,
    auto_recover: bool,
    quick_fall: f64,
    slow_rise: f64,
    slow_fall: f64,

    highest: Highest,
    /// Rises at once, and then falls.
    peak: f64,
    /// These two are for Auto recover. They always run, so that switching it does not jump.
    /// `quick` lets go as fast as after a short peak.
    quick: f64,
    /// Only rises if the sound is loud for long, and then falls slowly. It must follow `quick`
    /// and never `peak`. Otherwise each would hold the other up, and it would never let go.
    slow: f64,
    mean: Mean,
}

impl Turn {
    fn new(rate: f64, ahead: usize) -> Self {
        Self {
            rate,
            fall: 0.0,
            auto_recover: false,
            quick_fall: left_after_a_sample(QUICK_SECONDS, rate),
            slow_rise: 1.0 - left_after_a_sample(SLOW_RISE_SECONDS, rate),
            slow_fall: 1.0 - left_after_a_sample(SLOW_FALL_SECONDS, rate),
            highest: Highest::new(ahead),
            peak: 0.0,
            quick: 0.0,
            slow: 0.0,
            mean: Mean::new(ahead),
        }
    }

    /// Recover is in milliseconds, and always far longer than the mean.
    fn set(&mut self, recover: f32, auto_recover: bool) {
        // The mean makes the turn come half its length later, which would add to the time set.
        let seconds = f64::from(recover) / 1_000.0 - AHEAD_SECONDS / 2.0;
        self.fall = left_after_a_sample(seconds, self.rate);
        self.auto_recover = auto_recover;
    }

    fn reset(&mut self) {
        (self.peak, self.quick, self.slow) = (0.0, 0.0, 0.0);
        self.highest.reset();
        self.mean.reset();
    }

    /// Takes how far the newest peak is over, and gives how far to turn down what comes out.
    /// Each value in the mean already covers the peak that is about to come out, so the mean
    /// can never be too small.
    fn next(&mut self, over: f64) -> f64 {
        let most = self.highest.next(over);
        self.quick = something(most.max(self.quick * self.quick_fall));
        self.slow = if self.quick > self.slow {
            self.slow + self.slow_rise * (self.quick - self.slow)
        } else {
            something(self.slow + self.slow_fall * (self.quick - self.slow))
        };
        let (floor, fall) = if self.auto_recover {
            (self.slow.min(self.peak), self.quick_fall)
        } else {
            (0.0, self.fall)
        };
        self.peak = something(most.max(floor + (self.peak - floor) * fall));
        self.mean.next(self.peak)
    }
}

/// The highest of the last values. It keeps only those that can still become the highest,
/// so each value is added once and taken away once, and never more than fit.
struct Highest {
    /// How many samples ago each came, as the sample it came on, and the value. They fall from
    /// the first to the last. Never empty.
    values: Box<[(u64, f64)]>,
    /// Where the first is. Always inside.
    first: usize,
    /// How many there are.
    count: usize,
    now: u64,
}

impl Highest {
    fn new(length: usize) -> Self {
        Self {
            values: vec![(0, 0.0); length].into(),
            first: 0,
            count: 0,
            now: 0,
        }
    }

    fn reset(&mut self) {
        (self.first, self.count, self.now) = (0, 0, 0);
    }

    fn next(&mut self, value: f64) -> f64 {
        let length = self.values.len();
        if self.count > 0 && self.values[self.first].0 + length as u64 <= self.now {
            self.first = after(self.first, length);
            self.count -= 1;
        }
        // The first and the count are at most one length each, so this is inside.
        let place = |count: usize| (self.first + count) % length;
        while self.count > 0 && self.values[place(self.count - 1)].1 <= value {
            self.count -= 1;
        }
        // The oldest has just gone, so there is always room.
        self.values[place(self.count)] = (self.now, value);
        self.count += 1;
        self.now += 1;
        self.values[self.first].1
    }
}

/// The mean of the last values.
struct Mean {
    /// Never empty.
    values: Box<[f64]>,
    /// Where the oldest is. Always inside.
    at: usize,
    sum: f64,
}

impl Mean {
    fn new(length: usize) -> Self {
        Self {
            values: vec![0.0; length].into(),
            at: 0,
            sum: 0.0,
        }
    }

    fn reset(&mut self) {
        self.values.fill(0.0);
        (self.at, self.sum) = (0, 0.0);
    }

    fn next(&mut self, value: f64) -> f64 {
        self.sum += value - self.values[self.at];
        self.values[self.at] = value;
        self.at = after(self.at, self.values.len());
        if self.at == 0 {
            // Afresh, so that rounding never builds up.
            self.sum = self.values.iter().sum();
        }
        // Rounding could take it below 0.
        (self.sum / self.values.len() as f64).max(0.0)
    }
}

/// How much is left after one sample of something that falls to 37% in this time.
fn left_after_a_sample(seconds: f64, rate: f64) -> f64 {
    (-1.0 / (seconds * rate)).exp()
}

/// Exactly 0 if it is next to nothing.
fn something(db: f64) -> f64 {
    if db < NOTHING_DB { 0.0 } else { db }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, main, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Limiter".into(),
        main,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, [min, max]: [f32; 2], default, curve, smoothing_ms| {
        ParameterKind::Number {
            unit: unit.into(),
            min,
            max,
            default,
            curve,
            smoothing_ms,
        }
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Limiter".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                LOUDER,
                "Louder",
                true,
                number("dB", [0.0, 24.0], 0.0, Curve::Linear, GLIDE_MS),
                "How far the sound is turned up into the ceiling.",
            ),
            control(
                CEILING,
                "Ceiling",
                true,
                number("dB", [-12.0, 0.0], -1.0, Curve::Linear, GLIDE_MS),
                "No peak goes above this.",
            ),
            control(
                RECOVER,
                "Recover",
                true,
                number("ms", [10.0, 1_000.0], 80.0, Curve::Exponential, 0.0),
                "How soon it lets go after a peak.",
            ),
            control(
                AUTO_RECOVER,
                "Auto recover",
                false,
                ParameterKind::Switch { default: true },
                "Lets go quickly after a short peak and slowly after a long loud part.",
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_and_the_mean_are_those_of_the_last_values() {
        for length in [1, 2, 7, 72] {
            let (mut highest, mut mean) = (Highest::new(length), Mean::new(length));
            // The second time, nothing of the first may be left.
            for _ in 0..2 {
                let (mut bits, mut values) = (1_u32, vec![0.0; length]);
                for i in 0..2_000 {
                    bits = bits.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    // Few different values, so that many are equal, and long ways down.
                    let value = match i / 300 % 3 {
                        0 => f64::from(bits >> 29),
                        1 => f64::from(300 - i % 300),
                        _ => 0.0,
                    };
                    values.push(value);
                    let last = &values[values.len() - length..];
                    let most = last.iter().copied().fold(0.0, f64::max);
                    assert_eq!(highest.next(value), most, "{i} of {length}");
                    let sum: f64 = last.iter().sum();
                    assert!((mean.next(value) - sum / length as f64).abs() < 1e-9);
                }
                highest.reset();
                mean.reset();
            }
        }
    }
}
