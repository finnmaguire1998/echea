//! An effect that sets how loud and how wide a sound is.

use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.utility";

pub const LEVEL: ParameterId = ParameterId(1);
pub const WIDTH: ParameterId = ParameterId(2);
pub const BASS_IN_MIDDLE: ParameterId = ParameterId(3);

/// The lowest Level, which is silent.
const SILENT_DB: f32 = -60.0;
/// Below this, Bass in middle makes both sides the same.
const BASS_HERTZ: f32 = 120.0;
/// How long the filter for Bass in middle rings.
const TAIL_SECONDS: f32 = 0.05;

/// Sets how loud and how wide a sound is. At its defaults, the sound stays exactly as it is.
pub struct Utility {
    controls: Controls<3>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Utility {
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

impl Default for Utility {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Utility {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate as f32, self.controls.values));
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
    rate: f32,
    /// How many times louder the sound gets.
    level: Smoother,
    /// From 0 to 2.
    width: Smoother,
    /// How much of the filter is heard, from 0 to 1.
    bass: Smoother,
    /// Whether Bass in middle is switched on.
    bass_on: bool,
    /// Takes the bass out of the difference between the sides. It always runs, so that it is
    /// ready when it is switched on.
    filter: Filter,
    /// Every control is at its default. A glide may not have arrived yet.
    at_defaults: bool,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; 3]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut filter = Filter::new(rate);
        filter.set_mode(FilterMode::HighPass);
        filter.set(BASS_HERTZ, 0.707);
        let mut sound = Self {
            rate,
            level: glide(),
            width: glide(),
            bass: glide(),
            bass_on: false,
            filter,
            at_defaults: true,
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn follow(&mut self, [level, width, bass]: [f32; 3]) {
        let level = if level <= SILENT_DB {
            0.0
        } else {
            10_f32.powf(level / 20.0)
        };
        let width = width / 100.0;
        self.bass_on = bass > 0.0;
        self.at_defaults = level == 1.0 && width == 1.0 && !self.bass_on;
        let controls = [
            (&mut self.level, level),
            (&mut self.width, width),
            (&mut self.bass, bass),
        ];
        for (control, value) in controls {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
    }

    fn reset(&mut self, values: [f32; 3]) {
        self.filter.reset();
        self.fresh = true;
        self.follow(values);
    }

    fn is_moving(&self) -> bool {
        self.level.is_moving() || self.width.is_moving() || self.bass.is_moving()
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            // The sums could change the last bit, so leave them out where they do nothing.
            let unchanged = self.at_defaults && !self.is_moving();
            for sample in [&mut *left, &mut *right] {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            // These are wide enough that the loudest sound cannot become infinite.
            let sides = [f64::from(*left), f64::from(*right)];
            let side = (sides[0] - sides[1]) / 2.0;
            let without_bass = f64::from(self.filter.process(side as f32));
            if unchanged {
                continue;
            }
            let level = f64::from(self.level.next_sample());
            let width = f64::from(self.width.next_sample());
            let bass = f64::from(self.bass.next_sample());
            let kept = side + bass * (without_bass - side);
            let change = width * kept - side;
            *left = narrowed((sides[0] + change) * level);
            *right = narrowed((sides[1] - change) * level);
        }
    }

    fn tail(&self) -> u64 {
        if self.bass_on || self.bass.is_moving() {
            (TAIL_SECONDS * self.rate).ceil() as u64
        } else {
            0
        }
    }
}

/// Limits the sample to what fits.
fn narrowed(sample: f64) -> f32 {
    sample.max(f64::from(f32::MIN)).min(f64::from(f32::MAX)) as f32
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Utility".into(),
        main: true,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, min, max, default| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve: Curve::Linear,
        smoothing_ms: GLIDE_MS,
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Utility".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                LEVEL,
                "Level",
                number("dB", SILENT_DB, 24.0, 0.0),
                "How loud the sound is after this effect.",
            ),
            control(
                WIDTH,
                "Width",
                number("%", 0.0, 200.0, 100.0),
                "0 is the same in both speakers. More than 100 spreads the sound wider.",
            ),
            control(
                BASS_IN_MIDDLE,
                "Bass in middle",
                ParameterKind::Switch { default: false },
                "Keeps the low notes the same in both speakers, so they stay solid.",
            ),
        ],
    }
}
