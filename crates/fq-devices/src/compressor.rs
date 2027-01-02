//! An effect that evens out the loud and quiet moments of a sound. It can also listen to
//! another sound, given as a second input, so that a kick makes a bass dip.
//!
//! ```text
//!        ┌─ ear ─ how far to turn it down ─┐
//! in ────┤                                 ├─ blend ─ level ─── out
//!        └─────────────────────────────────┘
//! ```

use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::meter::{Reading, Readings};
use fq_engine::plan::Stereo;

use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::{from_db, narrowed};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.compressor";

pub const STARTS_AT: ParameterId = ParameterId(1);
/// Only for the ear. Songs never store it.
pub const LISTEN: ParameterId = ParameterId(2);
pub const STRENGTH: ParameterId = ParameterId(3);
pub const ATTACK: ParameterId = ParameterId(4);
pub const RELEASE: ParameterId = ParameterId(5);
pub const AUTO_RELEASE: ParameterId = ParameterId(6);
pub const KEEP_BASS_OUT: ParameterId = ParameterId(7);
pub const BLEND: ParameterId = ParameterId(8);
pub const LEVEL: ParameterId = ParameterId(9);
pub const KEEP_HIGHS_OUT: ParameterId = ParameterId(10);

const CONTROLS: usize = 10;

/// The curve bends this far below and above where it starts, in dB.
const BEND_DB: f32 = 3.0;
/// At this setting, Keep bass out is off.
const ALL_BASS_HERTZ: f32 = 20.0;
/// At this setting, Keep highs out is off.
const ALL_HIGHS_HERTZ: f32 = 20_000.0;
/// Flat, so that the filter does not ring.
const FLAT_Q: f32 = 0.707;
/// How long it waits before it lets go. Without this, it would follow each single wave of a
/// low note.
const HOLD_SECONDS: f64 = 0.01;
/// How fast Auto release lets go of a short peak.
const QUICK_SECONDS: f64 = 0.08;
/// How long a sound must be loud before Auto release counts it as a long loud part, and how
/// slowly it lets go of one.
const SLOW_RISE_SECONDS: f64 = 0.3;
const SLOW_FALL_SECONDS: f64 = 1.5;
/// Turning the sound down by less than this, in dB, is nothing. Numbers extremely close to 0
/// can slow the processor down.
const NOTHING_DB: f64 = 1e-6;
/// Far below where the curve can start. It stands for silence, which has no level in dB.
const SILENT: f32 = 1e-9;

/// How far a steady sound at this level is turned down, in dB, from 0 up.
pub fn turned_down(level_db: f32, starts_at_db: f32, strength: f32) -> f32 {
    (1.0 - 1.0 / strength) * bent(level_db - starts_at_db)
}

/// How far a level counts as over where the curve starts, in dB. It bends softly.
fn bent(over: f32) -> f32 {
    if over <= -BEND_DB {
        0.0
    } else if over < BEND_DB {
        (over + BEND_DB).powi(2) / (4.0 * BEND_DB)
    } else {
        over
    }
}

/// Turns down what is louder than a level. The left and the right are always turned down
/// alike, so that the sound does not wander from side to side.
pub struct Compressor {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl Compressor {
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

impl Default for Compressor {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Compressor {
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
        // The sound to listen to, if it is not its own.
        let key = context.inputs.get(1).copied();
        let mut done = 0;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                let frames = left.len().min(right.len());
                if let Some(sound) = sound {
                    let key = key.map(|key| Stereo {
                        left: key.left.get(done..done + frames).unwrap_or(&[]),
                        right: key.right.get(done..done + frames).unwrap_or(&[]),
                    });
                    sound.render(left, right, key, reading.as_mut());
                }
                done += frames;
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

    /// It does not look ahead, so a very sharp start can slip through.
    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }

    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// Everything that `prepare` makes.
struct Sound {
    ear: Ear,
    turn: Turn,
    /// In dB.
    starts_at: Smoother,
    /// 1 divided by Strength.
    slope: Smoother,
    /// How much of the sound is the one that is turned down, from 0 to 1.
    blend: Smoother,
    /// How many times louder the sound gets.
    level: Smoother,
    /// How much is heard of the sound that sets it off, from 0 to 1.
    listen: Smoother,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            ear: Ear::new(rate),
            turn: Turn::new(rate.into()),
            starts_at: glide(),
            slope: glide(),
            blend: glide(),
            level: glide(),
            listen: glide(),
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    /// Takes the values in the order of the descriptor.
    fn follow(&mut self, values: [f32; CONTROLS]) {
        let [
            starts_at,
            strength,
            attack,
            release,
            auto_release,
            keep_bass_out,
            keep_highs_out,
            blend,
            level,
            listen,
        ] = values;
        self.ear.follow(keep_bass_out, keep_highs_out, self.fresh);
        // These only change how fast it turns, so they need no glide.
        self.turn.set(attack, release, auto_release >= 0.5);
        let controls = [
            (&mut self.starts_at, starts_at),
            (&mut self.slope, 1.0 / strength),
            (&mut self.blend, blend / 100.0),
            (&mut self.level, from_db(level)),
            (&mut self.listen, listen),
        ];
        for (control, value) in controls {
            glide(control, value, self.fresh);
        }
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        self.ear.reset();
        self.turn.reset();
        self.fresh = true;
        self.follow(values);
    }

    /// Adds what it does to the reading, if there is one.
    fn render(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<Stereo<'_>>,
        mut reading: Option<&mut Reading>,
    ) {
        let finite = |side: f32| if side.is_finite() { side } else { 0.0 };
        for (at, (left, right)) in left.iter_mut().zip(right).enumerate() {
            self.fresh = false;
            let input = [*left, *right].map(finite);
            // Missing sound is silence.
            let from = key.map_or(input, |key| {
                [key.left, key.right].map(|side| finite(side.get(at).copied().unwrap_or(0.0)))
            });
            let heard = self.ear.hear(from);
            let loudest = narrowed(heard[0].abs().max(heard[1].abs()));

            let level_db = 20.0 * loudest.max(SILENT).log10();
            let over = level_db - self.starts_at.next_sample();
            let want = (1.0 - self.slope.next_sample()) * bent(over);
            let down_db = self.turn.next(want.into()) as f32;

            let gain = f64::from(from_db(-down_db));
            let turned = 1.0 + f64::from(self.blend.next_sample()) * (gain - 1.0);
            let blended = input.map(|side| f64::from(side) * turned);
            if let Some(reading) = &mut reading {
                reading.level = reading.level.max(loudest);
                reading.down_db = reading.down_db.max(down_db);
                reading.energy_in += energy(input.map(f64::from));
                reading.energy_out += energy(blended);
            }

            let level = f64::from(self.level.next_sample());
            let mut output = blended.map(|side| side * level);
            let listen = f64::from(self.listen.next_sample());
            // Without this, the sum could change the sign of a zero.
            if listen > 0.0 {
                for (output, heard) in output.iter_mut().zip(heard) {
                    *output = faded(*output, heard, listen);
                }
            }
            [*left, *right] = output.map(narrowed);
        }
    }
}

fn glide(control: &mut Smoother, value: f32, at_once: bool) {
    if at_once {
        control.jump(value);
    } else {
        control.set_target(value);
    }
}

/// Exact at both ends.
fn faded(from: f64, to: f64, part: f64) -> f64 {
    from * (1.0 - part) + to * part
}

fn energy([left, right]: [f64; 2]) -> f64 {
    left * left + right * right
}

/// Hears the sound that sets the effect off, which has less bass if Keep bass out is on,
/// and fewer highs if Keep highs out is on.
struct Ear {
    bass: Cut,
    highs: Cut,
}

impl Ear {
    fn new(rate: f32) -> Self {
        Self {
            bass: Cut::new(rate, FilterMode::HighPass),
            highs: Cut::new(rate, FilterMode::LowPass),
        }
    }

    fn follow(&mut self, bass_hertz: f32, highs_hertz: f32, at_once: bool) {
        let on = bass_hertz > ALL_BASS_HERTZ;
        self.bass.follow(bass_hertz, on, at_once);
        let on = highs_hertz < ALL_HIGHS_HERTZ;
        self.highs.follow(highs_hertz, on, at_once);
    }

    fn reset(&mut self) {
        self.bass.reset();
        self.highs.reset();
    }

    fn hear(&mut self, input: [f32; 2]) -> [f64; 2] {
        let heard = self.bass.hear(input.map(f64::from));
        self.highs.hear(heard)
    }
}

/// One of the ear's filters.
struct Cut {
    /// How much of the filter is heard, from 0 to 1.
    part: Smoother,
    /// In octaves above 1 Hz, so that a glide sounds even.
    hertz: Smoother,
    /// On the left and right. They always run, so that they are ready when the filter is
    /// switched on.
    filters: [Filter; 2],
}

impl Cut {
    fn new(rate: f32, mode: FilterMode) -> Self {
        let filter = || {
            let mut filter = Filter::new(rate);
            filter.set_mode(mode);
            filter
        };
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        Self {
            part: glide(),
            hertz: glide(),
            filters: [filter(), filter()],
        }
    }

    fn follow(&mut self, hertz: f32, on: bool, at_once: bool) {
        glide(&mut self.part, f32::from(on), at_once);
        glide(&mut self.hertz, hertz.log2(), at_once);
        if at_once {
            self.set_filters(hertz);
        }
    }

    fn set_filters(&mut self, hertz: f32) {
        for filter in &mut self.filters {
            filter.set(hertz, FLAT_Q);
        }
    }

    fn reset(&mut self) {
        for filter in &mut self.filters {
            filter.reset();
        }
    }

    fn hear(&mut self, input: [f64; 2]) -> [f64; 2] {
        if self.hertz.is_moving() {
            let hertz = self.hertz.next_sample().exp2();
            self.set_filters(hertz);
        }
        let part = f64::from(self.part.next_sample());
        let [left, right] = &mut self.filters;
        let filtered = [
            left.process(narrowed(input[0])),
            right.process(narrowed(input[1])),
        ];
        [0, 1].map(|side| faded(input[side], filtered[side].into(), part))
    }
}

/// How far the sound is turned down from one sample to the next. Everything here is in dB.
struct Turn {
    rate: f64,
    /// How much of the way `down` goes with each sample, from Attack.
    rise: f64,
    /// How much of `peak` is left after each sample, from Release.
    fall: f64,
    auto_release: bool,
    hold_samples: u32,
    quick_fall: f64,
    slow_rise: f64,
    slow_fall: f64,

    /// Rises at once, holds and then falls.
    peak: f64,
    /// How many samples `peak` still holds for.
    hold: u32,
    /// How far the sound is turned down.
    down: f64,
    /// These two are for Auto release. They always run, so that switching it does not jump.
    /// `quick` lets go as fast as after a short peak.
    quick: f64,
    /// Only rises if the sound is loud for long, and then falls slowly. It must follow `quick`
    /// and never `peak`. Otherwise each would hold the other up, and it would never let go.
    slow: f64,
}

impl Turn {
    fn new(rate: f64) -> Self {
        Self {
            rate,
            rise: 1.0,
            fall: 0.0,
            auto_release: false,
            hold_samples: (HOLD_SECONDS * rate).round() as u32,
            quick_fall: left_after_a_sample(QUICK_SECONDS, rate),
            slow_rise: 1.0 - left_after_a_sample(SLOW_RISE_SECONDS, rate),
            slow_fall: 1.0 - left_after_a_sample(SLOW_FALL_SECONDS, rate),
            peak: 0.0,
            hold: 0,
            down: 0.0,
            quick: 0.0,
            slow: 0.0,
        }
    }

    /// Attack and Release are in milliseconds.
    fn set(&mut self, attack: f32, release: f32, auto_release: bool) {
        self.rise = 1.0 - left_after_a_sample(f64::from(attack) / 1_000.0, self.rate);
        self.fall = left_after_a_sample(f64::from(release) / 1_000.0, self.rate);
        self.auto_release = auto_release;
    }

    fn reset(&mut self) {
        (self.peak, self.hold, self.down) = (0.0, 0, 0.0);
        (self.quick, self.slow) = (0.0, 0.0);
    }

    /// Takes how far the sound should be turned down by now, and gives how far it is.
    fn next(&mut self, want: f64) -> f64 {
        self.quick = something(want.max(self.quick * self.quick_fall));
        self.slow = if self.quick > self.slow {
            self.slow + self.slow_rise * (self.quick - self.slow)
        } else {
            something(self.slow + self.slow_fall * (self.quick - self.slow))
        };
        if want >= self.peak {
            self.peak = want;
            self.hold = self.hold_samples;
        } else if self.hold > 0 {
            self.hold -= 1;
        } else {
            let (floor, fall) = if self.auto_release {
                (self.slow.min(self.peak), self.quick_fall)
            } else {
                (0.0, self.fall)
            };
            self.peak = something(want.max(floor + (self.peak - floor) * fall));
        }
        let closer = self.down + self.rise * (self.peak - self.down);
        self.down = self.peak.min(closer);
        self.down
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
        group: "Compressor".into(),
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
    let even = |unit, range, default| number(unit, range, default, Curve::Linear, GLIDE_MS);
    let by_ratio =
        |unit, range, default| number(unit, range, default, Curve::Exponential, GLIDE_MS);
    let time = |range, default| number("ms", range, default, Curve::Exponential, 0.0);
    let switch = |default| ParameterKind::Switch { default };
    DeviceDescriptor {
        id: ID.into(),
        name: "Compressor".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                STARTS_AT,
                "Starts at",
                true,
                even("dB", [-60.0, 0.0], -20.0),
                "How loud a sound must be before it is turned down.",
            ),
            control(
                STRENGTH,
                "Strength",
                true,
                by_ratio(":1", [1.0, 20.0], 3.0),
                "How much of what is too loud is taken away.",
            ),
            control(
                ATTACK,
                "Attack",
                true,
                time([0.1, 100.0], 10.0),
                "How long it takes to turn a loud sound down. Longer lets more of each hit through.",
            ),
            control(
                RELEASE,
                "Release",
                true,
                time([10.0, 1_000.0], 120.0),
                "How long it takes to let go once the sound is quiet again.",
            ),
            control(
                AUTO_RELEASE,
                "Auto release",
                false,
                switch(true),
                "Lets go quickly after a short hit, and slowly after a long loud part.",
            ),
            control(
                KEEP_BASS_OUT,
                "Keep bass out",
                false,
                by_ratio("Hz", [ALL_BASS_HERTZ, 500.0], ALL_BASS_HERTZ),
                "Stops sound below this from setting it off. At 20 Hz it is off.",
            ),
            control(
                KEEP_HIGHS_OUT,
                "Keep highs out",
                false,
                by_ratio("Hz", [100.0, ALL_HIGHS_HERTZ], ALL_HIGHS_HERTZ),
                "Stops sound above this from setting it off. At 20,000 Hz it is off.",
            ),
            control(
                BLEND,
                "Blend",
                false,
                even("%", [0.0, 100.0], 100.0),
                "How much of the evened-out sound is mixed with the sound as it came in.",
            ),
            control(
                LEVEL,
                "Level",
                false,
                even("dB", [-24.0, 24.0], 0.0),
                "How loud the sound is after this effect.",
            ),
            control(
                LISTEN,
                "Listen",
                false,
                switch(false),
                "Hear only the sound that sets it off.",
            ),
        ],
    }
}
