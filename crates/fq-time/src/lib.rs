//! Musical time, measured in whole ticks so that it is always exact.

#![forbid(unsafe_code)]

pub mod grid;

/// Divides exactly into triplets, quintuplets, septuplets and 1/1024 notes.
pub const TICKS_PER_QUARTER: i64 = 80_640;
/// A sixteenth note.
pub const TICKS_PER_SIXTEENTH: i64 = TICKS_PER_QUARTER / 4;

/// Every song is in 4/4 for now. Only this crate may assume so.
const TICKS_PER_BAR: i64 = 4 * TICKS_PER_QUARTER;

/// The bar that a tick is in, counted from 0.
pub fn bar_at(tick: i64) -> i64 {
    tick.div_euclid(TICKS_PER_BAR)
}

/// The first tick of a bar.
pub fn bar_start(bar: i64) -> i64 {
    bar * TICKS_PER_BAR
}

/// A speed in quarter notes per minute, always within [`Tempo::MIN`] and
/// [`Tempo::MAX`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tempo(f64);

impl Tempo {
    pub const MIN: f64 = 20.0;
    pub const MAX: f64 = 300.0;

    /// `None` if the speed is out of range or not a number.
    pub fn new(bpm: f64) -> Option<Self> {
        (Self::MIN..=Self::MAX).contains(&bpm).then_some(Self(bpm))
    }

    pub fn bpm(self) -> f64 {
        self.0
    }

    /// How many samples one tick lasts, usually less than one.
    pub fn samples_per_tick(self, sample_rate: f64) -> f64 {
        sample_rate * 60.0 / (self.0 * TICKS_PER_QUARTER as f64)
    }

    /// How long a stretch of this many ticks lasts.
    pub fn seconds(self, ticks: i64) -> f64 {
        ticks as f64 * 60.0 / (self.0 * TICKS_PER_QUARTER as f64)
    }

    /// The first tick that is this many seconds or more from the start.
    pub fn ticks(self, seconds: f64) -> i64 {
        let ticks = seconds * self.0 * TICKS_PER_QUARTER as f64 / 60.0;
        // A whole number of ticks can come out a hair above itself.
        (ticks - 1e-3).ceil() as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_note_lengths_are_whole_ticks() {
        for parts in [3, 5, 7, 256] {
            assert_eq!(TICKS_PER_QUARTER % parts, 0, "{parts}");
        }
        assert_eq!(TICKS_PER_SIXTEENTH * 4, TICKS_PER_QUARTER);
    }

    #[test]
    fn a_tempo_is_always_usable() {
        assert_eq!(Tempo::new(120.0).unwrap().bpm(), 120.0);
        assert!(Tempo::new(Tempo::MIN).is_some());
        assert!(Tempo::new(Tempo::MAX).is_some());
        for bpm in [0.0, -120.0, 19.9, 300.1, f64::NAN, f64::INFINITY] {
            assert_eq!(Tempo::new(bpm), None, "{bpm}");
        }
    }

    #[test]
    fn ticks_convert_to_samples() {
        let quarter = |bpm, rate| {
            let tempo = Tempo::new(bpm).unwrap();
            tempo.samples_per_tick(rate) * TICKS_PER_QUARTER as f64
        };
        assert!((quarter(120.0, 48_000.0) - 24_000.0).abs() < 1e-6);
        assert!((quarter(60.0, 44_100.0) - 44_100.0).abs() < 1e-6);
    }

    #[test]
    fn ticks_and_seconds_go_both_ways() {
        let tempo = Tempo::new(120.0).unwrap();
        assert_eq!(tempo.seconds(bar_start(16)), 32.0);
        assert_eq!(tempo.ticks(32.0), bar_start(16));
        assert_eq!(tempo.ticks(0.0), 0);
        // Never before the time that was asked for, so that it reads back as that.
        for bpm in [20.0, 97.0, 133.33, 300.0] {
            let tempo = Tempo::new(bpm).unwrap();
            for seconds in 0..600 {
                let seconds = f64::from(seconds);
                let back = tempo.seconds(tempo.ticks(seconds));
                assert!(
                    back >= seconds - 1e-9 && back - seconds < 1e-4,
                    "{bpm} {seconds} {back}"
                );
            }
        }
    }

    #[test]
    fn a_bar_line_belongs_to_the_bar_after_it() {
        let bar = 4 * TICKS_PER_QUARTER;
        assert_eq!(
            [bar_start(0), bar_start(1), bar_start(3)],
            [0, bar, 3 * bar]
        );
        assert_eq!([bar_at(0), bar_at(bar - 1), bar_at(bar)], [0, 0, 1]);
        assert_eq!(bar_at(bar + 1), 1);
        assert_eq!([bar_at(-1), bar_start(-1)], [-1, -bar]);
        for bar in 0..10_000 {
            assert_eq!(bar_at(bar_start(bar)), bar);
            assert_eq!(bar_at(bar_start(bar + 1) - 1), bar);
        }
    }
}
