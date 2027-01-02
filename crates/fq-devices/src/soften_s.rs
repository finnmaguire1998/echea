//! An effect that calms harsh S and T sounds, only for the moment that they last.
//!
//! ```text
//!        ┌─ how sharp, next to the rest ─┐
//! in ────┤                               ├── out
//!        └─ turn the highs down by that ─┘
//! ```
//!
//! What it takes away is worked out on its own, and is exactly nothing while nothing is sharp.

use std::sync::Arc;

use fq_dsp::filter::Filter;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::meter::{Reading, Readings};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::{from_db, narrowed};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.soften_s";

pub const AMOUNT: ParameterId = ParameterId(1);
pub const WHERE: ParameterId = ParameterId(2);
pub const SENSITIVE: ParameterId = ParameterId(3);
/// Only for the ear. Songs never store it.
pub const HEAR_WHAT_GOES: ParameterId = ParameterId(4);

const CONTROLS: usize = 4;

/// Two filters after each other, whose `q` together make the slope even and steep: 24 dB per
/// octave without a bump.
const STAGES: [f32; 2] = [0.541_196_1, 1.306_563];
/// The filters start to work this many times below Where, so that Where itself is already
/// turned down by nearly the whole amount.
const BELOW: f32 = 1.5;
/// How sharp a sound must be at each end of Sensitive, in dB next to the rest of the voice.
const LEAST_SENSITIVE_DB: f32 = -6.0;
const MOST_SENSITIVE_DB: f32 = -30.0;
/// It starts at half this much power, and does all it can from twice as much.
const STARTS: f64 = 0.5;
const WHOLE: f64 = 2.0;
/// How long the sharp part is measured over.
const MEASURE_SECONDS: f64 = 0.000_15;
/// How long the rest of the voice is remembered. An S has no other sound in it, so it must be
/// compared with the voice just before it.
const REMEMBER_SECONDS: f64 = 0.2;
/// The rest counts as at least this loud, as power. It is 70 dB below full level. Without
/// this, the faint hiss of a silent room would count as sharp.
const SILENT: f64 = 1e-7;
/// A sound must be sharp for this long before it counts. The very start of any sound has more
/// highs than lows, for less than this, because the lows take longer to rise.
const SURE_SECONDS: f64 = 0.000_35;
/// How fast it acts, how long it waits, and how fast it then lets go.
const ACT_SECONDS: f64 = 0.000_2;
const HOLD_SECONDS: f64 = 0.005;
const LET_GO_SECONDS: f64 = 0.013;
/// Less of the whole turn than this is none.
const NONE: f64 = 1e-4;

/// Turns the highs down while they are sharp next to the rest of the sound. The left and the
/// right are always turned down alike, so that the sound does not wander from side to side.
pub struct SoftenS {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl SoftenS {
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

impl Default for SoftenS {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for SoftenS {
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

    /// It acts fast enough without looking ahead.
    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }

    /// `level` is that of the whole sound that came in. The energies leave out Hear what goes.
    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// Everything that `prepare` makes.
struct Sound {
    /// The stages for the left and for the right.
    filters: [[Filter; 2]; STAGES.len()],
    /// Where the filters are, in octaves above 1 Hz, so that a glide sounds even.
    octaves: Smoother,
    /// How much each stage leaves of a sharp sound's band, from 0 to 1. Of the part above it,
    /// each leaves this much twice over, so the two stages together leave its fourth power.
    left_over: Smoother,
    /// How much power the sharp part needs, where 1 is as much as the rest.
    needs: Smoother,
    /// How much is heard of what is taken away, from 0 to 1.
    listen: Smoother,
    how_sharp: HowSharp,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            filters: STAGES.map(|q| {
                let mut filter = Filter::new(rate);
                filter.set(1_000.0, q);
                [filter.clone(), filter]
            }),
            octaves: glide(),
            left_over: glide(),
            needs: glide(),
            listen: glide(),
            how_sharp: HowSharp::new(rate.into()),
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    /// Takes the values in the order of the descriptor.
    fn follow(&mut self, values: [f32; CONTROLS]) {
        let [amount, hertz, sensitive, listen] = values;
        let needs_db =
            LEAST_SENSITIVE_DB + (MOST_SENSITIVE_DB - LEAST_SENSITIVE_DB) * sensitive / 100.0;
        let octaves = (hertz / BELOW).log2();
        for (control, value) in [
            (&mut self.octaves, octaves),
            (&mut self.left_over, from_db(-amount / 4.0)),
            (&mut self.needs, from_db(2.0 * needs_db)),
            (&mut self.listen, listen),
        ] {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
        if self.fresh {
            self.set_filters(octaves.exp2());
        }
    }

    fn set_filters(&mut self, hertz: f32) {
        let [[first, second], others @ ..] = &mut self.filters;
        first.set(hertz, STAGES[0]);
        second.set_cutoff_of(first);
        for filter in others.iter_mut().flatten() {
            filter.set_cutoff_of(first);
        }
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        for filter in self.filters.iter_mut().flatten() {
            filter.reset();
        }
        self.how_sharp.reset();
        self.fresh = true;
        self.follow(values);
    }

    /// Adds what it does to the reading, if there is one.
    fn render(&mut self, left: &mut [f32], right: &mut [f32], mut reading: Option<&mut Reading>) {
        let mut least = 1.0_f64;
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            if self.octaves.is_moving() {
                let hertz = self.octaves.next_sample().exp2();
                self.set_filters(hertz);
            }
            let input = [*left, *right].map(|side| {
                let side = if side.is_finite() { side } else { 0.0 };
                f64::from(side)
            });
            let [[first_left, first_right], [second_left, second_right]] = &mut self.filters;
            let parts = [first_left.split(input[0]), first_right.split(input[1])];
            let sharp = power(parts[0][2], parts[1][2]);
            let rest = power(parts[0][0], parts[1][0]);
            let needs = f64::from(self.needs.next_sample());
            let part = self.how_sharp.next(sharp, rest, needs);

            // Exactly 1 if nothing is sharp.
            let keep = 1.0 - part * (1.0 - f64::from(self.left_over.next_sample()));
            least = least.min(keep);
            let taken =
                |[_, band, high]: [f64; 3]| (1.0 - keep) * band + (1.0 - keep * keep) * high;
            let once = [input[0] - taken(parts[0]), input[1] - taken(parts[1])];
            let softer = [
                once[0] - taken(second_left.split(once[0])),
                once[1] - taken(second_right.split(once[1])),
            ];
            if let Some(reading) = &mut reading {
                let loudest = input[0].abs().max(input[1].abs());
                reading.level = reading.level.max(loudest as f32);
                reading.energy_in += energy(input);
                reading.energy_out += energy(softer);
            }

            let listen = f64::from(self.listen.next_sample());
            let mut output = softer;
            // Without this, the sum could change the sign of a zero.
            if listen > 0.0 {
                for (output, input) in output.iter_mut().zip(input) {
                    *output = *output * (1.0 - listen) + (input - *output) * listen;
                }
            }
            [*left, *right] = output.map(narrowed);
        }
        if let Some(reading) = reading
            && least < 1.0
        {
            // Four times over, as for Amount.
            reading.down_db = reading.down_db.max(-80.0 * least.log10() as f32);
        }
    }
}

/// Of the louder side.
fn power(left: f64, right: f64) -> f64 {
    (left * left).max(right * right)
}

fn energy([left, right]: [f64; 2]) -> f64 {
    left * left + right * right
}

/// Follows how much of the whole turn a sound needs, from 0 to 1.
struct HowSharp {
    /// How much of the way `sharp` goes with each sample.
    measure: f64,
    /// How much of `rest` is left after each sample.
    remember: f64,
    /// How much of the way `part` goes up with each sample, and how much is left of it while
    /// it lets go.
    act: f64,
    let_go: f64,
    hold_samples: u32,
    sure_samples: u32,

    /// The power of the sharp part now.
    sharp: f64,
    /// The highest power of the rest lately.
    rest: f64,
    part: f64,
    /// How many samples `part` still holds for.
    hold: u32,
    /// How many samples it has been sharp for without a break, up to `sure_samples`.
    sharp_for: u32,
}

impl HowSharp {
    fn new(rate: f64) -> Self {
        let left_after_a_sample = |seconds: f64| (-1.0 / (seconds * rate)).exp();
        Self {
            measure: 1.0 - left_after_a_sample(MEASURE_SECONDS),
            // For power, which falls twice as fast in dB.
            remember: left_after_a_sample(REMEMBER_SECONDS / 2.0),
            act: 1.0 - left_after_a_sample(ACT_SECONDS),
            let_go: left_after_a_sample(LET_GO_SECONDS),
            sure_samples: (SURE_SECONDS * rate).round() as u32,
            hold_samples: (HOLD_SECONDS * rate).round() as u32,
            sharp: 0.0,
            rest: 0.0,
            part: 0.0,
            hold: 0,
            sharp_for: 0,
        }
    }

    fn reset(&mut self) {
        (self.sharp, self.rest, self.part) = (0.0, 0.0, 0.0);
        (self.hold, self.sharp_for) = (0, 0);
    }

    /// Takes the power of the sharp part and of the rest now, and how many times the rest the
    /// sharp part must be. Gives how much of the whole turn to make.
    fn next(&mut self, sharp: f64, rest: f64, needs: f64) -> f64 {
        self.sharp += self.measure * (sharp - self.sharp);
        // Numbers extremely close to 0 can slow the processor down.
        if self.sharp < SILENT * SILENT {
            self.sharp = 0.0;
        }
        self.rest = rest.max(self.rest * self.remember).max(SILENT);
        let enough = self.rest * needs;
        let is_sharp = self.sharp > STARTS * enough;
        self.sharp_for = if is_sharp {
            self.sure_samples.min(self.sharp_for + 1)
        } else {
            0
        };
        let want = if is_sharp && self.sharp_for == self.sure_samples {
            ((self.sharp / enough - STARTS) / (WHOLE - STARTS)).min(1.0)
        } else {
            0.0
        };
        if want >= self.part {
            self.part += self.act * (want - self.part);
            self.hold = self.hold_samples;
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            self.part = want.max(self.part * self.let_go);
            if self.part < NONE {
                self.part = 0.0;
            }
        }
        self.part
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, main, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Soften S".into(),
        main,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, [min, max]: [f32; 2], default, curve| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms: GLIDE_MS,
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Soften S".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                AMOUNT,
                "Amount",
                true,
                number("dB", [0.0, 12.0], 6.0, Curve::Linear),
                "How far a sharp sound is turned down while it lasts.",
            ),
            control(
                WHERE,
                "Where",
                true,
                number("Hz", [3_000.0, 10_000.0], 6_000.0, Curve::Exponential),
                "Sound from here up counts as sharp. High voices need it higher.",
            ),
            control(
                SENSITIVE,
                "Sensitive",
                true,
                number("%", [0.0, 100.0], 50.0, Curve::Linear),
                "Turn it up to calm milder sounds too. At the lowest, only the sharpest count.",
            ),
            control(
                HEAR_WHAT_GOES,
                "Hear what goes",
                false,
                ParameterKind::Switch { default: false },
                "Hear only what is being taken away.",
            ),
        ],
    }
}
