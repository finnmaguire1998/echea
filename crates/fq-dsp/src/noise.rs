//! Makes noise, for drums and breathy sounds.

/// White noise: the same sequence every time for the same seed.
#[derive(Clone, Debug)]
pub struct Noise {
    seed: u32,
    state: u64,
}

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            state: u64::from(seed),
        }
    }

    /// Starts the sequence again.
    pub fn reset(&mut self) {
        self.state = u64::from(self.seed);
    }

    /// From -1 to 1.
    pub fn next_sample(&mut self) -> f32 {
        // SplitMix64, a published method that is free for anyone to use. It counts up
        // in steps, and then scrambles the count, so any seed is as good as another.
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 31;
        (mixed >> 32) as u32 as i32 as f32 / 2_147_483_648.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(noise: &mut Noise, samples: usize) -> Vec<f32> {
        (0..samples).map(|_| noise.next_sample()).collect()
    }

    #[test]
    fn a_seed_always_gives_the_same_noise() {
        let mut noise = Noise::new(7);
        let first = take(&mut noise, 1_000);
        assert!(first != take(&mut noise, 1_000), "it moves on");
        noise.reset();
        assert!(first == take(&mut noise, 1_000));
        for seed in [0, 6, 8, u32::MAX] {
            assert!(first != take(&mut Noise::new(seed), 1_000), "{seed}");
        }
    }

    #[test]
    fn it_fills_the_range_evenly() {
        for seed in [0, 1, 2, u32::MAX] {
            let sound = take(&mut Noise::new(seed), 100_000);
            assert!(sound.iter().all(|s| (-1.0..=1.0).contains(s)));
            let mean = |f: fn(f64) -> f64| {
                let sum: f64 = sound.iter().map(|s| f(f64::from(*s))).sum();
                sum / sound.len() as f64
            };
            assert!(mean(|s| s).abs() < 0.01);
            // The power of numbers spread evenly from -1 to 1.
            assert!((mean(|s| s * s) - 1.0 / 3.0).abs() < 0.01);
            // White noise says nothing about its next sample.
            let next: f64 = sound.windows(2).map(|s| f64::from(s[0] * s[1])).sum();
            assert!((next / 100_000.0).abs() < 0.01);
        }
    }
}
