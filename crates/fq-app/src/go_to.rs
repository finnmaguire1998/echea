//! Typing where to go in the song. This reads what was typed and says times, and knows
//! nothing about the screen.

use fq_model::Song;
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, Tempo, bar_start};

pub const NOT_A_PLACE: &str = "Type a bar such as 17 or 17.3.2, or a time such as 1:05.";
pub const BEFORE_THE_START: &str = "The song starts at bar 1.";
pub const TOO_FAR: &str = "A song can only be 1,000 bars long.";

/// The place that was typed, in ticks, or why there is none. It is a bar, bar.beat or
/// bar.beat.sixteenth, each counted from 1, or a time as minutes:seconds.
pub fn read(typed: &str, tempo: Tempo) -> Result<i64, &'static str> {
    let typed = typed.trim();
    if let Some(after) = typed.strip_prefix('-') {
        // A minus sign in front of a place is a place before the start.
        let is_place = read(after, tempo) != Err(NOT_A_PLACE);
        return Err(if is_place {
            BEFORE_THE_START
        } else {
            NOT_A_PLACE
        });
    }
    let place = match typed.split_once(':') {
        Some((minutes, seconds)) => time(minutes, seconds, tempo)?,
        None => bars(typed)?,
    };
    (place < Song::LONGEST).then_some(place).ok_or(TOO_FAR)
}

/// A number written only in digits. One too long to hold is as large as can be.
fn number(digits: &str) -> Result<i64, &'static str> {
    let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    is_number
        .then(|| digits.parse().unwrap_or(i64::MAX))
        .ok_or(NOT_A_PLACE)
}

/// A bar, bar.beat or bar.beat.sixteenth.
fn bars(typed: &str) -> Result<i64, &'static str> {
    let mut parts = typed.split('.');
    let bar = number(parts.next().unwrap_or_default())?;
    let in_bar = |part: Option<&str>| match part {
        None => Ok(0),
        Some(part) => match number(part)? {
            count @ 1..=4 => Ok(count - 1),
            _ => Err(NOT_A_PLACE),
        },
    };
    let beat = in_bar(parts.next())?;
    let sixteenth = in_bar(parts.next())?;
    if parts.next().is_some() {
        return Err(NOT_A_PLACE);
    }
    if bar == 0 {
        return Err(BEFORE_THE_START);
    }
    if bar > Song::LONGEST / bar_start(1) {
        return Err(TOO_FAR);
    }
    Ok(bar_start(bar - 1) + beat * TICKS_PER_QUARTER + sixteenth * TICKS_PER_SIXTEENTH)
}

/// Minutes, and seconds below 60 that may have up to three decimals.
fn time(minutes: &str, seconds: &str, tempo: Tempo) -> Result<i64, &'static str> {
    let minutes = number(minutes)?;
    let (whole, decimals) = match seconds.split_once('.') {
        Some((whole, decimals)) => (whole, Some(decimals)),
        None => (seconds, None),
    };
    let fits = |part: &str, most: usize| part.len() <= most;
    if !fits(whole, 2) || number(whole)? >= 60 {
        return Err(NOT_A_PLACE);
    }
    if let Some(decimals) = decimals {
        number(decimals)?;
        if !fits(decimals, 3) {
            return Err(NOT_A_PLACE);
        }
    }
    let seconds: f64 = seconds.parse().map_err(|_| NOT_A_PLACE)?;
    // As a float, so that any number of minutes is only too far.
    Ok(tempo.ticks(minutes as f64 * 60.0 + seconds))
}

/// A time in minutes and whole seconds, such as "1:05".
pub fn clock(ticks: i64, tempo: Tempo) -> String {
    // A place typed as a whole second must not show as the one before.
    let seconds = (tempo.seconds(ticks) + 1e-6).floor() as i64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEAT: i64 = TICKS_PER_QUARTER;

    fn at(bpm: f64) -> Tempo {
        Tempo::new(bpm).unwrap()
    }

    #[test]
    fn a_bar_beat_and_sixteenth_count_from_one() {
        let sixteenth = TICKS_PER_SIXTEENTH;
        for (typed, place) in [
            ("1", 0),
            ("17", bar_start(16)),
            (" 17 ", bar_start(16)),
            ("17.3", bar_start(16) + 2 * BEAT),
            ("17.3.2", bar_start(16) + 2 * BEAT + sixteenth),
            ("1.4.4", bar_start(1) - sixteenth),
            ("1000.4.4", Song::LONGEST - sixteenth),
        ] {
            assert_eq!(read(typed, at(120.0)), Ok(place), "{typed}");
        }
    }

    #[test]
    fn a_time_goes_by_the_tempo() {
        for (typed, bpm, place) in [
            ("0:00", 120.0, 0),
            ("0:32", 120.0, bar_start(16)),
            ("1:05.5", 120.0, 131 * BEAT),
            ("0:32", 60.0, bar_start(8)),
            ("10:00", 60.0, 600 * BEAT),
            ("0:5", 60.0, 5 * BEAT),
        ] {
            assert_eq!(read(typed, at(bpm)), Ok(place), "{typed} at {bpm}");
        }
    }

    #[test]
    fn wrong_input_says_why() {
        for typed in [
            "", "x", "17.", ".3", "17.0", "17.5", "17.1.0", "17.1.5", "1.1.1.1", "+1", "1,5",
            "1 2", "1:60", "1:", ":30", "1:2:3", "1:005", "1:05.", "0:01.x", "1e3",
        ] {
            assert_eq!(read(typed, at(120.0)), Err(NOT_A_PLACE), "{typed}");
        }
        for typed in ["0", "-1", "0.3", "-0:05"] {
            assert_eq!(read(typed, at(120.0)), Err(BEFORE_THE_START), "{typed}");
        }
        // Bar 1001 is where the longest song ends.
        for typed in ["1001", "99999999999999999999", "99999:00", "33:20"] {
            assert_eq!(read(typed, at(120.0)), Err(TOO_FAR), "{typed}");
        }
    }

    #[test]
    fn times_show_minutes_and_whole_seconds() {
        for (ticks, bpm, shown) in [
            (0, 120.0, "0:00"),
            (bar_start(16), 120.0, "0:32"),
            (131 * BEAT, 120.0, "1:05"),
            (bar_start(1) - 1, 120.0, "0:01"),
            (Song::LONGEST, 20.0, "200:00"),
        ] {
            assert_eq!(clock(ticks, at(bpm)), shown);
        }
        // What was typed is what shows.
        let tempo = at(97.0);
        for (typed, shown) in [("0:07", "0:07"), ("2:41", "2:41")] {
            assert_eq!(clock(read(typed, tempo).unwrap(), tempo), shown);
        }
    }
}
