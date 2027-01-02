//! An echo that keeps time with the song.

use std::f32::consts::TAU;
use std::hint::black_box;
use std::iter;
use std::sync::Arc;

use fq_dsp::lfo::Lfo;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, ParameterDescriptor, ParameterId,
    ParameterKind, ProcessConfig, ProcessContext, Tail, TimedEvent,
};

use crate::effect::copy;

/// Permanent, because songs store it.
pub const ID: &str = "freequency.echo";

pub const TIME: ParameterId = ParameterId(1);
pub const REPEATS: ParameterId = ParameterId(2);
pub const AMOUNT: ParameterId = ParameterId(3);
pub const TONE: ParameterId = ParameterId(4);
pub const SIDE_TO_SIDE: ParameterId = ParameterId(5);
pub const HOLD: ParameterId = ParameterId(6);
pub const RIGHT_TIME: ParameterId = ParameterId(7);
pub const WOW: ParameterId = ParameterId(8);
pub const NUDGE: ParameterId = ParameterId(9);
pub const SWING: ParameterId = ParameterId(10);

/// How long Amount, Repeats, Tone, Side to side and Hold take to reach a new value.
const GLIDE_MS: f32 = 20.0;
/// Longer for Wow, because its own movement bends the pitch too.
const WOW_GLIDE_MS: f32 = 250.0;
/// How often Wow goes up and down.
const WOW_HERTZ: f32 = 0.7;
/// How much later and earlier the echoes are at most with all of Wow. This bends the pitch
/// by up to 30 cents, which is a third of the way to the next key.
const WOW_SECONDS: f64 = 0.004;
/// The furthest that Nudge goes, either way. It is less than the shortest echo lasts.
const NUDGE_MS: f32 = 30.0;
/// How long it takes to change from one distance to another.
const FADE_SECONDS: f64 = 0.03;
/// Songs cannot go slower or faster.
pub(crate) const SLOWEST_BPM: f64 = 20.0;
pub(crate) const FASTEST_BPM: f64 = 300.0;
/// How many beats each choice of Time lasts.
const BEATS: [f64; 11] = [
    0.25,
    0.5,
    0.75,
    1.0,
    1.5,
    2.0,
    1.0 / 3.0,
    2.0 / 3.0,
    0.375,
    1.25,
    1.75,
];
const LONGEST_BEATS: f64 = 2.0;
/// Anything quieter becomes 0, because extremely small numbers can slow a processor down.
const SILENT: f32 = 1e-15;

/// An echo that keeps time with the song. The original sound always passes through unchanged.
pub struct Echo {
    descriptor: Arc<DeviceDescriptor>,
    /// What each control is set to, in the order of the descriptor.
    values: [f32; 10],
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
        let mut defaults = [0.0; 10];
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
        let [
            time,
            repeats,
            amount,
            right_time,
            tone,
            side_to_side,
            hold,
            wow,
            swing,
            nudge,
        ] = self.values;
        // `limit` keeps the choice in the list.
        let beats = |choice| BEATS.get(choice).copied().unwrap_or(LONGEST_BEATS);
        let left = beats(time as usize);
        // The first choice is "Same".
        let right = (right_time as usize).checked_sub(1).map_or(left, beats);
        Settings {
            seconds: [left, right].map(|beats| beats * 60.0 / self.bpm),
            nudge: f64::from(nudge) / 1_000.0,
            swing: swing / 100.0,
            wow: wow / 100.0,
            hold: hold >= 0.5,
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

    /// Until the last echo is 60 dB quieter than the first. A held one never is.
    fn tail(&self) -> Tail {
        let Some(sound) = &self.sound else {
            return Tail::Samples(0);
        };
        let settings = self.settings();
        if settings.hold {
            return Tail::Infinite;
        }
        let repeats = f64::from(settings.repeats);
        let later = if repeats > 0.0 {
            // A little less, so that rounding never adds an echo. It is at most 31.
            (0.001_f64.ln() / repeats.ln() - 1e-6).ceil() as u64
        } else {
            0
        };
        Tail::Samples(later * longest(&sound.round) as u64 + sound.latest() as u64)
    }
}

/// What the controls and the tempo ask for.
struct Settings {
    /// From one echo to the next, on the left and right.
    seconds: [f64; 2],
    /// How much later every echo is heard. Below 0, it is earlier.
    nudge: f64,
    /// How much later every second echo is heard, as a part of half the time it waits.
    swing: f32,
    /// What is in the memory goes round as it is, and nothing is added.
    hold: bool,
    /// These are from 0 to 1.
    repeats: f32,
    amount: f32,
    side_to_side: f32,
    wow: f32,
    /// In hertz.
    tone: f32,
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    memory: Memory,
    /// Where the sound that goes round comes from, on the left and right.
    round: [Distance; 2],
    /// Where the sound that is heard comes from, which Nudge moves.
    heard: [Distance; 2],
    /// From 0 to 1, where 1 is held.
    hold: Smoother,
    /// Hold is on, even if it is still fading in.
    hold_is_on: bool,
    /// How far Wow moves what is heard, in samples.
    wow: Smoother,
    /// Wow is above 0, or soon will be.
    wavers: bool,
    /// Goes up and down with Wow.
    waver: Lfo,
    repeats: Smoother,
    amount: Smoother,
    side_to_side: Smoother,
    /// How far the filter moves towards its input with each sample, from 0 to 1.
    strength: Smoother,
    /// Where the filter is now, on each side.
    filtered: [f32; 2],
    /// Every second echo is heard late, or still was a moment ago.
    swings: bool,
    /// What in `memory` is to be heard late: the sound that came in, and every second time
    /// that it has gone round. The rest is heard on time. Only kept while `swings`.
    late: Memory,
    /// Where the late sound that is heard comes from.
    swung: [Distance; 2],
    /// How much of what comes in goes to `late`, from 0 to 1, so that it starts softly.
    late_part: Smoother,
    /// Where the filter is for what becomes late next, on each side.
    late_filtered: [f32; 2],
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, settings: &Settings) -> Self {
        let nudge = f64::from(NUDGE_MS) / 1_000.0;
        let memory = |beats: f64| {
            let seconds = beats * 60.0 / SLOWEST_BPM + nudge + WOW_SECONDS;
            Memory::new(samples(seconds, rate) + CURVE_REACH)
        };
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let distance = || Distance::new(samples(FADE_SECONDS, rate));
        let mut waver = Lfo::new(rate as f32);
        waver.set_frequency(WOW_HERTZ);
        let mut sound = Self {
            rate,
            memory: memory(LONGEST_BEATS),
            round: [distance(), distance()],
            heard: [distance(), distance()],
            hold: glide(),
            hold_is_on: false,
            wow: Smoother::new(rate as f32, WOW_GLIDE_MS / 1_000.0, 0.0),
            wavers: false,
            waver,
            repeats: glide(),
            amount: glide(),
            side_to_side: glide(),
            strength: glide(),
            filtered: [0.0; 2],
            swings: false,
            // Swing moves an echo by up to half of its time.
            late: memory(LONGEST_BEATS * 1.5),
            swung: [distance(), distance()],
            late_part: glide(),
            late_filtered: [0.0; 2],
            fresh: true,
        };
        sound.follow(settings);
        sound
    }

    fn follow(&mut self, settings: &Settings) {
        let round = settings.seconds.map(|seconds| samples(seconds, self.rate));
        // Rounded on its own, so that it is as far from the beat at every tempo.
        let nudge = (settings.nudge * self.rate).round() as isize;
        let heard = round.map(|distance| distance.saturating_add_signed(nudge).max(1));
        let swing = 0.5 * f64::from(settings.swing);
        let late = settings
            .seconds
            .map(|seconds| (seconds * swing * self.rate).round() as usize);
        let swung = [heard[0] + late[0], heard[1] + late[1]];
        if settings.swing > 0.0 && !self.swings {
            // Nothing is late yet, and what is heard moves away from where it is now.
            self.swings = true;
            self.swung = self.heard;
            self.late.forget();
            self.late_filtered = [0.0; 2];
            self.late_part.jump(0.0);
        }
        let wow = settings.wow * (WOW_SECONDS * self.rate) as f32;
        self.wavers = wow > 0.0;
        self.hold_is_on = settings.hold;
        let strength = 1.0 - (-TAU * settings.tone / self.rate as f32).exp();
        let controls = [
            (&mut self.repeats, settings.repeats),
            (&mut self.amount, settings.amount),
            (&mut self.side_to_side, settings.side_to_side),
            (&mut self.strength, strength),
            (&mut self.hold, f32::from(settings.hold)),
            (&mut self.wow, wow),
            (&mut self.late_part, 1.0),
        ];
        for (control, value) in controls {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
        let places = [&mut self.round, &mut self.heard, &mut self.swung];
        let places = places.into_iter().flatten();
        for (place, distance) in places.zip([round, heard, swung].into_iter().flatten()) {
            if self.fresh {
                place.jump(distance);
            } else {
                place.wanted = distance;
            }
        }
    }

    /// How many samples ago the oldest sound that is heard was played.
    fn latest(&self) -> usize {
        let reach = if self.wavers || self.wow.is_moving() {
            samples(WOW_SECONDS, self.rate) + CURVE_REACH
        } else {
            0
        };
        let heard = if self.swings {
            longest(&self.heard).max(longest(&self.swung))
        } else {
            longest(&self.heard)
        };
        heard + reach
    }

    fn reset(&mut self, settings: &Settings) {
        self.memory.forget();
        self.filtered = [0.0; 2];
        self.waver.reset(0.0);
        self.swings = false;
        self.fresh = true;
        self.follow(settings);
    }

    /// The late sound is heard on time again, so nothing changes when it is no longer kept.
    fn swung_is_back(&self) -> bool {
        let places = self.swung.iter().zip(&self.heard);
        let mut places = places.map(|(swung, heard)| (swung.rests(), heard.rests()));
        places.all(|(swung, heard)| swung.is_some() && swung == heard)
    }

    /// How much later Wow makes the next sample. Below 0, it is earlier.
    fn later(&mut self) -> f32 {
        let wow = self.wow.next_sample();
        // It waits where it is once Wow is at 0, whatever the size of the block.
        if wow > 0.0 {
            wow * self.waver.next_sample()
        } else {
            0.0
        }
    }

    /// Adds the echoes to the sound.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        // Most echoes have one distance for everything. They take the same steps, so it is
        // quicker to work them out once.
        let first = self.round[0];
        let together = self.round[1] == first && self.heard == [first; 2] && !self.swings;
        let wavers = self.wavers || self.wow.is_moving();
        let holds = self.hold_is_on || self.hold.is_moving();
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            let (echo, mut out);
            // What came round of the late sound.
            let mut late = [0.0; 2];
            if together {
                let place = self.round[0].next_sample();
                echo = fade(place, |distance| self.memory.read(distance));
                out = if wavers {
                    let later = self.later();
                    fade(place, |distance| self.memory.read_between(distance, later))
                } else {
                    echo
                };
            } else {
                let round = self.round.each_mut().map(Distance::next_sample);
                let heard = self.heard.each_mut().map(Distance::next_sample);
                echo = apart(round, |distance| self.memory.read(distance));
                let later = if wavers { self.later() } else { 0.0 };
                let hear = |memory: &Memory, places| {
                    if wavers {
                        apart(places, |distance| memory.read_between(distance, later))
                    } else {
                        apart(places, |distance| memory.read(distance))
                    }
                };
                out = hear(&self.memory, heard);
                if self.swings {
                    late = apart(round, |distance| self.late.read(distance));
                    // Takes the late sound away from where it would be, and adds it later.
                    let swung = self.swung.each_mut().map(Distance::next_sample);
                    let [from, to] = [heard, swung].map(|places| hear(&self.late, places));
                    out = [0, 1].map(|side| out[side] + (to[side] - from[side]));
                }
            }

            let strength = self.strength.next_sample();
            for (filtered, echo) in self.filtered.iter_mut().zip(echo) {
                *filtered = clean(*filtered + strength * (echo - *filtered));
            }

            // The first echo is what goes in now, so only the later ones are filtered.
            let repeats = self.repeats.next_sample();
            let again = self.filtered.map(|side| side * repeats);
            let side_to_side = self.side_to_side.next_sample();
            let mut new = circle([*left, *right], again, side_to_side);
            let hold = if holds { self.hold.next_sample() } else { 0.0 };
            if holds {
                // Exactly what is in the memory, so it can go round for ever. Mixing never
                // makes anything louder.
                let held = mix(echo, [echo[1], echo[0]], side_to_side);
                new = mix(new.map(clean), held, hold);
            }
            self.memory.write(new.map(clean));
            if self.swings {
                // What was on time is late the next time round, and the other way about.
                let on_time = [0, 1].map(|side| echo[side] - late[side]);
                for (filtered, echo) in self.late_filtered.iter_mut().zip(on_time) {
                    *filtered = clean(*filtered + strength * (echo - *filtered));
                }
                let again = self.late_filtered.map(|side| side * repeats);
                let input = [*left, *right];
                let mut next = circle(input, again, side_to_side);
                if holds {
                    let held = mix(on_time, [on_time[1], on_time[0]], side_to_side);
                    next = mix(next.map(clean), held, hold);
                }
                let part = self.late_part.next_sample();
                // A bad sample is not in the memory, so it must not be here either.
                self.late.write([0, 1].map(|side| {
                    if new[side].is_finite() {
                        clean(next[side] * part)
                    } else {
                        0.0
                    }
                }));
                self.swings = !self.swung_is_back();
            }

            let amount = self.amount.next_sample();
            *left += out[0] * amount;
            *right += out[1] * amount;
        }
        if together {
            self.round[1] = self.round[0];
            self.heard = self.round;
        }
    }
}

/// What goes round next: the sound that comes in, and what came round before.
fn circle([left, right]: [f32; 2], again: [f32; 2], side_to_side: f32) -> [f32; 2] {
    let [again_left, again_right] = again;
    let straight = [left + again_left, right + again_right];
    let crossed = [0.5 * left + 0.5 * right + again_right, again_left];
    mix(straight, crossed, side_to_side)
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

/// What comes from a distance that [`Distance::next_sample`] gave, while it may still be
/// changing. `read` gives the sound at one distance.
fn fade((from, to, part): (usize, usize, f32), read: impl Fn(usize) -> [f32; 2]) -> [f32; 2] {
    let echo = read(to);
    if part < 1.0 {
        mix(read(from), echo, part)
    } else {
        echo
    }
}

/// The same, when the left and right each have their own distance.
fn apart([left, right]: [(usize, usize, f32); 2], read: impl Fn(usize) -> [f32; 2]) -> [f32; 2] {
    [fade(left, &read)[0], fade(right, &read)[1]]
}

/// The longest distance of both sides.
fn longest(sides: &[Distance; 2]) -> usize {
    sides[0].longest().max(sides[1].longest())
}

/// How many more samples [`between`] needs.
const CURVE_REACH: usize = 3;

/// A smooth curve through four samples in a row. The result is between the middle two: `b`
/// when `part` is 0, and `c` when it is 1.
fn between([a, b, c, d]: [f32; 4], part: f32) -> f32 {
    // The curve goes through `b` and `c` in the direction of the samples on both sides.
    let (out, into) = (0.5 * (c - a), 0.5 * (d - b));
    let bend = out + into - 2.0 * (c - b);
    let turn = (c - b) - out - bend;
    b + part * (out + part * (turn + part * bend))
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

    /// What was written this many samples ago and `later` more, which need not be whole.
    fn read_between(&self, distance: usize, later: f32) -> [f32; 2] {
        // Rounded down. `floor` is slow on some processors.
        let whole = later as isize - isize::from(later < 0.0);
        let part = later - whole as f32;
        // The sample before it must have been played already.
        let first = distance.saturating_add_signed(whole).max(2) - 1;
        let samples = [0, 1, 2, 3].map(|i| self.read(first + i));
        [0, 1].map(|side| between(samples.map(|sample| sample[side]), part))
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
#[derive(Clone, Copy, PartialEq)]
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

    /// Where it is, if it is not moving and is not about to.
    fn rests(&self) -> Option<usize> {
        (self.done >= self.length && self.to == self.wanted).then_some(self.to)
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
    // Songs store the place in this list, so new ones go at the end.
    let times = [
        "1/16",
        "1/8",
        "1/8 dotted",
        "1/4",
        "1/4 dotted",
        "1/2",
        "1/8 triplet",
        "1/4 triplet",
        "1/16 dotted",
        "5/16",
        "7/16",
    ];
    DeviceDescriptor {
        id: ID.into(),
        name: "Echo".into(),
        kind: DeviceKind::Effect,
        // In this order the Echo's card is narrowest, because its lists are in two columns
        // both when it has two lines and when it has three. Its two switches follow each
        // other, so that they can share the room of one list.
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
                RIGHT_TIME,
                "Right time",
                ParameterKind::Choice {
                    names: iter::once("Same").chain(times).map(Into::into).collect(),
                    default: 0,
                },
                "How long each echo waits on the right side, if that is not the same as Time.",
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
            control(
                HOLD,
                "Hold",
                ParameterKind::Switch { default: false },
                "Keeps what is in the echo going round without fading. New sound is not added to it.",
            ),
            control(
                WOW,
                "Wow",
                ParameterKind::Number {
                    unit: "%".into(),
                    min: 0.0,
                    max: 100.0,
                    default: 0.0,
                    curve: Curve::Linear,
                    smoothing_ms: WOW_GLIDE_MS,
                },
                "How much the pitch of the echoes wavers, slowly up and down.",
            ),
            control(
                SWING,
                "Swing",
                number("%", 0.0, 100.0, 0.0, Curve::Linear),
                "Plays every second echo late, so the echoes roll instead of ticking evenly.",
            ),
            control(
                NUDGE,
                "Nudge",
                number("ms", -NUDGE_MS, NUDGE_MS, 0.0, Curve::Linear),
                "Plays every echo a little before or after the beat.",
            ),
        ],
    }
}
