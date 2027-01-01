//! Reads what the name of a file says about its recording.

use fq_media::EXTENSIONS;

/// What the name of a file says, such as "Piano C#3 soft.wav".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Named {
    /// The key of the note, where C4 is middle C, 60. `None` if there is no note, or if there
    /// are several different ones.
    pub key: Option<u8>,
    /// Whether it was played softly. `None` if it does not say "soft" or "loud", or says both.
    pub soft: Option<bool>,
}

impl Named {
    /// Reads the name of a file, without its folder.
    pub fn read(file: &str) -> Self {
        let name = match file.rsplit_once('.') {
            Some((name, ending)) if EXTENSIONS.contains(&&*ending.to_lowercase()) => name,
            _ => file,
        };
        let letters: Vec<char> = name.chars().collect();
        let keys = (0..letters.len()).filter_map(|at| note(&letters, at));
        let says = |word: &str| {
            let mut words = name.split(|c: char| !c.is_alphabetic());
            words.any(|w| w.to_lowercase() == word)
        };
        let soft = match (says("soft"), says("loud")) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        };
        Self {
            key: only(keys),
            soft,
        }
    }
}

/// The one thing in a list, which may be there several times.
fn only(mut all: impl Iterator<Item = u8>) -> Option<u8> {
    let first = all.next()?;
    all.all(|other| other == first).then_some(first)
}

/// The key of a note whose letter is at a place in a name, such as "C3", "F#2", "Bb4", "Ds5"
/// or "C-1".
fn note(name: &[char], at: usize) -> Option<u8> {
    let letter = name[at];
    let natural = match letter.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    // It starts a word, which can also be as in "PianoC3".
    let starts = match at.checked_sub(1).map(|before| name[before]) {
        None => true,
        Some(before) if before.is_alphabetic() => before.is_lowercase() && letter.is_uppercase(),
        Some(before) => !before.is_numeric() && before != '#' && before != '♯',
    };
    if !starts {
        return None;
    }
    let rest = &name[at + 1..];
    let (moved, rest) = match rest {
        ['#' | '♯' | 's' | 'S', rest @ ..] => (1, rest),
        ['b' | '♭', rest @ ..] => (-1, rest),
        _ => (0, rest),
    };
    let (octave, rest) = match rest {
        // "C-3" could be C3 or nothing, so it is left alone.
        ['-', digit @ ('1' | '2'), rest @ ..] => (-(digit.to_digit(10)? as i32), rest),
        [digit, rest @ ..] => (digit.to_digit(10)? as i32, rest),
        [] => return None,
    };
    // Nothing else may belong to it, except which take it is, as in "C3v2" and "C3rr1".
    let ends = match rest {
        ['v' | 'V', digit, ..] | ['r' | 'R', 'r' | 'R', digit, ..] => digit.is_ascii_digit(),
        [next, ..] => !next.is_alphanumeric(),
        [] => true,
    };
    let key = (octave + 1) * 12 + natural + moved;
    u8::try_from(key).ok().filter(|key| ends && *key <= 127)
}
