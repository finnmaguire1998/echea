//! An effect for metallic and robot sounds: ring modulation, and moving every frequency by
//! the same number of hertz.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, Transport,
};

use crate::echo::Memory;
use crate::effect::{Controls, GLIDE_MS};
use crate::timed::{self, SongClock, Timed, beats, time_names};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.metal";

pub const WHAT: ParameterId = ParameterId(1);
pub const FOLLOW: ParameterId = ParameterId(2);
pub const PITCH: ParameterId = ParameterId(3);
pub const WHOLE_NOTES: ParameterId = ParameterId(4);
pub const DOWN: ParameterId = ParameterId(5);
pub const DRIFT: ParameterId = ParameterId(6);
pub const DRIFT_TIME: ParameterId = ParameterId(7);
pub const DRIFT_SPEED: ParameterId = ParameterId(8);
pub const ECHO: ParameterId = ParameterId(9);
pub const ECHO_TIME: ParameterId = ParameterId(10);
pub const WIDTH: ParameterId = ParameterId(11);
pub const MIX: ParameterId = ParameterId(12);

const CONTROLS: usize = 12;

/// The choices of What.
pub const RING: f32 = 0.0;
pub const SHIFT: f32 = 1.0;

/// The unit of a pitch in hertz that also has a note name.
pub const PITCH_UNIT: &str = "Hz, note";

const LONGEST_ECHO_SECONDS: f32 = 0.5;
const MOST_ECHO: f32 = 85.0;
/// How long a change of pitch takes to get most of the way.
const GLIDE_SECONDS: f64 = 0.005;
/// The lowest frequency that Shift moves cleanly.
const LOWEST_HERTZ: f64 = 20.0;
/// How many filters turn the sound, half of them for each copy.
const FILTERS: usize = 16;

/// Whether the control does anything with these settings.
pub fn is_used(value: impl Fn(ParameterId) -> f32, control: ParameterId) -> bool {
    match control {
        PITCH | WHOLE_NOTES => value(FOLLOW) < 0.5,
        DOWN => value(WHAT) == SHIFT,
        DRIFT_TIME => value(DRIFT) > 0.0,
        DRIFT_SPEED => value(DRIFT) > 0.0 && value(DRIFT_TIME) == 0.0,
        ECHO_TIME => value(ECHO) > 0.0,
        _ => true,
    }
}

/// The note nearest to this pitch, in hertz.
pub fn nearest_note(hertz: f64) -> f64 {
    let steps = (12.0 * (hertz / 440.0).log2()).round();
    440.0 * (steps / 12.0).exp2()
}

/// How far each of the filters turns the sound. Together they make two copies that are a
/// quarter of a turn apart, from `lowest` up to as far below half the sample rate. `lowest`
/// is a part of the sample rate.
///
/// These are the filters of an elliptic half-band filter, worked out in the usual way.
fn turns(lowest: f64) -> [f64; FILTERS] {
    let order = (2 * FILTERS + 1) as f64;
    let k = ((1.0 - 2.0 * lowest) * PI / 4.0).tan().powi(2);
    let root = (1.0 - k * k).powf(0.25);
    let e = 0.5 * (1.0 - root) / (1.0 + root);
    let q = e * (1.0 + 2.0 * e.powi(4) + 15.0 * e.powi(8) + 150.0 * e.powi(12));
    std::array::from_fn(|place| {
        let place = (place + 1) as f64;
        let (mut top, mut below, mut sign) = (0.0, 0.5, 1.0);
        for i in 0..40 {
            let n = f64::from(i);
            top += sign * q.powf(n * (n + 1.0)) * ((2.0 * n + 1.0) * place * PI / order).sin();
            let m = n + 1.0;
            below -= sign * q.powf(m * m) * (2.0 * m * place * PI / order).cos();
            sign = -sign;
        }
        let w = top * q.powf(0.25) / below;
        let w2 = w * w;
        let x = ((1.0 - w2 * k) * (1.0 - w2 / k)).sqrt() / (1.0 + w2);
        (1.0 - x) / (1.0 + x)
    })
}

/// Two copies of a sound, a quarter of a turn apart.
#[derive(Clone, Copy, Default)]
struct Copies {
    /// For each filter, its last two inputs and outputs.
    memory: [[f64; 4]; FILTERS],
    /// The last sample, which one copy is a step behind.
    last: f64,
}

impl Copies {
    fn next(&mut self, turns: &[f64; FILTERS], input: f64) -> [f64; 2] {
        let mut paths = [input, self.last];
        self.last = input;
        for (place, (turn, [x1, x2, y1, y2])) in turns.iter().zip(&mut self.memory).enumerate() {
            let sound = &mut paths[place % 2];
            let mut out = turn * (*sound + *y2) - *x2;
            if out.abs() < 1e-20 {
                out = 0.0;
            }
            (*x2, *x1) = (*x1, *sound);
            (*y2, *y1) = (*y1, out);
            *sound = out;
        }
        paths
    }
}

/// Multiplies the sound by a tone, or moves every frequency in it up or down.
pub struct Metal {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Metal {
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

impl Default for Metal {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Metal {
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
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }

    fn follows_notes(&self) -> bool {
        true
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    clock: SongClock,
    turns: [f64; FILTERS],
    copies: [Copies; 2],
    memory: Memory,
    /// The pitch of Pitch, and of the last note of the track, in octaves above 1 Hz.
    pitch: f64,
    note: Option<f64>,
    follow: bool,
    /// Where the pitch is now.
    now: f64,
    /// Where each side's tone is in its turn.
    tones: [f64; 2],
    drift_phase: f64,
    drift_length: Option<f64>,
    drift_hertz: f64,
    drift: Smoother,
    /// 0 for Ring and 1 for Shift.
    shift: Smoother,
    /// 1 upwards and -1 downwards.
    way: Smoother,
    echo: Smoother,
    /// Where Echo and its time in samples are going, for the tail.
    asked_echo: (f64, f64),
    /// The echo's delay in samples, and where it is going.
    wait: Smoother,
    width: Smoother,
    mix: Smoother,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            clock: SongClock::new(rate),
            turns: turns(LOWEST_HERTZ / rate),
            copies: [Copies::default(); 2],
            memory: Memory::new((f64::from(LONGEST_ECHO_SECONDS) * rate) as usize + 4),
            pitch: 0.0,
            note: None,
            follow: false,
            now: 0.0,
            tones: [0.0; 2],
            drift_phase: 0.0,
            drift_length: None,
            drift_hertz: 1.0,
            drift: glide(),
            shift: glide(),
            way: glide(),
            echo: glide(),
            asked_echo: (0.0, 0.0),
            wait: Smoother::new(rate as f32, 0.2, 1.0),
            width: glide(),
            mix: glide(),
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        self.copies = [Copies::default(); 2];
        self.memory.forget();
        self.note = None;
        self.tones = [0.0; 2];
        self.drift_phase = 0.0;
        self.fresh = true;
        self.follow(values);
    }

    /// Until the last echo is 60 dB quieter, and the filters have stopped ringing.
    fn tail(&self) -> u64 {
        let (echo, wait) = self.asked_echo;
        let rounds = if echo > 0.001 {
            (0.001_f64.ln() / echo.ln()).ceil()
        } else {
            0.0
        };
        (0.5 * self.rate + rounds * wait.max(f64::from(LONGEST_ECHO_SECONDS) * self.rate)) as u64
    }
}

/// Holds what goes round, so that it can never grow without end.
fn limited(sample: f64) -> f64 {
    if sample.abs() <= 1.0 {
        sample
    } else {
        (1.0 + (sample.abs() - 1.0).tanh()).copysign(sample)
    }
}

impl Timed<CONTROLS> for Sound {
    fn begin(&mut self, transport: Transport) {
        self.clock.begin(transport);
    }

    fn note(&mut self, pitch: u8) {
        let hertz = 440.0 * ((f64::from(pitch) - 69.0) / 12.0).exp2();
        self.note = Some(hertz.log2());
    }

    fn follow(&mut self, values: [f32; CONTROLS]) {
        let [
            what,
            follow,
            pitch,
            whole,
            down,
            drift,
            time,
            speed,
            echo,
            echo_time,
            width,
            mix,
        ] = values;
        let pitch = f64::from(pitch);
        let pitch = if whole >= 0.5 {
            nearest_note(pitch)
        } else {
            pitch
        };
        self.pitch = pitch.log2();
        self.follow = follow >= 0.5;
        self.drift_length = beats(time);
        self.drift_hertz = f64::from(speed);
        let wait = (f64::from(echo_time) / 1_000.0 * self.rate).round() as f32;
        self.asked_echo = (f64::from(echo / 100.0), f64::from(wait));
        let controls = [
            (&mut self.drift, drift / 100.0),
            (&mut self.shift, what),
            (&mut self.way, if down >= 0.5 { -1.0 } else { 1.0 }),
            (&mut self.echo, echo / 100.0),
            (&mut self.wait, wait),
            (&mut self.width, width / 100.0),
            (&mut self.mix, mix / 100.0),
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
        let glide = 1.0 - (-1.0 / (GLIDE_SECONDS * self.rate)).exp();
        let samples = left.len().min(right.len());
        for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
            for sample in [&mut *left, &mut *right] {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            let wanted = self.note.filter(|_| self.follow).unwrap_or(self.pitch);
            if self.fresh {
                self.now = wanted;
                self.fresh = false;
            } else {
                self.now += glide * (wanted - self.now);
            }
            let slow = self.clock.turn(
                &mut self.drift_phase,
                self.drift_length,
                self.drift_hertz,
                i,
            );
            let drift = f64::from(self.drift.next_sample());
            let hertz = (self.now + drift * (slow * TAU).sin()).exp2();
            let shift = f64::from(self.shift.next_sample());
            let way = f64::from(self.way.next_sample());
            let echo = f64::from(self.echo.next_sample());
            let width = f64::from(self.width.next_sample());
            let mix = self.mix.next_sample();

            let wait = f64::from(self.wait.next_sample());
            let whole = wait as usize;
            let again = self
                .memory
                .read_between(whole.max(2), (wait - whole as f64) as f32);
            let mut made = [0.0_f32; 2];
            for (side, sample) in [*left, *right].into_iter().enumerate() {
                let input = f64::from(sample) + limited(echo * f64::from(again[side]));
                // The right side is moved further, by up to half as much again.
                let moved = hertz * (1.0 + 0.5 * width * side as f64);
                let tone = &mut self.tones[side];
                let (sin, cos) = (*tone * TAU).sin_cos();
                *tone = (*tone + moved.min(0.45 * self.rate) / self.rate).fract();
                let ring = input * sin;
                let [first, second] = self.copies[side].next(&self.turns, input);
                let shifted = first * cos - way * second * sin;
                let out = ring + shift * (shifted - ring);
                made[side] = out.clamp(-1e30, 1e30) as f32;
                // Too quiet to hear. WebAssembly would slow down working with it.
                if made[side].abs() < 1e-15 {
                    made[side] = 0.0;
                }
            }
            self.memory.write(made);
            if mix > 0.0 {
                for (sample, made) in [left, right].into_iter().zip(made) {
                    *sample += mix * (made - *sample);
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
        group: "Metal".into(),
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
    let switch = || ParameterKind::Switch { default: false };
    DeviceDescriptor {
        id: ID.into(),
        name: "Metal".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                WHAT,
                "What",
                ParameterKind::Choice {
                    names: ["Ring", "Shift"].map(Into::into).into(),
                    default: 0,
                },
                "Ring multiplies the sound by a tone. Shift moves every frequency by the same number of hertz.",
            ),
            control(
                FOLLOW,
                "Follow notes",
                switch(),
                "Takes the pitch from the notes that the track plays.",
            ),
            control(
                PITCH,
                "Pitch",
                number(PITCH_UNIT, [0.1, 5_000.0, 110.0], Curve::Exponential),
                "The tone, or how far the sound is moved.",
            ),
            control(
                WHOLE_NOTES,
                "Whole notes",
                switch(),
                "Puts Pitch on the nearest note.",
            ),
            control(
                DOWN,
                "Downwards",
                switch(),
                "Moves the sound down instead of up.",
            ),
            control(
                DRIFT,
                "Drift",
                number("%", [0.0, 100.0, 0.0], Curve::Linear),
                "How far the pitch slowly moves, up to an octave each way.",
            ),
            control(
                DRIFT_TIME,
                "Drift time",
                ParameterKind::Choice {
                    names: time_names(),
                    default: 0,
                },
                "How long one drift lasts, as a length of note. Free uses Drift speed.",
            ),
            control(
                DRIFT_SPEED,
                "Drift speed",
                number("Hz", [0.02, 10.0, 0.3], Curve::Exponential),
                "How many drifts there are in a second, when Drift time is Free.",
            ),
            control(
                ECHO,
                "Echo",
                number("%", [0.0, MOST_ECHO, 0.0], Curve::Linear),
                "Repeats that are moved again each time, so they climb or fall.",
            ),
            control(
                ECHO_TIME,
                "Echo time",
                number(
                    "ms",
                    [20.0, LONGEST_ECHO_SECONDS * 1_000.0, 250.0],
                    Curve::Exponential,
                ),
                "How long each repeat waits.",
            ),
            control(
                WIDTH,
                "Width",
                number("%", [0.0, 100.0, 0.0], Curve::Linear),
                "Moves the right speaker further than the left.",
            ),
            control(
                MIX,
                "Mix",
                number("%", [0.0, 100.0, 100.0], Curve::Linear),
                "How much of the new sound there is.",
            ),
        ],
    }
}
