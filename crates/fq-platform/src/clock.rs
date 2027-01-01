//! The clock that sound, MIDI and input times share, so that they can be compared.

#[cfg(target_os = "macos")]
use crate::macos::thread::HostClock;

/// An event older than this did not just happen.
const MOST_NANOS_AGO: u64 = 1_000_000_000;

/// Now, in nanoseconds on the clock that audio and MIDI times use.
pub fn now_nanos() -> u64 {
    #[cfg(target_os = "macos")]
    {
        let clock = HostClock::new();
        clock.to_nanos(clock.now())
    }
    // Counts from the first call.
    #[cfg(not(target_os = "macos"))]
    {
        use std::{sync::OnceLock, time::Instant};
        static START: OnceLock<Instant> = OnceLock::new();
        let nanos = START.get_or_init(Instant::now).elapsed().as_nanos();
        u64::try_from(nanos).unwrap_or(u64::MAX)
    }
}

/// When the input now being handled happened. This is earlier than [`now_nanos`] if the
/// window was busy. Without a believable time from the system, it is `now_nanos`. Main
/// thread only.
pub fn input_nanos() -> u64 {
    let now = now_nanos();
    event_seconds().map_or(now, |seconds| believe(now, seconds))
}

/// This time if it is between 0 and 1 second ago, and now if not. Real-time safe.
pub fn recent(nanos: u64) -> u64 {
    keep_recent(now_nanos(), nanos)
}

/// `nanos` if it is at most [`MOST_NANOS_AGO`] before `now`, and `now` if not.
fn keep_recent(now: u64, nanos: u64) -> u64 {
    match now.checked_sub(nanos) {
        Some(ago) if ago <= MOST_NANOS_AGO => nanos,
        _ => now,
    }
}

/// When the event being handled happened, in seconds on the same clock.
#[cfg(target_os = "macos")]
fn event_seconds() -> Option<f64> {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::MainThreadMarker;

    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    let event = app.currentEvent()?;
    // SAFETY: this only reads a number, which every kind of event has.
    Some(unsafe { event.timestamp() })
}

#[cfg(not(target_os = "macos"))]
fn event_seconds() -> Option<f64> {
    None
}

/// The time of an event in nanoseconds, or `now` if the event cannot be the one that is
/// being handled.
fn believe(now: u64, event_seconds: f64) -> u64 {
    // This gives 0 for a negative number, and for one that is not a number.
    keep_recent(now, (event_seconds * 1e9) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_recent_event_is_believed() {
        const NOW: u64 = 5_000_000_000_000;
        assert_eq!(believe(NOW, 5_000.0), NOW);
        assert_eq!(believe(NOW, 4_999.5), NOW - 500_000_000);
        assert_eq!(believe(NOW, 4_998.0), NOW);
        assert_eq!(believe(NOW, 5_000.5), NOW);
        for nonsense in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(believe(NOW, nonsense), NOW);
        }
    }

    #[test]
    fn only_a_recent_time_is_kept() {
        const NOW: u64 = 5_000_000_000_000;
        const SECOND: u64 = 1_000_000_000;
        for (nanos, expected) in [
            (NOW, NOW),
            (NOW - SECOND / 2, NOW - SECOND / 2),
            (NOW - SECOND, NOW - SECOND),
            (NOW - SECOND - 1, NOW),
            (NOW - 2 * SECOND, NOW),
            (0, NOW),
            (NOW + 1, NOW),
            (u64::MAX, NOW),
        ] {
            assert_eq!(keep_recent(NOW, nanos), expected, "{nanos}");
        }
    }

    #[test]
    fn a_recent_time_is_on_this_clock() {
        let before = now_nanos();
        assert_eq!(recent(before), before);
        let kept = recent(u64::MAX);
        assert!((before..=now_nanos()).contains(&kept));
    }

    #[test]
    fn the_clock_goes_forward() {
        let before = now_nanos();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let input = input_nanos();
        assert!(input >= before + 2_000_000);
        assert!(input <= now_nanos());
    }
}
