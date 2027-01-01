//! An echo that keeps time with the song.

use std::f32::consts::TAU;
use std::hint::black_box;
use std::iter;
use std::sync::Arc;

use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, ParameterDescriptor, ParameterId,
    ParameterKind, ProcessConfig, ProcessContext, Tail, TimedEvent,
};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.echo";

pub const TIME: ParameterId = ParameterId(1);
pub const REPEATS: ParameterId = ParameterId(2);
pub const AMOUNT: ParameterId = ParameterId(3);
pub const TONE: ParameterId = ParameterId(4);
pub const SIDE_TO_SIDE: ParameterId = ParameterId(5);

/// How long Amount, Repeats, Tone and Side to side take to reach a new value.
const GLIDE_MS: f32 = 20.0;
/// How long it takes to change from one distance to another.
const FADE_SECONDS: f64 = 0.03;
/// Songs cannot go slower or faster.
pub(crate) const SLOWEST_BPM: f64 = 20.0;
pub(crate) const FASTEST_BPM: f64 = 300.0;
/// How many beats each choice of Time lasts.
const BEATS: [f64; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];
const LONGEST_BEATS: f64 = 2.0;
/// Anything quieter becomes 0, because extremely small numbers can slow a processor down.
const SILENT: f32 = 1e-15;

/// An echo that keeps time with the song. The original sound always passes through unchanged.
pub struct Echo {
    descriptor: Arc<DeviceDescriptor>,
    /// What each control is set to, in the order of the descriptor.
    values: [f32; 5],
    bpm: f64,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Echo {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and
    /// ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        let descriptor = descriptor();
        let mut defaults = [0.0; 5];
        for (value, parameter) in defaults.iter_mut().zip(&descriptor.parameters) {
            *value = parameter.default_value();
        }
        let mut echo = Self {
            descriptor: Arc::new(descriptor),
            values: defaults,
            bpm: 120.0,
            sound: None,
        };
        for (id, value) in values {
            echo.set(*id, *value);
        }
        echo
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        let parameters = self.descriptor.parameters.iter().zip(&mut self.values);
        for (parameter, current) in parameters {
            if parameter.id == id
                && let Some(value) = parameter.limit(value)
            {
                *current = value;
            }
        }
        self.follow();
    }

    /// Tells the sound about the controls and the tempo.
    fn follow(&mut self) {
        let settings = self.settings();
        if let Some(sound) = &mut self.sound {
            sound.follow(&settings);
        }
    }

    fn settings(&self) -> Settings {
        let [time, repeats, amount, tone, side_to_side] = self.values;
        // `limit` keeps the choice in the list.
        let beats = BEATS.get(time as usize).copied().unwrap_or(LONGEST_BEATS);
        Settings {
            seconds: beats * 60.0 / self.bpm,
            repeats: repeats / 100.0,
            amount: amount / 100.0,
            tone,
            side_to_side,
        }
    }
}

impl Default for Echo {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Echo {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate, &self.settings()));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let bpm = context.transport.bpm;
        if bpm.is_finite() {
            self.bpm = bpm.clamp(SLOWEST_BPM, FASTEST_BPM);
            self.follow();
        }
        let (left, right) = (context.output.left, context.output.right);
        copy(context.inputs.first().map_or(&[], |input| input.left), left);
        copy(
            context.inputs.first().map_or(&[], |input| input.right),
            right,
        );
        let frames = left.len().min(right.len());
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            // From `done` to `frames`, so these ranges always fit.
            let frame = (*frame).clamp(done, frames);
            if let Some(sound) = &mut self.sound {
                sound.render(&mut left[done..frame], &mut right[done..frame]);
            }
            done = frame;
            if let DeviceEvent::SetParameter { id, value } = event {
                self.set(*id, *value);
            }
        }
        if let Some(sound) = &mut self.sound {
            sound.render(&mut left[done..frames], &mut right[done..frames]);
        }
    }

    fn reset(&mut self) {
        let settings = self.settings();
        if let Some(sound) = &mut self.sound {
            sound.reset(&settings);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    /// Until the last echo is 60 dB quieter than the first.
    fn tail(&self) -> Tail {
        let Some(sound) = &self.sound else {
            return Tail::Samples(0);
        };
        let repeats = f64::from(self.settings().repeats);
        let later = if repeats > 0.0 {
            // A little less, so that rounding never adds an echo. It is at most 31.
            (0.001_f64.ln() / repeats.ln() - 1e-6).ceil() as u64
        } else {
            0
        };
        Tail::Samples((1 + later) * sound.distance.longest() as u64)
    }
}

/// Copies the sound, with silence where there is none.
fn copy(from: &[f32], to: &mut [f32]) {
    let from = from.iter().copied().chain(iter::repeat(0.0));
    for (to, from) in to.iter_mut().zip(from) {
        *to = from;
    }
}

/// What the controls and the tempo ask for.
struct Settings {
    /// From one echo to the next.
    seconds: f64,
    /// These are from 0 to 1.
    repeats: f32,
    amount: f32,
    side_to_side: f32,
    /// In hertz.
    tone: f32,
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    memory: Memory,
    distance: Distance,
    repeats: Smoother,
    amount: Smoother,
    side_to_side: Smoother,
    /// How far the filter moves towards its input with each sample, from 0 to 1.
    strength: Smoother,
    /// Where the filter is now, on each side.
    filtered: [f32; 2],
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, settings: &Settings) -> Self {
        let longest = samples(LONGEST_BEATS * 60.0 / SLOWEST_BPM, rate);
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            memory: Memory::new(longest),
            distance: Distance::new(samples(FADE_SECONDS, rate)),
            repeats: glide(),
            amount: glide(),
            side_to_side: glide(),
            strength: glide(),
            filtered: [0.0; 2],
            fresh: true,
        };
        sound.follow(settings);
        sound
    }

    fn follow(&mut self, settings: &Settings) {
        let distance = samples(settings.seconds, self.rate);
        let strength = 1.0 - (-TAU * settings.tone / self.rate as f32).exp();
        let controls = [
            (&mut self.repeats, settings.repeats),
            (&mut self.amount, settings.amount),
            (&mut self.side_to_side, settings.side_to_side),
            (&mut self.strength, strength),
        ];
        for (control, value) in controls {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
        if self.fresh {
            self.distance.jump(distance);
        } else {
            self.distance.wanted = distance;
        }
    }

    fn reset(&mut self, settings: &Settings) {
        self.memory.forget();
        self.filtered = [0.0; 2];
        self.fresh = true;
        self.follow(settings);
    }

    /// Adds the echoes to the sound.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            let (from, to, part) = self.distance.next_sample();
            let mut echo = self.memory.read(to);
            if part < 1.0 {
                echo = mix(self.memory.read(from), echo, part);
            }
            let strength = self.strength.next_sample();
            for (filtered, echo) in self.filtered.iter_mut().zip(echo) {
                *filtered = clean(*filtered + strength * (echo - *filtered));
            }

            // The first echo is what goes in now, so only the later ones are filtered.
            let repeats = self.repeats.next_sample();
            let [again_left, again_right] = self.filtered.map(|side| side * repeats);
            let straight = [*left + again_left, *right + again_right];
            let crossed = [0.5 * *left + 0.5 * *right + again_right, again_left];
            let new = mix(straight, crossed, self.side_to_side.next_sample());
            self.memory.write(new.map(clean));

            let amount = self.amount.next_sample();
            *left += echo[0] * amount;
            *right += echo[1] * amount;
        }
    }
}

/// All of `from` when `part` is 0, and all of `to` when it is 1.
fn mix(from: [f32; 2], to: [f32; 2], part: f32) -> [f32; 2] {
    [0, 1].map(|side| from[side] * (1.0 - part) + to[side] * part)
}

/// Replaces sound that is too quiet to matter, or not a number.
fn clean(sample: f32) -> f32 {
    if sample.is_finite() && sample.abs() >= SILENT {
        sample
    } else {
        0.0
    }
}

/// At least 1.
fn samples(seconds: f64, rate: f64) -> usize {
    ((seconds * rate).round() as usize).max(1)
}

/// The latest sound, on the left and right. The oldest is replaced first.
pub(crate) struct Memory {
    sound: Vec<[f32; 2]>,
    /// Where the next sample goes. Always inside `sound`.
    next: usize,
    /// How many samples are not older than the last `forget`.
    known: usize,
}

impl Memory {
    pub(crate) fn new(length: usize) -> Self {
        let mut sound = vec![[0.0; 2]; length];
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here, and not on the audio thread. `black_box` stops the compiler
        // from leaving this out.
        black_box(sound.as_mut_slice()).fill([0.0; 2]);
        Self {
            sound,
            next: 0,
            known: 0,
        }
    }

    /// Quick, because it leaves the old sound where it is.
    pub(crate) fn forget(&mut self) {
        self.known = 0;
    }

    /// What was written this many samples ago, where 1 is the latest.
    pub(crate) fn read(&self, distance: usize) -> [f32; 2] {
        if distance > self.known {
            return [0.0; 2];
        }
        // `known` is at most the length, so this never goes below 0.
        let place = if distance > self.next {
            self.next + self.sound.len() - distance
        } else {
            self.next - distance
        };
        self.sound.get(place).copied().unwrap_or_default()
    }

    pub(crate) fn write(&mut self, sample: [f32; 2]) {
        if let Some(place) = self.sound.get_mut(self.next) {
            *place = sample;
        }
        self.next += 1;
        if self.next >= self.sound.len() {
            self.next = 0;
        }
        self.known = (self.known + 1).min(self.sound.len());
    }
}

/// How many samples ago the echo comes from. Moving there bit by bit would bend the
/// pitch, so this fades from one distance to the next.
pub(crate) struct Distance {
    from: usize,
    to: usize,
    pub(crate) wanted: usize,
    /// How many samples of the fade have been played, up to `length`.
    done: usize,
    length: usize,
}

impl Distance {
    pub(crate) fn new(length: usize) -> Self {
        Self {
            from: 1,
            to: 1,
            wanted: 1,
            done: length,
            length,
        }
    }

    pub(crate) fn jump(&mut self, distance: usize) {
        (self.from, self.to, self.wanted) = (distance, distance, distance);
        self.done = self.length;
    }

    /// The old distance, the new one, and how much of the new one to hear, from 0 to 1.
    pub(crate) fn next_sample(&mut self) -> (usize, usize, f32) {
        // A fade always finishes before the next one starts.
        if self.done >= self.length && self.to != self.wanted {
            (self.from, self.to) = (self.to, self.wanted);
            self.done = 0;
        }
        self.done = (self.done + 1).min(self.length);
        let part = self.done as f32 / self.length as f32;
        (self.from, self.to, part)
    }

    /// The longest that is still heard, or soon will be.
    pub(crate) fn longest(&self) -> usize {
        let old = if self.done < self.length {
            self.from
        } else {
            0
        };
        old.max(self.to).max(self.wanted)
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Echo".into(),
        main: true,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, min, max, default, curve| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms: GLIDE_MS,
    };
    let times = ["1/16", "1/8", "1/8 dotted", "1/4", "1/4 dotted", "1/2"];
    DeviceDescriptor {
        id: ID.into(),
        name: "Echo".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                TIME,
                "Time",
                ParameterKind::Choice {
                    names: times.map(Into::into).into(),
                    default: 2,
                },
                "How long each echo waits, as a length of note.",
            ),
            control(
                REPEATS,
                "Repeats",
                number("%", 0.0, 80.0, 40.0, Curve::Linear),
                "How loud each echo is compared with the one before, so more means they last longer.",
            ),
            control(
                AMOUNT,
                "Amount",
                number("%", 0.0, 100.0, 30.0, Curve::Linear),
                "How loud the echoes are. The original sound stays the same.",
            ),
            control(
                TONE,
                "Tone",
                number("Hz", 500.0, 18_000.0, 5_000.0, Curve::Exponential),
                "How bright the later echoes stay. Lower makes each one duller than the last.",
            ),
            control(
                SIDE_TO_SIDE,
                "Side to side",
                ParameterKind::Switch { default: false },
                "Sends the echoes to the left and right in turn.",
            ),
        ],
    }
}
