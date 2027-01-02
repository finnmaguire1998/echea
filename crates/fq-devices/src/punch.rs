//! An effect that gives a drum track weight and snap.
//!
//! ```text
//! in ─ Snap and Tail ─ Drive ─ Crunch ─ Soften highs ─ Glue ─┬─ Mix ─ out
//!  └─ low part ─ how loud it is ─ a tone at the note ────────┘
//! ```
//!
//! Each part that is at nothing is left out, so the sound passes through it unchanged.

use std::f64::consts::TAU;
use std::sync::Arc;

use fq_dsp::hits::{Follower, Hits};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::meter::{Reading, Readings};

use crate::drive::Bender;
use crate::effect::{Controls, GLIDE_MS, Step, go_through};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.punch";

pub const DRIVE: ParameterId = ParameterId(1);
pub const SHAPE: ParameterId = ParameterId(2);
pub const GLUE: ParameterId = ParameterId(3);
pub const CRUNCH: ParameterId = ParameterId(4);
pub const SNAP: ParameterId = ParameterId(5);
pub const TAIL: ParameterId = ParameterId(6);
pub const SOFTEN: ParameterId = ParameterId(7);
pub const THUMP: ParameterId = ParameterId(8);
pub const NOTE: ParameterId = ParameterId(9);
pub const RING: ParameterId = ParameterId(10);
pub const HEAR: ParameterId = ParameterId(11);
pub const MIX: ParameterId = ParameterId(12);

const CONTROLS: usize = 12;

/// The loudest sound that is worked on. Louder would sound the same.
const MOST: f32 = 1_000.0;
/// What Snap and Tail turn the sound up or down at most, in dB.
const SNAP_DB: f32 = 12.0;
const TAIL_DB: f32 = 12.0;
/// The part of the sound that sets off the thump, and the part that Crunch makes gritty.
const LOW_HERTZ: f32 = 150.0;
const MIDDLE_HERTZ: [f32; 2] = [400.0, 4_000.0];
const HIGH_HERTZ: f32 = 5_000.0;
/// How much of the highs Soften highs takes away at most.
const MOST_SOFTENED: f32 = 0.85;
/// A curve that leans moves the sound to one side. This moves it back.
const CENTRE_HERTZ: f32 = 10.0;
/// Glue turns down what is louder than this, by two thirds of the dB above it, and then turns
/// everything up a little.
const GLUE_FROM_DB: f32 = -18.0;
const GLUE_PART: f32 = 2.0 / 3.0;
const GLUE_UP_DB: f32 = 4.0;
/// How loud the thump is at most, next to the low part that sets it off.
const THUMP_TIMES: f32 = 1.5;

/// Gives a sound weight and snap.
pub struct Punch {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl Punch {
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

impl Default for Punch {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Punch {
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
        let mut loudest = 0.0_f32;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    loudest = loudest.max(sound.render(left, right));
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
        if readings.is_watched() {
            readings.note(Reading {
                level: loudest,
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

    /// `level` is the highest that the added thump has been.
    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// What one side keeps between samples.
#[derive(Clone, Copy, Default)]
struct Side {
    /// What the curves of Drive and Crunch saw last.
    drive_last: [f32; 3],
    crunch_last: f32,
    /// Where the filters are: below the middle, above it, the highs and the middle of Drive.
    under: f32,
    middle: f32,
    high: f32,
    centre: f32,
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    drive: Smoother,
    /// How much of each shape is heard.
    shapes: [Smoother; 3],
    glue: Smoother,
    crunch: Smoother,
    snap: Smoother,
    tail: Smoother,
    soften: Smoother,
    thump: Smoother,
    hear: Smoother,
    mix: Smoother,
    hits: Hits,
    /// What Snap and Tail turn the sound by, in dB, which may not jump.
    turned: Follower,
    turned_down: Follower,
    sides: [Side; 2],
    /// Two filters in a row that leave the low part.
    low: [f32; 2],
    low_level: Follower,
    glue_level: Follower,
    /// Where the added tone is in its turn, from 0 to 1, and how far it goes with each sample.
    phase: f64,
    turn: Smoother,
    ring_seconds: f32,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            drive: glide(),
            shapes: [glide(), glide(), glide()],
            glue: glide(),
            crunch: glide(),
            snap: glide(),
            tail: glide(),
            soften: glide(),
            thump: glide(),
            hear: glide(),
            mix: glide(),
            hits: Hits::new(rate),
            turned: Follower::new(rate, 0.000_5, 0.000_5),
            turned_down: Follower::new(rate, 0.000_5, 0.000_5),
            sides: [Side::default(); 2],
            low: [0.0; 2],
            low_level: Follower::new(rate, 0.003, 0.05),
            glue_level: Follower::new(rate, 0.01, 0.15),
            phase: 0.0,
            turn: glide(),
            ring_seconds: 0.0,
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn follow(&mut self, values: [f32; CONTROLS]) {
        let [
            drive,
            shape,
            glue,
            crunch,
            snap,
            tail,
            soften,
            thump,
            note,
            ring,
            hear,
            mix,
        ] = values;
        let hertz = 440.0 * ((note - 69.0) / 12.0).exp2();
        let [warm, strong, fuzz] = &mut self.shapes;
        let chosen = |place: f32| f32::from((shape - place).abs() < 0.5);
        let targets = [
            (&mut self.drive, drive / 100.0),
            (warm, chosen(0.0)),
            (strong, chosen(1.0)),
            (fuzz, chosen(2.0)),
            (&mut self.glue, glue),
            (&mut self.crunch, crunch / 100.0),
            (&mut self.snap, snap / 100.0),
            (&mut self.tail, tail / 100.0),
            (&mut self.soften, soften / 100.0),
            (&mut self.thump, thump / 100.0),
            (&mut self.hear, hear),
            (&mut self.mix, mix / 100.0),
            (&mut self.turn, hertz / self.rate),
        ];
        for (control, value) in targets {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
        // It falls to a thousandth, 60 dB, in the time that Ring says. A follower's time is
        // what it takes to fall to `1/e`.
        let seconds = ring / 1_000.0;
        if seconds != self.ring_seconds {
            self.ring_seconds = seconds;
            self.low_level.set_times(self.rate, 0.003, seconds / 6.9);
        }
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        self.hits.reset();
        self.turned.reset();
        self.turned_down.reset();
        self.sides = [Side::default(); 2];
        self.low = [0.0; 2];
        self.low_level.reset();
        self.glue_level.reset();
        self.phase = 0.0;
        self.fresh = true;
        self.follow(values);
    }

    /// Returns the loudest that the thump was.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> f32 {
        let pace = |hertz: f32| 1.0 - (-(TAU as f32) * hertz / self.rate).exp();
        let [under, over] = MIDDLE_HERTZ.map(pace);
        let (low_pace, high_pace) = (pace(LOW_HERTZ), pace(HIGH_HERTZ));
        let centre_pace = pace(CENTRE_HERTZ);
        let mut loudest = 0.0_f32;
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            for sample in [&mut *left, &mut *right] {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            let dry = [*left, *right];
            let mut wet = dry.map(|sample| sample.clamp(-MOST, MOST));

            let level = wet[0].abs().max(wet[1].abs());
            let [hit, ring] = self.hits.next(level);
            let (snap, tail) = (self.snap.next_sample(), self.tail.next_sample());
            let turn_db = snap * SNAP_DB * hit + tail * TAIL_DB * ring;
            // Two followers, because one only follows levels from 0 up.
            let turn_db =
                self.turned.next(turn_db.max(0.0)) - self.turned_down.next((-turn_db).max(0.0));
            if turn_db.abs() > 1e-4 {
                let gain = times(turn_db);
                wet = wet.map(|sample| sample * gain);
            }

            // The thump follows the low part of what comes in.
            let mono = (dry[0].clamp(-MOST, MOST) + dry[1].clamp(-MOST, MOST)) / 2.0;
            self.low[0] += low_pace * (mono - self.low[0]);
            self.low[1] += low_pace * (self.low[0] - self.low[1]);
            let low_level = self.low_level.next(self.low[1].abs());

            let drive = self.drive.next_sample();
            let shares = [0, 1, 2].map(|i| self.shapes[i].next_sample());
            let crunch = self.crunch.next_sample();
            let soften = self.soften.next_sample() * MOST_SOFTENED;
            // Full strength from a quarter of the way, so that it comes in without a jump.
            let driven = (drive * 4.0).min(1.0);
            let benders = (driven > 0.0).then(|| [0, 1, 2].map(|i| Bender::new(i, drive)));
            let grit = (crunch > 0.0).then(|| Bender::new(1, 0.5));
            for (sample, side) in wet.iter_mut().zip(&mut self.sides) {
                if let Some(benders) = &benders {
                    let mut bent = 0.0;
                    // Each shape runs even while it is not heard, so that it has no old
                    // sample to start from when it is chosen.
                    for ((bender, share), last) in
                        benders.iter().zip(shares).zip(&mut side.drive_last)
                    {
                        bent += share * bender.next(*sample, last);
                    }
                    side.centre += centre_pace * (bent - side.centre);
                    *sample += driven * (bent - side.centre - *sample);
                }
                side.under += under * (*sample - side.under);
                side.middle += over * (*sample - side.under - side.middle);
                if let Some(grit) = grit {
                    let bent = grit.next(side.middle, &mut side.crunch_last);
                    *sample += crunch * (bent - side.middle);
                }
                side.high += high_pace * (*sample - side.high);
                if soften > 0.0 {
                    *sample -= soften * (*sample - side.high);
                }
                for filter in [
                    &mut side.under,
                    &mut side.middle,
                    &mut side.high,
                    &mut side.centre,
                ] {
                    if filter.abs() < 1e-15 {
                        *filter = 0.0;
                    }
                }
            }
            for filter in &mut self.low {
                if filter.abs() < 1e-15 {
                    *filter = 0.0;
                }
            }

            let level = self.glue_level.next(wet[0].abs().max(wet[1].abs()));
            let glue = self.glue.next_sample();
            if glue > 0.0 {
                let above = (20.0 * level.max(1e-6).log10() - GLUE_FROM_DB).max(0.0);
                let gain = times(glue * (GLUE_UP_DB - GLUE_PART * above));
                wet = wet.map(|sample| sample * gain);
            }

            let turn = f64::from(self.turn.next_sample());
            self.phase = (self.phase + turn).fract();
            let thump = self.thump.next_sample() * THUMP_TIMES * low_level;
            let tone = if thump > 0.0 {
                thump * (self.phase * TAU).sin() as f32
            } else {
                0.0
            };
            loudest = loudest.max(thump);
            if thump > 0.0 {
                wet = wet.map(|sample| sample + tone);
            }

            let hear = self.hear.next_sample();
            if hear > 0.0 {
                wet = wet.map(|sample| sample + hear * (tone - sample));
            }
            let mix = self.mix.next_sample();
            for ((sample, dry), wet) in [left, right].into_iter().zip(dry).zip(wet) {
                // The sum would lose the sign of a zero, and could round a very loud one.
                if wet != dry {
                    *sample = dry + mix * (wet - dry);
                }
            }
        }
        loudest
    }

    fn tail(&self) -> u64 {
        // The thump rings for as long as Ring says, and the filters are soon silent.
        ((self.ring_seconds + 0.2) * self.rate).ceil() as u64
    }
}

/// How many times louder this many dB are.
fn times(db: f32) -> f32 {
    (db * (std::f32::consts::LOG2_10 / 20.0)).exp2()
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, group: &'static str, kind, help: &'static str| {
        ParameterDescriptor {
            id,
            name: name.into(),
            group: group.into(),
            main: true,
            help: Some(help.into()),
            kind,
        }
    };
    let number = |unit: &'static str, [min, max, default]: [f32; 3], curve| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms: GLIDE_MS,
    };
    let percent = |default| number("%", [0.0, 100.0, default], Curve::Linear);
    let either = || number("%", [-100.0, 100.0, 0.0], Curve::Linear);
    DeviceDescriptor {
        id: ID.into(),
        name: "Punch".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                DRIVE,
                "Drive",
                "Body",
                percent(20.0),
                "Bends the sound, which adds body.",
            ),
            control(
                SHAPE,
                "Shape",
                "Body",
                ParameterKind::Choice {
                    names: vec!["Soft".into(), "Medium".into(), "Hard".into()],
                    default: 0,
                },
                "How sharply Drive bends the sound.",
            ),
            control(
                GLUE,
                "Glue",
                "Body",
                ParameterKind::Switch { default: false },
                "Evens out loud and quiet, so that the drums sit together.",
            ),
            control(
                CRUNCH,
                "Crunch",
                "Top",
                percent(0.0),
                "Adds grit in the middle of the sound.",
            ),
            control(
                SNAP,
                "Snap",
                "Top",
                either(),
                "Makes hits sharper, or softer below 0.",
            ),
            control(
                TAIL,
                "Tail",
                "Top",
                either(),
                "Makes each hit ring on for longer, or shorter below 0.",
            ),
            control(
                SOFTEN,
                "Soften highs",
                "Top",
                percent(0.0),
                "Takes the edge off the highest part.",
            ),
            control(
                THUMP,
                "Thump",
                "Low",
                percent(30.0),
                "Adds a low tone under each low hit.",
            ),
            control(
                NOTE,
                "Tuned to",
                "Low",
                number("", [24.0, 55.0, 33.0], Curve::Linear),
                "The note of the added low tone.",
            ),
            control(
                RING,
                "Ring",
                "Low",
                number("ms", [50.0, 1_500.0, 250.0], Curve::Exponential),
                "How long the added low tone goes on.",
            ),
            control(
                HEAR,
                "Hear only the thump",
                "Low",
                ParameterKind::Switch { default: false },
                "Plays just the added tone, to tune it by ear.",
            ),
            control(
                MIX,
                "Mix",
                "Punch",
                percent(100.0),
                "How much of the effect there is.",
            ),
        ],
    }
}
