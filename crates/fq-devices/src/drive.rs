//! An effect that bends a sound, which makes it warmer, fuller or ragged.

use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::oversample::{MOST_FRAMES, MOST_HIGH, Oversampler};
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
pub const GROWL: ParameterId = ParameterId(7);

const CONTROLS: usize = 7;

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

/// One of the shapes on its own, for another effect. It keeps about the same loudness.
#[derive(Clone, Copy)]
pub(crate) struct Bender {
    push: f32,
    lean: f32,
    hump: f32,
    rest: f32,
    evens_out: f32,
}

impl Bender {
    /// `shape` is the place in the list of shapes, and `drive` goes from 0 to 1.
    pub(crate) fn new(shape: usize, drive: f32) -> Self {
        let shape = &SHAPES[shape.min(SHAPES.len() - 1)];
        let drive = drive.clamp(0.0, 1.0);
        let [low, high] = shape.push;
        Self {
            push: times(low + (high - low) * drive),
            lean: shape.lean,
            hump: shape.hump,
            rest: bent(shape.lean, shape.lean, shape.hump),
            evens_out: times(between(&shape.evens_out, 10.0 * drive)),
        }
    }

    /// Bends the next sample. `last` is kept between samples, and starts at 0.
    #[inline]
    pub(crate) fn next(&self, sample: f32, last: &mut f32) -> f32 {
        let now = sample * self.push + self.lean;
        let out = bent(*last, now, self.hump) - self.rest;
        *last = now;
        out * self.evens_out
    }
}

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

/// Growl sends what was bent back in, through a filter that rings here while Tone is in the
/// middle. Tone moves it by up to 1.2 octaves.
const RING_HERTZ: f64 = 700.0;
/// How narrow that filter is. Narrower rings longer, and growls less.
const RING_Q: f64 = 2.0;
/// How many samples later the sound comes back. With a few, the processor can work on the next
/// samples in the meantime.
const BACK_AFTER: usize = 2;
/// How much later still it is, in samples. Worked out by listening to every shape at every rate,
/// so that the growl rings at the same pitch.
const BACK_MORE: f64 = 0.15;
/// The furthest that the middle of the filter turns in half a sample. What [`Ring::new`] works
/// out is only right for small angles, and this is only reached below 22 kHz.
const MOST_ANGLE: f64 = 0.25;
/// How much louder a little ringing is after one round, with all of Growl and Drive. Above 1,
/// it rings by itself.
const MOST_ROUND: f32 = 4.0;
/// The ringing that comes back is at most this much of the sound that goes in, at Drive 0% and
/// 100%. So it is as loud beside a quiet sound as beside a loud one, and goes when the sound
/// does.
const BACK: [f32; 2] = [0.35, 1.0];
/// How much stronger the filter's sound is sent back, before it is limited to that.
const SENT_BACK: f32 = MOST_ROUND / (BACK[1] * RING_Q as f32);
/// The growl adds to the sound, so it is turned down by this much, in dB, with all of Growl.
const GROWL_EVENS_OUT: f32 = 3.0;
/// The most that the sound counts as, once it is pushed: a full sound with the most push.
/// Without this, the growl of a far louder one would last too long.
const MOST_SIZE: f32 = 80.0;
/// Added to the size of the sound, so that silence does not ring.
const HARDLY_ANY: f32 = 1e-5;
/// Far too quiet to hear.
const SILENT: f32 = 1e-12;
/// How many samples pass before the filter follows Tone again.
const RING_EVERY: usize = 8;
const GROWL_RISE_SECONDS: f32 = 0.002;
const GROWL_FALL_SECONDS: f32 = 0.045;
/// Limiting a lopsided wave leaves a constant offset, which this takes away.
const GROWL_CENTRE_HERTZ: f32 = 30.0;
/// How long the growl lasts at most once the sound stops.
const GROWL_TAIL_SECONDS: f32 = 0.5;
/// With Growl, peaks above this are rounded off, and never reach full level.
const ROUND_FROM: f64 = 0.8;

/// Bends a sound, which makes it warmer, fuller or ragged.
pub struct Drive {
    controls: Controls<CONTROLS>,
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
    /// `shares` is how much of each shape is heard. The others go from 0 to 1.
    fn new(shares: [f32; 3], drive: f32, clean_bass: f32, growl: f32) -> Self {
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
            evens_out: f64::from(times(evens_out - GROWL_EVENS_OUT * growl)),
        }
    }

    /// Bends these samples, which come in fours. `last` is the one before them, once it was
    /// pushed.
    #[inline]
    fn apply(&self, sound: &mut [f32], last: &mut f32) {
        let mut root = root(*last);
        for four in sound.as_chunks_mut::<4>().0 {
            let now = four.map(|sample| sample * self.push + self.lean);
            let before = [*last, now[0], now[1], now[2]];
            let b = now.map(self::root);
            let a = [root, b[0], b[1], b[2]];
            (*last, root) = (now[3], b[3]);
            for i in 0..4 {
                four[i] = bent_from([before[i], now[i]], [a[i], b[i]], self.hump) - self.rest;
            }
        }
    }
}

/// How the sound comes back round for Growl.
#[derive(Clone, Copy, Default)]
struct Ring {
    /// The tangent of half the angle that the filter's middle turns in a sample.
    tangent: f32,
    /// One over what the filter divides by.
    share: f32,
}

impl Ring {
    /// `root` is how many times higher than usual it rings, and `angle` is how far
    /// [`RING_HERTZ`] turns in half a sample.
    fn new(root: f64, angle: f64) -> Self {
        let angle = (angle * root).min(MOST_ANGLE);
        // The sound comes back late, which alone would make it ring lower. The filter is moved
        // up until both together are in step at the wanted pitch.
        let late = tangent(angle * (2.0 * (BACK_AFTER as f64 + BACK_MORE))) * (0.5 / RING_Q);
        let square = late * late;
        // Nearly the square root of `1 + square`, which is at most 1.1.
        let root = 1.0 + square * (0.5 - 0.125 * square);
        let tangent = tangent(angle) * (late + root);
        Self {
            tangent: tangent as f32,
            share: (1.0 / (1.0 + tangent * (tangent + 1.0 / RING_Q))) as f32,
        }
    }
}

/// The tangent of a small angle. Below 0.52, which is the most here from 44,100 samples a second
/// up, it is right to 1 in 10,000. It is far quicker than the exact one, and the same on every processor.
fn tangent(angle: f64) -> f64 {
    let square = angle * angle;
    let rest = 2.0 / 15.0 + square * (17.0 / 315.0 + square * (62.0 / 2_835.0));
    angle * (1.0 + square * (1.0 / 3.0 + square * rest))
}

/// What goes round on one side.
#[derive(Clone, Copy, Default)]
struct Round {
    /// Where the filter is.
    memory: [f32; 2],
    /// What comes back with the next samples, the soonest first.
    waiting: [f32; BACK_AFTER],
    /// How far what comes back is from the middle, which is taken away from it.
    centre: f32,
    /// What came back last.
    last: f32,
    /// How large the pushed sound is: what that goes to, and where it is.
    peak: f32,
    size: f32,
}

impl Round {
    /// Bends the samples that one sample became, with what comes back added. `last` is the one
    /// before them, without that.
    #[inline]
    fn apply(
        &mut self,
        bend: &Bend,
        step: &RoundStep,
        paces: Paces,
        sound: &mut [f32],
        last: &mut f32,
    ) {
        let first = sound.first().copied().unwrap_or(0.0);
        let now = (first * bend.push).abs().min(MOST_SIZE);
        // Never quite 0, because numbers extremely close to it can slow the processor down.
        self.peak = now.max(self.peak * paces.fall).max(SILENT);
        self.size += paces.rise * (self.peak - self.size);

        let [next, later] = self.waiting;
        // The middle of the sample before, which is as good, and is known already.
        let back = next * self.size - self.centre;
        self.centre = without_tiny_one(self.centre + paces.centring * back);
        // There are 8 or 4.
        let times = if sound.len() == 8 { 0.125 } else { 0.25 };
        let (mut added, each) = (self.last, (back - self.last) * times);
        self.last = back;
        let mut before = *last + added;
        let mut root = root(before);
        let mut sum = 0.0;
        for four in sound.as_chunks_mut::<4>().0 {
            let plain = four.map(|sample| sample * bend.push + bend.lean);
            let now: [f32; 4] = std::array::from_fn(|i| plain[i] + (added + each * (i + 1) as f32));
            let befores = [before, now[0], now[1], now[2]];
            let b = now.map(self::root);
            let a = [root, b[0], b[1], b[2]];
            for i in 0..4 {
                // The same as `bent_from`, but for rounding. It divides once instead of twice.
                let both = a[i] * b[i];
                let height = (befores[i] + now[i]) * (both + bend.hump);
                four[i] = height / ((a[i] + b[i]) * both) - bend.rest;
            }
            (before, *last, root) = (now[3], plain[3], b[3]);
            added += 4.0 * each;
            sum += (four[0] + four[1]) + (four[2] + four[3]);
        }

        // The filter keeps only what is near its middle, so a constant offset never comes back.
        let Ring { tangent, share } = step.ring;
        let [first, second] = self.memory;
        let middle = share * (first - tangent * second) + share * tangent * times * sum;
        let low = second + tangent * middle;
        self.memory = [2.0 * middle - first, 2.0 * low - second].map(without_tiny_one);
        // What the curve makes of a sound of this size is about `size / (1 + size)`. Against
        // that, the ringing is equally strong at every loudness.
        // This needs nothing that came round, so the processor can work it out early.
        let evened = SENT_BACK * (1.0 + self.size) / (self.size + HARDLY_ANY);
        let new = step.back * softly_limited(middle * evened);
        self.waiting = [later, new];
    }
}

/// Goes up to 1 and no further, and hardly changes a small number.
#[inline]
fn softly_limited(value: f32) -> f32 {
    let value = value.clamp(-1.5, 1.5);
    value - value * value * value * (4.0 / 27.0)
}

/// What both sides need to send one sample round.
#[derive(Clone, Copy, Default)]
struct RoundStep {
    ring: Ring,
    /// The most that comes back, as [`BACK`] has it. At 0, nothing does.
    back: f32,
}

/// How much of the way Growl goes with each sample.
#[derive(Clone, Copy)]
struct Paces {
    /// To the loudness of the sound, as it rises. Then how much of it is left as it falls.
    rise: f32,
    fall: f32,
    /// Back to the middle.
    centring: f32,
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
    bent_from([before, now], [root(before), root(now)], hump)
}

/// [`bent`], for when the [`root`] of each sample is known.
#[inline]
fn bent_from([before, now]: [f32; 2], [a, b]: [f32; 2], hump: f32) -> f32 {
    (before + now) / (a + b) * (1.0 + hump / (a * b))
}

/// What [`bent`] calls `q`.
#[inline]
fn root(sample: f32) -> f32 {
    (1.0 + sample * sample).sqrt()
}

/// Turns everything above [`TONE_HERTZ`] up or down. It turns slowly, over some octaves, and is
/// cheap to move.
#[derive(Clone, Copy, Default)]
struct Shelf {
    /// How many times higher than usual the growl rings.
    root: f64,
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
            root,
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

/// The same for the smaller numbers of Growl.
fn without_tiny_one(value: f32) -> f32 {
    if value.abs() < 1e-15 { 0.0 } else { value }
}

/// Leaves quiet samples as they are, and rounds off louder ones so that they stay below 1. It
/// works both out, because then the processor can do several at once.
#[inline]
fn rounded_off(sample: f64) -> f64 {
    let over = (sample.abs() - ROUND_FROM) * (1.0 / (1.0 - ROUND_FROM));
    // Never below 0, so that this never divides by 0.
    let most = over.max(0.0);
    // At most 0.999, because the nearest number that fits could be 1.
    let size = ROUND_FROM + (0.999 - ROUND_FROM) * (most / (1.0 + most));
    if over <= 0.0 {
        sample
    } else {
        size.copysign(sample)
    }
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
    growl: Smoother,
    /// How much of the sound is rounded off: all of it once Growl is on.
    rounding: Smoother,
    /// Growl is above 0, or soon will be.
    growls: bool,
    /// As [`BACK`] has it, for the Drive of the moment.
    back: f32,
    ring: Ring,
    /// How many samples of glides of Tone went by, below [`RING_EVERY`].
    ring_waits: usize,
    /// As [`Ring::new`] needs it.
    ring_angle: f64,
    paces: Paces,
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
    round: Round,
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
            round: Round::default(),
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
        self.round = Round::default();
        self.centre = 0.0;
        self.low = 0.0;
    }

    /// Brings the sound to the higher rate, and returns how many each sample became. `steps` has
    /// as many samples.
    fn up(
        &mut self,
        sound: &mut [f32],
        steps: &[SoundStep],
        parts: &mut [Parts; MOST_FRAMES],
        high: &mut [f32; MOST_HIGH],
    ) -> usize {
        for ((sample, step), part) in sound.iter_mut().zip(steps).zip(parts) {
            let input = if sample.is_finite() { *sample } else { 0.0 };
            let bass = step.clean_bass * self.bass.process(input.clamp(-MOST, MOST));
            let input = self.early.swap(input);
            *sample = input.clamp(-MOST, MOST) - bass;
            let late = self.waiting.swap([input, bass]);
            [part.dry, part.bass] = late.map(f64::from);
        }
        self.oversampler.up(sound, high)
    }

    /// Bends what one sample became, with what comes back round.
    #[inline]
    fn go_round(&mut self, bend: &Bend, around: &RoundStep, paces: Paces, sound: &mut [f32]) {
        if around.back > 0.0 {
            self.round.apply(bend, around, paces, sound, &mut self.last);
        } else {
            self.round = Round::default();
            bend.apply(sound, &mut self.last);
        }
    }

    /// Brings the bent sound back. `sound` is only room to work in.
    fn down(
        &mut self,
        high: &[f32; MOST_HIGH],
        sound: &mut [f32],
        steps: &[SoundStep],
        parts: &mut [Parts; MOST_FRAMES],
        centring: f64,
    ) {
        self.oversampler.down(high, sound);
        for ((sample, step), part) in sound.iter().zip(steps).zip(parts) {
            let driven = f64::from(*sample) * step.bend.evens_out;
            self.centre = without_tiny(self.centre + centring * (driven - self.centre));
            part.driven = step.shelf.apply(driven - self.centre, &mut self.low);
        }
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
    fn new(rate: f32, values: [f32; CONTROLS]) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            shares: [glide(), glide(), glide()],
            drive: glide(),
            tone: glide(),
            clean_bass: glide(),
            mix: glide(),
            level: glide(),
            growl: glide(),
            rounding: glide(),
            growls: false,
            back: 0.0,
            ring: Ring::default(),
            ring_waits: 0,
            ring_angle: std::f64::consts::PI * RING_HERTZ / f64::from(rate),
            paces: Paces {
                rise: 1.0 - (-1.0 / (GROWL_RISE_SECONDS * rate)).exp(),
                fall: (-1.0 / (GROWL_FALL_SECONDS * rate)).exp(),
                centring: std::f32::consts::TAU * GROWL_CENTRE_HERTZ / rate,
            },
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
    fn follow(&mut self, [shape, drive, tone, growl, clean_bass, mix, level]: [f32; CONTROLS]) {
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
        go(&mut self.growl, growl / 100.0);
        go(&mut self.rounding, f32::from(growl > 0.0));
        if growl > 0.0 && !self.growls {
            self.ring = Ring::new(self.shelf.root, self.ring_angle);
        }
        self.growls = growl > 0.0;
        if fresh {
            self.move_bend(clean_bass, growl / 100.0);
            self.move_tone();
            for side in &mut self.sides {
                side.last = self.bend.lean;
            }
        }
    }

    fn reset(&mut self, values: [f32; CONTROLS]) {
        self.fresh = true;
        self.ring_waits = 0;
        self.follow(values);
        for side in &mut self.sides {
            side.reset(self.bend.lean);
        }
    }

    fn move_bend(&mut self, clean_bass: f32, growl: f32) {
        let [warm, strong, fuzz] = &mut self.shares;
        let shares = [warm.next_sample(), strong.next_sample(), fuzz.next_sample()];
        let drive = self.drive.next_sample();
        self.back = BACK[0] + (BACK[1] - BACK[0]) * drive;
        self.bend = Bend::new(shares, drive, clean_bass, growl);
    }

    fn move_tone(&mut self) {
        self.shelf = Shelf::new(self.tone.next_sample(), self.middle);
        // Only Growl needs the rest. So small a part of a glide moves too little to be heard.
        self.ring_waits = (self.ring_waits + 1) % RING_EVERY;
        let is_due = self.ring_waits == 0 || !self.tone.is_moving();
        if is_due && (self.growls || self.growl.is_moving()) {
            self.ring = Ring::new(self.shelf.root, self.ring_angle);
        }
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
        let growls = self.growls || self.growl.is_moving();
        let mut rounds = [RoundStep::default(); MOST_FRAMES];
        for ((step, around), _) in steps.iter_mut().zip(&mut rounds).zip(&*left) {
            let bend_moves = self.drive.is_moving()
                || self.clean_bass.is_moving()
                || (growls && self.growl.is_moving())
                || self.shares.iter().any(Smoother::is_moving);
            step.clean_bass = self.clean_bass.next_sample();
            let growl = if growls {
                self.growl.next_sample()
            } else {
                0.0
            };
            if bend_moves {
                self.move_bend(step.clean_bass, growl);
            }
            if self.tone.is_moving() {
                self.move_tone();
            }
            step.bend = self.bend;
            step.shelf = self.shelf;
            if growls {
                around.ring = self.ring;
                around.back = growl * self.back;
            }
        }
        let [first, second] = &mut self.sides;
        let mut parts = [[Parts::default(); MOST_FRAMES]; 2];
        let mut high = [[0.0; MOST_HIGH]; 2];
        let ([left_parts, right_parts], [left_high, right_high]) = (&mut parts, &mut high);
        // Both sides have the same rate.
        let times = first.up(left, &steps, left_parts, left_high);
        second.up(right, &steps, right_parts, right_high);
        let (lefts, rights) = (
            left_high.chunks_exact_mut(times),
            right_high.chunks_exact_mut(times),
        );
        if growls {
            // What comes back round makes the processor wait for it. With the sides in turn, it
            // can work on one while it waits for the other.
            let places = steps.iter().zip(&rounds).take(left.len());
            for ((step, around), (left, right)) in places.zip(lefts.zip(rights)) {
                first.go_round(&step.bend, around, self.paces, left);
                second.go_round(&step.bend, around, self.paces, right);
            }
        } else {
            for (side, high) in [(&mut *first, lefts), (&mut *second, rights)] {
                side.round = Round::default();
                for (step, sound) in steps.iter().zip(high).take(left.len()) {
                    step.bend.apply(sound, &mut side.last);
                }
            }
        }
        first.down(left_high, left, &steps, left_parts, self.centring);
        second.down(right_high, right, &steps, right_parts, self.centring);
        let [left_parts, right_parts] = parts;
        let sound = left.iter_mut().zip(right);
        let parts = sound.zip(left_parts.into_iter().zip(right_parts));
        // Each way has a loop of its own, which is much quicker than asking for every sample.
        if self.rounding.is_moving() {
            for (sound, parts) in parts {
                let rounding = f64::from(self.rounding.next_sample());
                self.mix(sound, parts, |sample| {
                    narrowed(sample + rounding * (rounded_off(sample) - sample))
                });
            }
        } else if growls {
            for (sound, parts) in parts {
                self.mix(sound, parts, |sample| rounded_off(sample) as f32);
            }
        } else {
            for (sound, parts) in parts {
                self.mix(sound, parts, narrowed);
            }
        }
    }

    /// Puts one sample of both sides together. `finish` is what happens to it last.
    #[inline]
    fn mix(
        &mut self,
        (left, right): (&mut f32, &mut f32),
        (first, second): (Parts, Parts),
        finish: impl Fn(f64) -> f32,
    ) {
        let mix = f64::from(self.mix.next_sample());
        let level = f64::from(self.level.next_sample());
        let mixed =
            |Parts { dry, bass, driven }| finish((dry + mix * (bass + driven - dry)) * level);
        *left = mixed(first);
        *right = mixed(second);
    }

    fn latency(&self) -> u32 {
        let [side, _] = &self.sides;
        side.latency()
    }

    fn tail(&self) -> u64 {
        let growls = self.growls || self.growl.is_moving();
        let seconds = if growls {
            GROWL_TAIL_SECONDS
        } else {
            TAIL_SECONDS
        };
        (seconds * self.rate).ceil() as u64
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
                GROWL,
                "Growl",
                true,
                number("%", 0.0, 100.0, 0.0),
                "Feeds some of the sound back into itself, until it snarls and rings.",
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A constant offset going round would push the curve to one side, and use up its room.
    #[test]
    fn what_goes_round_has_no_constant_offset() {
        const RATE: f32 = 48_000.0;
        // A bass note, one that leans to one side, and a constant offset.
        let waves: [fn(f32) -> f32; 3] = [
            |turns| turns.fract() * 1.6 - 0.8,
            |turns| if turns.fract() < 0.2 { 0.8 } else { -0.2 },
            |turns| 0.3 + 0.3 * (turns * std::f32::consts::TAU).sin(),
        ];
        for shape in 0..3 {
            for (drive, tone) in [(30.0, 0.0), (100.0, -100.0), (100.0, 100.0)] {
                for (which, wave) in waves.iter().enumerate() {
                    let values = [shape as f32, drive, tone, 100.0, 0.0, 100.0, 0.0];
                    let mut sound = Sound::new(RATE, values);
                    let (mut first, mut sum, mut most) = (0.0_f64, 0.0_f64, 0.0_f32);
                    let second = RATE as usize;
                    for frame in 0..11 * second {
                        // A whole number of turns in a second keeps the sums exact enough.
                        let turns = (frame % second) as f32 * 55.0 / RATE;
                        let sample = wave(turns);
                        sound.render(&mut [sample], &mut [sample]);
                        let [Side { round, .. }, _] = &sound.sides;
                        let back = f64::from(round.last);
                        first += if frame < 10 * second { back } else { 0.0 };
                        // Ten seconds, once the first second has let the middle settle.
                        sum += if frame < second { 0.0 } else { back };
                        most = most.max(round.last.abs());
                    }
                    let db = |sum: f64| 20.0 * (sum / (10.0 * f64::from(RATE))).abs().log10();
                    let (whole, settled) = (db(first), db(sum));
                    // The loop carries the sound as loud as Drive pushed it, so this is next to
                    // a full sound that was pushed as hard.
                    let db = whole - 20.0 * f64::from(sound.bend.push).log10();
                    println!(
                        "{shape} {drive}% {tone}% {which}: {db:.1} dB, peak {most:.2}. Next to \
                         full level: {whole:.1} dB, and {settled:.1} dB after the first second"
                    );
                    assert!(most > 0.01, "nothing goes round");
                    assert!(db < -80.0, "{shape} {drive}% {tone}% {which}: {db}");
                }
            }
        }
    }
}
