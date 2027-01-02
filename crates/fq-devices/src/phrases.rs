//! What the sounds play when someone wants to hear one: two bars for each kind of sound,
//! written for this app and released under CC0 1.0.

use fq_engine::phrase::{Phrase, PhraseNote};

use crate::{drum::DrumKind, drum_kit::PLACES, presets::Category};

/// Two bars of sixteenths.
const STEPS: u32 = 32;
const BAR: u32 = 16;
const EIGHTH: u32 = 2;
const LOUDNESS: u8 = 100;
const HAT_LOUDNESS: u8 = 80;

/// The phrase that shows what a sound of this kind can do. Each of its steps is a sixteenth.
pub fn phrase(category: Category) -> Phrase {
    match category {
        Category::Drums => BEAT,
        Category::Bass => RIFF,
        Category::Keys
        | Category::Lead
        | Category::Pluck
        | Category::Organ
        | Category::Bells
        | Category::Guitar
        | Category::Woodwind => ARPEGGIO,
        // These can take a while to swell, so short notes would hardly be heard.
        Category::Pad
        | Category::Strings
        | Category::Brass
        | Category::Effects
        | Category::Texture => CHORDS,
    }
}

const fn note(pitch: u8, start: u32, length: u32) -> PhraseNote {
    PhraseNote {
        pitch,
        velocity: LOUDNESS,
        start,
        length,
    }
}

/// A hit, where 1 is the first step.
const fn hit(kind: DrumKind, velocity: u8, step: u32) -> PhraseNote {
    let mut place = 0;
    while PLACES[place].kind as u8 != kind as u8 {
        place += 1;
    }
    PhraseNote {
        pitch: PLACES[place].pitch,
        velocity,
        start: step - 1,
        length: 1,
    }
}

const fn kick(step: u32) -> PhraseNote {
    hit(DrumKind::Kick, LOUDNESS, step)
}

const fn snare(step: u32) -> PhraseNote {
    hit(DrumKind::Snare, LOUDNESS, step)
}

const fn hat(step: u32) -> PhraseNote {
    hit(DrumKind::ClosedHat, HAT_LOUDNESS, step)
}

const fn tom(step: u32) -> PhraseNote {
    hit(DrumKind::Tom, LOUDNESS, step)
}

const BEAT: Phrase = Phrase::new(
    &[
        kick(1),
        hat(1),
        hat(3),
        snare(5),
        hat(5),
        kick(7),
        hat(7),
        hat(9),
        kick(11),
        hat(11),
        snare(13),
        hat(13),
        hit(DrumKind::OpenHat, LOUDNESS, 15),
        kick(17),
        hat(17),
        hat(19),
        snare(21),
        hat(21),
        kick(23),
        hat(23),
        hat(25),
        kick(27),
        hat(27),
        snare(29),
        hit(DrumKind::Clap, LOUDNESS, 29),
        tom(30),
        tom(31),
        tom(32),
    ],
    STEPS,
);

/// An eighth, where 0 is the first.
const fn eighth(pitch: u8, place: u32) -> PhraseNote {
    note(pitch, place * EIGHTH, EIGHTH)
}

/// Up and down a chord, and then another, which ends with all of it together.
const ARPEGGIO: Phrase = Phrase::new(
    &[
        eighth(60, 0),
        eighth(63, 1),
        eighth(67, 2),
        eighth(72, 3),
        eighth(75, 4),
        eighth(72, 5),
        eighth(67, 6),
        eighth(63, 7),
        eighth(56, 8),
        eighth(60, 9),
        eighth(63, 10),
        eighth(68, 11),
        note(60, 24, 8),
        note(63, 24, 8),
        note(67, 24, 8),
    ],
    STEPS,
);

const RIFF: Phrase = Phrase::new(
    &[
        eighth(36, 0),
        eighth(36, 2),
        eighth(48, 3),
        eighth(43, 5),
        eighth(46, 6),
        eighth(43, 7),
        eighth(32, 8),
        eighth(32, 10),
        eighth(44, 11),
        eighth(31, 13),
        eighth(34, 14),
        eighth(36, 15),
    ],
    STEPS,
);

/// Two slow chords.
const CHORDS: Phrase = Phrase::new(
    &[
        note(48, 0, BAR),
        note(55, 0, BAR),
        note(60, 0, BAR),
        note(63, 0, BAR),
        note(44, BAR, BAR),
        note(51, BAR, BAR),
        note(60, BAR, BAR),
        note(63, BAR, BAR),
    ],
    STEPS,
);

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps of each pitch, where 1 is the first, and how loud each is.
    fn steps(name: &str) -> Vec<(u32, u8)> {
        let place = PLACES.iter().find(|place| place.name == name).unwrap();
        let notes = phrase(Category::Drums).notes().iter();
        notes
            .filter(|note| note.pitch == place.pitch)
            .map(|note| (note.start + 1, note.velocity))
            .collect()
    }

    #[test]
    fn a_kit_plays_all_six_drums() {
        let drums: [(&str, &[u32], u8); 6] = [
            ("Kick", &[1, 7, 11, 17, 23, 27], 100),
            ("Snare", &[5, 13, 21, 29], 100),
            ("Clap", &[29], 100),
            (
                "Closed hat",
                &[1, 3, 5, 7, 9, 11, 13, 17, 19, 21, 23, 25, 27],
                80,
            ),
            ("Open hat", &[15], 100),
            ("Tom", &[30, 31, 32], 100),
        ];
        assert_eq!(drums.len(), PLACES.len());
        for (name, expected, loudness) in drums {
            let expected: Vec<_> = expected.iter().map(|step| (*step, loudness)).collect();
            assert_eq!(steps(name), expected, "{name}");
        }
    }

    /// The name of a pitch, where C4 is middle C.
    fn name(pitch: u8) -> String {
        const NAMES: [&str; 12] = [
            "C", "D♭", "D", "E♭", "E", "F", "G♭", "G", "A♭", "A", "B♭", "B",
        ];
        format!("{}{}", NAMES[usize::from(pitch % 12)], pitch / 12 - 1)
    }

    /// What starts on each step that anything starts on: the step from 0, the notes, and how
    /// long they last.
    fn written(category: Category) -> Vec<(u32, String, u32)> {
        let mut written: Vec<(u32, String, u32)> = Vec::new();
        for note in phrase(category).notes() {
            assert_eq!(note.velocity, 100);
            match written.last_mut() {
                Some((start, names, length)) if *start == note.start => {
                    assert_eq!(*length, note.length);
                    names.push_str(&format!(" {}", name(note.pitch)));
                }
                _ => written.push((note.start, name(note.pitch), note.length)),
            }
        }
        written
    }

    /// Eighths from the start, where – is a rest.
    fn eighths(names: &str) -> Vec<(u32, String, u32)> {
        let names = (0..).step_by(2).zip(names.split(' '));
        let names = names.filter(|(_, name)| *name != "–");
        names.map(|(step, name)| (step, name.into(), 2)).collect()
    }

    #[test]
    fn short_sounding_kinds_play_an_arpeggio_and_a_chord() {
        let mut expected = eighths("C4 E♭4 G4 C5 E♭5 C5 G4 E♭4 A♭3 C4 E♭4 A♭4");
        expected.push((24, "C4 E♭4 G4".into(), 8));
        for category in [
            Category::Keys,
            Category::Lead,
            Category::Pluck,
            Category::Organ,
            Category::Bells,
        ] {
            assert_eq!(written(category), expected);
        }
    }

    #[test]
    fn a_bass_plays_a_riff() {
        let expected = eighths("C2 – C2 C3 – G2 B♭2 G2 A♭1 – A♭1 A♭2 – G1 B♭1 C2");
        assert_eq!(written(Category::Bass), expected);
    }

    #[test]
    fn slow_sounding_kinds_play_two_slow_chords() {
        let expected = [
            (0, "C3 G3 C4 E♭4".into(), 16),
            (16, "A♭2 E♭3 C4 E♭4".into(), 16),
        ];
        for category in [
            Category::Pad,
            Category::Strings,
            Category::Brass,
            Category::Effects,
        ] {
            assert_eq!(written(category), expected);
        }
    }

    #[test]
    fn every_phrase_lasts_two_bars() {
        for category in [
            Category::Drums,
            Category::Bass,
            Category::Keys,
            Category::Lead,
            Category::Pad,
            Category::Pluck,
            Category::Organ,
            Category::Strings,
            Category::Brass,
            Category::Bells,
            Category::Effects,
        ] {
            assert_eq!(phrase(category).steps(), 32);
        }
    }
}
