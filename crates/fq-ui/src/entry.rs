//! Reading a value that someone typed for a dial, such as "2k", "200 ms", "1/8" or "C3".
//!
//! Nothing here knows what a dial sets. It reads what the dial shows, such as "2.5 kHz", in
//! the same way as what was typed, so that each dial takes the words it uses itself.

use crate::dial::DialRange;

/// Lists of whole values up to this long are searched for their names.
const MOST_NAMES: f64 = 1024.0;

/// A number and what it counts, such as 200 and time.
#[derive(Clone, Copy, Debug)]
struct Quantity {
    number: f64,
    /// What its suffix multiplies it by, to reach the unit of its family.
    scale: f64,
    /// `None` without a unit.
    family: Option<&'static str>,
}

impl Quantity {
    /// In the unit of its family: milliseconds for a time, hertz for a frequency.
    fn base(self) -> f64 {
        self.number * self.scale
    }
}

/// Small letters, an ordinary minus and a point, without spaces.
fn tidy(text: &str) -> String {
    let text = text.to_lowercase().replace('−', "-").replace(',', ".");
    text.split_whitespace().collect()
}

fn unit(suffix: &str) -> Option<(f64, Option<&'static str>)> {
    Some(match suffix {
        "" => (1.0, None),
        "k" => (1000.0, None),
        "hz" => (1.0, Some("frequency")),
        "khz" => (1000.0, Some("frequency")),
        "ms" => (1.0, Some("time")),
        "s" | "sec" | "secs" => (1000.0, Some("time")),
        "db" => (1.0, Some("level")),
        "%" => (1.0, Some("share")),
        "oct" | "octaves" => (1.0, Some("octaves")),
        "st" | "semi" | "semis" | "semitones" => (1.0, Some("semitones")),
        "ct" | "cent" | "cents" => (1.0, Some("cents")),
        "bit" | "bits" => (1.0, Some("bits")),
        ":1" => (1.0, Some("ratio")),
        _ => return None,
    })
}

/// A whole or decimal number, or a fraction such as "1/8".
fn number(text: &str) -> Option<f64> {
    let plain = |text: &str| {
        let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
        let only = digits.bytes().all(|b| b.is_ascii_digit() || b == b'.');
        (only && !digits.is_empty()).then(|| text.parse::<f64>().ok())?
    };
    match text.split_once('/') {
        Some((above, below)) => {
            let below = plain(below).filter(|below| *below != 0.0)?;
            Some(plain(above)? / below)
        }
        None => plain(text),
    }
}

/// Reads text that [`tidy`] made.
fn quantity(text: &str) -> Option<Quantity> {
    let end = text
        .char_indices()
        .find(|(at, c)| {
            let sign = *at == 0 && matches!(c, '-' | '+');
            !(sign || c.is_ascii_digit() || matches!(c, '.' | '/'))
        })
        .map_or(text.len(), |(at, _)| at);
    let (scale, family) = unit(&text[end..])?;
    let number = number(&text[..end])?;
    Some(Quantity {
        number,
        scale,
        family,
    })
}

/// The side that a pan is typed with, and how far: "L 30" or "right20".
fn side(text: &str) -> Option<f64> {
    let sides = [("left", -1.0), ("right", 1.0), ("l", -1.0), ("r", 1.0)];
    let (rest, sign) = sides
        .into_iter()
        .find_map(|(word, sign)| Some((text.strip_prefix(word)?, sign)))?;
    number(rest).filter(|far| *far >= 0.0).map(|far| far * sign)
}

/// The value that has this name, such as "C3", "1/8" or "Off".
fn named(text: &str, range: DialRange, show: &dyn Fn(f64) -> String) -> Option<f64> {
    let is = |value: f64| tidy(&show(value)) == text;
    if range.whole && range.max - range.min <= MOST_NAMES {
        let first = range.min.ceil() as i64;
        let all = first..=range.max.floor() as i64;
        return all.map(|value| value as f64).find(|value| is(*value));
    }
    let ends = [range.min, range.max, range.default];
    ends.into_iter().find(|value| is(*value))
}

/// What the dial shows, as quantities: by how much its values are multiplied to get the
/// unit of their family, and which family that is.
fn shown_as(range: DialRange, show: &dyn Fn(f64) -> String) -> Option<(f64, &'static str)> {
    let along = [1.0, 0.75, 0.5, 0.25, 0.0];
    let values = along.map(|along| range.min + along * (range.max - range.min));
    let found = values.into_iter().filter_map(|value| {
        let quantity = quantity(&tidy(&show(value)))?;
        let family = quantity.family?;
        // A whole power of ten, which rounding what is shown cannot hide.
        let ratio = (quantity.base() / value).abs();
        let factor = 10f64.powf(ratio.log10().round());
        (value.abs() >= 1.0 && ratio.is_finite() && ratio > 0.0).then_some((factor, family))
    });
    found.into_iter().next()
}

/// The value that `typed` asks for, or why there is none, in a few words.
pub fn parse(typed: &str, range: DialRange, show: &dyn Fn(f64) -> String) -> Result<f64, String> {
    let text = tidy(typed);
    if let Some(value) = named(&text, range, show) {
        return Ok(value);
    }
    let refused = || format!("Type a value such as {}", show(range.default));
    let centre = matches!(text.as_str(), "c" | "centre" | "center");
    let value = if centre && tidy(&show(0.0)) == "middle" {
        0.0
    } else if let Some(value) = side(&text).filter(|_| tidy(&show(range.min)).starts_with("left")) {
        value
    } else {
        let quantity = quantity(&text).ok_or_else(refused)?;
        match quantity.family {
            // Without a unit, it is in the dial's own.
            None => quantity.base(),
            Some(family) => {
                let shown = shown_as(range, show);
                let (factor, _) = shown
                    .filter(|(_, other)| *other == family)
                    .ok_or_else(refused)?;
                quantity.base() / factor
            }
        }
    };
    let slack = (range.max - range.min).abs() * 1e-9;
    if !(range.min - slack..=range.max + slack).contains(&value) {
        return Err(format!("{} to {}", show(range.min), show(range.max)));
    }
    let value = if range.whole { value.round() } else { value };
    Ok(value.clamp(range.min, range.max) + 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(min: f64, max: f64, whole: bool) -> DialRange {
        DialRange {
            min,
            max,
            default: min,
            exponential: false,
            whole,
        }
    }

    fn hertz(v: f64) -> String {
        if v >= 999.5 {
            format!("{:.1} kHz", v / 1000.0)
        } else {
            format!("{v:.0} Hz")
        }
    }

    fn millis(v: f64) -> String {
        if v >= 999.5 {
            format!("{:.1} s", v / 1000.0)
        } else {
            format!("{v:.0} ms")
        }
    }

    fn decibels(v: f64) -> String {
        if v <= -60.0 {
            "Off".into()
        } else if v < 0.0 {
            format!("−{:.1} dB", -v)
        } else {
            format!("{v:.1} dB")
        }
    }

    fn near(found: Result<f64, String>, wanted: f64) {
        let found = found.expect("it is a value");
        assert!((found - wanted).abs() < 0.01, "{found} for {wanted}");
    }

    #[test]
    fn numbers_take_the_units_of_the_dial() {
        let cutoff = range(20.0, 20_000.0, false);
        for typed in ["2k", "2 k", "2000", "2000 Hz", "2 kHz", "2KHZ", "2,0 khz"] {
            near(parse(typed, cutoff, &hertz), 2000.0);
        }
        let time = range(1.0, 5000.0, false);
        near(parse("200 ms", time, &millis), 200.0);
        near(parse("200", time, &millis), 200.0);
        near(parse("1.5 s", time, &millis), 1500.0);
        let level = range(-60.0, 12.0, false);
        near(parse("-6", level, &decibels), -6.0);
        near(parse("−6 dB", level, &decibels), -6.0);
        near(parse("off", level, &decibels), -60.0);
        let percent = |v: f64| format!("{v:.0} %");
        near(parse("50%", range(0.0, 100.0, true), &percent), 50.0);
        near(parse("33.4", range(0.0, 100.0, true), &percent), 33.0);
    }

    #[test]
    fn names_such_as_notes_divisions_and_sides_are_understood() {
        let names = |v: f64| {
            let names = [
                "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
            ];
            let v = v as i32;
            format!("{}{}", names[v as usize % 12], v / 12 - 1)
        };
        near(parse("C3", range(0.0, 127.0, true), &names), 48.0);
        near(parse("c#3", range(0.0, 127.0, true), &names), 49.0);
        let division = |v: f64| ["1/16", "1/8", "1/4"][v as usize].to_owned();
        near(parse("1/8", range(0.0, 2.0, true), &division), 1.0);
        let pan = |v: f64| match v as i32 {
            0 => "Middle".to_owned(),
            left if left < 0 => format!("Left {}", -left),
            right => format!("Right {right}"),
        };
        let sides = range(-100.0, 100.0, true);
        near(parse("L 30", sides, &pan), -30.0);
        near(parse("right 20", sides, &pan), 20.0);
        near(parse("middle", sides, &pan), 0.0);
        near(parse("-40", sides, &pan), -40.0);
    }

    #[test]
    fn nonsense_and_values_out_of_reach_are_explained() {
        let cutoff = range(20.0, 20_000.0, false);
        for typed in ["", "loud", "2 bananas", "200 ms", "k", "1/0", "--3"] {
            let why = parse(typed, cutoff, &hertz).unwrap_err();
            assert!(why.starts_with("Type a value"), "{typed}: {why}");
        }
        let why = parse("30k", cutoff, &hertz).unwrap_err();
        assert_eq!(why, "20 Hz to 20.0 kHz");
    }
}
