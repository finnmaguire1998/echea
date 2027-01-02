//! A note's start, length, pitch and loudness as they are typed and shown. This knows nothing
//! about the screen or the song.

use fq_model::{Key, MIDI_MAX};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_at, bar_start};
use fq_ui::piano::name;

/// A start as bar, beat and step, each counted from 1. A step is a sixteenth.
pub fn start_text(tick: i64) -> String {
    let bar = bar_at(tick);
    let into = tick - bar_start(bar);
    let beat = into / TICKS_PER_QUARTER;
    let step = steps_text(into % TICKS_PER_QUARTER + TICKS_PER_SIXTEENTH);
    format!("{}.{}.{step}", bar + 1, beat + 1)
}

/// A number of sixteenths, with up to two decimals if it is not whole.
pub fn steps_text(ticks: i64) -> String {
    let steps = ticks as f64 / TICKS_PER_SIXTEENTH as f64;
    let text = format!("{steps:.2}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

/// A number of sixteenths, as ticks. `None` if it is no number, or below 0.
fn ticks(steps: &str) -> Option<i64> {
    let digits = steps.chars().all(|c| c.is_ascii_digit() || c == '.');
    let steps: f64 = steps.parse().ok().filter(|_| digits)?;
    (steps < 1e9).then(|| (steps * TICKS_PER_SIXTEENTH as f64).round() as i64)
}

/// A place typed as "bar", "bar.beat" or "bar.beat.step", as a tick.
pub fn parse_start(typed: &str) -> Option<i64> {
    let mut parts = typed.trim().splitn(3, '.');
    let whole = |part: &str| {
        let digits = part.chars().all(|c| c.is_ascii_digit());
        let number: i64 = part.parse().ok().filter(|_| digits)?;
        (1..1_000_000).contains(&number).then_some(number)
    };
    let bar = whole(parts.next()?)?;
    let beat = parts.next().map_or(Some(1), whole)?;
    let step = parts.next().map_or(Some(TICKS_PER_SIXTEENTH), ticks)?;
    let into = step - TICKS_PER_SIXTEENTH;
    let is_inside = beat <= 4 && (0..TICKS_PER_QUARTER).contains(&into);
    is_inside.then(|| bar_start(bar - 1) + (beat - 1) * TICKS_PER_QUARTER + into)
}

/// A length in sixteenths, as ticks, which are more than none.
pub fn parse_length(typed: &str) -> Option<i64> {
    ticks(typed.trim()).filter(|ticks| *ticks > 0)
}

/// A pitch's name and octave, such as C♯3, spelled as the key spells it.
pub fn pitch_text(pitch: u8, key: Option<Key>) -> String {
    let Some(key) = key else { return name(pitch) };
    let note = key.note_name(pitch);
    // B♯ and C♭ are in the octave of their letter.
    let bent = match note.chars().nth(1) {
        Some('♯') => 1,
        Some('♭') => -1,
        _ => 0,
    };
    let octave = (i32::from(pitch) - bent).div_euclid(12) - 1;
    format!("{note}{octave}")
}

/// What was typed for a pitch or a loudness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    /// Every chosen note gets this.
    Same(u8),
    /// Each changes by this much.
    By(i32),
}

/// `+5` or `-5`.
fn change(typed: &str) -> Option<i32> {
    let signed = typed.starts_with(['+', '-']);
    let digits = typed.get(1..)?.chars().all(|c| c.is_ascii_digit());
    let by: i32 = typed.parse().ok().filter(|_| signed && digits)?;
    (by.unsigned_abs() < 1_000).then_some(by)
}

fn number(typed: &str) -> Option<u8> {
    let digits = typed.chars().all(|c| c.is_ascii_digit());
    typed.parse().ok().filter(|n| digits && *n <= MIDI_MAX)
}

/// A name such as C#3 or Db3, as a pitch.
fn named(typed: &str) -> Option<u8> {
    let mut rest = typed.chars();
    let letter = rest.next()?.to_ascii_uppercase();
    let natural = "C D EF G A B".find(letter).filter(|_| letter != ' ')?;
    let rest = rest.as_str();
    let (bent, octave) = match rest.chars().next()? {
        c @ ('#' | '♯') => (1, &rest[c.len_utf8()..]),
        c @ ('b' | '♭') => (-1, &rest[c.len_utf8()..]),
        _ => (0, rest),
    };
    let octave: i8 = octave.parse().ok()?;
    let pitch = (i32::from(octave) + 1) * 12 + natural as i32 + bent;
    u8::try_from(pitch).ok().filter(|pitch| *pitch <= MIDI_MAX)
}

pub fn parse_pitch(typed: &str) -> Option<Typed> {
    let typed = typed.trim();
    let same = number(typed).or_else(|| named(typed)).map(Typed::Same);
    same.or_else(|| change(typed).map(Typed::By))
}

/// A loudness from 1 to 127, or a change.
pub fn parse_loudness(typed: &str) -> Option<Typed> {
    let typed = typed.trim();
    let same = number(typed).filter(|loud| *loud > 0).map(Typed::Same);
    same.or_else(|| change(typed).map(Typed::By))
}

#[cfg(test)]
mod tests {
    use fq_model::Scale;

    use super::*;

    const STEP: i64 = TICKS_PER_SIXTEENTH;

    #[test]
    fn a_start_is_shown_and_typed_as_bar_beat_and_step() {
        for (tick, text) in [
            (0, "1.1.1"),
            (5 * STEP, "1.2.2"),
            (35 * STEP, "3.1.4"),
            (STEP / 2, "1.1.1.5"),
        ] {
            assert_eq!(start_text(tick), text);
            assert_eq!(parse_start(text), Some(tick));
        }
        assert_eq!(parse_start("2"), Some(16 * STEP));
        assert_eq!(parse_start(" 2.3 "), Some(24 * STEP));
        for wrong in ["", "0", "1.5", "1.1.5", "1.1.0", "a", "-1", "1..1", "+1"] {
            assert_eq!(parse_start(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_length_is_a_number_of_steps() {
        assert_eq!(steps_text(4 * STEP), "4");
        assert_eq!(steps_text(STEP * 3 / 2), "1.5");
        assert_eq!(parse_length("0.5"), Some(STEP / 2));
        assert_eq!(parse_length("16"), Some(16 * STEP));
        for wrong in ["", "0", "-1", "x", "1e3", "inf"] {
            assert_eq!(parse_length(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_pitch_is_a_name_a_number_or_a_change() {
        for typed in ["C#3", "c♯3", "Db3", "D♭3", "49"] {
            assert_eq!(parse_pitch(typed), Some(Typed::Same(49)), "{typed}");
        }
        assert_eq!(parse_pitch("C-1"), Some(Typed::Same(0)));
        assert_eq!(parse_pitch("b3"), Some(Typed::Same(59)));
        assert_eq!(parse_pitch("bb3"), Some(Typed::Same(58)));
        assert_eq!(parse_pitch("G9"), Some(Typed::Same(127)));
        assert_eq!(parse_pitch("+5"), Some(Typed::By(5)));
        assert_eq!(parse_pitch("-12"), Some(Typed::By(-12)));
        for wrong in ["", "H3", " 3#", "C", "128", "G#9", "+", "5+", "+-5"] {
            assert_eq!(parse_pitch(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_loudness_is_from_1_to_127_or_a_change() {
        assert_eq!(parse_loudness("90"), Some(Typed::Same(90)));
        assert_eq!(parse_loudness("-5"), Some(Typed::By(-5)));
        for wrong in ["0", "128", "loud", ""] {
            assert_eq!(parse_loudness(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_name_is_spelled_as_the_key_spells_it() {
        assert_eq!(pitch_text(60, None), "C4");
        let flat = Key::new(5, Scale::Major);
        assert_eq!(pitch_text(70, Some(flat)), "B♭4");
        for root in 0..12 {
            for scale in Scale::ALL {
                for pitch in 0..=MIDI_MAX {
                    let text = pitch_text(pitch, Some(Key::new(root, scale)));
                    assert_eq!(parse_pitch(&text), Some(Typed::Same(pitch)), "{text}");
                }
            }
        }
    }
}
