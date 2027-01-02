//! Finds out from its name, its length and what it says about itself whether a sound file is
//! a loop, and which key it is in.

use fq_model::{Key, Scale};

/// The tempos that a name can say.
const TEMPOS: std::ops::RangeInclusive<f64> = 60.0..=200.0;
/// How many bars a loop can have.
const MOST_BARS: f64 = 32.0;
const BEATS_PER_BAR: f64 = 4.0;
/// How many beats it may be too long or too short.
const OFF: f64 = 0.1;

/// The tempo and the number of beats of a loop, or `None` if it is not one. `said` is the
/// tempo that the file gives, which wins over its name if it makes a whole number of bars.
pub fn find_loop(name: &str, said: Option<f64>, seconds: f64) -> Option<(f64, u32)> {
    let said = said.and_then(|bpm| fits(bpm, seconds));
    said.or_else(|| loop_tempo(name, seconds))
}

/// The tempo and the beats, if this many seconds are a whole number of bars at this tempo.
fn fits(bpm: f64, seconds: f64) -> Option<(f64, u32)> {
    let beats = seconds * bpm / 60.0;
    let bars = (beats / BEATS_PER_BAR).round();
    let whole = bars * BEATS_PER_BAR;
    // The last part is for the rounding of these sums.
    let is_near = (beats - whole).abs() <= OFF + 1e-9;
    ((1.0..=MOST_BARS).contains(&bars) && is_near).then_some((bpm, whole as u32))
}

/// A loop by its name alone. Its name has a tempo, on its own or beside "bpm", and it lasts a
/// whole number of bars at that tempo.
fn loop_tempo(name: &str, seconds: f64) -> Option<(f64, u32)> {
    let fits = |bpm: f64| fits(bpm, seconds).filter(|_| TEMPOS.contains(&bpm));
    let numbers = numbers(without_type(name));
    // One beside "bpm" is the tempo, whatever else is there.
    if let Some((bpm, _)) = numbers.iter().find(|(_, beside)| *beside) {
        return fits(*bpm);
    }
    numbers.into_iter().find_map(|(number, _)| fits(number))
}

/// The first key that a name says, such as "Am", "F#min" or "B flat" written "Bb major". A
/// letter on its own is not one, because too many words and labels are single letters.
pub fn name_key(name: &str) -> Option<Key> {
    let words: Vec<_> = without_type(name)
        .split(|c: char| is_space(c) || "()[]{},.+&".contains(c))
        .filter(|word| !word.is_empty())
        .collect();
    (0..words.len()).find_map(|at| {
        let (root, rest) = root_of(words[at])?;
        if rest.is_empty() {
            // "A minor".
            return Some(Key::new(root, long_mode(words.get(at + 1)?)?));
        }
        if rest == "m" {
            // "Am I late" and "Who am I" are words.
            let is_i = |at: Option<usize>| at.and_then(|at| words.get(at)) == Some(&"I");
            let sentence = words[at] == "Am" && (is_i(at.checked_sub(1)) || is_i(Some(at + 1)));
            return (!sentence).then(|| Key::new(root, Scale::Minor));
        }
        Some(Key::new(root, long_mode(rest)?))
    })
}

/// The key that a tag in a file gives. There a letter on its own is a major key.
pub fn tag_key(text: &str) -> Option<Key> {
    let (root, rest) = root_of(text.trim())?;
    let rest = rest.trim_start();
    let scale = match rest {
        "" => Scale::Major,
        "m" => Scale::Minor,
        _ => long_mode(rest)?,
    };
    Some(Key::new(root, scale))
}

/// The first note that a word starts with, and the rest of the word.
fn root_of(word: &str) -> Option<(u8, &str)> {
    let mut letters = word.chars();
    let natural = match letters.next()? {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest = letters.as_str();
    let mut after = rest.chars();
    Some(match after.next() {
        Some('#' | '♯') => ((natural + 1) % 12, after.as_str()),
        Some('b' | '♭') => ((natural + 11) % 12, after.as_str()),
        _ => (natural, rest),
    })
}

fn long_mode(word: &str) -> Option<Scale> {
    let is = |other: &str| word.eq_ignore_ascii_case(other);
    if is("min") || is("minor") {
        Some(Scale::Minor)
    } else if is("maj") || is("major") {
        Some(Scale::Major)
    } else {
        None
    }
}

/// Without ".wav" and the like.
fn without_type(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((start, end)) if end.contains(|c: char| c.is_alphabetic()) => start,
        _ => name,
    }
}

/// The numbers that are on their own or beside "bpm", and whether they are beside it.
fn numbers(name: &str) -> Vec<(f64, bool)> {
    let is_part = |c: char| c.is_ascii_digit() || c == '.';
    let mut found = Vec::new();
    let mut rest = 0;
    while let Some(start) = name[rest..].find(|c: char| c.is_ascii_digit()) {
        let start = rest + start;
        let length = name[start..].find(|c| !is_part(c));
        let end = length.map_or(name.len(), |length| start + length);
        rest = end;
        let (before, after) = (&name[..start], &name[end..]);
        let number = name[start..end].trim_end_matches('.').parse::<f64>();
        let Ok(number) = number else { continue };
        let beside = ends_with_bpm(before) || starts_with_bpm(after);
        let letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
        let is_alone = !letter(before.chars().next_back()) && !letter(after.chars().next());
        if beside || is_alone {
            found.push((number, beside));
        }
    }
    found
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '_' | '-')
}

fn starts_with_bpm(text: &str) -> bool {
    let text = text.trim_start_matches(is_space);
    let mut rest = text.chars().skip(3);
    is_bpm(text.get(..3)) && !rest.next().is_some_and(char::is_alphabetic)
}

fn ends_with_bpm(text: &str) -> bool {
    let text = text.trim_end_matches(is_space);
    let Some(start) = text.len().checked_sub(3) else {
        return false;
    };
    let before = text.get(..start).and_then(|text| text.chars().next_back());
    is_bpm(text.get(start..)) && !before.is_some_and(char::is_alphabetic)
}

fn is_bpm(word: Option<&str>) -> bool {
    word.is_some_and(|word| word.eq_ignore_ascii_case("bpm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long this many beats last.
    fn beats(beats: f64, bpm: f64) -> f64 {
        beats * 60.0 / bpm
    }

    #[test]
    fn a_tempo_in_the_file_wins_if_it_makes_whole_bars() {
        let eight = beats(8.0, 100.0);
        assert_eq!(
            find_loop("Loop 150.wav", Some(100.0), eight),
            Some((100.0, 8))
        );
        assert_eq!(
            find_loop("Loop 100.wav", Some(93.0), eight),
            Some((100.0, 8))
        );
        assert_eq!(find_loop("Loop.wav", Some(93.0), eight), None);
        assert_eq!(
            find_loop("Loop.wav", Some(240.0), beats(8.0, 240.0)),
            Some((240.0, 8))
        );
        assert_eq!(find_loop("Loop 100.wav", None, eight), Some((100.0, 8)));
    }

    /// Names, and the key that each says: its first note and whether it is minor.
    #[test]
    fn keys_are_read_carefully_from_names() {
        let (minor, major) = (Scale::Minor, Scale::Major);
        let keys = [
            ("Am", 9, minor),
            ("A min", 9, minor),
            ("Amin", 9, minor),
            ("A minor", 9, minor),
            ("A#m", 10, minor),
            ("Pad Am.wav", 9, minor),
            ("Am_pad.wav", 9, minor),
            ("pad-am-Am.wav", 9, minor),
            ("Loop 90bpm Am.wav", 9, minor),
            ("Loop Am 90.wav", 9, minor),
            ("Keys (F#min).aif", 6, minor),
            ("Keys [Gbm].aif", 6, minor),
            ("Bbm_Rhodes.flac", 10, minor),
            ("B♭ minor strings", 10, minor),
            ("C♯m choir", 1, minor),
            ("Dm7 no, Dm.wav", 2, minor),
            ("Ebmaj keys", 3, major),
            ("Eb major keys", 3, major),
            ("C Maj", 0, major),
            ("Cmaj.wav", 0, major),
            ("G MAJOR", 7, major),
            ("Fminor", 5, minor),
            ("E Min 120", 4, minor),
            ("120_Gm_bass", 7, minor),
            ("Bass Bm", 11, minor),
            ("Cb major", 11, major),
            ("B# minor", 0, minor),
            ("Em+strings", 4, minor),
        ];
        for (name, root, scale) in keys {
            assert_eq!(name_key(name), Some(Key::new(root, scale)), "{name}");
        }
        for name in [
            "Am I late",
            "Am I late.wav",
            "Who Am I",
            "Bass",
            "Bass loop 90",
            "Kick",
            "A",
            "C",
            "F#",
            "Bb",
            "Take A",
            "A loop",
            "am",
            "am pad",
            "AM radio",
            "CM",
            "Cmaj7",
            "Am7",
            "Dim",
            "Gmin9",
            "Emma",
            "Amen break",
            "Admin",
            "Abmaj9",
            "Beat 100",
            "Dmaj7 chord",
            "Fmajestic",
            "E minimal",
            "G minus",
            "Hm",
            "Xm",
            "a minor detail",
            "Am-I-late",
            "",
            ".wav",
            "90",
        ] {
            assert_eq!(name_key(name), None, "{name}");
        }
        assert!(keys.len() + 36 >= 60);
    }

    #[test]
    fn a_tag_can_give_a_key_with_one_letter() {
        for (text, root, scale) in [
            ("C", 0, Scale::Major),
            ("F#", 6, Scale::Major),
            ("Am", 9, Scale::Minor),
            ("Bbm", 10, Scale::Minor),
            ("F# minor", 6, Scale::Minor),
            (" Ebmaj ", 3, Scale::Major),
        ] {
            assert_eq!(tag_key(text), Some(Key::new(root, scale)), "{text}");
        }
        for text in ["", "o", "8A", "H", "Am7", "unknown", "C / Am"] {
            assert_eq!(tag_key(text), None, "{text}");
        }
    }

    #[test]
    fn a_loop_needs_a_tempo_in_its_name_and_a_length_that_fits() {
        // 8 beats at 90 a minute last 5.333 seconds.
        assert_eq!(loop_tempo("Dusty_90bpm.wav", 5.333), Some((90.0, 8)));
        assert_eq!(loop_tempo("Dusty_90bpm.wav", 5.0), None);
        assert_eq!(loop_tempo("Kick 100.wav", 0.4), None);
        assert_eq!(loop_tempo("808 Loop 120.wav", 8.0), Some((120.0, 16)));
    }

    #[test]
    fn the_tempo_can_be_anywhere_in_the_name() {
        for (name, bpm) in [
            ("120 Dusty 04.wav", 120.0),
            ("Take 2 (128 BPM).aif", 128.0),
            ("bpm_95 shaker.mp3", 95.0),
            ("Shaker-Bpm95.mp3", 95.0),
            ("Loop 92.5bpm.wav", 92.5),
            ("Loop 92.5", 92.5),
            ("Loop 140", 140.0),
            ("Größe 90 – 1.flac", 90.0),
            // The one beside "bpm" wins, wherever it is.
            ("Loop 90 180 bpm.wav", 180.0),
            ("180bpm loop 90.wav", 180.0),
        ] {
            assert_eq!(loop_tempo(name, beats(8.0, bpm)), Some((bpm, 8)), "{name}");
        }
    }

    #[test]
    fn with_two_numbers_the_first_that_fits_the_length_counts() {
        let name = "Set 100 loop 125.wav";
        assert_eq!(loop_tempo(name, beats(4.0, 125.0)), Some((125.0, 4)));
        assert_eq!(loop_tempo(name, beats(4.0, 100.0)), Some((100.0, 4)));
        // Both fit: 16 beats at 100, and 20 at 125.
        assert_eq!(loop_tempo(name, beats(16.0, 100.0)), Some((100.0, 16)));
        // The other one is not tried.
        let name = "Set 100 loop 125bpm.wav";
        assert_eq!(loop_tempo(name, beats(4.0, 100.0)), None);
    }

    #[test]
    fn other_names_are_no_loops() {
        for name in [
            "",
            "Dusty.wav",
            "K90.wav",
            "90s loop.wav",
            "59 loop.wav",
            "59bpm.wav",
            "201 loop.wav",
            "1.90.2.wav",
            "bpm.wav",
        ] {
            // Four beats at the tempo that it could have.
            for bpm in [59.0, 90.0, 201.0] {
                assert_eq!(loop_tempo(name, beats(4.0, bpm)), None, "{name}");
            }
        }
        assert!(loop_tempo("60 loop.wav", beats(4.0, 60.0)).is_some());
        assert!(loop_tempo("200 loop.wav", beats(4.0, 200.0)).is_some());
    }

    #[test]
    fn it_may_be_a_tenth_of_a_beat_too_long_or_too_short() {
        let length = |count| loop_tempo("100bpm.wav", beats(count, 100.0));
        for inside in [7.9, 7.95, 8.0, 8.1] {
            assert_eq!(length(inside), Some((100.0, 8)), "{inside}");
        }
        for outside in [7.89, 8.11, 6.0, 0.05, 3.89, 4.0 * 33.0] {
            assert_eq!(length(outside), None, "{outside}");
        }
        assert_eq!(length(4.0), Some((100.0, 4)));
        assert_eq!(length(4.0 * 32.0), Some((100.0, 128)));
        assert_eq!(length(f64::NAN), None);
    }
}
