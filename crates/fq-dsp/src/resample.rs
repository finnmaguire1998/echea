//! Plays a sound at another speed, which changes its pitch.
//!
//! [`Reader`] works out what a sound is between its samples. Going faster than the sound
//! was recorded would need ever more samples for each one that is played, so there are
//! smaller copies for that, from [`halve`]. [`level`] says which to use.

use std::f64::consts::PI;
use std::sync::OnceLock;

/// How many samples a [`Reader`] adds up when it does not have to remove anything.
const POINTS: usize = 32;
/// The most it adds up, at a step of 2.
const MOST_POINTS: usize = 64;
/// How many places between two samples have their own weights. Others lie on a straight
/// line between two of these.
const PLACES: usize = 256;
/// How many tables there are for the steps from 1 to 2.
const STRETCHES: usize = 8;
/// Points are added up in groups of this many, because processors do that at once.
const LANES: usize = 8;

/// The weights of the points around a place: a sinc and its window, as a sum of cosines.
///
/// The usual windows are not good enough with 32 points: when a sound recorded at
/// 44.1 kHz holds a tone at 20 kHz, its nearest echo would be only 60 dB down. These
/// numbers were found by linear programming instead. For such a sound, they keep
/// everything up to 18 kHz within 0.3 dB and 20 kHz within 0.4 dB. Every echo is at least
/// 85 dB down, and those further away are quieter, so that all of them together are 82 dB
/// down.
const SHAPE: [f64; 24] = [
    0.061_719_175_65,
    0.060_874_707_22,
    0.064_678_893_94,
    0.061_031_494_86,
    0.063_019_645_01,
    0.063_098_695_18,
    0.061_130_806_81,
    0.064_483_469_94,
    0.060_381_678_70,
    0.064_584_692_64,
    0.060_893_300_15,
    0.063_525_530_13,
    0.062_245_579_29,
    0.062_351_534_66,
    0.059_980_210_69,
    0.026_680_078_14,
    0.003_133_569_57,
    0.000_002_004_81,
    -0.000_002_718_07,
    0.000_002_303_23,
    -0.000_000_310_16,
    -0.000_001_069_64,
    0.000_001_764_40,
    -0.000_001_829_42,
];

/// How much a sample counts that is `distance` samples away.
fn shape(distance: f64) -> f64 {
    let half = POINTS as f64 / 2.0;
    if distance.abs() >= half {
        return 0.0;
    }
    // Each cosine follows from the two before it.
    let angle = PI * distance / half;
    let (mut before, mut now) = ((angle / 2.0).cos(), (angle / 2.0).cos());
    let mut sum = 0.0;
    for weight in SHAPE {
        sum += weight * now;
        (before, now) = (now, 2.0 * angle.cos() * now - before);
    }
    sum
}

/// Weights for one amount of stretching.
struct Table {
    /// A multiple of [`LANES`], and at most [`MOST_POINTS`].
    points: usize,
    /// `points` weights for each place from 0 up to and including [`PLACES`].
    weights: Vec<f32>,
}

impl Table {
    /// A stretch of 2 removes the upper half of what the sound holds.
    fn new(stretch: f64) -> Self {
        let points = (POINTS as f64 * stretch).ceil() as usize;
        let points = points.next_multiple_of(LANES).min(MOST_POINTS);
        let before = (points / 2 - 1) as f64;
        let mut weights = Vec::with_capacity(points * (PLACES + 1));
        for place in 0..=PLACES {
            let place = before + place as f64 / PLACES as f64;
            let row = (0..points).map(|point| shape((point as f64 - place) / stretch));
            // Do not make each row add up to exactly 1. That would undo part of what SHAPE
            // does, and bring echoes back at 75 dB down.
            weights.extend(row.map(|weight| (weight / stretch) as f32));
        }
        Self { points, weights }
    }
}

/// How to read a sound at some step. Make it with [`Reader::stretch`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// From 0, which does not stretch, up to [`STRETCHES`].
    table: usize,
    /// Whether samples can be copied.
    copies: bool,
}

/// Reads a sound between its samples. Every voice shares one.
pub struct Reader {
    tables: Vec<Table>,
}

impl Reader {
    /// The only one there is. The first call makes it, which takes a few milliseconds
    /// and allocates, so make that call away from the audio thread. It is never freed.
    pub fn shared() -> &'static Self {
        static SHARED: OnceLock<Reader> = OnceLock::new();
        SHARED.get_or_init(|| Self {
            tables: (0..=STRETCHES)
                .map(|table| Table::new((table as f64 / STRETCHES as f64).exp2()))
                .collect(),
        })
    }

    /// How to read a sound when each sample played is `step` samples further on. Work
    /// it out once for each note.
    ///
    /// Above a step of 1, this removes what the slower output cannot hold. It does that
    /// properly up to a step of 2, so choose a [`level`] first.
    pub fn stretch(step: f64) -> Stretch {
        // Rounded up, so that it always removes enough. The cast turns what is not a
        // number into 0, and stops at the largest `usize`.
        let table = (step.log2() * STRETCHES as f64).ceil().max(0.0) as usize;
        Stretch {
            table: table.min(STRETCHES),
            copies: step == 1.0,
        }
    }

    /// The left and right of a sound at a place, which is counted in samples and can lie
    /// between two. Without a right side, both are the same. There is silence before and
    /// after the sound.
    ///
    /// At a step of exactly 1, a place on a sample gives exactly that sample.
    #[inline]
    pub fn read(
        &self,
        stretch: Stretch,
        left: &[f32],
        right: Option<&[f32]>,
        place: f64,
    ) -> (f32, f32) {
        let whole = place.floor();
        let part = place - whole;
        // This also stops places that are not finite.
        if !(0.0..1.0).contains(&part) {
            return (0.0, 0.0);
        }
        // The cast cannot overflow: it stops at the largest `i64`.
        let whole = whole as i64;
        if stretch.copies && part == 0.0 {
            let at = |side: &[f32]| {
                let place = usize::try_from(whole).ok();
                place.and_then(|i| side.get(i)).copied().unwrap_or(0.0)
            };
            let first = at(left);
            return (first, right.map_or(first, at));
        }
        let Some(Table { points, weights }) = self.tables.get(stretch.table) else {
            return (0.0, 0.0);
        };
        let points = *points;
        let row = part * PLACES as f64;
        let between = row.fract() as f32;
        let row = row as usize * points;
        let (Some(low), Some(high)) = (
            weights.get(row..row + points),
            weights.get(row + points..row + 2 * points),
        ) else {
            return (0.0, 0.0);
        };
        let first = whole.saturating_sub(points as i64 / 2 - 1);
        let mut space = [0.0; MOST_POINTS];
        let left = around(left, first, points, &mut space);
        match right {
            None => {
                let [sum] = add_up(low, high, between, [left]);
                (sum, sum)
            }
            Some(right) => {
                let mut space = [0.0; MOST_POINTS];
                let right = around(right, first, points, &mut space);
                let [left, right] = add_up(low, high, between, [left, right]);
                (left, right)
            }
        }
    }
}

/// `points` samples from `first` on, with silence around the sound. `space` must be
/// silent, and is used at the edges of the sound.
#[inline]
fn around<'a>(sound: &'a [f32], first: i64, points: usize, space: &'a mut [f32]) -> &'a [f32] {
    let inside = usize::try_from(first).ok();
    let end = |start: usize| start.saturating_add(points);
    if let Some(samples) = inside.and_then(|start| sound.get(start..end(start))) {
        return samples;
    }
    for (i, sample) in space.iter_mut().enumerate().take(points) {
        let place = usize::try_from(first.saturating_add(i as i64)).ok();
        *sample = place.and_then(|i| sound.get(i)).copied().unwrap_or(0.0);
    }
    space.get(..points).unwrap_or(&[])
}

/// Each side times the weights, which lie `between` two rows.
#[inline]
fn add_up<const SIDES: usize>(
    low: &[f32],
    high: &[f32],
    between: f32,
    sides: [&[f32]; SIDES],
) -> [f32; SIDES] {
    let mut sums = [[0.0; LANES]; SIDES];
    let mut sides = sides.map(|side| side.as_chunks::<LANES>().0.iter());
    let (low, high) = (low.as_chunks::<LANES>().0, high.as_chunks::<LANES>().0);
    for (low, high) in low.iter().zip(high) {
        let mut weights = [0.0; LANES];
        for i in 0..LANES {
            weights[i] = low[i] + (high[i] - low[i]) * between;
        }
        for (sums, side) in sums.iter_mut().zip(&mut sides) {
            if let Some(samples) = side.next() {
                for i in 0..LANES {
                    sums[i] += weights[i] * samples[i];
                }
            }
        }
    }
    sums.map(|sums| sums.iter().sum())
}

/// Which copy of a sound to read, if the first is the sound itself and each has half as
/// many samples as the one before. It leaves a step from 1 up to 2 on that copy, unless
/// the sound is slower than that or there are not enough copies.
pub fn level(step: f64, levels: usize) -> usize {
    let mut level = 0;
    let mut left = step;
    while left >= 2.0 && level + 1 < levels {
        left /= 2.0;
        level += 1;
    }
    level
}

/// How many samples [`halve`] looks at on each side of the one it makes.
const HALF: usize = 95;

/// Half as many samples, rounded up, with nothing left that the new rate cannot hold.
/// Its sample `i` is where sample `2 * i` was. Allocates, and takes a while.
pub fn halve(sound: &[f32]) -> Vec<f32> {
    // A sinc with a Kaiser window, for 100 dB. It keeps 86% of what the new rate could
    // hold, and fades from there.
    const CUTOFF: f64 = 0.2325;
    const KAISER: f64 = 10.06;
    let weight = |i: usize| {
        let distance = i as f64 - HALF as f64;
        let across = distance / (HALF + 1) as f64;
        let window = bessel(KAISER * (1.0 - across * across).sqrt());
        let angle = 2.0 * PI * CUTOFF * distance;
        let sinc = if i == HALF { 1.0 } else { angle.sin() / angle };
        sinc * window
    };
    // One more than it needs, so that they fit in lanes. The last one stays 0.
    let mut weights = [0.0_f32; 2 * HALF + 2];
    let sum: f64 = (0..=2 * HALF).map(weight).sum();
    for (i, place) in weights.iter_mut().enumerate().take(2 * HALF + 1) {
        *place = (weight(i) / sum) as f32;
    }
    (0..sound.len().div_ceil(2))
        .map(|i| {
            let mut space = [0.0; 2 * HALF + 2];
            let first = 2 * i as i64 - HALF as i64;
            let samples = around(sound, first, weights.len(), &mut space);
            let [sum] = add_up(&weights, &weights, 0.0, [samples]);
            sum
        })
        .collect()
}

/// The modified Bessel function of order 0, which shapes a Kaiser window.
pub(crate) fn bessel(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for i in 1..40 {
        term *= (x / 2.0 / f64::from(i)).powi(2);
        sum += term;
    }
    sum
}
