//! How strong each frequency in a sound is. Not for the audio thread.

use std::f64::consts::TAU;

/// The strength of each frequency, from 0 up to half the sample rate.
pub struct Spectrum {
    /// How far apart the frequencies are.
    pub hertz: f64,
    pub power: Vec<f64>,
}

impl Spectrum {
    /// The sides must be equally long. Looks at windows of `length` samples, each half a window
    /// after the one before, and adds them up. It looks at `2^padding` times as many
    /// frequencies as the window alone tells apart. The sides add their strengths, so that two
    /// opposite sides do not cancel out. A sample that is not finite counts as silence.
    pub fn new([left, right]: [&[f32]; 2], rate: f64, length: usize, padding: u32) -> Self {
        let length = length.max(4);
        let size = length.next_power_of_two() << padding;
        let turns: Vec<_> = (0..size / 2)
            .map(|i| (TAU * i as f64 / size as f64).sin_cos())
            .collect();
        let window: Vec<_> = (0..length)
            .map(|i| 0.5 - 0.5 * (TAU * (i as f64 + 0.5) / length as f64).cos())
            .collect();
        let mut power = vec![0.0; size / 2 + 1];
        let mut space = vec![(0.0, 0.0); size];
        let mut start = 0;
        loop {
            space.fill((0.0, 0.0));
            // One side is the real part and the other the imaginary one, so both take one go.
            let sides = left[start..].iter().zip(&right[start..]);
            for ((place, (&l, &r)), window) in space.iter_mut().zip(sides).zip(&window) {
                let [l, r] = [l, r].map(|sample| if sample.is_finite() { sample } else { 0.0 });
                *place = (f64::from(l) * window, f64::from(r) * window);
            }
            transform(&mut space, &turns);
            for (i, power) in power.iter_mut().enumerate() {
                let (a, b) = (space[i], space[(size - i) % size]);
                *power += a.0 * a.0 + a.1 * a.1 + b.0 * b.0 + b.1 * b.1;
            }
            start += length / 2;
            if start + length > left.len() {
                break;
            }
        }
        Self {
            hertz: rate / size as f64,
            power,
        }
    }

    /// The size of a frequency between the ones that it has.
    pub fn size_at(&self, hertz: f64) -> f64 {
        let place = hertz / self.hertz;
        let i = place as usize;
        let Some(&[a, b]) = self.power.get(i..i + 2) else {
            return 0.0;
        };
        let (a, b) = (a.sqrt(), b.sqrt());
        a + (b - a) * (place - i as f64)
    }

    /// The strongest frequency from `low` to `high`, and its power. `None` if the strength only
    /// rises or falls between them.
    pub fn peak(&self, low: f64, high: f64) -> Option<(f64, f64)> {
        let first = ((low / self.hertz).ceil() as usize).max(1);
        let last = ((high / self.hertz) as usize).min(self.power.len().saturating_sub(2));
        let best = (first..=last)
            .filter(|&i| self.power[i] > 0.0)
            .max_by(|&a, &b| self.power[a].total_cmp(&self.power[b]))?;
        let [a, b, c] = [best - 1, best, best + 1].map(|i| self.power[i].max(1e-300).ln());
        if b < a || b < c || a + c >= 2.0 * b {
            return None;
        }
        // The top of a curve through the three.
        let beside = 0.5 * (a - c) / (a - 2.0 * b + c);
        Some(((best as f64 + beside) * self.hertz, self.power[best]))
    }
}

/// A Fourier transform, in place. `turns` has the sine and cosine of each of the first half of
/// `space.len()` equal parts of a turn.
fn transform(space: &mut [(f64, f64)], turns: &[(f64, f64)]) {
    let size = space.len();
    let bits = size.trailing_zeros();
    for i in 1..size {
        let other = i.reverse_bits() >> (usize::BITS - bits);
        if i < other {
            space.swap(i, other);
        }
    }
    let mut half = 1;
    while half < size {
        let step = size / 2 / half;
        for part in space.chunks_exact_mut(2 * half) {
            let (low, high) = part.split_at_mut(half);
            for ((a, b), &(sin, cos)) in low.iter_mut().zip(high).zip(turns.iter().step_by(step)) {
                let turned = (b.0 * cos + b.1 * sin, b.1 * cos - b.0 * sin);
                *b = (a.0 - turned.0, a.1 - turned.1);
                *a = (a.0 + turned.0, a.1 + turned.1);
            }
        }
        half *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_the_frequency_and_strength_of_two_tones() {
        let tone = |hertz: f64, size: f64| {
            move |i: usize| (size * (TAU * hertz * i as f64 / 8_000.0).sin()) as f32
        };
        let (low, high) = (tone(440.3, 1.0), tone(1_000.0, 0.5));
        let sound: Vec<f32> = (0..4_000).map(|i| low(i) + high(i)).collect();
        // The sides are opposite, and must not cancel out.
        let other: Vec<f32> = sound.iter().map(|sample| -sample).collect();
        for length in [1_000, 1_024, 4_000] {
            let spectrum = Spectrum::new([&sound, &other], 8_000.0, length, 2);
            let (first, strong) = spectrum.peak(400.0, 480.0).unwrap();
            let (second, weak) = spectrum.peak(900.0, 1_100.0).unwrap();
            assert!((first - 440.3).abs() < 0.1, "{first}");
            assert!((second - 1_000.0).abs() < 0.1, "{second}");
            assert!((strong / weak - 4.0).abs() < 0.2, "{strong} {weak}");
            assert!(spectrum.size_at(700.0) < 0.01 * spectrum.size_at(1_000.0));
        }
    }

    #[test]
    fn a_sample_that_is_not_finite_counts_as_silence() {
        let mut sound = vec![0.5; 1_000];
        sound[300] = 0.0;
        let expected = Spectrum::new([&sound, &sound], 8_000.0, 500, 0).power;
        for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut damaged = sound.clone();
            damaged[300] = odd;
            let found = Spectrum::new([&damaged, &damaged], 8_000.0, 500, 0).power;
            assert_eq!(found, expected);
        }
    }

    #[test]
    fn there_is_no_peak_on_a_slope_or_out_of_range() {
        let spectrum = Spectrum {
            hertz: 1.0,
            power: vec![0.0, 1.0, 2.0, 3.0, 2.0],
        };
        assert_eq!(spectrum.peak(1.0, 2.0), None);
        assert!(spectrum.peak(1.0, 9.0).is_some());
        assert_eq!(spectrum.peak(7.0, 9.0), None);
        assert_eq!(spectrum.size_at(1.0e9), 0.0);
    }
}
