//! The key of a song, and how its notes are named.

/// A kind of scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Major,
    Minor,
    HarmonicMinor,
    Dorian,
    Mixolydian,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
}

impl Scale {
    pub const ALL: [Self; 8] = [
        Self::Major,
        Self::Minor,
        Self::HarmonicMinor,
        Self::Dorian,
        Self::Mixolydian,
        Self::MajorPentatonic,
        Self::MinorPentatonic,
        Self::Blues,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
            Self::HarmonicMinor => "harmonic minor",
            Self::Dorian => "Dorian",
            Self::Mixolydian => "Mixolydian",
            Self::MajorPentatonic => "major pentatonic",
            Self::MinorPentatonic => "minor pentatonic",
            Self::Blues => "blues",
        }
    }

    /// Semitones above the first note.
    pub(crate) fn steps(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Self::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Self::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Self::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Self::MajorPentatonic => &[0, 2, 4, 7, 9],
            Self::MinorPentatonic => &[0, 3, 5, 7, 10],
            Self::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }

    /// The scale of seven notes whose spelling this one takes.
    fn spelt_as(self) -> Self {
        match self {
            Self::MajorPentatonic => Self::Major,
            Self::MinorPentatonic | Self::Blues => Self::Minor,
            other => other,
        }
    }
}

/// A first note and a scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    /// Semitones above C, under 12.
    root: u8,
    pub scale: Scale,
}

const LETTERS: [char; 7] = ['C', 'D', 'E', 'F', 'G', 'A', 'B'];
/// The pitch of each letter.
const NATURALS: [i8; 7] = [0, 2, 4, 5, 7, 9, 11];
const SHARPS: [&str; 12] = [
    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
];
const FLATS: [&str; 12] = [
    "C", "D♭", "D", "E♭", "E", "F", "G♭", "G", "A♭", "A", "B♭", "B",
];
/// The first notes whose usual name is the flat one.
const USUALLY_FLAT: [u8; 4] = [1, 3, 8, 10];

/// A note's name without its octave, when there is no key.
pub fn sharp_name(pitch: u8) -> &'static str {
    SHARPS[usize::from(pitch % 12)]
}

impl Key {
    /// `root` counts semitones above C, and any octave of it will do.
    pub fn new(root: u8, scale: Scale) -> Self {
        Self {
            root: root % 12,
            scale,
        }
    }

    pub fn root(self) -> u8 {
        self.root
    }

    /// Semitones above the first note of each note of the scale of seven notes that this one
    /// is spelt as, which chords are built on.
    pub(crate) fn seven(self) -> &'static [u8] {
        self.scale.spelt_as().steps()
    }

    /// Semitones above the first note of each note of the scale.
    pub(crate) fn scale_steps(self) -> &'static [u8] {
        self.scale.steps()
    }

    pub fn contains(self, pitch: u8) -> bool {
        let above = (pitch % 12 + 12 - self.root) % 12;
        self.scale.steps().contains(&above)
    }

    /// The notes of the key, the nearest first, and the lower first of two that are as near.
    pub fn by_distance(self, pitch: u8) -> impl Iterator<Item = u8> {
        let around = (0..=127).flat_map(move |far| {
            let below = pitch.checked_sub(far);
            let above = pitch.checked_add(far).filter(|pitch| *pitch <= 127);
            // At no distance, both are the same.
            [below, above.filter(|_| far > 0)].into_iter().flatten()
        });
        around.filter(move |near| self.contains(*near))
    }

    /// The nearest note of the key, the lower if two are as near.
    pub fn nearest(self, pitch: u8) -> u8 {
        self.by_distance(pitch).next().unwrap_or(pitch)
    }

    /// How many notes of the key are above `low` and not above `high`.
    pub fn steps_between(self, low: u8, high: u8) -> usize {
        (low..=high)
            .skip(1)
            .filter(|pitch| self.contains(*pitch))
            .count()
    }

    /// The next note of the key above, or below. `None` past the last pitch.
    pub fn step(self, pitch: u8, up: bool) -> Option<u8> {
        if up {
            (pitch.saturating_add(1)..=127).find(|next| *next > pitch && self.contains(*next))
        } else {
            (0..pitch).rev().find(|next| self.contains(*next))
        }
    }

    /// The letter of the first note, and the number of sharps (or flats, if negative) that
    /// each note of its seven-note scale then has, by letter.
    fn spelling(self) -> (usize, [Option<i8>; 12]) {
        let steps = self.scale.spelt_as().steps();
        let spelt = |letter: usize, steps: &[u8]| {
            let mut by_pitch = [None; 12];
            let mut total = 0;
            for (degree, step) in (0..).zip(steps) {
                let pitch = (self.root + step) % 12;
                let natural = NATURALS[(letter + degree) % 7];
                let sharps = (pitch as i8 - natural + 6).rem_euclid(12) - 6;
                total += u32::from(sharps.unsigned_abs());
                by_pitch[usize::from(pitch)] = Some(sharps);
            }
            (total, by_pitch)
        };
        let natural = NATURALS.iter().position(|n| *n == self.root as i8);
        let letter = natural.unwrap_or_else(|| {
            let above = |pitch: i8| NATURALS.iter().position(|n| *n == pitch);
            let root = self.root as i8;
            // One letter is a semitone below, for the sharp, and one above, for the flat.
            let sharp = above(root - 1).expect("black keys lie between white ones");
            let flat = above(root + 1).expect("black keys lie between white ones");
            let usual = if USUALLY_FLAT.contains(&self.root) {
                [flat, sharp]
            } else {
                [sharp, flat]
            };
            // The first of two that are as simple.
            // A harmonic minor is called what the minor is.
            let signature = match self.scale {
                Scale::HarmonicMinor => Scale::Minor,
                other => other.spelt_as(),
            };
            let simplest = usual
                .into_iter()
                .min_by_key(|letter| spelt(*letter, signature.steps()).0);
            simplest.expect("there are two")
        });
        (letter, spelt(letter, steps).1)
    }

    /// A note's name without its octave, spelt for this key. There are no double sharps or
    /// flats, and no B♯ or C♭, so that the octave is always that of the pitch.
    pub fn note_name(self, pitch: u8) -> String {
        let class = usize::from(pitch % 12);
        // The blues has a lowered fifth beside the fifth.
        if self.scale == Scale::Blues && (class + 12 - usize::from(self.root)) % 12 == 6 {
            return FLATS[class].into();
        }
        let (_, by_pitch) = self.spelling();
        let flats = by_pitch.iter().flatten().any(|sharps| *sharps < 0);
        let plain = if flats { FLATS } else { SHARPS }[class];
        // Outside the seven, and a blues note that is not one of them, go by the key.
        let Some(sharps @ -1..=1) = by_pitch[class] else {
            return plain.into();
        };
        let natural = (class as i8 - sharps).rem_euclid(12);
        let letter = NATURALS.iter().position(|n| *n == natural);
        let Some(letter) = letter else {
            return plain.into();
        };
        let letter = LETTERS[letter];
        match sharps {
            1 if letter != 'B' => format!("{letter}♯"),
            -1 if letter != 'C' => format!("{letter}♭"),
            0 => letter.into(),
            _ => plain.into(),
        }
    }

    /// The first note of the major key that shares the most notes with this one, such as C
    /// for A minor.
    fn relative_major(self) -> u8 {
        let above = match self.scale {
            Scale::Major | Scale::MajorPentatonic => 0,
            Scale::Minor | Scale::HarmonicMinor | Scale::MinorPentatonic | Scale::Blues => 3,
            Scale::Dorian => 10,
            Scale::Mixolydian => 5,
        };
        (self.root + above) % 12
    }

    /// How many semitones to move something in this key so that it fits a song in `song`: the
    /// shortest way, from 5 down to 6 up. A minor key fits its relative major.
    pub fn shift_to_fit(self, song: Self) -> i8 {
        let up = (song.relative_major() + 12 - self.relative_major()) % 12;
        let up = up as i8;
        if up > 6 { up - 12 } else { up }
    }

    /// Such as "B♭ major".
    pub fn name(self) -> String {
        format!("{} {}", self.note_name(self.root), self.scale.name())
    }
}

impl crate::Song {
    /// See [`crate::Command::SetPartKey`].
    pub(crate) fn set_part_key(
        &mut self,
        id: crate::ClipId,
        key: Option<Option<Key>>,
    ) -> Result<crate::Command, crate::EditError> {
        let old = self.clip_mut(id)?.set_key(key);
        Ok(crate::Command::SetPartKey(id, old))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(root: u8, scale: Scale) -> Key {
        Key::new(root, scale)
    }

    fn notes(key: Key) -> String {
        let pitches = (0..12).map(|step| key.root() + step);
        let inside = pitches.filter(|pitch| key.contains(*pitch));
        let names: Vec<_> = inside.map(|pitch| key.note_name(pitch)).collect();
        names.join(" ")
    }

    #[test]
    fn something_moves_the_shortest_way_to_fit_a_song() {
        let minor = |root| key(root, Scale::Minor);
        let c = key(0, Scale::Major);
        assert_eq!(minor(9).shift_to_fit(c), 0, "A minor fits C major");
        assert_eq!(c.shift_to_fit(minor(9)), 0);
        assert_eq!(minor(5).shift_to_fit(minor(9)), 4, "F minor to A minor");
        assert_eq!(minor(9).shift_to_fit(minor(5)), -4);
        assert_eq!(
            c.shift_to_fit(key(6, Scale::Major)),
            6,
            "up when both are as far"
        );
        assert_eq!(minor(9).shift_to_fit(key(2, Scale::Dorian)), 0);
        assert_eq!(c.shift_to_fit(key(7, Scale::Mixolydian)), 0);
        for from in 0..12 {
            for to in 0..12 {
                let shift = minor(from).shift_to_fit(minor(to));
                assert!((-5..=6).contains(&shift));
                assert_eq!(
                    (i16::from(from) + i16::from(shift)).rem_euclid(12),
                    to.into()
                );
            }
        }
    }

    #[test]
    fn major_keys_are_spelt_as_usual() {
        let expected = [
            "C D E F G A B",
            "D♭ E♭ F G♭ A♭ B♭ C",
            "D E F♯ G A B C♯",
            "E♭ F G A♭ B♭ C D",
            "E F♯ G♯ A B C♯ D♯",
            "F G A B♭ C D E",
            "F♯ G♯ A♯ B C♯ D♯ E♯",
            "G A B C D E F♯",
            "A♭ B♭ C D♭ E♭ F G",
            "A B C♯ D E F♯ G♯",
            "B♭ C D E♭ F G A",
            "B C♯ D♯ E F♯ G♯ A♯",
        ];
        for (root, expected) in (0..).zip(expected) {
            let got = notes(key(root, Scale::Major));
            assert_eq!(got, expected, "root {root}");
        }
    }

    #[test]
    fn other_scales_are_spelt_for_their_key() {
        let cases = [
            (1, Scale::Minor, "C♯ D♯ E F♯ G♯ A B"),
            (3, Scale::Minor, "E♭ F G♭ A♭ B♭ B D♭"),
            (8, Scale::Minor, "G♯ A♯ B C♯ D♯ E F♯"),
            (10, Scale::Minor, "B♭ C D♭ E♭ F G♭ A♭"),
            (9, Scale::HarmonicMinor, "A B C D E F G♯"),
            // A double sharp is shown as the plain note.
            (8, Scale::HarmonicMinor, "G♯ A♯ B C♯ D♯ E G"),
            (2, Scale::Dorian, "D E F G A B C"),
            (7, Scale::Mixolydian, "G A B C D E F"),
            (5, Scale::MajorPentatonic, "F G A C D"),
            (9, Scale::MinorPentatonic, "A C D E G"),
            (0, Scale::Blues, "C E♭ F G♭ G B♭"),
        ];
        for (root, scale, expected) in cases {
            assert_eq!(notes(key(root, scale)), expected, "{root} {scale:?}");
        }
    }

    /// Worked out by counting letters from the usual first note of each key, not by this code.
    #[test]
    fn every_scale_in_every_key_has_the_expected_names() {
        let expected = [
            (
                Scale::Major,
                [
                    "C D E F G A B",
                    "D♭ E♭ F G♭ A♭ B♭ C",
                    "D E F♯ G A B C♯",
                    "E♭ F G A♭ B♭ C D",
                    "E F♯ G♯ A B C♯ D♯",
                    "F G A B♭ C D E",
                    "F♯ G♯ A♯ B C♯ D♯ E♯",
                    "G A B C D E F♯",
                    "A♭ B♭ C D♭ E♭ F G",
                    "A B C♯ D E F♯ G♯",
                    "B♭ C D E♭ F G A",
                    "B C♯ D♯ E F♯ G♯ A♯",
                ],
            ),
            (
                Scale::Minor,
                [
                    "C D E♭ F G A♭ B♭",
                    "C♯ D♯ E F♯ G♯ A B",
                    "D E F G A B♭ C",
                    "E♭ F G♭ A♭ B♭ B D♭",
                    "E F♯ G A B C D",
                    "F G A♭ B♭ C D♭ E♭",
                    "F♯ G♯ A B C♯ D E",
                    "G A B♭ C D E♭ F",
                    "G♯ A♯ B C♯ D♯ E F♯",
                    "A B C D E F G",
                    "B♭ C D♭ E♭ F G♭ A♭",
                    "B C♯ D E F♯ G A",
                ],
            ),
            (
                Scale::HarmonicMinor,
                [
                    "C D E♭ F G A♭ B",
                    "C♯ D♯ E F♯ G♯ A C",
                    "D E F G A B♭ C♯",
                    "E♭ F G♭ A♭ B♭ B D",
                    "E F♯ G A B C D♯",
                    "F G A♭ B♭ C D♭ E",
                    "F♯ G♯ A B C♯ D E♯",
                    "G A B♭ C D E♭ F♯",
                    "G♯ A♯ B C♯ D♯ E G",
                    "A B C D E F G♯",
                    "B♭ C D♭ E♭ F G♭ A",
                    "B C♯ D E F♯ G A♯",
                ],
            ),
            (
                Scale::Dorian,
                [
                    "C D E♭ F G A B♭",
                    "C♯ D♯ E F♯ G♯ A♯ B",
                    "D E F G A B C",
                    "E♭ F G♭ A♭ B♭ C D♭",
                    "E F♯ G A B C♯ D",
                    "F G A♭ B♭ C D E♭",
                    "F♯ G♯ A B C♯ D♯ E",
                    "G A B♭ C D E F",
                    "A♭ B♭ B D♭ E♭ F G♭",
                    "A B C D E F♯ G",
                    "B♭ C D♭ E♭ F G A♭",
                    "B C♯ D E F♯ G♯ A",
                ],
            ),
            (
                Scale::Mixolydian,
                [
                    "C D E F G A B♭",
                    "D♭ E♭ F G♭ A♭ B♭ B",
                    "D E F♯ G A B C",
                    "E♭ F G A♭ B♭ C D♭",
                    "E F♯ G♯ A B C♯ D",
                    "F G A B♭ C D E♭",
                    "F♯ G♯ A♯ B C♯ D♯ E",
                    "G A B C D E F",
                    "A♭ B♭ C D♭ E♭ F G♭",
                    "A B C♯ D E F♯ G",
                    "B♭ C D E♭ F G A♭",
                    "B C♯ D♯ E F♯ G♯ A",
                ],
            ),
            (
                Scale::MajorPentatonic,
                [
                    "C D E G A",
                    "D♭ E♭ F A♭ B♭",
                    "D E F♯ A B",
                    "E♭ F G B♭ C",
                    "E F♯ G♯ B C♯",
                    "F G A C D",
                    "F♯ G♯ A♯ C♯ D♯",
                    "G A B D E",
                    "A♭ B♭ C E♭ F",
                    "A B C♯ E F♯",
                    "B♭ C D F G",
                    "B C♯ D♯ F♯ G♯",
                ],
            ),
            (
                Scale::MinorPentatonic,
                [
                    "C E♭ F G B♭",
                    "C♯ E F♯ G♯ B",
                    "D F G A C",
                    "E♭ G♭ A♭ B♭ D♭",
                    "E G A B D",
                    "F A♭ B♭ C E♭",
                    "F♯ A B C♯ E",
                    "G B♭ C D F",
                    "G♯ B C♯ D♯ F♯",
                    "A C D E G",
                    "B♭ D♭ E♭ F A♭",
                    "B D E F♯ A",
                ],
            ),
            (
                Scale::Blues,
                [
                    "C E♭ F G♭ G B♭",
                    "C♯ E F♯ G G♯ B",
                    "D F G A♭ A C",
                    "E♭ G♭ A♭ A B♭ D♭",
                    "E G A B♭ B D",
                    "F A♭ B♭ B C E♭",
                    "F♯ A B C C♯ E",
                    "G B♭ C D♭ D F",
                    "G♯ B C♯ D D♯ F♯",
                    "A C D E♭ E G",
                    "B♭ D♭ E♭ E F A♭",
                    "B D E F F♯ A",
                ],
            ),
        ];
        assert_eq!(expected.map(|(scale, _)| scale), Scale::ALL);
        for (scale, keys) in expected {
            for (root, names) in (0..).zip(keys) {
                assert_eq!(notes(key(root, scale)), names, "{root} {scale:?}");
            }
        }
    }

    #[test]
    fn every_key_has_a_name_for_every_note() {
        for root in 0..12 {
            for scale in Scale::ALL {
                let key = key(root, scale);
                let mut names: Vec<_> = (0..12).map(|pitch| key.note_name(pitch)).collect();
                for bad in ["B♯", "C♭", "𝄪", "𝄫"] {
                    assert!(
                        !names.iter().any(|name| name.contains(bad)),
                        "{}",
                        key.name()
                    );
                }
                names.sort();
                names.dedup();
                assert_eq!(names.len(), 12, "{}: {names:?}", key.name());
            }
        }
        assert_eq!(key(5, Scale::Major).note_name(70), "B♭");
        assert_eq!(key(0, Scale::Major).note_name(70), "A♯");
    }

    #[test]
    fn a_song_and_a_part_keep_their_keys_and_undo() {
        use crate::{Command, Song};

        let mut song = Song::default();
        let track = song.tracks().next().expect("a song has a track").0;
        let clip = song.track(track).and_then(|track| track.clips().next());
        let clip = clip.expect("the track has a clip").0;
        let (f, d) = (key(5, Scale::Major), key(2, Scale::Minor));
        let before = song.clone();
        let undo = song.apply(Command::SetKey(Some(f))).unwrap();
        assert_ne!(song, before);
        assert_eq!(song.key_of(clip), Some(f));
        let own = song
            .apply(Command::SetPartKey(clip, Some(Some(d))))
            .unwrap();
        assert_eq!((song.key(), song.key_of(clip)), (Some(f), Some(d)));
        song.apply(Command::SetPartKey(clip, Some(None))).unwrap();
        assert_eq!(song.key_of(clip), None);
        song.apply(own).unwrap();
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn the_nearest_note_of_the_key_is_the_lower_of_two() {
        let c = key(0, Scale::Major);
        assert_eq!([60, 61, 63, 66].map(|p| c.nearest(p)), [60, 60, 62, 65]);
        assert_eq!(key(1, Scale::Major).nearest(127), 126);
        let near: Vec<_> = c.by_distance(61).take(4).collect();
        assert_eq!(near, [60, 62, 59, 64]);
        assert_eq!(c.by_distance(0).count(), 75);
        assert_eq!(
            [(60, 72), (60, 60), (61, 64)].map(|(a, b)| c.steps_between(a, b)),
            [7, 0, 2]
        );
        assert_eq!(key(11, Scale::Major).nearest(0), 1);
        assert_eq!((c.step(60, true), c.step(60, false)), (Some(62), Some(59)));
        assert_eq!((c.step(61, true), c.step(61, false)), (Some(62), Some(60)));
        assert_eq!((c.step(127, true), c.step(0, false)), (None, None));
    }
}
