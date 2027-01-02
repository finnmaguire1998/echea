//! A date and time as text.

use std::time::SystemTime;

/// The date and time in the Mac's own time zone and style, such as "31 Dec 2026 at 23:59:05".
/// Other systems get the time in UTC, such as "2026-12-31 23:59:05 UTC".
pub fn text(time: SystemTime) -> String {
    let since = time.duration_since(SystemTime::UNIX_EPOCH);
    let seconds = since.map_or(0, |since| since.as_secs());
    system::text(seconds)
}

/// The time of day alone, such as "22:41". Other systems get it in UTC.
pub fn clock(time: SystemTime) -> String {
    let since = time.duration_since(SystemTime::UNIX_EPOCH);
    let seconds = since.map_or(0, |since| since.as_secs());
    system::clock(seconds)
}

#[cfg(target_os = "macos")]
mod system {
    use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};

    pub fn text(seconds: u64) -> String {
        // SAFETY: Makes a date from a number, and has no other effect.
        let date = unsafe { NSDate::dateWithTimeIntervalSince1970(seconds as f64) };
        // SAFETY: The date is valid, and the styles are ones that the system defines.
        let text = unsafe {
            NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
                &date,
                NSDateFormatterStyle::NSDateFormatterMediumStyle,
                NSDateFormatterStyle::NSDateFormatterMediumStyle,
            )
        };
        text.to_string()
    }

    pub fn clock(seconds: u64) -> String {
        // SAFETY: As in `text`.
        let date = unsafe { NSDate::dateWithTimeIntervalSince1970(seconds as f64) };
        // SAFETY: As in `text`.
        let text = unsafe {
            NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
                &date,
                NSDateFormatterStyle::NSDateFormatterNoStyle,
                NSDateFormatterStyle::NSDateFormatterShortStyle,
            )
        };
        text.to_string()
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    pub fn clock(seconds: u64) -> String {
        format!("{:02}:{:02}", seconds / 3_600 % 24, seconds / 60 % 60)
    }

    pub fn text(seconds: u64) -> String {
        let (day, second) = (seconds / 86_400, seconds % 86_400);
        // Counted from 1 March of the year 0, so that a leap day ends each year. This is Howard
        // Hinnant's `civil_from_days`.
        let day = day + 719_468;
        let era = day / 146_097;
        let of_era = day % 146_097;
        let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let month = (5 * of_year + 2) / 153;
        let date = of_year - (153 * month + 2) / 5 + 1;
        let month = if month < 10 { month + 3 } else { month - 9 };
        let year = year + era * 400 + u64::from(month <= 2);
        format!(
            "{year}-{month:02}-{date:02} {:02}:{:02}:{:02} UTC",
            second / 3_600,
            second / 60 % 60,
            second % 60
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_clock_shows_hours_and_minutes() {
        let shown = clock(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_761_599));
        if cfg!(target_os = "macos") {
            assert!(shown.contains(':'), "{shown}");
        } else {
            assert_eq!(shown, "23:59");
        }
    }

    #[test]
    fn a_time_has_its_date_and_its_second() {
        let at = |seconds| text(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
        // The last second of 2026, and a leap day.
        let (end, leap) = (at(1_798_761_599), at(1_709_208_000));
        if cfg!(target_os = "macos") {
            // The style and time zone are the Mac's own.
            assert_ne!(end, leap);
            assert!(end.contains("202"), "{end}");
        } else {
            assert_eq!(end, "2026-12-31 23:59:59 UTC");
            assert_eq!(leap, "2024-02-29 12:00:00 UTC");
            assert_eq!(at(0), "1970-01-01 00:00:00 UTC");
        }
    }
}
