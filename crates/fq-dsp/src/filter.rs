//! Removes part of a sound, such as its highest frequencies.

use std::f64::consts::PI;

use crate::{checked_rate, limited};

/// Values smaller than this, 400 dB below full level, become exactly 0.
/// Numbers extremely close to 0 can slow the processor down.
const TINY: f64 = 1e-20;

/// Which part of the sound to keep.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterMode {
    /// Below the cutoff.
    LowPass,
    /// Above the cutoff.
    HighPass,
    /// Around the cutoff, where the level does not change whatever `q` is.
    BandPass,
}

/// A state-variable filter with a slope of 12 dB per octave.
///
/// It solves the analogue circuit's equations with the trapezoidal rule. Its
/// memory is the charge that two capacitors would hold, which keeps it stable
/// while the cutoff moves.
#[derive(Clone, Debug)]
pub struct Filter {
    rate: f64,
    highest_cutoff: f32,
    mode: FilterMode,
    /// The cutoff, adjusted as the bilinear transform does.
    warped: f64,
    /// 1 divided by `q`.
    damping: f64,
    /// Worked out from the two above.
    a1: f64,
    a2: f64,
    a3: f64,
    /// The memory.
    band: f64,
    low: f64,
}

impl Filter {
    /// Starts as a low-pass filter at 1 kHz, or as close as the sample rate
    /// allows, with a flat `q`.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32) -> Self {
        let mut filter = Self {
            rate: checked_rate(sample_rate),
            highest_cutoff: (0.45 * sample_rate).min(20_000.0),
            mode: FilterMode::LowPass,
            warped: 0.0,
            damping: 0.0,
            a1: 0.0,
            a2: 0.0,
            a3: 0.0,
            band: 0.0,
            low: 0.0,
        };
        filter.set(1_000.0, 0.707);
        filter
    }

    pub fn set_mode(&mut self, mode: FilterMode) {
        self.mode = mode;
    }

    /// The cutoff is limited to between 20 Hz and the lower of 20 kHz and 0.45 of
    /// the sample rate. `q` is limited to between 0.5 and 20, and 0.707 is flat.
    /// Cheap enough to call for every sample.
    pub fn set(&mut self, cutoff_hertz: f32, q: f32) {
        if let Some(cutoff) = limited(cutoff_hertz, 20.0, self.highest_cutoff) {
            self.warped = (PI * f64::from(cutoff) / self.rate).tan();
        }
        if let Some(q) = limited(q, 0.5, 20.0) {
            self.damping = 1.0 / f64::from(q);
        }
        self.work_out();
    }

    /// Forgets the sound so far.
    pub fn reset(&mut self) {
        self.band = 0.0;
        self.low = 0.0;
    }

    /// How much louder or quieter a steady sine of this frequency comes out, in dB, with the
    /// settings as they are.
    pub fn response_db(&self, hertz: f32) -> f32 {
        let k = self.damping;
        let mix = match self.mode {
            FilterMode::LowPass => [0.0, 0.0, 1.0],
            FilterMode::HighPass => [1.0, -k, -1.0],
            FilterMode::BandPass => [0.0, k, 0.0],
        };
        crate::response_db(mix, self.warped, k, f64::from(hertz) / self.rate)
    }

    /// Takes the cutoff of another filter at the same sample rate, and keeps its own `q`.
    /// Cheaper than [`Self::set`] when several filters move together.
    pub fn set_cutoff_of(&mut self, other: &Self) {
        self.warped = other.warped;
        self.work_out();
    }

    fn work_out(&mut self) {
        let g = self.warped;
        self.a1 = 1.0 / (1.0 + g * (g + self.damping));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }

    pub fn process(&mut self, input: f32) -> f32 {
        let input = if input.is_finite() {
            f64::from(input)
        } else {
            0.0
        };
        let [low, band, high] = self.split(input);
        let output = match self.mode {
            FilterMode::LowPass => low,
            FilterMode::HighPass => high,
            FilterMode::BandPass => band,
        };
        // The loudest possible inputs could otherwise become infinite here.
        without_tiny(output)
            .max(f64::from(f32::MIN))
            .min(f64::from(f32::MAX)) as f32
    }

    /// Splits the sound into what each [`FilterMode`] would keep: the low, the band and the
    /// high part. They add up to the input. The input must be finite.
    pub fn split(&mut self, input: f64) -> [f64; 3] {
        let rest = input - self.low;
        let band = self.a1 * self.band + self.a2 * rest;
        let low = self.low + self.a2 * self.band + self.a3 * rest;
        self.band = without_tiny(2.0 * band - self.band);
        self.low = without_tiny(2.0 * low - self.low);
        let band = self.damping * band;
        [low, band, input - band - low]
    }
}

fn without_tiny(value: f64) -> f64 {
    if value.abs() < TINY { 0.0 } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How much louder or quieter a steady sine comes out, in dB, by playing one.
    fn played(filter: &mut Filter, hertz: f32, rate: f32) -> f32 {
        let turn = std::f32::consts::TAU * hertz / rate;
        let mut peak = 0.0_f32;
        for i in 0..rate as usize {
            let output = filter.process((turn * i as f32).sin());
            if i > rate as usize / 2 {
                peak = peak.max(output.abs());
            }
        }
        20.0 * peak.log10()
    }

    #[test]
    fn the_response_is_what_is_played() {
        let modes = [
            FilterMode::LowPass,
            FilterMode::HighPass,
            FilterMode::BandPass,
        ];
        for mode in modes {
            for (cutoff, q) in [(100.0, 0.707), (1_000.0, 4.0), (6_000.0, 0.707)] {
                for hertz in [50.0, 100.0, 997.0, 1_000.0, 5_003.0] {
                    let mut filter = Filter::new(48_000.0);
                    filter.set_mode(mode);
                    filter.set(cutoff, q);
                    let worked_out = filter.response_db(hertz);
                    if worked_out > -60.0 {
                        let played = played(&mut filter, hertz, 48_000.0);
                        assert!(
                            (worked_out - played).abs() < 0.1,
                            "{mode:?} {cutoff} {q} at {hertz}: {worked_out} and {played}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_three_parts_are_what_each_mode_keeps_and_add_up_to_the_input() {
        let modes = [
            FilterMode::LowPass,
            FilterMode::BandPass,
            FilterMode::HighPass,
        ];
        let mut filters = modes.map(|mode| {
            let mut filter = Filter::new(48_000.0);
            filter.set_mode(mode);
            filter.set(4_000.0, 0.541);
            filter
        });
        let mut split = Filter::new(48_000.0);
        split.set(300.0, 0.541);
        split.set_cutoff_of(&filters[0]);
        for i in 0..2_000 {
            let input = (i as f32 * 0.37).sin() * (i as f32 * 0.011).cos();
            let parts = split.split(input.into());
            for (part, filter) in parts.iter().zip(&mut filters) {
                assert_eq!(*part as f32, filter.process(input));
            }
            let sum: f64 = parts.iter().sum();
            assert!((sum - f64::from(input)).abs() < 1e-12);
        }
    }

    /// If the memory never gains energy without any input, no pattern of changes
    /// can make the filter unstable.
    #[test]
    fn changing_settings_never_adds_energy() {
        let mut random = 1_u32;
        let mut next = move || {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as f32 / u32::MAX as f32
        };
        for rate in [44_100.0, 48_000.0, 192_000.0] {
            let mut filter = Filter::new(rate);
            for i in 0..200_000 {
                if i % 50 == 0 {
                    filter.band = f64::from(next() - 0.5);
                    filter.low = f64::from(next() - 0.5);
                }
                let energy = |filter: &Filter| filter.band.powi(2) + filter.low.powi(2);
                let before = energy(&filter);
                // The whole range of each setting, evenly by ear.
                filter.set(20.0 * 1_000_f32.powf(next()), 0.5 * 40_f32.powf(next()));
                filter.process(0.0);
                let after = energy(&filter);
                assert!(after <= before * (1.0 + 1e-12), "{before} became {after}");
            }
        }
    }
}
