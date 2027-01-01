//! Decides when to start each frame while the song plays.
//!
//! Drawing waits until the display can take a frame. The app cannot hear keys while it
//! waits, so it sleeps for most of that time instead, and starts drawing just before.

use std::time::Duration;

/// How long each frame should wait for the display. This leaves room for a slow one.
const SPARE: Duration = Duration::from_millis(4);
/// For a screen that does not say how often it draws. Too short is safe: frames
/// then only wait for longer.
const SHORTEST_FRAME: Duration = Duration::from_micros(8_333);

/// How long after the display was last ready to start on the next frame.
/// `preparing` is how long the last frame took before it asked the display, and `frame`
/// is how long the screen shows each one, if it says.
///
/// This keeps nothing from one frame to the next. Adjusting the time a little with each
/// frame can get stuck drawing only every second one.
pub fn pause(preparing: Duration, frame: Option<Duration>) -> Duration {
    let frame = frame.unwrap_or(SHORTEST_FRAME);
    frame.saturating_sub(SPARE).saturating_sub(preparing)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAMES: usize = 600;
    const AT_60_HZ: f64 = 1_000.0 / 60.0;

    /// Draws this many frames on a pretend display, which only takes one at fixed times.
    /// Returns how long each waited, in milliseconds, and how many screen frames were
    /// missed. `work` gives the time each frame needs before and after it waits. `told`
    /// is how long the screen says that it shows each one.
    fn play(
        frame_ms: f64,
        told: Option<f64>,
        frames: usize,
        work: impl Fn(usize) -> (f64, f64),
    ) -> (Vec<f64>, usize) {
        let ms = |ms: f64| Duration::from_secs_f64(ms / 1_000.0);
        let (mut now, mut shown, mut missed) = (0.0, -frame_ms, 0);
        let waits = (0..frames)
            .map(|n| {
                let (before, after) = work(n);
                let asked: f64 = now + before;
                let next = ((asked / frame_ms - 1e-9).ceil() * frame_ms).max(shown + frame_ms);
                if n > 0 {
                    missed += ((next - shown) / frame_ms).round() as usize - 1;
                }
                shown = next;
                let rest = pause(ms(before), told.map(ms)).as_secs_f64() * 1_000.0;
                now = next + rest.max(after);
                next - asked
            })
            .collect();
        (waits, missed)
    }

    fn quick(_: usize) -> (f64, f64) {
        (0.5, 0.5)
    }

    #[test]
    fn every_frame_waits_briefly_at_any_rate() {
        for rate in [30.0, 60.0, 120.0] {
            let frame = 1_000.0 / rate;
            let (waits, missed) = play(frame, Some(frame), FRAMES, quick);
            for wait in &waits[1..] {
                assert!((wait - 4.0).abs() < 0.01, "{wait} ms at {rate} Hz");
            }
            assert_eq!(missed, 0, "at {rate} Hz");
        }
    }

    #[test]
    fn a_screen_that_does_not_say_its_rate_misses_nothing() {
        let (waits, missed) = play(AT_60_HZ, None, FRAMES, quick);
        assert_eq!(missed, 0);
        // It still waits for less time than without a pause.
        assert!(waits[1..].iter().all(|wait| *wait < 13.0));
    }

    #[test]
    fn frames_that_become_slower_miss_at_most_one() {
        let slower = |n| (if n < FRAMES / 2 { 0.5 } else { 6.0 }, 0.5);
        let (_, missed) = play(AT_60_HZ, Some(AT_60_HZ), FRAMES, slower);
        assert!(missed <= 1, "missed {missed}");
    }

    #[test]
    fn one_very_slow_frame_does_not_affect_later_ones() {
        let hitch = |n| (0.5, if n == 300 { 40.0 } else { 0.5 });
        let missed = |frames| play(AT_60_HZ, Some(AT_60_HZ), frames, hitch).1;
        assert_eq!(missed(301), 0);
        // The frame after it is late, and none after that.
        assert!(missed(302) > 0);
        assert_eq!(missed(302), missed(FRAMES));
    }

    #[test]
    fn a_frame_that_needs_all_the_time_starts_at_once() {
        let frame = Some(Duration::from_millis(8));
        assert_eq!(pause(Duration::from_millis(1), frame).as_millis(), 3);
        assert_eq!(pause(Duration::from_millis(4), frame), Duration::ZERO);
        assert_eq!(pause(Duration::from_secs(1), frame), Duration::ZERO);
        assert_eq!(pause(Duration::ZERO, Some(Duration::ZERO)), Duration::ZERO);
    }
}
