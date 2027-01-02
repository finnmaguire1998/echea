//! An effect that draws every hit out into a short wash, and leaves the pitch alone.
//!
//! The sound goes through a chain of short delays that each hand on every frequency as loud as
//! it came, but not at the same time. So a held note stays as it is, and only what is sudden
//! is spread out. Two chains that differ make the left and the right different.

use std::f64::consts::{FRAC_PI_2, TAU};

use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
};

use crate::effect::{Controls, GLIDE_MS, effect_device};
use crate::level::narrowed;
use crate::reverb::{Line, next_prime, without_tiny};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.smear";

pub const SPREAD: ParameterId = ParameterId(1);
pub const MOVEMENT: ParameterId = ParameterId(2);
pub const TONE: ParameterId = ParameterId(3);
pub const WIDTH: ParameterId = ParameterId(4);
pub const MIX: ParameterId = ParameterId(5);

const CONTROLS: usize = 5;
pub const LONGEST_MS: f32 = 1_500.0;
/// The top of Tone, where nothing is taken away.
const OPEN_HERTZ: f32 = 20_000.0;
/// From here up to there, less and less is taken away.
const OPENS_HERTZ: f32 = 12_000.0;

const CHAINS: usize = 2;
const STAGES: usize = 9;
/// How much of each delay comes back.
const GAIN: f32 = 0.6;
/// How long all the delays of a chain are together, as a part of Spread. With this, nine
/// tenths of a hit are over well before twice the Spread.
const TOGETHER: f64 = 0.9;
/// The shortest delay, as a part of the longest.
const SHORTEST: f64 = 0.05;
/// How far each delay is from an even series, so that no two echoes fall together.
const UNEVEN: [[f64; 4]; CHAINS] = [[1.0, 1.05, 0.96, 1.02], [1.06, 0.95, 1.03, 0.97]];
/// The second chain at most, next to a whole. Less than half of the energy, so that little is
/// lost when both speakers are added together.
const WIDEST: f32 = 0.55;
/// How many of the longest delays drift, and how far at most.
///
/// One delay bends a tone by at most half of this, times `TAU`, times how often it goes round
/// each second, times `(1 + GAIN) / (1 - GAIN)`. Where the two chains nearly cancel, at the
/// full Width, that counts up to three times for the first and twice for the second. With
/// these numbers, all of it together is 4.7 cents.
const DRIFTING: usize = 2;
const DRIFT_MS: f32 = 0.3;
/// How long Movement takes to get to a new value. Any faster would bend the pitch.
const DRIFT_SECONDS: f32 = 2.0;
/// Whatever moves slowly is worked out once for this many samples.
const EVERY: usize = 32;
/// How long it takes to go from one Spread to the next.
const CHANGE_SECONDS: f32 = 0.05;
/// How long until a hit is 60 dB quieter, as a part of Spread.
const TAIL: f64 = 5.5;
/// Far louder than any music. It keeps the sums finite.
const LOUDEST: f32 = 1e6;

/// Draws every hit out into a short wash.
pub struct Smear {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

effect_device!(Smear);

/// How long each delay of this chain is, in seconds.
fn delays(chain: usize, spread_ms: f32) -> [f64; STAGES] {
    let uneven = UNEVEN[chain % CHAINS];
    let parts: [f64; STAGES] = std::array::from_fn(|stage| {
        SHORTEST.powf(stage as f64 / (STAGES - 1) as f64) * uneven[stage % uneven.len()]
    });
    let all: f64 = parts.iter().sum();
    parts.map(|part| part / all * TOGETHER * f64::from(spread_ms) / 1_000.0)
}

/// How loud what becomes of a single hit is, in each of this many equal parts of a time. The
/// hit itself was 1. The time is as many times as long as Spread, which changes nothing else.
/// For the picture, and not for the audio thread.
pub fn after_a_hit(times: f32, parts: usize) -> Vec<f32> {
    // Enough to tell the parts of the picture apart.
    const RATE: f64 = 2_000.0;
    let spread_ms = 250.0;
    let frames = (f64::from(times * spread_ms) / 1_000.0 * RATE) as usize;
    let mut energy = vec![0.0; parts];
    for chain in 0..CHAINS {
        let mut stages = delays(chain, spread_ms).map(|delay| Stage::new(delay, RATE));
        for (stage, delay) in stages.iter_mut().zip(delays(chain, spread_ms)) {
            stage.from = samples(delay, RATE);
        }
        for frame in 0..frames {
            let mut sound = [[if frame == 0 { 1.0 } else { 0.0 }; 2]];
            for stage in &mut stages {
                stage.process(&mut sound, None, None);
            }
            if let Some(part) = energy.get_mut(frame * parts / frames) {
                *part += sound[0][0].powi(2) / CHAINS as f32;
            }
        }
    }
    energy.into_iter().map(f32::sqrt).collect()
}

fn samples(seconds: f64, rate: f64) -> usize {
    next_prime((seconds * rate) as usize).max(2)
}

/// One delay, with what it lets through and what comes back balanced so that every frequency
/// stays as loud as it is.
struct Stage {
    memory: Line<2>,
    /// In samples, without the drift. `to` is where a change of Spread is going.
    from: usize,
    to: usize,
}

/// A value that goes evenly from the first sample of a part to the next part.
#[derive(Clone, Copy, Default)]
struct Ramp {
    now: f32,
    step: f32,
    /// How many samples of the part are over.
    done: usize,
    /// What it is when the next part begins, so that it gets there exactly.
    then: f32,
}

impl Ramp {
    fn still(value: f32) -> Self {
        Self {
            now: value,
            step: 0.0,
            done: 0,
            then: value,
        }
    }

    fn go_on(&mut self, then: f32) {
        self.now = self.then;
        self.step = (then - self.now) / EVERY as f32;
        self.then = then;
    }

    /// The same, for what is left of the part after this many samples.
    fn after(self, done: usize) -> Self {
        Self { done, ..self }
    }

    fn at(self, i: usize) -> f32 {
        self.now + self.step * (self.done + i) as f32
    }
}

impl Stage {
    fn new(longest: f64, rate: f64) -> Self {
        let most = samples(longest, rate);
        let drift = f64::from(DRIFT_MS) / 1_000.0 * rate;
        Self {
            memory: Line::new(most + drift as usize + 4),
            from: most,
            to: most,
        }
    }

    /// `change` is how much of `to` is heard, from 0 to 1. `drift` is in samples.
    fn process(&mut self, sound: &mut [[f32; 2]], change: Option<Ramp>, drift: Option<Ramp>) {
        let (from, to) = (self.from, self.to);
        match (change, drift) {
            (None, None) => self.go(sound, |memory, _| memory.read(from)),
            (None, Some(drift)) => self.go(sound, |memory, i| between(memory, from, drift.at(i))),
            (Some(change), None) => self.go(sound, |memory, i| {
                blend(memory.read(from), memory.read(to), change.at(i))
            }),
            (Some(change), Some(drift)) => self.go(sound, |memory, i| {
                let drift = drift.at(i);
                let (old, new) = (between(memory, from, drift), between(memory, to, drift));
                blend(old, new, change.at(i))
            }),
        }
    }

    #[inline]
    fn go(&mut self, sound: &mut [[f32; 2]], read: impl Fn(&Line<2>, usize) -> [f32; 2]) {
        for (i, sample) in sound.iter_mut().enumerate() {
            let before = read(&self.memory, i);
            let new = [0, 1].map(|side| without_tiny(sample[side] - GAIN * before[side]));
            self.memory.write(new);
            *sample = [0, 1].map(|side| before[side] + GAIN * new[side]);
        }
    }
}

fn blend(old: [f32; 2], new: [f32; 2], part: f32) -> [f32; 2] {
    [0, 1].map(|side| old[side] + (new[side] - old[side]) * part)
}

/// What was written between two samples. Exactly what was written where `drift` is whole.
/// `distance` is at least 2.
#[inline]
fn between(memory: &Line<2>, distance: usize, drift: f32) -> [f32; 2] {
    // Never below 0.
    let whole = drift as usize;
    let part = drift - whole as f32;
    let first = distance + whole;
    let [a, b, c, d] = [first - 1, first, first + 1, first + 2].map(|it| memory.read(it));
    [0, 1].map(|side| {
        let (a, b, c, d) = (a[side], b[side], c[side], d[side]);
        // A curve through `b` and `c` that bends towards the samples around them.
        let bend = 2.0 * a - 5.0 * b + 4.0 * c - d + part * (3.0 * (b - c) + d - a);
        b + 0.5 * part * (c - a + part * bend)
    })
}

/// How each control is heard.
#[derive(Clone, Copy)]
struct Settings {
    spread_ms: f32,
    /// From 0 to 1.
    movement: f32,
    /// In octaves above 1 Hz, so that it glides evenly.
    tone: f32,
    /// How much of each chain is heard.
    chains: [f32; CHAINS],
    dry: f32,
    wet: f32,
}

impl Settings {
    fn new([spread_ms, movement, tone, width, mix]: [f32; CONTROLS]) -> Self {
        let second = WIDEST * width / 100.0;
        // The smeared sound has nothing in common with the sound, so this keeps the two
        // together as loud as either.
        let (wet, dry) = match mix {
            0.0 => (0.0, 1.0),
            100.0 => (1.0, 0.0),
            _ => (f64::from(mix) / 100.0 * FRAC_PI_2).sin_cos(),
        };
        Self {
            spread_ms,
            movement: movement / 100.0,
            tone: tone.log2(),
            chains: [(1.0 - second * second).sqrt(), second],
            dry: dry as f32,
            wet: wet as f32,
        }
    }
}

/// How much of the way the filter goes with each sample, and how much of what it takes away
/// is put back. At the top of Tone, that is everything.
fn filter(tone: f32, rate: f64) -> [f32; 2] {
    let goes = -(-TAU * f64::from(tone.exp2()) / rate).exp_m1();
    let opens = (tone - OPENS_HERTZ.log2()) / (OPEN_HERTZ / OPENS_HERTZ).log2();
    [goes as f32, opens.clamp(0.0, 1.0)]
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    settings: Settings,
    /// The Spread that the delays have, or are going to.
    spread_ms: f32,
    /// The longest Spread that may still be heard.
    longest_ms: f32,
    stages: [[Stage; STAGES]; CHAINS],
    /// How many parts of [`EVERY`] samples of a change are left, and how many it has.
    change: usize,
    change_parts: usize,
    /// Where each drift is on its way, in whole turns, and how far it goes each time.
    turns: [[f64; DRIFTING]; CHAINS],
    turn_step: [[f64; DRIFTING]; CHAINS],
    drift: [[Ramp; DRIFTING]; CHAINS],
    movement: Smoother,
    tone: Smoother,
    filter: [Ramp; 2],
    filtered: [f32; 2],
    chains: [Smoother; CHAINS],
    dry: Smoother,
    wet: Smoother,
    /// How many samples of this part have been played, out of [`EVERY`].
    done: usize,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let settings = Settings::new(values);
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let exact = f64::from(rate);
        let parts = rate / EVERY as f32;
        Self {
            rate: exact,
            settings,
            spread_ms: settings.spread_ms,
            longest_ms: settings.spread_ms,
            stages: [0, 1].map(|chain| delays(chain, LONGEST_MS).map(|it| Stage::new(it, exact))),
            change: 0,
            change_parts: ((CHANGE_SECONDS * parts) as usize).max(1),
            turns: [[0.0; DRIFTING]; CHAINS],
            // Each takes from 10 to 18 seconds.
            turn_step: [[0.055, 0.085], [0.095, 0.065]]
                .map(|all| all.map(|hertz| hertz * EVERY as f64 / exact)),
            drift: Default::default(),
            // These two move once for each part.
            movement: Smoother::new(parts, DRIFT_SECONDS, 0.0),
            tone: Smoother::new(parts, GLIDE_MS / 1_000.0, 0.0),
            filter: Default::default(),
            filtered: [0.0; 2],
            chains: [glide(), glide()],
            dry: glide(),
            wet: glide(),
            done: 0,
            fresh: true,
        }
    }

    fn follow(&mut self, values: [f32; CONTROLS]) {
        self.settings = Settings::new(values);
        // Before the first sample, `begin` does this once for all changes.
        if !self.fresh {
            self.longest_ms = self.longest_ms.max(self.settings.spread_ms);
            for (control, value) in self.controls() {
                control.set_target(value);
            }
        }
    }

    fn controls(&mut self) -> [(&mut Smoother, f32); 6] {
        let settings = self.settings;
        let [first, second] = &mut self.chains;
        [
            (&mut self.movement, settings.movement),
            (&mut self.tone, settings.tone),
            (first, settings.chains[0]),
            (second, settings.chains[1]),
            (&mut self.dry, settings.dry),
            (&mut self.wet, settings.wet),
        ]
    }

    /// Starts exactly where the controls are.
    fn begin(&mut self) {
        for (control, value) in self.controls() {
            control.jump(value);
        }
        self.spread_ms = self.settings.spread_ms;
        self.longest_ms = self.spread_ms;
        self.change = 0;
        self.set_delays();
        for stage in self.stages.iter_mut().flatten() {
            stage.from = stage.to;
        }
        for (chain, turns) in self.turns.iter_mut().enumerate() {
            *turns = [0, 1].map(|place| (chain * 2 + place) as f64 * 0.27);
        }
        let most = self.furthest();
        for (drift, turns) in self.drift.iter_mut().zip(&self.turns) {
            *drift = turns.map(|turn| Ramp::still(drift_at(turn, most)));
        }
        self.filter = filter(self.settings.tone, self.rate).map(Ramp::still);
        self.done = 0;
        self.fresh = false;
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        for stage in self.stages.iter_mut().flatten() {
            stage.memory.forget();
        }
        self.filtered = [0.0; 2];
        self.fresh = true;
        self.follow(values);
    }

    /// How far a delay drifts at most, in samples.
    fn furthest(&mut self) -> f32 {
        self.movement.next_sample() * DRIFT_MS / 1_000.0 * self.rate as f32
    }

    fn set_delays(&mut self) {
        for (chain, stages) in self.stages.iter_mut().enumerate() {
            for (stage, delay) in stages.iter_mut().zip(delays(chain, self.spread_ms)) {
                stage.to = samples(delay, self.rate);
            }
        }
    }

    /// Works out whatever moves slowly, for the next [`EVERY`] samples.
    fn advance(&mut self) {
        let most = self.furthest();
        let steps = self.turns.iter_mut().flatten();
        let steps = steps.zip(self.turn_step.iter().flatten());
        for ((turns, step), drift) in steps.zip(self.drift.iter_mut().flatten()) {
            *turns = (*turns + step).fract();
            drift.go_on(drift_at(*turns, most));
        }

        let filter = filter(self.tone.next_sample(), self.rate);
        for (ramp, then) in self.filter.iter_mut().zip(filter) {
            ramp.go_on(then);
        }

        self.change = self.change.saturating_sub(1);
        if self.change == 0 {
            for stage in self.stages.iter_mut().flatten() {
                stage.from = stage.to;
            }
            if self.spread_ms != self.settings.spread_ms {
                self.spread_ms = self.settings.spread_ms;
                self.change = self.change_parts;
                self.set_delays();
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        if self.fresh && frames > 0 {
            self.begin();
        }
        let mut played = 0;
        while played < frames {
            if self.done == EVERY {
                self.advance();
                self.done = 0;
            }
            let count = (EVERY - self.done).min(frames - played);
            // `played + count` is at most `frames`.
            let range = played..played + count;
            self.render_part(&mut left[range.clone()], &mut right[range]);
            self.done += count;
            played += count;
        }
    }

    /// Plays some of the samples between two calls of [`advance`](Self::advance).
    fn render_part(&mut self, left: &mut [f32], right: &mut [f32]) {
        let done = self.done;
        let change = (self.change > 0).then(|| {
            let gone = (self.change_parts - self.change) as f32;
            let mut heard = Ramp::still(gone / self.change_parts as f32);
            heard.go_on((gone + 1.0) / self.change_parts as f32);
            heard.after(done)
        });

        let mut input = [[0.0; 2]; EVERY];
        // There are never more than `EVERY`.
        let input = &mut input[..left.len()];
        for ((input, left), right) in input.iter_mut().zip(left.iter()).zip(right.iter()) {
            *input = [*left, *right].map(|it| if it.is_finite() { it } else { 0.0 });
        }
        let mut wet = [[[0.0; 2]; EVERY]; CHAINS];
        for ((wet, stages), drift) in wet.iter_mut().zip(&mut self.stages).zip(&self.drift) {
            let wet = &mut wet[..input.len()];
            for (wet, input) in wet.iter_mut().zip(input.iter()) {
                *wet = input.map(|it| it.clamp(-LOUDEST, LOUDEST));
            }
            for (place, stage) in stages.iter_mut().enumerate() {
                let drift = drift.get(place).map(|drift| drift.after(done));
                let drift = drift.filter(|it| it.now != 0.0 || it.step != 0.0);
                stage.process(wet, change, drift);
            }
        }

        let [goes, opens] = self.filter.map(|it| it.after(done));
        // The sums could change the last bit, so leave them out where they do nothing.
        let away = self.settings.wet == 0.0;
        let [first, second] = &wet;
        let all = input.iter().zip(first.iter().zip(second));
        for (i, ((left, right), (input, (first, second)))) in
            left.iter_mut().zip(right).zip(all).enumerate()
        {
            let [one, two] = self.chains.each_mut().map(Smoother::next_sample);
            // The second chain is turned upside down on the right. So all that both sides have
            // in common cancels there, when the two are added together.
            let sound = [
                first[0] * one + second[0] * two,
                first[1] * one - second[1] * two,
            ];
            for (filtered, sound) in self.filtered.iter_mut().zip(sound) {
                *filtered = without_tiny(*filtered + (sound - *filtered) * goes.at(i));
            }
            let silent = away && !self.wet.is_moving();
            let (dry, wet) = (self.dry.next_sample(), self.wet.next_sample());
            [*left, *right] = if silent {
                *input
            } else {
                [0, 1].map(|side| {
                    let low = self.filtered[side];
                    let sound = low + (sound[side] - low) * opens.at(i);
                    narrowed(f64::from(input[side]) * f64::from(dry) + f64::from(sound * wet))
                })
            };
        }
    }

    /// Until a hit is 60 dB quieter.
    fn tail(&self) -> u64 {
        if self.settings.wet == 0.0 && (self.fresh || !self.wet.is_moving()) {
            return 0;
        }
        let longest = self.longest_ms.max(self.settings.spread_ms);
        (TAIL * f64::from(longest) / 1_000.0 * self.rate).ceil() as u64
    }
}

/// Never below 0.
fn drift_at(turns: f64, most: f32) -> f32 {
    ((TAU * turns).sin() as f32 + 1.0) / 2.0 * most
}

fn descriptor() -> DeviceDescriptor {
    let control = |id,
                   name: &'static str,
                   (unit, min, max, default): (&'static str, _, _, _),
                   curve,
                   help: &'static str| {
        ParameterDescriptor {
            id,
            name: name.into(),
            group: "Smear".into(),
            main: true,
            help: Some(help.into()),
            kind: ParameterKind::Number {
                unit: unit.into(),
                min,
                max,
                default,
                curve,
                smoothing_ms: GLIDE_MS,
            },
        }
    };
    use Curve::{Exponential, Linear};
    DeviceDescriptor {
        id: ID.into(),
        name: "Smear".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                SPREAD,
                "Spread",
                ("ms", 20.0, LONGEST_MS, 400.0),
                Exponential,
                "How far each hit is drawn out.",
            ),
            control(
                MOVEMENT,
                "Movement",
                ("%", 0.0, 100.0, 30.0),
                Linear,
                "A slow drift that keeps long sounds from ringing.",
            ),
            control(
                TONE,
                "Tone",
                ("Hz", 500.0, OPEN_HERTZ, 7_000.0),
                Exponential,
                "How bright the smeared sound is.",
            ),
            control(
                WIDTH,
                "Width",
                ("%", 0.0, 100.0, 60.0),
                Linear,
                "How different the left and the right are.",
            ),
            control(
                MIX,
                "Mix",
                ("%", 0.0, 100.0, 85.0),
                Linear,
                "How much of the smeared sound is heard. At 0 the sound stays as it is, and at 100% only the smeared sound is left.",
            ),
        ],
    }
}
