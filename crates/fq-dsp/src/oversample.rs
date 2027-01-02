//! Lets an effect bend a sound at several times its sample rate.
//!
//! Bending a sound adds new, higher tones. Those that are too high for the sample rate come
//! back as false, lower tones that do not belong to the music. At a higher rate, they can be
//! filtered out first.

use std::f64::consts::PI;

use crate::checked_rate;
use crate::resample::bessel;

/// The sound is bent at 8 times its rate if 4 times would be less than this.
const LEAST_RATE: f64 = 400_000.0;
const MOST_TIMES: usize = 8;
/// The most samples that [`Oversampler::process`] takes at once.
pub const MOST_FRAMES: usize = 32;
/// The most that those become at the higher rate.
pub const MOST_HIGH: usize = MOST_TIMES * MOST_FRAMES;
/// Points are added up in groups of this many, because processors do that at once.
const LANES: usize = 16;

/// The first doubling must filter steeply, because nothing above half the sample rate may be
/// left. It keeps everything up to 0.43 of the sample rate, which is 19 kHz at 44.1 kHz and
/// 20.7 kHz at 48 kHz.
const STEEP_POINTS: usize = 127;
/// Where that filter is half way down, as a part of the doubled rate. It ends at 0.25.
const STEEP_CUTOFF: f64 = 0.2325;
/// How strongly the ends of each filter fade. More removes more, and is less steep.
const STEEP_FADE: f64 = 6.8;
const HALF_FADE: f64 = 9.0;

/// Bends one side of a stereo sound at a higher rate, and comes back to its own.
pub struct Oversampler {
    /// Each doubles the rate again. They have a wide gap to fade in, so they are short. The
    /// last is only for lower sample rates.
    first: Steep,
    second: Half<12, { 12 + 2 * MOST_FRAMES }>,
    third: Option<Half<8, { 8 + 4 * MOST_FRAMES }>>,
}

impl Oversampler {
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32) -> Self {
        let third = checked_rate(sample_rate) * 4.0 < LEAST_RATE;
        Self {
            first: Steep::new(if third { 8 } else { 4 }),
            second: Half::new(),
            third: third.then(Half::new),
        }
    }

    /// How many samples late the sound comes out, if `bend` makes it half a sample late at the
    /// higher rate. That is what the average of each sample and the one before does.
    pub fn latency_samples(&self) -> u32 {
        // Up and down again, each half as long as its filter. The second filter has 25 points
        // at 4 times the rate, and the third 17 at 8 times, where half of them are 0.
        (STEEP_POINTS as u32 - 1) / 2 + 24 / 4 + self.third.as_ref().map_or(0, |_| 16 / 8)
    }

    /// Forgets the sound so far.
    pub fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
        if let Some(third) = &mut self.third {
            third.reset();
        }
    }

    /// Gives `bend` the sound at the higher rate, a sample of this rate at a time: its place,
    /// and the 4 or 8 that it became, always as many. The sound must be finite, and so must
    /// what `bend` leaves. Only the first [`MOST_FRAMES`] are processed.
    pub fn process(&mut self, sound: &mut [f32], mut bend: impl FnMut(usize, &mut [f32])) {
        let mut high = [0.0; MOST_HIGH];
        let times = self.up(sound, &mut high);
        let frames = sound.len().min(MOST_FRAMES);
        for (place, sound) in high.chunks_exact_mut(times).take(frames).enumerate() {
            bend(place, sound);
        }
        self.down(&high, sound);
    }

    /// The first half of [`Self::process`], for bending two sounds at the same time. Each sample
    /// becomes the next 4 or 8 in `high`. Returns which. [`Self::down`] has to follow, with as
    /// many samples.
    pub fn up(&mut self, sound: &[f32], high: &mut [f32; MOST_HIGH]) -> usize {
        let frames = sound.len().min(MOST_FRAMES);
        let sound = &sound[..frames];
        // `frames` is at most `MOST_FRAMES`, so these always fit.
        let mut double = [0.0; 2 * MOST_FRAMES];
        let double = &mut double[..2 * frames];
        self.first.up(sound, double);
        if let Some(third) = &mut self.third {
            let mut four = [0.0; 4 * MOST_FRAMES];
            let four = &mut four[..4 * frames];
            self.second.up(double, four);
            third.up(four, &mut high[..8 * frames]);
            8
        } else {
            self.second.up(double, &mut high[..4 * frames]);
            4
        }
    }

    /// The second half of [`Self::process`].
    pub fn down(&mut self, high: &[f32; MOST_HIGH], sound: &mut [f32]) {
        let frames = sound.len().min(MOST_FRAMES);
        let sound = &mut sound[..frames];
        let mut double = [0.0; 2 * MOST_FRAMES];
        let double = &mut double[..2 * frames];
        if let Some(third) = &mut self.third {
            let mut four = [0.0; 4 * MOST_FRAMES];
            let four = &mut four[..4 * frames];
            third.down(&high[..8 * frames], four);
            self.second.down(four, double);
        } else {
            self.second.down(&high[..4 * frames], double);
        }
        self.first.down(double, sound);
    }
}

/// The last `PAST` samples, and then room for new ones, up to `LENGTH` in all.
struct Line<const PAST: usize, const LENGTH: usize>([f32; LENGTH]);

impl<const PAST: usize, const LENGTH: usize> Line<PAST, LENGTH> {
    fn new() -> Self {
        Self([0.0; LENGTH])
    }

    /// Puts these after the past. There must be room for them.
    #[inline]
    fn add(&mut self, new: impl Iterator<Item = f32>) {
        for (place, sample) in self.0.iter_mut().skip(PAST).zip(new) {
            *place = sample;
        }
    }

    /// Makes the last of the past and `count` new ones the past.
    #[inline]
    fn move_on(&mut self, count: usize) {
        let count = count.min(LENGTH - PAST);
        // `count + PAST` is at most `LENGTH`.
        self.0.copy_within(count..count + PAST, 0);
    }
}

/// Doubles the rate and halves it again, with one steep filter each way.
struct Steep {
    /// Every second point, for the first and the second of two new samples. All weights are
    /// for the oldest sample first.
    up: [[f32; 64]; 2],
    down: [f32; 128],
    before: Line<63, { 63 + MOST_FRAMES }>,
    after: Line<127, { 127 + 2 * MOST_FRAMES }>,
}

impl Steep {
    /// `times` is how many times higher than the sample rate the sound is bent. On the way
    /// down, the filter makes up for the half sample there that bending takes.
    fn new(times: u32) -> Self {
        let filter = low_pass(0.0);
        // Each new sample has only half of the points.
        let half = |first| {
            std::array::from_fn(|i| filter.get(2 * (63 - i) + first).map_or(0.0, |p| 2.0 * p))
        };
        let down = low_pass(1.0 / f64::from(times));
        Self {
            up: [half(0), half(1)],
            down: std::array::from_fn(|i| down.get(127 - i).copied().unwrap_or(0.0)),
            before: Line::new(),
            after: Line::new(),
        }
    }

    fn reset(&mut self) {
        self.before = Line::new();
        self.after = Line::new();
    }

    fn up(&mut self, sound: &[f32], double: &mut [f32]) {
        self.before.add(sound.iter().copied());
        let [first, second] = &self.up;
        let pairs = double.as_chunks_mut::<2>().0;
        for (pair, past) in pairs.iter_mut().zip(self.before.0.array_windows()) {
            *pair = [add_up(first, past), add_up(second, past)];
        }
        self.before.move_on(sound.len());
    }

    fn down(&mut self, double: &[f32], sound: &mut [f32]) {
        self.after.add(double.iter().copied());
        // The second of each two comes after the sample that they make.
        let pasts = self.after.0.array_windows().step_by(2);
        for (sample, past) in sound.iter_mut().zip(pasts) {
            *sample = add_up(&self.down, past);
        }
        self.after.move_on(double.len());
    }
}

/// Doubles the rate and halves it again, where there is a wide gap. Its filter is half way
/// down in the middle of its range, so every second point is 0, apart from the middle one,
/// which is a half. `N` is how many others there are, and `LENGTH` has room for the past and
/// the most samples at the lower rate.
struct Half<const N: usize, const LENGTH: usize> {
    /// The same from either end.
    weights: [f32; N],
    before: Line<N, LENGTH>,
    firsts: Line<N, LENGTH>,
    seconds: Line<N, LENGTH>,
}

impl<const N: usize, const LENGTH: usize> Half<N, LENGTH> {
    fn new() -> Self {
        let points: [f64; N] = std::array::from_fn(|i| {
            let distance = 2.0 * i as f64 + 1.0 - N as f64;
            windowed_sinc(distance, N as f64, HALF_FADE, 0.25)
        });
        // Together they are the other half.
        let sum: f64 = 2.0 * points.iter().sum::<f64>();
        Self {
            weights: points.map(|point| (point / sum) as f32),
            before: Line::new(),
            firsts: Line::new(),
            seconds: Line::new(),
        }
    }

    fn reset(&mut self) {
        for line in [&mut self.before, &mut self.firsts, &mut self.seconds] {
            *line = Line::new();
        }
    }

    fn up(&mut self, sound: &[f32], double: &mut [f32]) {
        self.before.add(sound.iter().copied());
        // The newest of each is the new sample.
        let pasts = self.before.0.iter().skip(N / 2);
        let sums = self.before.0.array_windows().skip(1);
        let pairs = double.as_chunks_mut::<2>().0;
        for ((pair, middle), past) in pairs.iter_mut().zip(pasts).zip(sums) {
            *pair = [*middle, 2.0 * add_up_few(&self.weights, past)];
        }
        self.before.move_on(sound.len());
    }

    fn down(&mut self, double: &[f32], sound: &mut [f32]) {
        let pairs = double.as_chunks::<2>().0;
        self.firsts.add(pairs.iter().map(|[first, _]| *first));
        self.seconds.add(pairs.iter().map(|[_, second]| *second));
        let middles = self.firsts.0.iter().skip(N / 2);
        // The second of each two comes after the sample that they make, so the newest here is
        // from the two before.
        let pasts = self.seconds.0.array_windows();
        for ((sample, middle), past) in sound.iter_mut().zip(middles).zip(pasts) {
            *sample = 0.5 * middle + add_up_few(&self.weights, past);
        }
        self.firsts.move_on(pairs.len());
        self.seconds.move_on(pairs.len());
    }
}

/// [`add_up`] for a multiple of 4 that is too few for its groups.
#[inline]
fn add_up_few<const N: usize>(weights: &[f32; N], past: &[f32; N]) -> f32 {
    let mut sums = [0.0; 4];
    let weights = weights.as_chunks::<4>().0;
    for (weights, past) in weights.iter().zip(past.as_chunks::<4>().0) {
        for i in 0..4 {
            sums[i] += weights[i] * past[i];
        }
    }
    (sums[0] + sums[1]) + (sums[2] + sums[3])
}

#[inline]
fn add_up<const N: usize>(weights: &[f32; N], past: &[f32; N]) -> f32 {
    let mut sums = [0.0; LANES];
    let weights = weights.as_chunks::<LANES>().0;
    for (weights, past) in weights.iter().zip(past.as_chunks::<LANES>().0) {
        for i in 0..LANES {
            sums[i] += weights[i] * past[i];
        }
    }
    let mut four = [0.0; 4];
    for group in sums.as_chunks::<4>().0 {
        for i in 0..4 {
            four[i] += group[i];
        }
    }
    (four[0] + four[1]) + (four[2] + four[3])
}

/// The steep filter, this part of a sample earlier. It lets a steady level through as it is.
fn low_pass(earlier: f64) -> Vec<f32> {
    let middle = (STEEP_POINTS - 1) as f64 / 2.0;
    let point = |i: usize| {
        let distance = i as f64 - middle + earlier;
        windowed_sinc(distance, middle + 1.0, STEEP_FADE, STEEP_CUTOFF)
    };
    let filter: Vec<f64> = (0..STEEP_POINTS).map(point).collect();
    let sum: f64 = filter.iter().sum();
    filter.iter().map(|point| (point / sum) as f32).collect()
}

/// One point of a filter that is half way down at `cutoff`, a part of the rate. It is this many
/// samples from the middle of a Kaiser window, which ends `half` samples from there.
fn windowed_sinc(distance: f64, half: f64, fade: f64, cutoff: f64) -> f64 {
    let across = distance / half;
    let window = bessel(fade * (1.0 - across * across).max(0.0).sqrt());
    let angle = 2.0 * PI * cutoff * distance;
    let sinc = if distance == 0.0 {
        1.0
    } else {
        angle.sin() / angle
    };
    sinc * window
}
