//! The copies of each wave that play together, for a wide sound: how far each is tuned from the
//! note, how loud it is, and where it is from left to right.

use std::array;
use std::f32::consts::{FRAC_PI_4, SQRT_2};

use crate::synth::STEP;

/// The most copies of a wave.
pub(crate) const MOST: usize = 7;

/// How far the copies are from each other in tuning at most, each way, in semitones.
const FURTHEST: f32 = 0.5;

/// Where in its cycle each copy starts, ahead of the first. Found by trying many, so that
/// copies that are not apart in tuning are about as loud as one wave, whether 3, 5 or 7 play.
pub(crate) const STARTS: [f32; MOST] = [
    0.0, 0.640_625, 0.921_875, 0.531_25, 0.953_125, 0.109_375, 0.718_75,
];

/// For 1, 3, 5 and 7 copies, how far each is from the note, from -1 to 1. The first is always
/// on it, and the others come in pairs, one to each side.
const PLACES: [[f32; MOST]; 4] = [
    [0.0; MOST],
    [0.0, -1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
    [0.0, -1.0, 1.0, -0.5, 0.5, 0.0, 0.0],
    [0.0, -1.0, 1.0, -2.0 / 3.0, 2.0 / 3.0, -1.0 / 3.0, 1.0 / 3.0],
];

/// A level that moves in a straight line during each step.
#[derive(Clone, Copy, Default)]
pub(crate) struct Slope {
    pub(crate) from: f32,
    pub(crate) to: f32,
}

impl Slope {
    /// The level at a sample of the step, from 0. The last one reaches the end.
    pub(crate) fn at(self, sample: usize) -> f32 {
        self.from + (self.to - self.from) * ((sample + 1) as f32 / STEP as f32)
    }

    pub(crate) fn advance(&mut self, to: f32) {
        self.from = self.to;
        self.to = to;
    }

    pub(crate) fn jump(&mut self, to: f32) {
        *self = Self { from: to, to };
    }
}

/// What the copies of every wave are like in one step.
#[derive(Clone, Copy)]
pub(crate) struct Copies {
    /// How many of them can be heard. The first always counts.
    pub(crate) count: usize,
    /// How many times the frequency of the note each plays at.
    pub(crate) ratio: [f32; MOST],
    level: [Slope; MOST],
    /// How much more than 1 the left and right of each are, for where it is.
    pan: [[Slope; 2]; MOST],
}

impl Default for Copies {
    fn default() -> Self {
        Self {
            count: 1,
            ratio: [1.0; MOST],
            level: [Slope::default(); MOST],
            pan: [[Slope::default(); 2]; MOST],
        }
    }
}

/// Where every copy is going.
struct Target {
    ratio: [f32; MOST],
    level: [f32; MOST],
    pan: [[f32; 2]; MOST],
}

/// `choice` is the place in the list of 1, 3, 5 and 7, which may be between two of them while
/// it changes. `apart` and `spread` are from 0 to 1.
fn target(choice: f32, apart: f32, spread: f32) -> Target {
    let choice = choice.clamp(0.0, (PLACES.len() - 1) as f32);
    let low = (choice.floor() as usize).min(PLACES.len() - 1);
    let high = (low + 1).min(PLACES.len() - 1);
    let part = choice - low as f32;
    let place: [f32; MOST] = array::from_fn(|i| {
        let (from, to) = (PLACES[low][i], PLACES[high][i]);
        from + (to - from) * part
    });
    // Each pair fades in as the choice passes it.
    let heard: [f32; MOST] =
        array::from_fn(|i| (choice - i.div_ceil(2) as f32 + 1.0).clamp(0.0, 1.0));
    let power: f32 = heard.iter().map(|level| level * level).sum();
    let scale = power.sqrt().recip();
    Target {
        ratio: array::from_fn(|i| (place[i] * apart * FURTHEST / 12.0).exp2()),
        level: heard.map(|level| level * scale),
        pan: array::from_fn(|i| {
            let (sin, cos) = (FRAC_PI_4 * (1.0 + place[i] * spread)).sin_cos();
            if place[i] * spread == 0.0 {
                [0.0; 2]
            } else {
                [SQRT_2 * cos - 1.0, SQRT_2 * sin - 1.0]
            }
        }),
    }
}

impl Copies {
    /// Goes there at once.
    pub(crate) fn jump(&mut self, choice: f32, apart: f32, spread: f32) {
        let target = target(choice, apart, spread);
        self.ratio = target.ratio;
        for (slope, to) in self.level.iter_mut().zip(target.level) {
            slope.jump(to);
        }
        for (slopes, to) in self.pan.iter_mut().zip(target.pan) {
            slopes[0].jump(to[0]);
            slopes[1].jump(to[1]);
        }
        self.count_heard();
    }

    /// Starts the next step.
    pub(crate) fn advance(&mut self, choice: f32, apart: f32, spread: f32) {
        let target = target(choice, apart, spread);
        self.ratio = target.ratio;
        for (slope, to) in self.level.iter_mut().zip(target.level) {
            slope.advance(to);
        }
        for (slopes, to) in self.pan.iter_mut().zip(target.pan) {
            slopes[0].advance(to[0]);
            slopes[1].advance(to[1]);
        }
        self.count_heard();
    }

    fn count_heard(&mut self) {
        let heard = |slope: &Slope| slope.from != 0.0 || slope.to != 0.0;
        self.count = self
            .level
            .iter()
            .rposition(heard)
            .map_or(1, |last| last + 1);
    }

    /// Whether there is only the wave itself, as it is.
    pub(crate) fn is_one(&self) -> bool {
        self.count == 1 && self.level[0].from == 1.0 && self.level[0].to == 1.0
    }

    /// The left and right of a copy, for a note whose copies are this far apart from left to
    /// right, from 0 to 1. `copy` must be less than [`MOST`].
    pub(crate) fn gains(&self, copy: usize, width: f32) -> [Slope; 2] {
        let (level, pan) = (self.level[copy], self.pan[copy]);
        pan.map(|pan| Slope {
            from: level.from * (1.0 + pan.from * width),
            to: level.to * (1.0 + pan.to * width),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_copy_is_the_wave_as_it_is() {
        let mut copies = Copies::default();
        copies.jump(0.0, 1.0, 1.0);
        assert!(copies.is_one());
        assert_eq!(copies.ratio[0], 1.0);
        let [left, right] = copies.gains(0, 1.0).map(|gain| gain.to);
        assert_eq!([left, right], [1.0, 1.0]);
    }

    #[test]
    fn each_choice_plays_that_many_at_the_same_loudness() {
        for (choice, count) in [(0.0, 1), (1.0, 3), (2.0, 5), (3.0, 7)] {
            let mut copies = Copies::default();
            copies.jump(choice, 1.0, 1.0);
            assert_eq!(copies.count, count);
            let gains = (0..count).map(|i| copies.gains(i, 1.0).map(|gain| gain.to));
            let power: f32 = gains.map(|[l, r]| l * l + r * r).sum();
            assert!((power - 2.0).abs() < 1e-5, "{count}: {power}");
            // The furthest is 50 cents to each side.
            let cents = |i: usize| 1_200.0 * copies.ratio[i].log2();
            if count > 1 {
                assert!((cents(1) + 50.0).abs() < 1e-3 && (cents(2) - 50.0).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn copies_that_start_apart_are_about_as_loud_as_one_wave() {
        use std::f32::consts::TAU;
        for count in [3, 5, 7] {
            // The harmonics of a saw.
            let (mut together, mut alone) = (0.0, 0.0);
            for harmonic in 1..=32 {
                let h = harmonic as f32;
                let (sin, cos) = STARTS[..count].iter().fold((0.0, 0.0), |(s, c), start| {
                    let (sin, cos) = (TAU * h * start).sin_cos();
                    (s + sin, c + cos)
                });
                together += (sin * sin + cos * cos) / (h * h);
                alone += count as f32 / (h * h);
            }
            let db = 10.0 * (together / alone).log10();
            assert!(db.abs() < 1.0, "{count}: {db} dB");
        }
    }
}
