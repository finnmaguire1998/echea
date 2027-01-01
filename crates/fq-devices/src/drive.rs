//! An effect that bends a sound, which makes it warmer, fuller or ragged.

use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::oversample::{MOST_FRAMES, Oversampler};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.drive";

pub const SHAPE: ParameterId = ParameterId(1);
pub const DRIVE: ParameterId = ParameterId(2);
pub const TONE: ParameterId = ParameterId(3);
pub const CLEAN_BASS: ParameterId = ParameterId(4);
pub const MIX: ParameterId = ParameterId(5);
pub const LEVEL: ParameterId = ParameterId(6);

/// How one shape bends the sound, and how loud that leaves it.
struct Shape {
    /// How much louder the sound is before it is bent, in dB, at Drive 0% and 100%.
    push: [f32; 2],
    /// How far off the middle the curve is. This adds even harmonics, which sound warm.
    lean: f32,
    /// How far the curve rises above where it ends, which makes the sound ragged.
    hump: f32,
    /// What keeps the loudness about the same, in dB, at each tenth of Drive. Worked out in
    /// advance, so that a song always sounds the same.
    evens_out: [f32; 11],
    /// How much quieter still, in dB, at Drive 100% with Keep bass clean. Without its bass, a
    /// sound is bent less, and so it gets louder.
    without_bass: f32,
}

/// In the order of the list: Warm, Strong, Fuzz.
///
/// To work out `evens_out` again after a change to the rest, run
/// `cargo test --release -p fq-devices --test drive -- --ignored --nocapture`.
const SHAPES: [Shape; 3] = [
    Shape {
        push: [-9.0, 24.0],
        lean: 0.5,
        hump: 0.0,
        evens_out: [
            11.9, 8.6, 5.3, 2.0, -1.3, -4.6, -7.9, -11.1, -14.0, -16.6, -18.8,
        ],
        without_bass: 0.0,
    },
    Shape {
        push: [-6.0, 34.0],
        lean: 0.0,
        hump: 0.0,
        evens_out: [
            6.0, 2.1, -1.9, -5.8, -9.5, -12.9, -15.9, -18.4, -20.4, -22.0, -23.2,
        ],
        without_bass: 1.0,
    },
    Shape {
        push: [6.0, 38.0],
        lean: 0.5,
        hump: 3.0,
        evens_out: [
            -10.6, -14.2, -17.8, -21.0, -23.6, -25.6, -26.9, -27.9, -28.4, -28.7, -28.9,
        ],
        without_bass: 2.0,
    },
];

/// Below this, the sound goes round the drive while Keep bass clean is on.
pub const BASS_HERTZ: f32 = 150.0;
/// Flat up to there. The rest is the sound without this bass. To take one from the other
/// cleanly, the sound has to be as late as the filter makes the bass, which is 1.5 ms.
const BASS_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;
const BASS_SECONDS: f32 = 1.0 / (std::f32::consts::TAU * BASS_HERTZ * BASS_Q);
/// The middle of where Tone turns, and how far it goes, in dB.
const TONE_HERTZ: f64 = 1_800.0;
const TONE_DB: f32 = 15.0;
/// A curve that leans moves the whole sound to one side. This moves it back.
const CENTRE_HERTZ: f64 = 5.0;
/// Until that, which is the slowest part, is 60 dB quieter.
const TAIL_SECONDS: f32 = 0.25;
/// The loudest sound that is bent: 60 dB over full level. More would sound the same.
const MOST: f32 = 1_000.0;

/// Bends a sound, which makes it warmer, fuller or ragged.
pub struct Drive {
    controls: Controls<6>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Drive {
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

impl Default for Drive {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Drive {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate as f32, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self { controls, sound } = self;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    sound.render(left, right);
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        self.sound.as_ref().map_or(0, Sound::latency)
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }
}

/// The curve, as it is now.
#[derive(Clone, Copy, Default)]
struct Bend {
    push: f32,
    lean: f32,
    hump: f32,
    /// What silence would come out as, which is taken away again.
    rest: f32,
    evens_out: f64,
}

impl Bend {
    /// `shares` is how much of each shape is heard. `drive` and `clean_bass` go from 0 to 1.
    fn new(shares: [f32; 3], drive: f32, clean_bass: f32) -> Self {
        let place = 10.0 * drive.clamp(0.0, 1.0);
        let (mut push, mut evens_out, mut lean, mut hump) = (0.0, 0.0, 0.0, 0.0);
        for (share, shape) in shares.into_iter().zip(&SHAPES) {
            let [low, high] = shape.push;
            push += share * (low + (high - low) * drive);
            let without_bass = shape.without_bass * drive * clean_bass;
            evens_out += share * (between(&shape.evens_out, place) - without_bass);
            lean += share * shape.lean;
            hump += share * shape.hump;
        }
        Self {
            push: times(push),
            lean,
            hump,
            rest: bent(lean, lean, hump),
            evens_out: f64::from(times(evens_out)),
        }
    }

    /// Bends these samples, which come in fours. `last` is the one before them, once it was
    /// pushed.
    #[inline]
    fn apply(&self, sound: &mut [f32], last: &mut f32) {
        for four in sound.as_chunks_mut::<4>().0 {
            let now = four.map(|sample| sample * self.push + self.lean);
            let before = [*last, now[0], now[1], now[2]];
            *last = now[3];
            for i in 0..4 {
                four[i] = bent(before[i], now[i], self.hump) - self.rest;
            }
        }
    }
}

/// How many times louder this many dB are.
fn times(db: f32) -> f32 {
    (db * (std::f32::consts::LOG2_10 / 20.0)).exp2()
}

/// On the straight lines between these values.
fn between(values: &[f32], place: f32) -> f32 {
    let whole = place as usize;
    let at = |i: usize| values.get(i).or(values.last()).copied().unwrap_or(0.0);
    at(whole) + (at(whole + 1) - at(whole)) * (place - whole as f32)
}

/// The average height of the curve between two samples, which makes far fewer false tones than
/// its height at each sample.
///
/// The curve is `x / q + hump * x / q³`, where `q` is the square root of `1 + x²`. The area
/// below it is `q - hump / q`, so this is the difference between two areas over the distance
/// between the samples, written so that it never divides by 0. It uses nothing but sums and
/// square roots, which every processor rounds alike.
#[inline]
fn bent(before: f32, now: f32, hump: f32) -> f32 {
    let (a, b) = ((1.0 + before * before).sqrt(), (1.0 + now * now).sqrt());
    (before + now) / (a + b) * (1.0 + hump / (a * b))
}

/// Turns everything above [`TONE_HERTZ`] up or down. It turns slowly, over some octaves, and is
/// cheap to move.
#[derive(Clone, Copy, Default)]
struct Shelf {
    /// How many times louder the highs get.
    gain: f64,
    /// How much of the way to the sound its low part goes in half a sample.
    pace: f64,
}

impl Shelf {
    /// `middle` is the tangent of the angle that [`TONE_HERTZ`] turns in half a sample.
    fn new(db: f32, middle: f64) -> Self {
        // The low part ends higher as the gain rises, so that the middle stays where it is.
        let root = f64::from(times(db / 2.0));
        let pace = middle * root;
        Self {
            gain: root * root,
            pace: pace / (1.0 + pace),
        }
    }

    #[inline]
    fn apply(self, sample: f64, memory: &mut f64) -> f64 {
        let step = self.pace * (sample - *memory);
        let low = *memory + step;
        *memory = without_tiny(low + step);
        low + self.gain * (sample - low)
    }
}

/// Numbers extremely close to 0 can slow the processor down.
fn without_tiny(value: f64) -> f64 {
    if value.abs() < 1e-20 { 0.0 } else { value }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    /// How much of each shape is heard.
    shares: [Smoother; 3],
    drive: Smoother,
    /// In dB.
    tone: Smoother,
    clean_bass: Smoother,
    mix: Smoother,
    /// How many times louder the sound gets.
    level: Smoother,
    bend: Bend,
    sides: [Side; 2],
    shelf: Shelf,
    /// As [`Shelf::new`] needs it.
    middle: f64,
    /// How much of the way back to the middle each sample goes.
    centring: f64,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

/// What the left and the right each have of their own.
struct Side {
    bass: Filter,
    /// The sound as it came, until its bass is ready.
    early: Late<f32>,
    oversampler: Oversampler,
    last: f32,
    /// How far the driven sound is from the middle.
    centre: f64,
    /// The low part of the driven sound, for Tone.
    low: f64,
    /// The sound as it came, and its bass, until the rest is driven.
    waiting: Late<[f32; 2]>,
}

/// Gives back each thing this many samples later.
struct Late<T> {
    waiting: Vec<T>,
    at: usize,
}

impl<T: Copy + Default> Late<T> {
    fn new(samples: usize) -> Self {
        Self {
            waiting: vec![T::default(); samples],
            at: 0,
        }
    }

    fn reset(&mut self) {
        self.waiting.fill(T::default());
        self.at = 0;
    }

    #[inline]
    fn swap(&mut self, mut value: T) -> T {
        if let Some(place) = self.waiting.get_mut(self.at) {
            std::mem::swap(place, &mut value);
        }
        self.at += 1;
        if self.at >= self.waiting.len() {
            self.at = 0;
        }
        value
    }
}

impl Side {
    fn new(rate: f32) -> Self {
        let mut bass = Filter::new(rate);
        bass.set_mode(FilterMode::LowPass);
        bass.set(BASS_HERTZ, BASS_Q);
        let oversampler = Oversampler::new(rate);
        Self {
            bass,
            early: Late::new((BASS_SECONDS * rate).round() as usize),
            waiting: Late::new(oversampler.latency_samples() as usize),
            oversampler,
            last: 0.0,
            centre: 0.0,
            low: 0.0,
        }
    }

    fn latency(&self) -> u32 {
        self.early.waiting.len() as u32 + self.oversampler.latency_samples()
    }

    fn reset(&mut self, lean: f32) {
        self.bass.reset();
        self.early.reset();
        self.waiting.reset();
        self.oversampler.reset();
        self.last = lean;
        self.centre = 0.0;
        self.low = 0.0;
    }

    /// Drives the sound where it is. `steps` has as many.
    fn process(
        &mut self,
        sound: &mut [f32],
        steps: &[SoundStep],
        centring: f64,
    ) -> [Parts; MOST_FRAMES] {
        let mut parts = [Parts::default(); MOST_FRAMES];
        for ((sample, step), part) in sound.iter_mut().zip(steps).zip(&mut parts) {
            let input = if sample.is_finite() { *sample } else { 0.0 };
            let bass = step.clean_bass * self.bass.process(input.clamp(-MOST, MOST));
            let input = self.early.swap(input);
            *sample = input.clamp(-MOST, MOST) - bass;
            let late = self.waiting.swap([input, bass]);
            [part.dry, part.bass] = late.map(f64::from);
        }
        let last = &mut self.last;
        self.oversampler.process(sound, |place, sound| {
            if let Some(step) = steps.get(place) {
                step.bend.apply(sound, last);
            }
        });
        for ((sample, step), part) in sound.iter().zip(steps).zip(&mut parts) {
            let driven = f64::from(*sample) * step.bend.evens_out;
            self.centre = without_tiny(self.centre + centring * (driven - self.centre));
            part.driven = step.shelf.apply(driven - self.centre, &mut self.low);
        }
        parts
    }
}

/// What one sample of one side is made of.
#[derive(Clone, Copy, Default)]
struct Parts {
    /// As it came, but as late as the rest.
    dry: f64,
    /// What goes round the drive.
    bass: f64,
    driven: f64,
}

/// What both sides need for one sample.
#[derive(Clone, Copy, Default)]
struct SoundStep {
    bend: Bend,
    shelf: Shelf,
    clean_bass: f32,
}

impl Sound {
    fn new(rate: f32, values: [f32; 6]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            shares: [glide(), glide(), glide()],
            drive: glide(),
            tone: glide(),
            clean_bass: glide(),
            mix: glide(),
            level: glide(),
            bend: Bend::default(),
            sides: [Side::new(rate), Side::new(rate)],
            shelf: Shelf::default(),
            middle: (std::f64::consts::PI * TONE_HERTZ / f64::from(rate)).tan(),
            centring: std::f64::consts::TAU * CENTRE_HERTZ / f64::from(rate),
            fresh: true,
        };
        sound.reset(values);
        sound
    }

    /// The values are in the order of the descriptor.
    fn follow(&mut self, [shape, drive, tone, clean_bass, mix, level]: [f32; 6]) {
        let fresh = self.fresh;
        let go = |smoother: &mut Smoother, value| {
            if fresh {
                smoother.jump(value);
            } else {
                smoother.set_target(value);
            }
        };
        for (place, share) in self.shares.iter_mut().enumerate() {
            go(share, f32::from(shape as usize == place));
        }
        go(&mut self.drive, drive / 100.0);
        go(&mut self.tone, tone / 100.0 * TONE_DB);
        go(&mut self.clean_bass, clean_bass);
        go(&mut self.mix, mix / 100.0);
        go(&mut self.level, times(level));
        if fresh {
            self.move_bend(clean_bass);
            self.move_tone();
            for side in &mut self.sides {
                side.last = self.bend.lean;
            }
        }
    }

    fn reset(&mut self, values: [f32; 6]) {
        self.fresh = true;
        self.follow(values);
        for side in &mut self.sides {
            side.reset(self.bend.lean);
        }
    }

    fn move_bend(&mut self, clean_bass: f32) {
        let [warm, strong, fuzz] = &mut self.shares;
        let shares = [warm.next_sample(), strong.next_sample(), fuzz.next_sample()];
        self.bend = Bend::new(shares, self.drive.next_sample(), clean_bass);
    }

    fn move_tone(&mut self) {
        self.shelf = Shelf::new(self.tone.next_sample(), self.middle);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let parts = left
            .chunks_mut(MOST_FRAMES)
            .zip(right.chunks_mut(MOST_FRAMES));
        for (left, right) in parts {
            self.render_part(left, right);
        }
    }

    /// At most [`MOST_FRAMES`], and as many on both sides.
    fn render_part(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.fresh = false;
        let mut steps = [SoundStep::default(); MOST_FRAMES];
        for (step, _) in steps.iter_mut().zip(&*left) {
            let bend_moves = self.drive.is_moving()
                || self.clean_bass.is_moving()
                || self.shares.iter().any(Smoother::is_moving);
            step.clean_bass = self.clean_bass.next_sample();
            if bend_moves {
                self.move_bend(step.clean_bass);
            }
            if self.tone.is_moving() {
                self.move_tone();
            }
            step.bend = self.bend;
            step.shelf = self.shelf;
        }
        let [first, second] = &mut self.sides;
        let first = first.process(left, &steps, self.centring);
        let second = second.process(right, &steps, self.centring);
        let parts = first.into_iter().zip(second);
        for ((left, right), (first, second)) in left.iter_mut().zip(right).zip(parts) {
            let mix = f64::from(self.mix.next_sample());
            let level = f64::from(self.level.next_sample());
            let mixed =
                |Parts { dry, bass, driven }| narrowed((dry + mix * (bass + driven - dry)) * level);
            *left = mixed(first);
            *right = mixed(second);
        }
    }

    fn latency(&self) -> u32 {
        let [side, _] = &self.sides;
        side.latency()
    }

    fn tail(&self) -> u64 {
        (TAIL_SECONDS * self.rate).ceil() as u64
    }
}

/// Limits the sample to what fits.
fn narrowed(sample: f64) -> f32 {
    sample.max(f64::from(f32::MIN)).min(f64::from(f32::MAX)) as f32
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, main, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Drive".into(),
        main,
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
        name: "Drive".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                SHAPE,
                "Shape",
                true,
                ParameterKind::Choice {
                    names: ["Warm", "Strong", "Fuzz"].map(Into::into).into(),
                    default: 0,
                },
                "Warm is gentle, Strong is fuller, and Fuzz is ragged.",
            ),
            control(
                DRIVE,
                "Drive",
                true,
                number("%", 0.0, 100.0, 30.0),
                "How hard the sound is pushed.",
            ),
            control(
                TONE,
                "Tone",
                true,
                number("%", -100.0, 100.0, 0.0),
                "Makes the driven sound darker or brighter.",
            ),
            control(
                CLEAN_BASS,
                "Keep bass clean",
                false,
                ParameterKind::Switch { default: false },
                "Sound below 150 Hz goes round the drive.",
            ),
            control(
                MIX,
                "Mix",
                true,
                number("%", 0.0, 100.0, 100.0),
                "How much of the driven sound is heard.",
            ),
            control(
                LEVEL,
                "Level",
                false,
                number("dB", -24.0, 24.0, 0.0),
                "How loud the sound is after this effect.",
            ),
        ],
    }
}
