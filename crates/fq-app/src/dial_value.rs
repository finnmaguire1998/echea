//! A dial's value as text, for the clipboard: written so that other apps can read it, and
//! read back with or without its unit.

use crate::piano_roll;

/// What a dial's number means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hertz,
    Milliseconds,
    Seconds,
    Decibels,
    Percent,
    Bits,
    Cents,
    Semitones,
    Octaves,
    /// Left is below 0 and right is above it.
    Pan,
    /// The number of a key, shown as its name.
    Note,
    Plain,
}

impl Kind {
    /// The kind of a number with this unit.
    pub fn of_unit(unit: &str) -> Self {
        match unit.trim() {
            "Hz" => Self::Hertz,
            "ms" => Self::Milliseconds,
            "s" => Self::Seconds,
            "dB" => Self::Decibels,
            "%" => Self::Percent,
            "bits" => Self::Bits,
            "cents" => Self::Cents,
            "semitones" => Self::Semitones,
            "oct" | "octaves" => Self::Octaves,
            _ => Self::Plain,
        }
    }

    /// Why a value of another kind cannot be pasted here.
    fn refusal(self) -> &'static str {
        match self {
            Self::Hertz => "This dial is in hertz",
            Self::Milliseconds | Self::Seconds => "This dial is a length of time",
            Self::Decibels => "This dial is in decibels",
            Self::Percent => "This dial is in per cent",
            Self::Bits => "This dial is in bits",
            Self::Cents => "This dial is in cents",
            Self::Semitones => "This dial is in semitones",
            Self::Octaves => "This dial is in octaves",
            Self::Pan => "This dial is for left and right",
            Self::Note => "This dial is a note",
            Self::Plain => "This dial is a plain number",
        }
    }

    fn is_time(self) -> bool {
        matches!(self, Self::Milliseconds | Self::Seconds)
    }
}

/// Why there is nothing to paste.
pub const NOTHING: &str = "There is no value to paste";

/// The exact value with its unit, such as "850 Hz".
pub fn write(value: f64, kind: Kind) -> String {
    // A song keeps this much of a number.
    let value = value as f32;
    let unit = match kind {
        Kind::Hertz => " Hz",
        Kind::Milliseconds => " ms",
        Kind::Seconds => " s",
        Kind::Decibels => " dB",
        Kind::Percent => " %",
        Kind::Bits => " bits",
        Kind::Cents => " cents",
        Kind::Semitones => " semitones",
        Kind::Octaves => " octaves",
        Kind::Plain => "",
        Kind::Note => return piano_roll::name(value.round().clamp(0.0, 127.0) as u8),
        Kind::Pan if value < 0.0 => return format!("Left {}", -value),
        Kind::Pan if value > 0.0 => return format!("Right {value}"),
        Kind::Pan => return "Middle".into(),
    };
    format!("{value}{unit}")
}

/// The value that this text gives a dial of this kind, or why it gives none. It may be
/// beyond the dial's ends.
pub fn read(text: &str, kind: Kind) -> Result<f64, &'static str> {
    let text = text.trim().replace('−', "-");
    let lower = text.to_lowercase();
    match (lower.as_str(), kind) {
        // What dials say at their ends.
        ("off", Kind::Decibels) => return Ok(f64::NEG_INFINITY),
        ("full", Kind::Hertz) => return Ok(f64::INFINITY),
        ("middle", Kind::Pan) => return Ok(0.0),
        _ => {}
    }
    if kind == Kind::Pan {
        for (side, sign) in [("left ", -1.0), ("right ", 1.0)] {
            if let Some(number) = lower.strip_prefix(side) {
                return number_of(number).map(|n| sign * n).ok_or(NOTHING);
            }
        }
    }
    if let Some(note) = (0..=127).find(|note| piano_roll::name(*note).to_lowercase() == lower) {
        return match kind {
            Kind::Note => Ok(note.into()),
            _ => Err(kind.refusal()),
        };
    }
    let end = text
        .find(|c: char| !c.is_ascii_digit() && !"+-.".contains(c))
        .unwrap_or(text.len());
    let number = number_of(&text[..end]).ok_or(NOTHING)?;
    let (unit, times) = match text[end..].trim().to_lowercase().as_str() {
        "" => return Ok(number),
        "hz" => (Kind::Hertz, 1.0),
        "khz" => (Kind::Hertz, 1_000.0),
        "ms" => (Kind::Milliseconds, 1.0),
        "s" => (Kind::Seconds, 1.0),
        "db" => (Kind::Decibels, 1.0),
        "%" => (Kind::Percent, 1.0),
        "bit" | "bits" => (Kind::Bits, 1.0),
        "cent" | "cents" => (Kind::Cents, 1.0),
        "semi" | "semitone" | "semitones" => (Kind::Semitones, 1.0),
        "oct" | "octave" | "octaves" => (Kind::Octaves, 1.0),
        _ => return Err(NOTHING),
    };
    let number = number * times;
    match (unit, kind) {
        (Kind::Milliseconds, Kind::Seconds) => Ok(number / 1_000.0),
        (Kind::Seconds, Kind::Milliseconds) => Ok(number * 1_000.0),
        _ if unit == kind || unit.is_time() && kind.is_time() => Ok(number),
        _ => Err(kind.refusal()),
    }
}

fn number_of(text: &str) -> Option<f64> {
    let number: f64 = text.trim().parse().ok()?;
    number.is_finite().then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exact_value_is_written_and_comes_back() {
        for (value, kind, expected) in [
            (850.0, Kind::Hertz, "850 Hz"),
            (2_543.25, Kind::Hertz, "2543.25 Hz"),
            (f64::from(-6.3_f32), Kind::Decibels, "-6.3 dB"),
            (50.0, Kind::Percent, "50 %"),
            (-30.0, Kind::Pan, "Left 30"),
            (0.0, Kind::Pan, "Middle"),
            (60.0, Kind::Note, "C4"),
            (0.25, Kind::Plain, "0.25"),
        ] {
            let text = write(value, kind);
            assert_eq!(text, expected);
            assert_eq!(read(&text, kind).map(|v| v as f32), Ok(value as f32));
        }
    }

    #[test]
    fn a_number_from_another_app_is_read_with_or_without_its_unit() {
        for (text, kind, expected) in [
            ("850", Kind::Hertz, 850.0),
            (" 850Hz ", Kind::Hertz, 850.0),
            ("2.5 kHz", Kind::Hertz, 2_500.0),
            ("−6 dB", Kind::Decibels, -6.0),
            ("+3 semitones", Kind::Semitones, 3.0),
            ("1.5 s", Kind::Milliseconds, 1_500.0),
            ("250 ms", Kind::Seconds, 0.25),
            ("30", Kind::Pan, 30.0),
        ] {
            assert_eq!(read(text, kind), Ok(expected), "{text}");
        }
    }

    #[test]
    fn another_unit_is_refused_and_other_text_is_no_value() {
        assert_eq!(
            read("850 Hz", Kind::Decibels),
            Err("This dial is in decibels")
        );
        assert_eq!(read("C4", Kind::Hertz), Err("This dial is in hertz"));
        for text in ["", "hello", "1,5", "nan", "inf", "3 apples", "--4"] {
            assert_eq!(read(text, Kind::Hertz), Err(NOTHING), "{text}");
        }
    }
}
