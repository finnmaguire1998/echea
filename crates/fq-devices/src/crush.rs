//! An effect that makes a sound rough, as early digital samplers did.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};
use std::sync::Arc;

use fq_dsp::noise::Noise;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.crush";

pub const RATE: ParameterId = ParameterId(1);
pub const BITS: ParameterId = ParameterId(2);
pub const JITTER: ParameterId = ParameterId(3);
pub const SMOOTH: ParameterId = ParameterId(4);
pub const MIX: ParameterId = ParameterId(5);

/// The highest Rate. It takes every sample, however many the song has in a second.
pub const FULL_HERTZ: f32 = 48_000.0;
/// The most Bits, which leave the sound as it is.
const ALL_BITS: f32 = 16.0;
/// Rounding up makes a quiet sound louder, so it may add this much at most. 1 dB is 1.122.
const MOST_ROUNDING: f64 = 1.12;
/// Smooth starts at this part of Rate, and never higher than this many hertz.
const SMOOTH_PART: f64 = 1.0 / 3.0;
const SMOOTH_HERTZ: f64 = 8_000.0;
/// How many times its own length each of Smooth's two filters needs, one after the other, to
/// get 60 dB quieter.
const LENGTHS_60_DB: f64 = 9.3;
/// Smaller values become exactly 0, because numbers extremely close to 0 can slow the
/// processor down.
const TINY: f64 = 1e-20;
/// Where the sequence for Jitter starts. Any number does.
const SEED: u32 = 57;

/// Samples a sound again, less often and with fewer steps of loudness. False tones are the
/// point of it, so nothing here takes them away.
pub struct Crush {
    controls: Controls<5>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Crush {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and
    /// ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            sound: None,
        }
    }
}

impl Default for Crush {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Crush {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self { controls, sound } = self;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    sound.render(left, right);
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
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
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    /// How many times to sample the input for each sample of the song, up to 1.
    often: f64,
    /// How many steps of loudness there are from 0 to full level. `None` keeps them all.
    steps: Option<f64>,
    /// From 0 to 1.
    jitter: f64,
    /// How long until the next one, where 1 is the usual time between two.
    wait: f64,
    timing: Noise,
    /// What was sampled last, on the left and right.
    held: [f64; 2],
    /// Two filters in a row for each side. They always run, so that they are ready when
    /// Smooth is switched on.
    smoothed: [[f64; 2]; 2],
    /// How far each filter moves to its input with each sample. It stays below 1, so they
    /// can never go past what they are given.
    follows: f64,
    /// How much of the filters is heard, from 0 to 1.
    smooth: Smoother,
    smooth_on: bool,
    /// From 0 to 1.
    mix: Smoother,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, values: [f32; 5]) -> Self {
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            often: 1.0,
            steps: None,
            jitter: 0.0,
            wait: 0.0,
            timing: Noise::new(SEED),
            held: [0.0; 2],
            smoothed: [[0.0; 2]; 2],
            follows: 0.0,
            smooth: glide(),
            smooth_on: false,
            mix: glide(),
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    /// Only Smooth and Mix glide. The others decide what the next sample to be held is, so a
    /// change is one more step like all the rest.
    fn follow(&mut self, [hertz, bits, jitter, smooth, mix]: [f32; 5]) {
        self.often = if hertz >= FULL_HERTZ {
            1.0
        } else {
            (f64::from(hertz) / self.rate).min(1.0)
        };
        self.steps = (bits < ALL_BITS).then(|| f64::from(bits - 1.0).exp2());
        self.jitter = f64::from(jitter) / 100.0;
        let cutoff = (self.often * SMOOTH_PART).min(SMOOTH_HERTZ / self.rate);
        self.follows = follows(cutoff);
        self.smooth_on = smooth > 0.0;
        for (control, value) in [(&mut self.smooth, smooth), (&mut self.mix, mix / 100.0)] {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
    }

    fn reset(&mut self, values: [f32; 5]) {
        self.wait = 0.0;
        self.timing.reset();
        self.held = [0.0; 2];
        self.smoothed = [[0.0; 2]; 2];
        self.fresh = true;
        self.follow(values);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            for sample in [&mut *left, &mut *right] {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            if self.wait <= 0.0 {
                self.held = [&*left, &*right].map(|sample| self.rounded(f64::from(*sample)));
                let uneven = self.jitter * f64::from(self.timing.next_sample());
                // At most one for each sample of the song, so a debt is not carried on.
                self.wait = (self.wait + 1.0 + uneven).max(0.0);
            }
            self.wait -= self.often;
            let smooth = f64::from(self.smooth.next_sample());
            let mix = f64::from(self.mix.next_sample());
            let sides = [left, right].into_iter().zip(self.held);
            for ((sample, held), filters) in sides.zip(&mut self.smoothed) {
                let mut soft = held;
                for filter in filters {
                    *filter += self.follows * (soft - *filter);
                    if filter.abs() < TINY {
                        *filter = 0.0;
                    }
                    soft = *filter;
                }
                let crushed = held + smooth * (soft - held);
                let dry = f64::from(*sample);
                // The sum would lose the sign of a zero.
                if crushed != dry {
                    *sample = (dry + mix * (crushed - dry)) as f32;
                }
            }
        }
    }

    /// To the nearest step, or to the one nearer silence if the nearest is too much louder.
    fn rounded(&self, sample: f64) -> f64 {
        let Some(steps) = self.steps else {
            return sample;
        };
        let place = sample.abs() * steps;
        let nearest = place.round();
        let step = if nearest > place * MOST_ROUNDING {
            place.floor()
        } else {
            nearest
        };
        (step / steps).copysign(sample)
    }

    /// Until the last value is no longer held, and the filters are 60 dB quieter.
    fn tail(&self) -> u64 {
        let holds = self.often < 1.0 || self.jitter > 0.0;
        let hold = if holds { 2.0 / self.often } else { 0.0 };
        let rings = self.smooth_on || self.smooth.is_moving();
        let ring = if rings {
            LENGTHS_60_DB / -(1.0 - self.follows).ln()
        } else {
            0.0
        };
        (hold + ring).ceil() as u64
    }
}

/// How far a simple filter must move to its input with each sample, so that two in a row are
/// 3 dB quieter at this cutoff. That is a part of the sample rate.
fn follows(cutoff: f64) -> f64 {
    // Each filter alone changes the power by this much there. Solving its response for how
    // far it moves gives a quadratic equation.
    let power = FRAC_1_SQRT_2;
    let k = power / (1.0 - power) * (1.0 - (TAU * cutoff).cos());
    (k * k + 2.0 * k).sqrt() - k
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Crush".into(),
        main: true,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, [min, max, default]: [f32; 3], curve, smoothing_ms| {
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
        name: "Crush".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                RATE,
                "Rate",
                number("Hz", [500.0, FULL_HERTZ, 12_000.0], Curve::Exponential, 0.0),
                "How often the sound is sampled. Lower is rougher and duller.",
            ),
            control(
                BITS,
                "Bits",
                number("bits", [4.0, ALL_BITS, 10.0], Curve::Linear, 0.0),
                "How many steps of loudness there are. Fewer is grittier.",
            ),
            control(
                JITTER,
                "Jitter",
                number("%", [0.0, 100.0, 0.0], Curve::Linear, 0.0),
                "Makes the timing of the samples uneven, which adds noise.",
            ),
            control(
                SMOOTH,
                "Smooth",
                ParameterKind::Switch { default: false },
                "Softens the top of the crushed sound. It follows Rate.",
            ),
            control(
                MIX,
                "Mix",
                number("%", [0.0, 100.0, 100.0], Curve::Linear, GLIDE_MS),
                "How much of the crushed sound there is.",
            ),
        ],
    }
}
