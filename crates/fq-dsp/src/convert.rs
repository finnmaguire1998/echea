//! Changes the sample rate of a whole sound, once, as exactly as matters. The sampler's
//! [`Reader`](crate::resample::Reader) is for playing live, where time is short.
//!
//! Up to about 9/10 of half the lower rate, which is 20 kHz of 44,100, nothing changes by more
//! than 0.1 dB, and what should not be there is more than 100 dB down.

/// How far down what should not be there is, in dB, with some to spare.
const STOP_DB: f64 = 120.0;
/// Where the filter starts to fall, as a share of half the lower rate. It has fallen all the
/// way at 1.
const PASS: f64 = 0.907;
/// How many places between two samples the filter is worked out for. It goes between them in a
/// straight line, which is out by about 130 dB less than the sound.
const STEPS: usize = 2_048;
/// How many samples are added up side by side, which lets the processor do them at once.
const LANES: usize = 8;

/// A filter that turns sound at one rate into sound at another. Making it takes a moment.
pub struct Converter {
    from: u64,
    to: u64,
    /// The samples that it reads before and after the place that it works out.
    half: usize,
    /// For each of [`STEPS`] places between two samples, and one more, how much of each of the
    /// `2 * half` samples around it to take.
    table: Vec<f32>,
}

impl Converter {
    /// # Panics
    ///
    /// If a rate is 0.
    pub fn new(from: u32, to: u32) -> Self {
        assert!(from > 0 && to > 0, "a rate cannot be 0");
        // Everything here is in cycles of the sound's own samples.
        let half_rate = 0.5 * f64::from(to).min(f64::from(from)) / f64::from(from);
        let cutoff = half_rate * (1.0 + PASS) / 2.0;
        let width = half_rate * (1.0 - PASS);
        // Kaiser's rule for how long a filter with this steepness must be.
        let length = (STOP_DB - 7.95) / (2.285 * std::f64::consts::TAU * width);
        let half = ((length / 2.0).ceil() as usize).next_multiple_of(LANES / 2);
        let beta = 0.1102 * (STOP_DB - 8.7);
        let scale = bessel(beta);
        let taps = 2 * half;
        let mut table = Vec::with_capacity((STEPS + 1) * taps);
        for step in 0..=STEPS {
            let part = step as f64 / STEPS as f64;
            for tap in 0..taps {
                // How far the sample is from the place.
                let away = tap as f64 + 1.0 - half as f64 - part;
                let edge = (away / half as f64).clamp(-1.0, 1.0);
                let window = bessel(beta * (1.0 - edge * edge).sqrt()) / scale;
                let x = std::f64::consts::TAU * cutoff * away;
                let wave = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                table.push((2.0 * cutoff * wave * window) as f32);
            }
        }
        Self {
            from: from.into(),
            to: to.into(),
            half,
            table,
        }
    }

    /// How many samples come out of this many.
    pub fn frames(&self, input: usize) -> usize {
        let out = (input as u128 * u128::from(self.to) + u128::from(self.from) / 2)
            / u128::from(self.from);
        out as usize
    }

    /// The sound at the new rate. Its first sample is at the same time as the first of
    /// `input`. `carry_on` gets the share that is done now and then, and stops it by
    /// returning false. Then there is nothing.
    pub fn convert(
        &self,
        input: &[f32],
        carry_on: &mut dyn FnMut(f32) -> bool,
    ) -> Option<Vec<f32>> {
        let taps = 2 * self.half;
        // Silence before and after, so that every place has samples around it.
        let mut padded = vec![0.0; input.len() + 2 * taps];
        padded[taps..taps + input.len()].copy_from_slice(input);
        let frames = self.frames(input.len());
        let mut output = Vec::with_capacity(frames);
        for n in 0..frames {
            if n % 65_536 == 0 && !carry_on(n as f32 / frames as f32) {
                return None;
            }
            let at = n as u64 * self.from;
            let whole = (at / self.to) as usize;
            let part = (at % self.to) as f64 / self.to as f64 * STEPS as f64;
            let step = (part as usize).min(STEPS - 1);
            let between = (part - step as f64) as f32;
            let first = whole + taps + 1 - self.half;
            let samples = &padded[first..first + taps];
            let rows = &self.table[step * taps..(step + 2) * taps];
            let (below, above) = rows.split_at(taps);
            let (below, above) = (dot(samples, below), dot(samples, above));
            output.push(below + (above - below) * between);
        }
        Some(output)
    }
}

/// The sum of each sample times its share.
fn dot(samples: &[f32], shares: &[f32]) -> f32 {
    let mut sums = [0.0_f32; LANES];
    let (samples, shares) = (
        samples.as_chunks::<LANES>().0,
        shares.as_chunks::<LANES>().0,
    );
    for (samples, shares) in samples.iter().zip(shares) {
        for ((sum, sample), share) in sums.iter_mut().zip(samples).zip(shares) {
            *sum += sample * share;
        }
    }
    sums.iter().sum()
}

/// The Bessel function of the first kind and order 0, which shapes a Kaiser window.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term, mut n) = (1.0, 1.0, 0.0);
    while term > sum * 1e-18 {
        n += 1.0;
        term *= (x / (2.0 * n)).powi(2);
        sum += term;
    }
    sum
}
