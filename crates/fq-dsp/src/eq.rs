//! Turns one part of a stereo sound up or down, or takes it away.

use std::f64::consts::PI;

use crate::{checked_rate, limited};

/// Values smaller than this, 400 dB below full level, become exactly 0.
/// Numbers extremely close to 0 can slow the processor down.
const TINY: f64 = 1e-20;

/// Which part of the sound a [`Band`] changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandShape {
    /// Everything below its frequency.
    LowShelf,
    /// Around its frequency.
    Bell,
    /// Everything above its frequency.
    HighShelf,
    /// Takes away everything below its frequency, by 12 dB an octave. It has no gain.
    LowCut,
    /// Takes away everything above its frequency, by 12 dB an octave. It has no gain.
    HighCut,
    /// Takes away what is around its frequency. It has no gain.
    Notch,
}

/// One band of an equaliser, for a left and a right side.
///
/// It is the same state-variable filter as [`Filter`](crate::filter::Filter), with its parts
/// mixed back in as Andrew Simper describes for the trapezoidal rule. It stays stable while
/// its settings move. At 0 dB, a shelf or a bell gives exactly what it was given.
#[derive(Clone, Debug)]
pub struct Band {
    rate: f64,
    highest: f32,
    shape: BandShape,
    /// Its frequency, adjusted as the bilinear transform does.
    warped: f64,
    damping: f64,
    /// How much of the input, the band part and the low part comes out.
    mix: [f64; 3],
    /// Worked out from `warped` and `damping`.
    a: [f64; 3],
    /// The band and low memory of each side.
    memory: [[f64; 2]; 2],
}

impl Band {
    /// Starts at 1 kHz and 0 dB, which changes nothing for a shelf or a bell.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32, shape: BandShape) -> Self {
        let mut band = Self {
            rate: checked_rate(sample_rate),
            highest: (0.45 * sample_rate).min(20_000.0),
            shape,
            warped: 0.0,
            damping: 0.0,
            mix: [1.0, 0.0, 0.0],
            a: [0.0; 3],
            memory: [[0.0; 2]; 2],
        };
        band.set(1_000.0, 0.707, 0.0);
        band
    }

    /// The frequency is limited to between 20 Hz and the lower of 20 kHz and 0.45 of the
    /// sample rate, `q` to between 0.1 and 10, and the gain to 24 dB either way. A setting
    /// that is not finite leaves everything as it was.
    pub fn set(&mut self, hertz: f32, q: f32, gain_db: f32) {
        let (Some(hertz), Some(q), Some(gain_db)) = (
            limited(hertz, 20.0, self.highest),
            limited(q, 0.1, 10.0),
            limited(gain_db, -24.0, 24.0),
        ) else {
            return;
        };
        // The square root of how many times louder.
        let a = 10_f64.powf(f64::from(gain_db) / 40.0);
        let g = (PI * f64::from(hertz) / self.rate).tan();
        let k = 1.0 / f64::from(q);
        (self.warped, self.damping, self.mix) = match self.shape {
            BandShape::LowShelf => (g / a.sqrt(), k, [1.0, k * (a - 1.0), a * a - 1.0]),
            BandShape::Bell => (g, k / a, [1.0, k / a * (a * a - 1.0), 0.0]),
            BandShape::HighShelf => (g * a.sqrt(), k, [a * a, k * (1.0 - a) * a, 1.0 - a * a]),
            BandShape::LowCut => (g, k, [1.0, -k, -1.0]),
            BandShape::HighCut => (g, k, [0.0, 0.0, 1.0]),
            BandShape::Notch => (g, k, [1.0, -k, 0.0]),
        };
        let a1 = 1.0 / (1.0 + self.warped * (self.warped + self.damping));
        let a2 = self.warped * a1;
        self.a = [a1, a2, self.warped * a2];
    }

    /// Forgets the sound so far.
    pub fn reset(&mut self) {
        self.memory = [[0.0; 2]; 2];
    }

    /// The left and right sample. One that is not finite counts as silence.
    pub fn process(&mut self, input: [f64; 2]) -> [f64; 2] {
        let [a1, a2, a3] = self.a;
        let [m0, m1, m2] = self.mix;
        let mut output = [0.0; 2];
        for ((output, input), memory) in output.iter_mut().zip(input).zip(&mut self.memory) {
            let input = if input.is_finite() { input } else { 0.0 };
            let [band_memory, low_memory] = *memory;
            let rest = input - low_memory;
            let band = a1 * band_memory + a2 * rest;
            let low = low_memory + a2 * band_memory + a3 * rest;
            *memory = [
                without_tiny(2.0 * band - band_memory),
                without_tiny(2.0 * low - low_memory),
            ];
            *output = without_tiny(m0 * input + m1 * band + m2 * low);
        }
        output
    }

    /// How much louder or quieter a steady sine of this frequency comes out, in dB, with the
    /// settings as they are.
    pub fn response_db(&self, hertz: f32) -> f32 {
        let turns = f64::from(hertz) / self.rate;
        crate::response_db(self.mix, self.warped, self.damping, turns)
    }
}

fn without_tiny(value: f64) -> f64 {
    if value.abs() < TINY { 0.0 } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Those that a gain turns up or down.
    const GAINS: [BandShape; 3] = [BandShape::LowShelf, BandShape::Bell, BandShape::HighShelf];
    const SHAPES: [BandShape; 6] = [
        BandShape::LowShelf,
        BandShape::Bell,
        BandShape::HighShelf,
        BandShape::LowCut,
        BandShape::HighCut,
        BandShape::Notch,
    ];

    /// How much louder or quieter a steady sine comes out, in dB, by playing one.
    fn played(band: &mut Band, hertz: f64) -> f64 {
        let turn = std::f64::consts::TAU * hertz / 48_000.0;
        let mut peak = 0.0_f64;
        for i in 0..48_000 {
            let [left, right] = band.process([(turn * f64::from(i)).sin(); 2]);
            assert_eq!(left.to_bits(), right.to_bits());
            if i > 24_000 {
                peak = peak.max(left.abs());
            }
        }
        20.0 * peak.log10()
    }

    #[test]
    fn the_response_is_what_is_played() {
        for shape in SHAPES {
            for (hertz, gain) in [(200.0, 15.0), (1_000.0, -12.0), (4_000.0, 6.0)] {
                for at in [50.0, 200.0, 997.0, 4_001.0, 12_007.0] {
                    let mut band = Band::new(48_000.0, shape);
                    band.set(hertz, 0.707, gain);
                    let worked_out = f64::from(band.response_db(at as f32));
                    // Below this, a notch leaves less than what the start still rings.
                    if worked_out < -60.0 {
                        continue;
                    }
                    let played = played(&mut band, at);
                    assert!(
                        (worked_out - played).abs() < 0.1,
                        "{shape:?} {hertz} {gain} at {at}: {worked_out} and {played}"
                    );
                }
            }
        }
    }

    /// A shelf reaches its gain far out on its own side and leaves the other side alone.
    #[test]
    fn each_shape_changes_its_own_part() {
        let cases = [
            (BandShape::LowShelf, [12.0, 0.0, 0.0]),
            (BandShape::Bell, [0.0, 12.0, 0.0]),
            (BandShape::HighShelf, [0.0, 0.0, 12.0]),
        ];
        for (shape, expected) in cases {
            let mut band = Band::new(48_000.0, shape);
            band.set(1_000.0, 0.707, 12.0);
            for (hertz, expected) in [20.0, 1_000.0, 23_000.0].into_iter().zip(expected) {
                let got = band.response_db(hertz);
                // A shelf is at half its gain where it turns.
                if hertz != 1_000.0 || shape == BandShape::Bell {
                    assert!((got - expected).abs() < 0.2, "{shape:?} at {hertz}: {got}");
                }
            }
        }
    }

    #[test]
    fn the_cuts_and_the_notch_take_their_own_part_away() {
        let cases = [
            (BandShape::LowCut, [-48.0, -3.01, 0.0]),
            (BandShape::HighCut, [0.0, -3.01, -48.0]),
        ];
        // The gain is ignored.
        for gain in [0.0, 24.0] {
            for (shape, expected) in cases {
                let mut band = Band::new(48_000.0, shape);
                band.set(1_000.0, 0.707, gain);
                for (hertz, expected) in [62.5, 1_000.0, 16_000.0].into_iter().zip(expected) {
                    let got = band.response_db(hertz);
                    // Near the top, a cut goes deeper than 12 dB an octave.
                    let near = (got - expected).abs() < 0.2;
                    let deeper = expected < -40.0 && got < expected;
                    assert!(near || deeper, "{shape:?} at {hertz}: {got}");
                }
            }
            let mut notch = Band::new(48_000.0, BandShape::Notch);
            notch.set(1_000.0, 0.707, gain);
            assert!(notch.response_db(1_000.0) < -60.0);
            for hertz in [20.0, 20_000.0] {
                assert!(notch.response_db(hertz).abs() < 0.1, "at {hertz}");
            }
        }
    }

    #[test]
    fn at_no_gain_the_sound_stays_exactly_as_it_is() {
        for shape in GAINS {
            let mut band = Band::new(48_000.0, shape);
            for i in 0..1_000 {
                let input = [f64::from(i).sin(), f64::from(i).cos()];
                let output = band.process(input);
                assert_eq!(
                    output.map(f64::to_bits),
                    input.map(f64::to_bits),
                    "{shape:?}"
                );
            }
        }
    }

    /// If the memory never gains energy without any input, no pattern of changes
    /// can make a band unstable.
    #[test]
    fn changing_settings_never_adds_energy() {
        let mut random = 1_u32;
        let mut next = move || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as f32 / u32::MAX as f32
        };
        for shape in SHAPES {
            let mut band = Band::new(48_000.0, shape);
            for i in 0..50_000 {
                if i % 50 == 0 {
                    let value = f64::from(next() - 0.5);
                    band.memory = [[value, f64::from(next() - 0.5)]; 2];
                }
                let energy = |band: &Band| band.memory[0][0].powi(2) + band.memory[0][1].powi(2);
                let before = energy(&band);
                let hertz = 20.0 * 1_000_f32.powf(next());
                band.set(hertz, 0.1 * 100_f32.powf(next()), 48.0 * next() - 24.0);
                band.process([0.0; 2]);
                assert!(energy(&band) <= before * (1.0 + 1e-12), "{shape:?}");
            }
        }
    }
}
