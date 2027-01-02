//! An effect that sets how loud and how wide a sound is, and can turn its waveform upside down.

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
};

use crate::effect::{Controls, GLIDE_MS, effect_device};
use crate::level::{SILENT_DB, amplitude, narrowed};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.utility";

pub const LEVEL: ParameterId = ParameterId(1);
pub const WIDTH: ParameterId = ParameterId(2);
pub const BASS_IN_MIDDLE: ParameterId = ParameterId(3);
/// Off, Both, Left or Right, counted from 0.
pub const FLIP: ParameterId = ParameterId(4);

/// Below this, Bass in middle makes both sides the same.
const BASS_HERTZ: f32 = 120.0;
/// How long a side takes to turn over. It is silent halfway.
const FLIP_MS: f32 = 10.0;
/// How long the filter for Bass in middle rings.
const TAIL_SECONDS: f32 = 0.05;

/// Sets how loud and how wide a sound is, and which sides are upside down. At its defaults, the sound stays exactly as it is.
pub struct Utility {
    controls: Controls<4>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

effect_device!(Utility);

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    /// What the left and right are multiplied by, before anything else. It goes from 1 to −1.
    flip: [Smoother; 2],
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
    fn new(rate: f32, values: [f32; 4]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut filter = Filter::new(rate);
        filter.set_mode(FilterMode::HighPass);
        filter.set(BASS_HERTZ, 0.707);
        let mut sound = Self {
            rate,
            flip: [(); 2].map(|()| Smoother::new(rate, FLIP_MS / 1_000.0, 1.0)),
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

    fn follow(&mut self, [level, width, bass, flip]: [f32; 4]) {
        let level = amplitude(level);
        let width = width / 100.0;
        self.bass_on = bass > 0.0;
        let side = |flipped| if flipped { -1.0 } else { 1.0 };
        let [left, right] = match flip as u8 {
            1 => [true, true],
            2 => [true, false],
            3 => [false, true],
            _ => [false, false],
        }
        .map(side);
        let is_flipped = left < 0.0 || right < 0.0;
        self.at_defaults = level == 1.0 && width == 1.0 && !self.bass_on && !is_flipped;
        let [flip_left, flip_right] = &mut self.flip;
        let controls = [
            (flip_left, left),
            (flip_right, right),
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

    fn reset(&mut self, values: [f32; 4]) {
        self.filter.reset();
        self.fresh = true;
        self.follow(values);
    }

    fn is_moving(&self) -> bool {
        let mut all = [&self.level, &self.width, &self.bass]
            .into_iter()
            .chain(&self.flip);
        all.any(Smoother::is_moving)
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
            if !unchanged {
                *left *= self.flip[0].next_sample();
                *right *= self.flip[1].next_sample();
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
            control(
                FLIP,
                "Flip",
                ParameterKind::Choice {
                    names: ["Off", "Both", "Left", "Right"].map(Into::into).into(),
                    default: 0,
                },
                "Turns the waveform upside down. Try it when two recordings of the same thing \
                 sound thin together.",
            ),
        ],
    }
}
