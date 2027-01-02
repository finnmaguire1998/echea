//! An effect that makes a plain sound wide and moving: chorus, ensemble, vibrato, flanger
//! and phaser.

use std::f64::consts::PI;
use std::hint::black_box;
use std::sync::Arc;

use fq_dsp::filter::Filter;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, Transport,
};
use fq_engine::meter::{Reading, Readings};

use crate::effect::{Controls, GLIDE_MS};
use crate::timed::{self, SongClock, Timed, beats, sine, time_names};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.motion";

pub const MODE: ParameterId = ParameterId(1);
pub const TIME: ParameterId = ParameterId(2);
pub const SPEED: ParameterId = ParameterId(3);
pub const DEPTH: ParameterId = ParameterId(4);
pub const FEEDBACK: ParameterId = ParameterId(5);
pub const WIDTH: ParameterId = ParameterId(6);
pub const BASS: ParameterId = ParameterId(7);
pub const MIX: ParameterId = ParameterId(8);

const CONTROLS: usize = 8;

/// The choices of Mode.
pub const CHORUS: f32 = 0.0;
pub const ENSEMBLE: f32 = 1.0;
pub const VIBRATO: f32 = 2.0;
pub const FLANGER: f32 = 3.0;
pub const PHASER: f32 = 4.0;

/// The lowest "Leave bass alone below", which leaves nothing alone.
pub const NO_BASS: f32 = 20.0;
const HIGHEST_BASS: f32 = 1_000.0;
/// The split is this many times higher than the setting, so that below the setting the
/// level changes by less than 0.5 dB.
const SPLIT_ABOVE: f32 = 2.0;
/// The two kinds of `q` of a steep split: two filters of the fourth order in a row.
const QS: [f32; 4] = [0.541_196, 1.306_563, 0.541_196, 1.306_563];
/// The longest delay of any mode, with its wobble.
const LONGEST_SECONDS: f64 = 0.03;
/// How far the delay may move with each sample, in samples. Sweeps stay below it, so it
/// only takes away the sudden steps of a jump.
const MOST_DRIFT: f64 = 0.5;
/// How long it takes to fade out of one mode, and then into the next.
const CHANGE_SECONDS: f64 = 0.01;
/// How long the phaser takes to move across its whole sweep, at its quickest.
const SWEEP_SECONDS: f64 = 0.005;
const STAGES: usize = 6;
/// The lowest that the phaser turns the sound, about 300 Hz, and how far it sweeps, both in
/// octaves.
const PHASER_LOWEST_OCTAVES: f64 = 8.228_818_690_495_881;
const PHASER_OCTAVES: f64 = 4.0;
/// The shortest delay of the flanger, and how many times longer the longest is.
const FLANGER_SHORTEST: f64 = 0.000_4;
const FLANGER_LONGER: f64 = 12.0;

/// Whether the control does anything in this mode.
pub fn is_used(mode: f32, control: ParameterId) -> bool {
    control != FEEDBACK || (mode != ENSEMBLE && mode != VIBRATO)
}

/// The delays of each voice of a mode in seconds, on one side, at this place in the sweep.
/// `side` is how far round the sweep this side is. Also how much of each voice is heard.
pub fn voices(mode: f32, depth: f64, turn: f64, side: f64) -> ([f64; 3], f64) {
    let sweep = |offset: f64| sine(turn + side + offset);
    if mode == ENSEMBLE {
        let voice = |place: f64, base: f64| {
            let offset = place / 3.0;
            let wobble = sine(5.0 * turn + side + offset);
            base + depth * (0.004 * sweep(offset) + 0.000_2 * wobble)
        };
        let delays = [voice(0.0, 0.009), voice(1.0, 0.013), voice(2.0, 0.017)];
        (delays, 1.0 / 3.0_f64.sqrt())
    } else {
        let delay = if mode == VIBRATO {
            0.005 + depth * 0.003 * sweep(0.0)
        } else if mode == FLANGER {
            FLANGER_SHORTEST * FLANGER_LONGER.powf(depth * (0.5 + 0.5 * sweep(0.0)))
        } else {
            0.012 + depth * 0.005 * sweep(0.0)
        };
        ([delay, 0.0, 0.0], 1.0)
    }
}

/// Where the phaser's sweep is, in octaves above 1 Hz.
pub fn phaser_octaves(depth: f64, turn: f64, side: f64) -> f64 {
    let sweep = 0.5 + 0.5 * sine(turn + side);
    PHASER_LOWEST_OCTAVES + PHASER_OCTAVES * depth * sweep
}

/// Delays or turns the sound, by an amount that keeps moving.
pub struct Motion {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl Motion {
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
            readings: Arc::default(),
        }
    }
}

impl Default for Motion {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Motion {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        timed::process(&mut self.controls, &mut self.sound, context);
        if let Some(sound) = &self.sound {
            // Where the sweep is, for the picture.
            self.readings.note(Reading {
                level: sound.seen as f32,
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

    /// Where the sweep is, from 0 up to 1.
    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// The latest sound that went into the delays, on the left and right.
struct Ring {
    /// Its length is a power of two.
    sound: Vec<[f32; 2]>,
    /// Where the next sample goes.
    next: usize,
}

impl Ring {
    fn new(samples: usize) -> Self {
        let mut ring = Self {
            sound: vec![[0.0; 2]; samples.next_power_of_two()],
            next: 0,
        };
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here. `black_box` stops the compiler from leaving this out.
        ring.forget();
        ring
    }

    fn forget(&mut self) {
        black_box(self.sound.as_mut_slice()).fill([0.0; 2]);
    }

    fn write(&mut self, sample: [f32; 2]) {
        let mask = self.sound.len().wrapping_sub(1);
        if let Some(place) = self.sound.get_mut(self.next & mask) {
            *place = sample;
        }
        self.next = self.next.wrapping_add(1);
    }

    /// What one side had this many samples ago, where 1 is the latest, on a smooth curve
    /// through the samples around it. `distance` is at least 2.
    fn read(&self, side: usize, distance: f64) -> f32 {
        let mask = self.sound.len().wrapping_sub(1);
        let whole = distance as usize;
        let part = (distance - whole as f64) as f32;
        let [a, b, c, d] = [0, 1, 2, 3].map(|i: usize| {
            let place = self.next.wrapping_sub(whole + i).wrapping_add(1) & mask;
            self.sound.get(place).map_or(0.0, |sample| sample[side])
        });
        // The curve goes through `b` and `c` in the direction of the samples on both sides.
        let (out, into) = (0.5 * (c - a), 0.5 * (d - b));
        let bend = out + into - 2.0 * (c - b);
        let turn = (c - b) - out - bend;
        b + part * (out + part * (turn + part * bend))
    }
}

/// The two halves of a steep split, for one side. Together they are the sound with only
/// its phase turned, so the low half is what is left of that without the high half.
struct Split {
    high: [Filter; 4],
    turned: [Filter; 2],
}

impl Split {
    fn new(rate: f32) -> Self {
        let filter = |place: usize| {
            let mut filter = Filter::new(rate);
            filter.set(1_000.0, QS[place]);
            filter
        };
        Self {
            high: std::array::from_fn(filter),
            turned: std::array::from_fn(filter),
        }
    }

    fn set(&mut self, hertz: f32) {
        // The cutoff is worked out once, and each filter keeps its own `q`.
        let [first, others @ ..] = &mut self.high;
        first.set(hertz, QS[0]);
        for filter in others.iter_mut().chain(&mut self.turned) {
            filter.set_cutoff_of(first);
        }
    }

    /// The low half and the high half.
    fn next(&mut self, input: f32) -> [f32; 2] {
        // An all-pass is the sound less twice what its band-pass keeps. The loudest sound
        // is limited, so that no sum here becomes infinite.
        let input = f64::from(input).clamp(-1e30, 1e30);
        let turned = (self.turned.iter_mut())
            .fold(input, |sound, filter| sound - 2.0 * filter.split(sound)[1]);
        let high = (self.high.iter_mut()).fold(input, |sound, filter| filter.split(sound)[2]);
        [(turned - high) as f32, high as f32]
    }

    fn reset(&mut self) {
        for filter in self.high.iter_mut().chain(&mut self.turned) {
            filter.reset();
        }
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    clock: SongClock,
    phase: f64,
    length: Option<f64>,
    hertz: f64,
    /// The mode that is heard, and the one that is wanted.
    mode: f32,
    wanted: f32,
    /// How much of the mode is heard while it changes, from 0 to 1.
    heard: f64,
    depth: Smoother,
    feedback: Smoother,
    /// Where Feedback is going, for the tail.
    asked_feedback: f32,
    width: Smoother,
    mix: Smoother,
    /// The split in octaves above 1 Hz, and how much of it there is, from 0 to 1.
    split_at: Smoother,
    split_on: Smoother,
    /// The split that the filters are at.
    set_at: f32,
    splits: [Split; 2],
    memory: Ring,
    /// Each side's delays, in samples.
    delays: [[f64; 3]; 2],
    /// Where each side's phaser is, in octaves above 1 Hz.
    turned: [f64; 2],
    stages: [[f32; STAGES]; 2],
    /// What goes back into the effect.
    back: [f32; 2],
    /// Where the sweep is, for the picture.
    seen: f64,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
    /// The delays have to jump to where they are wanted, because they are not heard.
    jump: bool,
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
            mode: CHORUS,
            wanted: CHORUS,
            heard: 1.0,
            depth: glide(),
            feedback: glide(),
            asked_feedback: 0.0,
            width: glide(),
            mix: glide(),
            split_at: glide(),
            split_on: glide(),
            set_at: 0.0,
            splits: [Split::new(rate as f32), Split::new(rate as f32)],
            memory: Ring::new((LONGEST_SECONDS * rate) as usize + 4),
            delays: [[1.0; 3]; 2],
            turned: [0.0; 2],
            stages: [[0.0; STAGES]; 2],
            back: [0.0; 2],
            seen: 0.0,
            fresh: true,
            jump: true,
        };
        sound.follow(values);
        sound
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        self.phase = 0.0;
        self.seen = 0.0;
        self.memory.forget();
        self.splits.iter_mut().for_each(Split::reset);
        self.set_at = 0.0;
        self.stages = [[0.0; STAGES]; 2];
        self.back = [0.0; 2];
        self.heard = 1.0;
        self.fresh = true;
        self.jump = true;
        self.follow(values);
    }

    /// The sound of the mode, for one side of the sound that goes into it.
    fn effect(&mut self, high: [f32; 2], turn: f64, depth: f64, width: f64) -> [f32; 2] {
        let sides = [0.0, 0.5 * width];
        // Written in every mode, so that a change of mode never finds old sound.
        if self.mode == PHASER {
            self.memory.write(high);
            let most = PHASER_OCTAVES / (SWEEP_SECONDS * self.rate);
            let mut out = [0.0; 2];
            for (side, offset) in sides.into_iter().enumerate() {
                let wanted = phaser_octaves(depth, turn, offset);
                if self.jump {
                    self.turned[side] = wanted;
                } else {
                    self.turned[side] += (wanted - self.turned[side]).clamp(-most, most);
                }
                let hertz = self.turned[side].exp2().min(0.45 * self.rate);
                let warped = (PI * hertz / self.rate) as f32;
                let warped = warped.tan();
                let turns = (warped - 1.0) / (warped + 1.0);
                let mut sound = high[side] + self.back[side];
                for state in &mut self.stages[side] {
                    let next = turns * sound + *state;
                    *state = sound - turns * next;
                    if state.abs() < 1e-15 {
                        *state = 0.0;
                    }
                    sound = next;
                }
                out[side] = sound;
            }
            out
        } else {
            let mut out = [0.0; 2];
            for (side, offset) in sides.into_iter().enumerate() {
                let (delays, level) = voices(self.mode, depth, turn, offset);
                let mut sum = 0.0;
                for (place, wanted) in self.delays[side].iter_mut().zip(delays) {
                    if wanted <= 0.0 {
                        continue;
                    }
                    let wanted = wanted * self.rate;
                    if self.jump {
                        *place = wanted;
                    } else {
                        *place += (wanted - *place).clamp(-MOST_DRIFT, MOST_DRIFT);
                    }
                    sum += self.memory.read(side, *place);
                }
                out[side] = sum * level as f32;
            }
            let into = [high[0] + self.back[0], high[1] + self.back[1]];
            self.memory.write(into);
            out
        }
    }

    /// Until the feedback has died away, and the split has stopped ringing.
    fn tail(&self) -> u64 {
        let mut feedback = f64::from(self.asked_feedback);
        if !is_used(self.wanted, FEEDBACK) {
            feedback = 0.0;
        }
        let rounds = if feedback > 0.001 {
            (0.001_f64.ln() / feedback.ln()).ceil()
        } else {
            0.0
        };
        ((0.5 + rounds * LONGEST_SECONDS) * self.rate) as u64
    }
}

impl Timed<CONTROLS> for Sound {
    fn begin(&mut self, transport: Transport) {
        self.clock.begin(transport);
    }

    fn follow(&mut self, [mode, time, speed, depth, feedback, width, bass, mix]: [f32; CONTROLS]) {
        self.length = beats(time);
        self.hertz = f64::from(speed);
        self.wanted = mode;
        if self.fresh {
            self.mode = mode;
        }
        self.asked_feedback = feedback / 100.0;
        let split = bass > NO_BASS;
        let at = (bass.max(NO_BASS) * SPLIT_ABOVE).log2();
        let controls = [
            (&mut self.depth, depth / 100.0),
            (&mut self.feedback, feedback / 100.0),
            (&mut self.width, width / 100.0),
            (&mut self.mix, mix / 100.0),
            (&mut self.split_at, at),
            (&mut self.split_on, f32::from(split)),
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
        let change = 1.0 / (CHANGE_SECONDS * self.rate);
        let samples = left.len().min(right.len());
        for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
            self.fresh = false;
            for sample in [&mut *left, &mut *right] {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            let turn = self.clock.turn(&mut self.phase, self.length, self.hertz, i);
            self.seen = turn;
            if self.mode != self.wanted {
                self.heard -= change;
                if self.heard <= 0.0 {
                    self.heard = 0.0;
                    self.mode = self.wanted;
                    self.stages = [[0.0; STAGES]; 2];
                    self.jump = true;
                }
            } else {
                self.heard = (self.heard + change).min(1.0);
            }
            let depth = f64::from(self.depth.next_sample());
            let width = f64::from(self.width.next_sample());
            let mut feedback = self.feedback.next_sample();
            if !is_used(self.mode, FEEDBACK) {
                feedback = 0.0;
            }
            let mix = self.mix.next_sample();
            let at = self.split_at.next_sample();
            let split = self.split_on.next_sample();
            if at != self.set_at {
                self.set_at = at;
                let hertz = at.exp2();
                self.splits.iter_mut().for_each(|split| split.set(hertz));
            }
            let dry = [*left, *right];
            // Far past anything heard, yet small enough for the sums below to stay finite.
            let limited = dry.map(|side| side.clamp(-1e30, 1e30));
            let mut low = [0.0; 2];
            let mut high = limited;
            // Nothing runs while the bass is not left alone.
            if split > 0.0 {
                for (side, filters) in self.splits.iter_mut().enumerate() {
                    let [lows, highs] = filters.next(dry[side]);
                    low[side] = split * lows;
                    high[side] = limited[side] + split * (highs - limited[side]);
                }
            }
            let wet = self.effect(high, turn, depth, width);
            self.jump = false;
            let heard = self.heard as f32;
            for side in 0..2 {
                // It fades with the mode, so that what goes round never stops short.
                let back = (wet[side] * feedback * heard).clamp(-16.0, 16.0);
                // Too quiet to hear. WebAssembly would slow down working with it.
                self.back[side] = if back.abs() < 1e-15 { 0.0 } else { back };
            }
            // The split turns the sound a little, so it only comes in with Mix.
            let joined = (mix * 20.0).min(1.0);
            if joined > 0.0 {
                for (side, sample) in [left, right].into_iter().enumerate() {
                    // Feedback makes peaks much louder, so this is turned down a little.
                    let softer = 1.0 - 0.5 * feedback;
                    let moved = high[side] + heard * (wet[side] * softer - high[side]);
                    let new = low[side] + high[side] + mix * (moved - high[side]);
                    *sample += joined * (new - *sample);
                    if !sample.is_finite() {
                        *sample = 0.0;
                    }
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
        group: "Motion".into(),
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
        name: "Motion".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                MODE,
                "Mode",
                ParameterKind::Choice {
                    names: ["Chorus", "Ensemble", "Vibrato", "Flanger", "Phaser"]
                        .map(Into::into)
                        .into(),
                    default: 0,
                },
                "Chorus and Ensemble add copies, Vibrato bends the pitch, and Flanger and Phaser sweep.",
            ),
            control(
                TIME,
                "Time",
                ParameterKind::Choice {
                    names: time_names(),
                    default: 0,
                },
                "How long one sweep lasts, as a length of note. Free uses Speed.",
            ),
            control(
                SPEED,
                "Speed",
                number("Hz", [0.02, 10.0, 0.6], Curve::Exponential),
                "How many sweeps there are in a second, when Time is Free.",
            ),
            control(
                DEPTH,
                "Depth",
                number("%", [0.0, 100.0, 50.0], Curve::Linear),
                "How far the sweep goes.",
            ),
            control(
                FEEDBACK,
                "Feedback",
                number("%", [0.0, 90.0, 20.0], Curve::Linear),
                "How much of the moved sound goes round again, which sharpens it.",
            ),
            control(
                WIDTH,
                "Width",
                number("%", [0.0, 100.0, 70.0], Curve::Linear),
                "How different the two speakers are.",
            ),
            control(
                BASS,
                "Leave bass alone below",
                number("Hz", [NO_BASS, HIGHEST_BASS, NO_BASS], Curve::Exponential),
                "Keeps the low end steady. At 20 Hz, all of the sound moves.",
            ),
            control(
                MIX,
                "Mix",
                number("%", [0.0, 100.0, 50.0], Curve::Linear),
                "How much of the moved sound there is.",
            ),
        ],
    }
}
