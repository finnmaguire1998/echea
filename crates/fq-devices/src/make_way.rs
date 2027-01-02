//! Turns an effect down while the sound that goes into it plays, and lets it rise in the gaps.

use fq_dsp::smoother::Smoother;
use fq_engine::device::{Curve, ParameterKind};
use fq_engine::meter::Reading;

use crate::compressor::Turn;
use crate::effect::GLIDE_MS;

/// The furthest that an effect is turned down, in dB.
pub const MOST_DB: f32 = 24.0;
pub(crate) const MAKE_WAY: &str = "Make way";
pub(crate) const RETURN: &str = "Return";
pub(crate) const RETURN_HELP: &str =
    "How long it takes to rise again once the sound stops. It needs Make way.";
/// Of Return, in milliseconds.
const RETURNS: [f32; 2] = [50.0, 1_000.0];
const USUAL_RETURN: f32 = 300.0;

/// A sound as quiet as the first does not count as playing, and one as loud as the second
/// counts fully. In dB, and as the sizes of a sample.
const QUIET_DB: f32 = -50.0;
const LOUD_DB: f32 = -30.0;
const QUIET: f32 = 0.003_162_278;
const LOUD: f32 = 0.031_622_78;
/// Quick enough for the start of a word, and too slow to click.
const ATTACK_MS: f32 = 10.0;
/// It listens to the loudest of this many parts of the sound, each this long. All but one are
/// longer than half a wave of the lowest sound that can be heard, so that no steady tone lets
/// go between its peaks.
const PARTS: usize = 3;
const PART_SECONDS: f64 = 0.013;
/// After Return, 95% of the way back is done. That is three times as long as it takes to go 63%.
const RETURN_PARTS: f32 = 3.0;

/// The dial that says how far the effect is turned down.
pub(crate) fn amount_kind() -> ParameterKind {
    number("dB", [0.0, MOST_DB], 0.0, Curve::Linear, GLIDE_MS)
}

/// The dial that says how quickly it rises.
pub(crate) fn return_kind() -> ParameterKind {
    number("ms", RETURNS, USUAL_RETURN, Curve::Exponential, 0.0)
}

fn number(
    unit: &'static str,
    [min, max]: [f32; 2],
    default: f32,
    curve: Curve,
    smoothing_ms: f32,
) -> ParameterKind {
    ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms,
    }
}

pub(crate) struct MakeWay {
    /// How far to turn the effect down, in dB.
    most: Smoother,
    /// It is above 0, or soon will be.
    on: bool,
    /// The loudest sample of each of the last parts, the newest first.
    loudest: [f32; PARTS],
    /// How many samples the newest has still to come, and how many each has.
    left: u32,
    part: u32,
    /// How loud the sound is, and how much of the way down that asks for, from 0 to 1.
    loud: f32,
    want: f32,
    /// How much of that is done.
    turn: Turn,
    /// How far the effect is turned down, and how many times quieter that makes it.
    down_db: f32,
    gain: f32,
    /// What it did since this was last taken.
    reading: Reading,
}

impl MakeWay {
    pub(crate) fn new(rate: f64) -> Self {
        let part = (PART_SECONDS * rate).ceil() as u32;
        Self {
            most: Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0),
            on: false,
            loudest: [0.0; PARTS],
            left: part,
            part,
            loud: 0.0,
            want: 0.0,
            turn: Turn::new(rate, 0.0),
            down_db: 0.0,
            gain: 1.0,
            reading: Reading::default(),
        }
    }

    /// Takes the values of both dials.
    pub(crate) fn follow(&mut self, most_db: f32, return_ms: f32, at_once: bool) {
        if !self.on && !self.most.is_moving() {
            // It did not listen until now.
            self.forget();
        }
        self.on = most_db > 0.0;
        self.turn.set(ATTACK_MS, return_ms / RETURN_PARTS, false);
        if at_once {
            self.most.jump(most_db);
        } else {
            self.most.set_target(most_db);
        }
    }

    pub(crate) fn reset(&mut self) {
        self.forget();
        self.reading = Reading::default();
    }

    fn forget(&mut self) {
        self.loudest = [0.0; PARTS];
        self.left = self.part;
        (self.loud, self.want) = (0.0, 0.0);
        self.turn.reset();
    }

    /// Hears one sample of the sound that goes in. Returns how many times louder the effect
    /// is, which is at most 1, and exactly 1 while the dial is at 0.
    #[inline]
    pub(crate) fn next(&mut self, [left, right]: [f32; 2]) -> f32 {
        if !self.on && !self.most.is_moving() {
            return 1.0;
        }
        let size = |side: f32| if side.is_finite() { side.abs() } else { 0.0 };
        let now = size(left).max(size(right));
        let [newest, ..] = &mut self.loudest;
        *newest = newest.max(now);
        let loud = self.loudest.into_iter().fold(0.0, f32::max);
        // These two often stay the same for long, and take the most work.
        if loud != self.loud {
            self.loud = loud;
            self.want = how_loud(loud);
        }
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            self.left = self.part;
            self.loudest.rotate_right(1);
            let [newest, ..] = &mut self.loudest;
            *newest = 0.0;
        }
        let down_db = self.most.next_sample() * self.turn.next(self.want.into()) as f32;
        if down_db != self.down_db {
            self.down_db = down_db;
            self.gain = (down_db * (-std::f32::consts::LOG2_10 / 20.0)).exp2();
        }
        self.reading.level = self.reading.level.max(now);
        self.reading.down_db = self.reading.down_db.max(down_db);
        self.gain
    }

    /// What it heard and did since the last call.
    pub(crate) fn take_reading(&mut self) -> Reading {
        std::mem::take(&mut self.reading)
    }
}

/// How much a sound of this size counts as playing, from 0 to 1.
fn how_loud(size: f32) -> f32 {
    if size <= QUIET {
        0.0
    } else if size >= LOUD {
        1.0
    } else {
        (20.0 * size.log10() - QUIET_DB) / (LOUD_DB - QUIET_DB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATES: [f64; 4] = [44_100.0, 48_000.0, 96_000.0, 192_000.0];

    fn ready(rate: f64, most_db: f32, return_ms: f32) -> MakeWay {
        let mut way = MakeWay::new(rate);
        way.follow(most_db, return_ms, true);
        way
    }

    /// How far it is turned down after each of these samples, in dB.
    fn down(way: &mut MakeWay, sound: impl Iterator<Item = f32>) -> Vec<f32> {
        sound
            .map(|sample| -20.0 * way.next([sample, 0.0]).log10())
            .collect()
    }

    fn tone(size: f32, hertz: f64, rate: f64, seconds: f64) -> impl Iterator<Item = f32> {
        let turn = hertz / rate * std::f64::consts::TAU;
        (0..(seconds * rate) as usize).map(move |i| size * (i as f64 * turn).sin() as f32)
    }

    fn silence(rate: f64, seconds: f64) -> impl Iterator<Item = f32> {
        std::iter::repeat_n(0.0, (seconds * rate) as usize)
    }

    #[test]
    fn at_0_nothing_is_turned_down() {
        let mut way = ready(48_000.0, 0.0, 50.0);
        assert!(tone(1.0, 100.0, 48_000.0, 0.1).all(|sample| way.next([sample; 2]) == 1.0));
        assert_eq!(way.take_reading(), Reading::default());
    }

    #[test]
    fn a_steady_tone_does_not_pump() {
        for rate in RATES {
            for hertz in [20.0, 27.5, 55.0, 440.0, 5_000.0] {
                // The first two only count partly.
                for size in [0.006, 0.015, 0.1, 1.0] {
                    let all = down(&mut ready(rate, 24.0, 50.0), tone(size, hertz, rate, 1.0));
                    let settled = &all[all.len() / 2..];
                    let least = settled.iter().copied().fold(f32::INFINITY, f32::min);
                    let most = settled.iter().copied().fold(0.0, f32::max);
                    assert!(
                        most > 1.0 && most - least <= 0.5,
                        "{hertz} Hz of {size} at {rate}: {least} to {most} dB"
                    );
                }
            }
        }
    }

    #[test]
    fn it_goes_as_far_as_the_dial_says_and_back_in_the_time_of_return() {
        for rate in RATES {
            for most in [6.0, 24.0] {
                for return_ms in [50.0, 300.0, 1_000.0] {
                    let mut way = ready(rate, most, return_ms);
                    let all = down(&mut way, tone(0.5, 200.0, rate, 0.2));
                    // Soon enough for the start of a word.
                    assert!(all[(0.04 * rate) as usize] > 0.9 * most);
                    assert!(all.iter().all(|down| *down <= most + 0.001));
                    assert!(all.last().is_some_and(|down| *down > 0.99 * most));

                    let all = down(&mut way, silence(rate, 4.0));
                    let back = all.iter().position(|down| *down <= 0.05 * most);
                    let ms = back.expect("it comes back") as f64 / rate * 1_000.0;
                    // It waits a little before it lets go.
                    let late = ms - f64::from(return_ms);
                    assert!(
                        (0.0..45.0).contains(&late),
                        "{return_ms} ms at {rate}: {ms}"
                    );
                    assert!(all.last().is_some_and(|down| *down < 0.001 * most));
                }
            }
        }
    }

    #[test]
    fn quiet_noise_between_words_does_not_hold_it_down() {
        let mut way = ready(48_000.0, 24.0, 300.0);
        assert!(tone(0.003, 100.0, 48_000.0, 0.5).all(|sample| way.next([sample; 2]) == 1.0));
    }

    #[test]
    fn it_tells_how_far_it_went() {
        let mut way = ready(48_000.0, 12.0, 300.0);
        down(&mut way, tone(0.5, 100.0, 48_000.0, 0.5));
        let reading = way.take_reading();
        assert!((reading.level - 0.5).abs() < 0.001);
        assert!((reading.down_db - 12.0).abs() < 0.1, "{reading:?}");
        assert_eq!(way.take_reading(), Reading::default());
    }
}
