//! How loud a sound is, as broadcasting and streaming services measure it, and how high its
//! peaks are.
//!
//! [`Loudness`] follows ITU-R BS.1770 and EBU R 128. Each side is weighted towards what ears
//! notice, then the power of both is added up over blocks of 0.4 seconds. The result is in
//! LUFS, which is close to a dB, with 0 as loud as a file can be. [`PeakFinder`] also looks
//! between the samples, where the sound that comes out of a speaker can go higher than any
//! of them.

use std::f64::consts::PI;

use crate::checked_rate;

/// Blocks quieter than this, in LUFS, do not count.
const QUIETEST: f64 = -70.0;
/// Nor do blocks this far below the loudness of the rest.
const GATE: f64 = 10.0;
/// How many parts of 0.1 seconds make a block of 0.4 seconds.
const BLOCK: usize = 4;
/// How many make the 3 seconds of [`Loudness::recent`].
const RECENT: usize = 30;
/// How many steps of 0.1 LU there are from [`QUIETEST`]. The last also holds all that is
/// louder still.
const STEPS: usize = 1_000;
/// A filter that holds less than this is emptied, so that silence cannot fill it with
/// numbers so small that they are slow to work with.
const TINY: f64 = 1e-30;

/// One filter of the weighting, with the state of both sides.
#[derive(Clone, Debug)]
struct Weight {
    b: [f64; 3],
    a: [f64; 2],
    state: [[f64; 2]; 2],
}

impl Weight {
    /// Lifts the high sounds, as the head does.
    fn shelf(rate: f64) -> Self {
        let k = (PI * 1_681.974_450_955_533 / rate).tan();
        let q = 0.707_175_236_955_419_6;
        let vh = 10f64.powf(3.999_843_853_973_347 / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        let b = [
            vh + vb * k / q + k * k,
            2.0 * (k * k - vh),
            vh - vb * k / q + k * k,
        ];
        Self::new(b.map(|b| b / a0), k, q)
    }

    /// Takes away the lowest sounds, which are hardly heard.
    fn low_cut(rate: f64) -> Self {
        let k = (PI * 38.135_470_876_024_44 / rate).tan();
        Self::new([1.0, -2.0, 1.0], k, 0.500_327_037_323_877_3)
    }

    fn new(b: [f64; 3], k: f64, q: f64) -> Self {
        let a0 = 1.0 + k / q + k * k;
        Self {
            b,
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            state: [[0.0; 2]; 2],
        }
    }

    fn next(&mut self, side: usize, input: f64) -> f64 {
        let state = &mut self.state[side];
        let output = self.b[0] * input + state[0];
        state[0] = self.b[1] * input - self.a[0] * output + state[1];
        state[1] = self.b[2] * input - self.a[1] * output;
        output
    }

    fn settle(&mut self) {
        for value in self.state.as_flattened_mut() {
            if !value.is_finite() || value.abs() < TINY {
                *value = 0.0;
            }
        }
    }
}

/// The blocks whose loudness falls in one step.
#[derive(Clone, Copy, Debug, Default)]
struct Step {
    blocks: u64,
    /// Their power, added up.
    power: f64,
}

/// Measures how loud a stereo sound is. The two sides are given together, in any number of
/// samples at a time.
#[derive(Clone, Debug)]
pub struct Loudness {
    weights: [Weight; 2],
    /// How many samples make 0.1 seconds.
    part: u64,
    /// How many of the part that is being added up are in, and their squares.
    count: u64,
    sum: f64,
    /// The power of the last parts, and where the next one goes.
    parts: [f64; RECENT],
    at: usize,
    /// How many of `parts` are filled.
    filled: usize,
    /// Every block so far, by its loudness. It never grows.
    steps: Box<[Step]>,
}

impl Loudness {
    /// May allocate. Panics unless the sample rate is a positive number.
    pub fn new(sample_rate: f32) -> Self {
        let rate = checked_rate(sample_rate);
        Self {
            weights: [Weight::shelf(rate), Weight::low_cut(rate)],
            // This cast cannot overflow: it stops at the largest `u64`.
            part: ((rate * 0.1).round() as u64).max(1),
            count: 0,
            sum: 0.0,
            parts: [0.0; RECENT],
            at: 0,
            filled: 0,
            steps: vec![Step::default(); STEPS].into_boxed_slice(),
        }
    }

    /// Adds the next samples. A sample that is not a number counts as silence. If one side
    /// is longer, the rest of it is left out. Real-time safe.
    pub fn add(&mut self, left: &[f32], right: &[f32]) {
        for (&left, &right) in left.iter().zip(right) {
            for (side, sample) in [left, right].into_iter().enumerate() {
                let sample = if sample.is_finite() { sample } else { 0.0 };
                let [shelf, low_cut] = &mut self.weights;
                let weighted = low_cut.next(side, shelf.next(side, f64::from(sample)));
                self.sum += weighted * weighted;
            }
            self.count = self.count.saturating_add(1);
            if self.count >= self.part {
                self.end_part();
            }
        }
    }

    /// The loudness of the last 3 seconds, in LUFS. `None` until there have been 3 seconds,
    /// and while they are quieter than -70 LUFS.
    pub fn recent(&self) -> Option<f32> {
        self.last(RECENT).and_then(counted)
    }

    /// The loudness of everything since `new` or `reset`, in LUFS, leaving out what is much
    /// quieter than the rest. `None` for less than 0.4 seconds, or if it is all quieter than
    /// -70 LUFS.
    pub fn whole(&self) -> Option<f32> {
        let mean = |steps: &mut dyn Iterator<Item = &Step>| {
            let (blocks, power) = steps.fold((0u64, 0.0), |(blocks, power), step| {
                (blocks.saturating_add(step.blocks), power + step.power)
            });
            (blocks > 0).then_some(power / blocks as f64)
        };
        let all = mean(&mut self.steps.iter())?;
        let lowest = loudness(all) - GATE;
        let mut loud = self
            .steps
            .iter()
            .filter(|step| step.blocks > 0 && loudness(step.power / step.blocks as f64) > lowest);
        mean(&mut loud).and_then(counted)
    }

    /// Forgets everything, as if new. Real-time safe.
    pub fn reset(&mut self) {
        for weight in &mut self.weights {
            weight.state = [[0.0; 2]; 2];
        }
        (self.count, self.sum, self.at, self.filled) = (0, 0.0, 0, 0);
        self.parts = [0.0; RECENT];
        self.steps.fill(Step::default());
    }

    /// The loudness of the last 0.4 seconds.
    #[cfg(test)]
    fn momentary(&self) -> Option<f32> {
        self.last(BLOCK).and_then(counted)
    }

    /// The power of the last `many` parts, if there have been that many.
    fn last(&self, many: usize) -> Option<f64> {
        if self.filled < many {
            return None;
        }
        // The newest part is just before `at`.
        let newest_first = (1..=many).map(|back| (self.at + RECENT - back) % RECENT);
        let sum: f64 = newest_first.filter_map(|at| self.parts.get(at)).sum();
        Some(sum / many as f64)
    }

    fn end_part(&mut self) {
        if let Some(part) = self.parts.get_mut(self.at) {
            *part = self.sum / self.count as f64;
        }
        (self.count, self.sum) = (0, 0.0);
        self.at = (self.at + 1) % RECENT;
        self.filled = (self.filled + 1).min(RECENT);
        self.weights.iter_mut().for_each(Weight::settle);
        let Some(power) = self.last(BLOCK) else {
            return;
        };
        let above = loudness(power) - QUIETEST;
        if above > 0.0 && above.is_finite() {
            // The cast stops at the ends, and `min` keeps the loudest in the last step.
            let step = ((above * 10.0) as usize).min(STEPS - 1);
            if let Some(step) = self.steps.get_mut(step) {
                step.blocks = step.blocks.saturating_add(1);
                step.power += power;
            }
        }
    }
}

/// The loudness of a mean power, in LUFS.
fn loudness(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}

/// The same, unless it is too quiet to count.
fn counted(power: f64) -> Option<f32> {
    let loudness = loudness(power);
    (loudness > QUIETEST && loudness.is_finite()).then_some(loudness as f32)
}

/// How many samples a [`PeakFinder`] adds up for each place.
const TAPS: usize = 2 * PeakFinder::DELAY;
/// How many places it looks at for each sample.
const PLACES: usize = 4;

/// Finds peaks between the samples too.
#[derive(Clone, Debug)]
pub struct PeakFinder {
    /// For each sample from the newest back, its weight at each place.
    weights: [[f32; PLACES]; TAPS],
    /// The last samples of each side, newest first from `at`. Each is there twice, so that
    /// they can be read in one go.
    history: [[f32; 2 * TAPS]; 2],
    at: usize,
}

impl PeakFinder {
    /// How many samples later than its input a peak is reported.
    pub const DELAY: usize = 16;

    /// May allocate.
    pub fn new() -> Self {
        let mut weights = [[0.0; PLACES]; TAPS];
        let delay = Self::DELAY as f64;
        for place in 0..PLACES {
            // How far each sample is from the place, which is the sample `DELAY` back or
            // up to three quarters of a sample after it.
            let column: [f64; TAPS] = std::array::from_fn(|back| {
                let away = back as f64 - delay + place as f64 / PLACES as f64;
                sinc(away) * window(away / delay)
            });
            let sum: f64 = column.iter().sum();
            for (row, weight) in weights.iter_mut().zip(column) {
                row[place] = (weight / sum) as f32;
            }
        }
        Self {
            weights,
            history: [[0.0; 2 * TAPS]; 2],
            at: 0,
        }
    }

    /// Takes the next sample of each side, and gives the highest that the sound gets near
    /// the sample [`DELAY`](Self::DELAY) back, on either side, where 1 is full level. A
    /// sample that is not a number counts as silence. Real-time safe.
    pub fn next(&mut self, left: f32, right: f32) -> f32 {
        self.at = if self.at == 0 { TAPS - 1 } else { self.at - 1 };
        let at = self.at;
        let mut highest = 0.0f32;
        for (history, sample) in self.history.iter_mut().zip([left, right]) {
            let sample = if sample.is_finite() { sample } else { 0.0 };
            // `at` is below `TAPS`, so both places and the window are inside.
            history[at] = sample;
            history[at + TAPS] = sample;
            let mut sums = [0.0f32; PLACES];
            for (weights, sample) in self.weights.iter().zip(&history[at..at + TAPS]) {
                for (sum, weight) in sums.iter_mut().zip(weights) {
                    *sum += weight * sample;
                }
            }
            for sum in sums {
                // `max` passes over a sum that is not a number.
                highest = highest.max(sum.abs());
            }
        }
        highest.min(f32::MAX)
    }
}

impl Default for PeakFinder {
    fn default() -> Self {
        Self::new()
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// A Kaiser window of 7, for `x` from -1 to 1.
fn window(x: f64) -> f64 {
    const BETA: f64 = 7.0;
    if x.abs() >= 1.0 {
        return 0.0;
    }
    bessel(BETA * (1.0 - x * x).sqrt()) / bessel(BETA)
}

/// The modified Bessel function of the first kind, of order 0.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / 2.0 / k) * (x / 2.0 / k);
        sum += term;
        k += 1.0;
    }
    sum
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    /// Case 12 of EBU Tech 3341.
    #[test]
    fn the_last_blocks_stay_level() {
        for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            let part = (f64::from(rate) * 0.1) as usize;
            let mut sound = Vec::new();
            for _ in 0..25 {
                for (level, seconds) in [(-20.0, 0.18), (-30.0, 0.22)] {
                    for _ in 0..(seconds * f64::from(rate)).round() as usize {
                        let turns = 1_000.0 * sound.len() as f64 / f64::from(rate);
                        let amplitude = 10f64.powf(level / 20.0);
                        sound.push((amplitude * (TAU * turns).sin()) as f32);
                    }
                }
            }
            let mut loudness = Loudness::new(rate);
            for (i, samples) in sound.chunks(part).enumerate() {
                loudness.add(samples, samples);
                let now = loudness.momentary();
                if i >= 9 {
                    let level = now.is_some_and(|now| (now + 23.0).abs() <= 0.1);
                    assert!(level, "{rate}, {i}: {now:?}");
                }
            }
        }
    }

    /// Silence after sound must not leave numbers that are slow to work with.
    #[test]
    fn the_filters_empty_in_silence() {
        let mut loudness = Loudness::new(48_000.0);
        loudness.add(&[0.5; 4_800], &[0.5; 4_800]);
        let silence = [0.0; 4_800];
        for _ in 0..200 {
            loudness.add(&silence, &silence);
        }
        for weight in &loudness.weights {
            assert_eq!(weight.state, [[0.0; 2]; 2]);
        }
    }
}
