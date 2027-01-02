//! What the notes that are played together are called.

use crate::{Chord, ChordKind, Key, sharp_name};

/// The words for a kind of chord, as they are said.
fn words(kind: ChordKind) -> &'static str {
    match kind {
        ChordKind::Major => "major",
        ChordKind::Minor => "minor",
        ChordKind::Diminished => "diminished",
        ChordKind::Augmented => "augmented",
        ChordKind::Sus2 => "suspended 2nd",
        ChordKind::Sus4 => "suspended 4th",
        ChordKind::Sixth => "6",
        ChordKind::Minor6 => "minor 6",
        ChordKind::Major7 => "major 7",
        ChordKind::Seventh => "7",
        ChordKind::Minor7 => "minor 7",
        ChordKind::HalfDiminished => "half diminished",
        ChordKind::Diminished7 => "diminished 7",
        ChordKind::Major9 => "major 9",
        ChordKind::Ninth => "9",
        ChordKind::Minor9 => "minor 9",
        ChordKind::Add9 => "added 9th",
    }
}

/// The distance between two different notes, by semitones less whole octaves.
const INTERVALS: [&str; 12] = [
    "Octave",
    "Minor second",
    "Major second",
    "Minor third",
    "Major third",
    "Perfect fourth",
    "Tritone",
    "Perfect fifth",
    "Minor sixth",
    "Major sixth",
    "Minor seventh",
    "Major seventh",
];

/// A note's name without its octave, spelt for the key if there is one.
fn note(key: Option<Key>, pitch: u8) -> String {
    key.map_or_else(|| sharp_name(pitch).into(), |key| key.note_name(pitch))
}

/// The same, as it is said.
fn spoken(name: &str) -> String {
    name.replace('♭', " flat").replace('♯', " sharp")
}

/// What these notes are called when they are played together: a chord such as
/// "C major over E (C/E)", the distance between two notes, or else the notes' names. `None`
/// for fewer than two pitches.
pub fn played_name(pitches: impl IntoIterator<Item = u8>, key: Option<Key>) -> Option<String> {
    let mut all = 0_u128;
    for pitch in pitches {
        all |= 1 << (pitch & 127);
    }
    if all.count_ones() < 2 {
        return None;
    }
    let bass = all.trailing_zeros() as u8;
    // Each note once, from the lowest.
    let mut notes: Vec<u8> = Vec::new();
    for pitch in bass..128 {
        if all & (1 << pitch) != 0 && !notes.iter().any(|other| other % 12 == pitch % 12) {
            notes.push(pitch);
        }
    }
    let above = |pitch: u8, root: u8| (pitch % 12 + 12 - root % 12) % 12;
    if let [_] | [_, _] = notes.as_slice() {
        let other = notes.last().copied().unwrap_or(bass);
        return Some(INTERVALS[usize::from(above(other, bass))].into());
    }
    let classes = notes
        .iter()
        .fold(0_u16, |bits, pitch| bits | 1 << (pitch % 12));
    // Here a chord is named even where another reading is as good.
    let Some((Chord { root, kind }, _)) = Chord::read(classes, bass) else {
        let names: Vec<_> = notes
            .iter()
            .map(|pitch| spoken(&note(key, *pitch)))
            .collect();
        return Some(names.join(", "));
    };
    let (root_name, bass_name) = (note(key, root), note(key, bass));
    let mut long = format!("{} {}", spoken(&root_name), words(kind));
    let mut brief = format!("{root_name}{}", kind.suffix());
    if bass % 12 != root {
        long = format!("{long} over {}", spoken(&bass_name));
        brief = format!("{brief}/{bass_name}");
    }
    Some(format!("{long} ({brief})"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scale;

    fn name(pitches: &[u8]) -> String {
        played_name(pitches.iter().copied(), None).unwrap_or_default()
    }

    #[test]
    fn the_examples_are_named() {
        assert_eq!(name(&[57, 60, 64, 67]), "A minor 7 (Am7)");
        assert_eq!(name(&[64, 67, 72]), "C major over E (C/E)");
        assert_eq!(name(&[60, 67]), "Perfect fifth");
        assert_eq!(name(&[55, 60]), "Perfect fourth");
        assert_eq!(name(&[60, 72]), "Octave");
        assert_eq!(name(&[48, 60, 72]), "Octave");
        assert_eq!(name(&[60, 67, 72]), "Perfect fifth");
        let flat = Key::new(1, Scale::Major);
        let cluster = played_name([60, 61, 67], Some(flat));
        assert_eq!(cluster.as_deref(), Some("C, D flat, G"));
        assert_eq!(played_name([60], None), None);
        assert_eq!(played_name([], None), None);
    }

    #[test]
    fn sharps_and_flats_are_those_of_the_key() {
        let e_flat = Key::new(3, Scale::Major);
        assert_eq!(
            played_name([63, 67, 70], Some(e_flat)).as_deref(),
            Some("E flat major (E♭)")
        );
        assert_eq!(name(&[63, 67, 70]), "D sharp major (D♯)");
    }

    /// Notes with a clear chord are called the same here as everywhere else.
    #[test]
    fn a_clear_chord_has_the_name_it_has_above_the_notes() {
        for first in 48..60_u8 {
            for set in 0..1_u32 << 12 {
                let pitches = (0..12).filter(|n| set & (1 << n) != 0).map(|n| first + n);
                let pitches: Vec<_> = pitches.collect();
                let Some(chord) = Chord::of(pitches.iter().copied()) else {
                    continue;
                };
                let short = chord.name(None, pitches.first().copied());
                let said = name(&pitches);
                assert!(said.ends_with(&format!("({short})")), "{pitches:?}: {said}");
            }
        }
    }

    /// The words and short form of each kind that has to be named.
    const ASKED: [(&[u8], &str, &str); 15] = [
        (&[0, 4, 7], "major", ""),
        (&[0, 3, 7], "minor", "m"),
        (&[0, 3, 6], "diminished", "dim"),
        (&[0, 4, 8], "augmented", "aug"),
        (&[0, 2, 7], "suspended 2nd", "sus2"),
        (&[0, 5, 7], "suspended 4th", "sus4"),
        (&[0, 4, 7, 9], "6", "6"),
        (&[0, 3, 7, 9], "minor 6", "m6"),
        (&[0, 4, 7, 10], "7", "7"),
        (&[0, 4, 7, 11], "major 7", "maj7"),
        (&[0, 3, 7, 10], "minor 7", "m7"),
        (&[0, 4, 7, 10, 14], "9", "9"),
        (&[0, 4, 7, 11, 14], "major 9", "maj9"),
        (&[0, 3, 7, 10, 14], "minor 9", "m9"),
        (&[0, 4, 7, 14], "added 9th", "add9"),
    ];

    /// Every kind, on every root, with each of its notes at the bottom.
    #[test]
    fn every_chord_is_named_in_every_position() {
        for root in 0..12_u8 {
            for (intervals, words, short) in ASKED {
                for bass in intervals {
                    let low = 48 + root + bass % 12;
                    let others = intervals.iter().filter(|other| *other != bass);
                    let above = others.map(|other| low + 1 + (root + other + 71 - low) % 12);
                    let pitches: Vec<_> = [low].into_iter().chain(above).collect();
                    let got = name(&pitches);

                    let spelt = |pitch: u8| sharp_name(pitch).to_owned();
                    let (root_name, bass_name) = (spelt(root), spelt(low));
                    let over = *bass % 12 != 0;
                    let mut long = format!("{} {words}", spoken(&root_name));
                    let mut brief = format!("{root_name}{short}");
                    if over {
                        long += &format!(" over {}", spoken(&bass_name));
                        brief += &format!("/{bass_name}");
                    }
                    let expected = format!("{long} ({brief})");
                    // These have the notes of another chord, which the lowest note or the
                    // usual reading picks.
                    let twin = match (words, *bass % 12) {
                        // C6 is Am7, and Cm6 is Am7♭5.
                        ("6", 9) => Some((9, 9, "minor 7", "m7")),
                        ("6", 4 | 7) => Some((9, *bass, "minor 7", "m7")),
                        ("minor 6", 9) => Some((9, 9, "half diminished", "m7♭5")),
                        ("minor 6", 3 | 7) => Some((9, *bass, "half diminished", "m7♭5")),
                        ("minor 7", 3) => Some((3, 3, "6", "6")),
                        // Csus2 is Gsus4.
                        ("suspended 2nd", 2) => Some((7, 2, "suspended 4th", "sus4")),
                        ("suspended 2nd", 7) => Some((7, 7, "suspended 4th", "sus4")),
                        ("suspended 4th", 5) => Some((5, 5, "suspended 2nd", "sus2")),
                        // An augmented chord is named from whichever note is lowest.
                        ("augmented", _) => Some((*bass, *bass, "augmented", "aug")),
                        _ => None,
                    };
                    let expected = match twin {
                        Some((twin, bass, words, short)) => {
                            let (twin, bass) = (spelt(root + twin), spelt(root + bass));
                            let mut long = format!("{} {words}", spoken(&twin));
                            let mut brief = format!("{twin}{short}");
                            if twin != bass {
                                long += &format!(" over {}", spoken(&bass));
                                brief += &format!("/{bass}");
                            }
                            format!("{long} ({brief})")
                        }
                        None => expected,
                    };
                    assert_eq!(got, expected, "{pitches:?}");
                }
            }
        }
    }
}
