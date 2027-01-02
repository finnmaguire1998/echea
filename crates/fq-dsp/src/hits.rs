//! Finds where a sound is hit and where it rings on, from how fast its loudness changes.
//!
//! Each answer compares two followers of the same sound, so a quiet hit counts the same as a
//! loud one.

use crate::checked_rate;

/// Quieter than this is silence, which has no hits: -70 dB.
const FLOOR: f32 = 0.000_316;
/// This many dB between the followers counts fully.
const FULL_DB: f32 = 12.0;

/// Goes up and down after a level, each at its own speed.
#[derive(Clone, Copy, Debug)]
pub struct Follower {
    /// How much of the way it goes with each sample.
    rise: f32,
    fall: f32,
    at: f32,
}

impl Follower {
    /// With these times, in seconds, to go nearly two thirds of the way.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32, rise: f32, fall: f32) -> Self {
        let rate = checked_rate(sample_rate) as f32;
        let pace = |seconds: f32| 1.0 - (-1.0 / (seconds * rate).max(1.0)).exp();
        Self {
            rise: pace(rise),
            fall: pace(fall),
            at: 0.0,
        }
    }

    /// Changes its times, and stays where it is. Real-time safe.
    pub fn set_times(&mut self, sample_rate: f32, rise: f32, fall: f32) {
        let at = self.at;
        *self = Self::new(sample_rate, rise, fall);
        self.at = at;
    }

    /// Takes the next level, from 0 up, and returns where it is. Real-time safe.
    #[inline]
    pub fn next(&mut self, level: f32) -> f32 {
        let pace = if level > self.at {
            self.rise
        } else {
            self.fall
        };
        self.at += pace * (level - self.at);
        // Numbers extremely close to 0 can slow the processor down.
        if self.at < 1e-12 {
            self.at = 0.0;
        }
        self.at
    }

    pub fn reset(&mut self) {
        self.at = 0.0;
    }
}

/// How much a sound is being hit, and how much it is ringing on.
#[derive(Clone, Copy, Debug)]
pub struct Hits {
    quick: Follower,
    slow: Follower,
    short: Follower,
    long: Follower,
}

impl Hits {
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32) -> Self {
        let follower = |rise, fall| Follower::new(sample_rate, rise, fall);
        Self {
            quick: follower(0.000_5, 0.08),
            slow: follower(0.025, 0.08),
            short: follower(0.001, 0.03),
            long: follower(0.001, 0.3),
        }
    }

    /// Takes how loud the next sample is, and returns how much it is a hit and how much it is
    /// ringing on, each from 0 to 1. Real-time safe.
    #[inline]
    pub fn next(&mut self, level: f32) -> [f32; 2] {
        let level = level.min(1_000.0);
        let above = |more: f32, less: f32| {
            if more < FLOOR {
                0.0
            } else {
                let db = 20.0 * (more / less.max(FLOOR)).log10();
                (db / FULL_DB).clamp(0.0, 1.0)
            }
        };
        let hit = above(self.quick.next(level), self.slow.next(level));
        let short = self.short.next(level);
        let ring = above(self.long.next(level), short);
        [hit, ring]
    }

    pub fn reset(&mut self) {
        for follower in [
            &mut self.quick,
            &mut self.slow,
            &mut self.short,
            &mut self.long,
        ] {
            follower.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_is_a_hit_and_an_end_rings() {
        let mut hits = Hits::new(48_000.0);
        assert_eq!(hits.next(0.0), [0.0; 2]);
        let [hit, _] = (0..48).map(|_| hits.next(0.5)).last().unwrap();
        assert!(hit > 0.9, "{hit}");
        let [hit, ring] = (0..48_000).map(|_| hits.next(0.5)).last().unwrap();
        assert!(hit < 0.01 && ring < 0.01);
        let [_, ring] = (0..4_800).map(|_| hits.next(0.0)).last().unwrap();
        assert!(ring > 0.9, "{ring}");
    }
}
