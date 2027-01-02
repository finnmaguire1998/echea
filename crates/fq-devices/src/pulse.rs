//! An effect that makes the sound throb, chops it in time, or moves it from side to side.

use std::f64::consts::{FRAC_PI_4, SQRT_2, TAU};
use std::sync::Arc;

use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, Transport,
};

use crate::effect::{Controls, GLIDE_MS};
use crate::timed::{self, SongClock, Timed, beats, time_names, time_of};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.pulse";

pub const WHAT: ParameterId = ParameterId(1);
pub const TIME: ParameterId = ParameterId(2);
pub const SPEED: ParameterId = ParameterId(3);
pub const DEPTH: ParameterId = ParameterId(4);
pub const SHAPE: ParameterId = ParameterId(5);
pub const PUMP: ParameterId = ParameterId(6);
pub const KEEP_HITS: ParameterId = ParameterId(7);

const CONTROLS: usize = 7;

/// The choices of What.
pub const VOLUME: f32 = 0.0;
pub const SIDE_TO_SIDE: f32 = 1.0;

/// How long the edge of a hard chop takes.
const EDGE_SECONDS: f64 = 0.003;
/// The fastest that the level moves, as the time from silence to full. It is quicker than any
/// edge, so it only takes away the sudden steps of a jump or a change of control.
const SLEW_SECONDS: f64 = 0.001;
/// How long the start of a hit is left at full level.
const HIT_SECONDS: f64 = 0.015;
const HIT_RISE_SECONDS: f64 = 0.0005;
const HIT_FALL_SECONDS: f64 = 0.01;
/// A hit is this much louder than what came before it, and no quieter than this.
const HIT_TIMES: f32 = 2.0;
const HIT_LEAST: f32 = 0.01;

/// How loud each speaker is through one turn: the level at this place in it, from 0 to 1.
/// `edge` is how long a sharp edge takes, as a part of a turn.
fn wave(turn: f64, shape: f64, pump: bool, edge: f64) -> f64 {
    // The edge before a turn starts, so that the dip lands on the beat.
    let falling = (1.0 - (turn - (1.0 - edge)) / edge).clamp(0.0, 1.0);
    if pump {
        // It drops as the turn starts, and swells back, sooner with a harder shape.
        let back = 0.75 - 0.6 * shape;
        let rise = (turn / back).min(1.0);
        let rise = 0.5 - 0.5 * (rise * TAU / 2.0).cos();
        return rise.min(falling);
    }
    let smooth = 0.5 - 0.5 * (turn * TAU).cos();
    // Quiet for the first half of the turn, and full for the second.
    let rising = ((turn - (0.5 - edge)) / edge).clamp(0.0, 1.0);
    let hard = rising.min(falling);
    smooth + shape * (hard - smooth)
}

/// The level of the left and right at this place in a turn.
///
/// `depth` and `shape` are from 0 to 1, and `sides` is 0 for volume and 1 for side to side.
pub fn levels(turn: f64, depth: f64, shape: f64, pump: bool, edge: f64, sides: f64) -> [f64; 2] {
    let level = wave(turn, shape, pump, edge.clamp(1e-6, 0.25));
    let volume = 1.0 - depth * (1.0 - level);
    // From the left to the right and back. The power of the two speakers stays the same.
    let place = depth * (2.0 * level - 1.0);
    let angle = (place + 1.0) * FRAC_PI_4;
    let sided = [angle.cos() * SQRT_2, angle.sin() * SQRT_2];
    sided.map(|side| volume + sides * (side - volume))
}

/// Dips and moves the level in time. The place in the turn comes from the place in the song.
pub struct Pulse {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Pulse {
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

impl Default for Pulse {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Pulse {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        timed::process(&mut self.controls, &mut self.sound, context);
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
        Tail::Samples(0)
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    clock: SongClock,
    phase: f64,
    length: Option<f64>,
    hertz: f64,
    pump: bool,
    keep_hits: bool,
    depth: Smoother,
    shape: Smoother,
    sides: Smoother,
    /// The level of each side now.
    level: [f64; 2],
    /// How loud the sound is, followed quickly and slowly.
    fast: f32,
    slow: f32,
    /// How many samples of a hit are left.
    hit: usize,
    /// How much of the level is set aside for a hit, from 0 to 1.
    kept: f64,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            clock: SongClock::new(rate),
            phase: 0.0,
            length: None,
            hertz: 1.0,
            pump: false,
            keep_hits: false,
            depth: glide(),
            shape: glide(),
            sides: glide(),
            level: [1.0; 2],
            fast: 0.0,
            slow: 0.0,
            hit: 0,
            kept: 0.0,
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        self.phase = 0.0;
        self.level = [1.0; 2];
        (self.fast, self.slow) = (0.0, 0.0);
        self.hit = 0;
        self.kept = 0.0;
        self.fresh = true;
        self.follow(values);
    }

    /// Whether a drum hit started a moment ago.
    fn heard_hit(&mut self, loud: f32) -> bool {
        let follow = |value: &mut f32, seconds: [f64; 2]| {
            let seconds = seconds[usize::from(loud < *value)];
            *value += (1.0 - (-1.0 / (seconds * self.rate)).exp()) as f32 * (loud - *value);
            if *value < 1e-15 {
                *value = 0.0;
            }
        };
        follow(&mut self.fast, [0.0001, 0.02]);
        follow(&mut self.slow, [0.03, 0.1]);
        if self.fast > HIT_LEAST && self.fast > HIT_TIMES * self.slow {
            self.hit = (HIT_SECONDS * self.rate) as usize;
        }
        let hit = self.hit > 0;
        self.hit = self.hit.saturating_sub(1);
        hit
    }
}

impl Timed<CONTROLS> for Sound {
    fn begin(&mut self, transport: Transport) {
        self.clock.begin(transport);
    }

    fn follow(&mut self, [what, time, speed, depth, shape, pump, keep]: [f32; CONTROLS]) {
        self.length = beats(time);
        self.hertz = f64::from(speed);
        self.pump = pump >= 0.5;
        self.keep_hits = keep >= 0.5;
        let controls = [
            (&mut self.depth, depth / 100.0),
            (&mut self.shape, shape / 100.0),
            (&mut self.sides, what),
        ];
        for (control, value) in controls {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let per_second = self
            .length
            .map_or(self.hertz, |beats| self.clock.beats_per_second() / beats);
        let edge = EDGE_SECONDS * per_second;
        let step = 1.0 / (SLEW_SECONDS * self.rate);
        let samples = left.len().min(right.len());
        for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
            for sample in [&mut *left, &mut *right] {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            let turn = self.clock.turn(&mut self.phase, self.length, self.hertz, i);
            let depth = f64::from(self.depth.next_sample());
            let shape = f64::from(self.shape.next_sample());
            let sides = f64::from(self.sides.next_sample());
            let wanted = levels(turn, depth, shape, self.pump, edge, sides);
            for (level, wanted) in self.level.iter_mut().zip(wanted) {
                if self.fresh {
                    *level = wanted;
                } else {
                    *level += (wanted - *level).clamp(-step, step);
                }
            }
            self.fresh = false;
            let loud = left.abs().max(right.abs());
            let hit = self.heard_hit(loud) && self.keep_hits;
            let (to, seconds) = if hit {
                (1.0, HIT_RISE_SECONDS)
            } else {
                (0.0, HIT_FALL_SECONDS)
            };
            let most = 1.0 / (seconds * self.rate);
            self.kept += (to - self.kept).clamp(-most, most);
            for (sample, level) in [left, right].into_iter().zip(self.level) {
                // A hit keeps its full level, and is never turned down by it.
                let level = level + self.kept * (level.max(1.0) - level);
                if level != 1.0 {
                    *sample = (f64::from(*sample) * level) as f32;
                }
            }
        }
        self.clock.pass(samples);
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Pulse".into(),
        main: true,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, [min, max, default]: [f32; 3], curve| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms: GLIDE_MS,
    };
    DeviceDescriptor {
        id: ID.into(),
        name: "Pulse".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                WHAT,
                "What",
                ParameterKind::Choice {
                    names: ["Volume", "Side to side"].map(Into::into).into(),
                    default: 0,
                },
                "What moves: how loud the sound is, or where it is between the speakers.",
            ),
            control(
                TIME,
                "Time",
                ParameterKind::Choice {
                    names: time_names(),
                    default: time_of(5) as usize,
                },
                "How long one turn lasts, as a length of note. Free uses Speed.",
            ),
            control(
                SPEED,
                "Speed",
                number("per second", [0.05, 20.0, 4.0], Curve::Exponential),
                "How many turns there are in a second, when Time is Free.",
            ),
            control(
                DEPTH,
                "Depth",
                number("%", [0.0, 100.0, 50.0], Curve::Linear),
                "How far it goes. At 0% the sound is left as it is.",
            ),
            control(
                SHAPE,
                "Shape",
                number("%", [0.0, 100.0, 0.0], Curve::Linear),
                "From a smooth wave to a hard chop.",
            ),
            control(
                PUMP,
                "Pump",
                ParameterKind::Switch { default: false },
                "Dips as each turn starts and swells back, as dance music does on each beat.",
            ),
            control(
                KEEP_HITS,
                "Keep hits",
                ParameterKind::Switch { default: false },
                "Leaves the first moment of each drum hit at full level.",
            ),
        ],
    }
}
