//! Finds out from its name and length whether a sound file is a loop.

/// The tempos that a name can say.
const TEMPOS: std::ops::RangeInclusive<f64> = 60.0..=200.0;
/// How many bars a loop can have.
const MOST_BARS: f64 = 32.0;
const BEATS_PER_BAR: f64 = 4.0;
/// How many beats it may be too long or too short.
const OFF: f64 = 0.1;

/// The tempo and the number of beats of a loop, or `None` if it is not one.
///
/// Its name has a tempo, on its own or beside "bpm", and it lasts a whole number of bars at
/// that tempo.
pub fn loop_tempo(name: &str, seconds: f64) -> Option<(f64, u32)> {
    let fits = |bpm: f64| {
        let beats = seconds * bpm / 60.0;
        let bars = (beats / BEATS_PER_BAR).round();
        let whole = bars * BEATS_PER_BAR;
        // The last part is for the rounding of these sums.
        let is_near = (beats - whole).abs() <= OFF + 1e-9;
        let fits = TEMPOS.contains(&bpm) && (1.0..=MOST_BARS).contains(&bars) && is_near;
        fits.then_some((bpm, whole as u32))
    };
    let numbers = numbers(without_type(name));
    // One beside "bpm" is the tempo, whatever else is there.
    if let Some((bpm, _)) = numbers.iter().find(|(_, beside)| *beside) {
        return fits(*bpm);
    }
    numbers.into_iter().find_map(|(number, _)| fits(number))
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
