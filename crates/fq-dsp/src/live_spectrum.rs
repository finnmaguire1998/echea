//! Which frequencies a sound has now, for drawing.

use std::f64::consts::TAU;

/// What counts as silence, in dB below a steady sine at full level.
pub const SILENCE_DB: f32 = -140.0;

/// Measures two sounds of the same length at once, such as what goes into a filter and what
/// comes out.
pub struct LiveSpectrum {
    /// How many samples it looks at, which is a power of 2.
    size: usize,
    /// Fades the samples in and out, so that their ends do not count as sound.
    window: Box<[f32]>,
    /// The cosine and sine of each part of half a turn.
    turns: Box<[[f32; 2]]>,
    /// One sound is the real part and the other the imaginary one.
    values: Box<[[f32; 2]]>,
    /// How loud each sound is at each multiple of the lowest frequency, in dB.
    levels: Box<[[f32; 2]]>,
}

impl LiveSpectrum {
    /// # Panics
    ///
    /// Unless the size is a power of 2, and at least 8.
    pub fn new(size: usize) -> Self {
        assert!(size >= 8 && size.is_power_of_two(), "the size must fit");
        let part = |i: usize| i as f64 / size as f64;
        Self {
            size,
            window: (0..size)
                .map(|i| (0.5 - 0.5 * (TAU * part(i)).cos()) as f32)
                .collect(),
            turns: (0..size / 2)
                .map(|i| {
                    let (sin, cos) = (-TAU * part(i)).sin_cos();
                    [cos as f32, sin as f32]
                })
                .collect(),
            values: vec![[0.0; 2]; size].into(),
            levels: vec![[SILENCE_DB; 2]; size / 2 + 1].into(),
        }
    }

    /// How many samples it looks at.
    pub fn size(&self) -> usize {
        self.size
    }

    /// Measures the two sounds. Samples that are missing are silent, and more than
    /// [`size`](Self::size) are left out.
    pub fn measure(&mut self, sounds: [&[f32]; 2]) {
        let sample = |side: usize, i: usize| {
            let sample = sounds[side].get(i).copied().unwrap_or(0.0);
            if sample.is_finite() { sample } else { 0.0 }
        };
        for (i, (value, window)) in self.values.iter_mut().zip(&self.window).enumerate() {
            *value = [sample(0, i) * window, sample(1, i) * window];
        }
        self.transform();
        // The window lets half of the level through, and the other half of it is at the
        // negative frequency.
        let scale = 4.0 / self.size as f32;
        for (k, levels) in self.levels.iter_mut().enumerate() {
            let [a, b] = self.values[k % self.size];
            let [c, d] = self.values[(self.size - k) % self.size];
            // What is alike in the two halves is of the first sound, and the rest of the second.
            let first = (a + c).hypot(b - d) / 2.0;
            let second = (b + d).hypot(c - a) / 2.0;
            *levels = [first, second].map(|size| {
                let db = 20.0 * (size * scale).log10();
                // Silence has no level in dB.
                if db > SILENCE_DB { db } else { SILENCE_DB }
            });
        }
    }

    /// How loud both sounds are between these two frequencies, in dB, where 0 is a steady sine at
    /// full level. `rate` is that of their samples.
    pub fn between(&self, low: f32, high: f32, rate: f32) -> [f32; 2] {
        let place = |hertz: f32| hertz * self.size as f32 / rate;
        let (low, high) = (place(low), place(high));
        let mut loudest = self.at((low + high) / 2.0);
        let last = self.levels.len() - 1;
        // These casts stop at 0 and at the largest number.
        for k in low.ceil() as usize..=(high.floor() as usize).min(last) {
            for (loudest, level) in loudest.iter_mut().zip(self.levels[k]) {
                *loudest = loudest.max(level);
            }
        }
        loudest
    }

    /// The level between two measured places, on a smooth curve through their neighbours.
    fn at(&self, place: f32) -> [f32; 2] {
        let last = self.levels.len() as isize - 1;
        let first = place.floor();
        let part = place - first;
        let first = first as isize;
        let near = [-1, 0, 1, 2].map(|by| self.levels[(first + by).clamp(0, last) as usize]);
        [0, 1].map(|side| {
            let [a, b, c, d] = near.map(|levels| levels[side]);
            // Beside a steady tone there can be next to nothing, which would bend the curve
            // far too much.
            let least = b.max(c) - 20.0;
            let (a, d) = (a.max(least), d.max(least));
            let bend = 2.0 * a - 5.0 * b + 4.0 * c - d + (3.0 * (b - c) + d - a) * part;
            let level = b + 0.5 * part * (c - a + part * bend);
            level.max(SILENCE_DB)
        })
    }

    /// A fast Fourier transform, in place.
    fn transform(&mut self) {
        let values = &mut self.values;
        let shift = usize::BITS - self.size.trailing_zeros();
        for i in 0..self.size {
            let other = i.reverse_bits() >> shift;
            if i < other {
                values.swap(i, other);
            }
        }
        let mut half = 1;
        while half < self.size {
            let every = self.size / 2 / half;
            for group in values.chunks_exact_mut(2 * half) {
                let (low, high) = group.split_at_mut(half);
                let turns = self.turns.iter().step_by(every);
                for ((low, high), [cos, sin]) in low.iter_mut().zip(high).zip(turns) {
                    let turned = [high[0] * cos - high[1] * sin, high[0] * sin + high[1] * cos];
                    *high = [low[0] - turned[0], low[1] - turned[1]];
                    *low = [low[0] + turned[0], low[1] + turned[1]];
                }
            }
            half *= 2;
        }
    }
}
