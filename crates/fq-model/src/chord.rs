//! Chords: what each is made of, what it is called, and which ones suit a key.

use crate::{Key, MIDI_MAX, sharp_name};

/// The most notes that a chord here has.
pub const MOST: usize = 5;

/// A kind of chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordKind {
    Major,
    Minor,
    Diminished,
    Augmented,
    Sus2,
    Sus4,
    Sixth,
    Minor6,
    Major7,
    Seventh,
    Minor7,
    HalfDiminished,
    Diminished7,
    Major9,
    Ninth,
    Minor9,
    Add9,
}

impl ChordKind {
    /// In the order that menus list them.
    pub const ALL: [Self; 17] = [
        Self::Major,
        Self::Minor,
        Self::Diminished,
        Self::Augmented,
        Self::Sus2,
        Self::Sus4,
        Self::Sixth,
        Self::Minor6,
        Self::Major7,
        Self::Seventh,
        Self::Minor7,
        Self::HalfDiminished,
        Self::Diminished7,
        Self::Major9,
        Self::Ninth,
        Self::Minor9,
        Self::Add9,
    ];

    /// Where two chords have the same notes and neither root is the lowest note, the one that
    /// comes first here is meant. So a suspended fourth comes before a suspended second, and a
    /// seventh before a sixth.
    const LIKELIEST: [Self; 17] = [
        Self::Major,
        Self::Minor,
        Self::Diminished,
        Self::Augmented,
        Self::Sus4,
        Self::Sus2,
        Self::Seventh,
        Self::Major7,
        Self::Minor7,
        Self::HalfDiminished,
        Self::Diminished7,
        Self::Sixth,
        Self::Minor6,
        Self::Ninth,
        Self::Major9,
        Self::Minor9,
        Self::Add9,
    ];

    /// Semitones above the root, from the lowest.
    pub fn intervals(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 4, 7],
            Self::Minor => &[0, 3, 7],
            Self::Diminished => &[0, 3, 6],
            Self::Augmented => &[0, 4, 8],
            Self::Sus2 => &[0, 2, 7],
            Self::Sus4 => &[0, 5, 7],
            Self::Sixth => &[0, 4, 7, 9],
            Self::Minor6 => &[0, 3, 7, 9],
            Self::Major7 => &[0, 4, 7, 11],
            Self::Seventh => &[0, 4, 7, 10],
            Self::Minor7 => &[0, 3, 7, 10],
            Self::HalfDiminished => &[0, 3, 6, 10],
            Self::Diminished7 => &[0, 3, 6, 9],
            Self::Major9 => &[0, 4, 7, 11, 14],
            Self::Ninth => &[0, 4, 7, 10, 14],
            Self::Minor9 => &[0, 3, 7, 10, 14],
            Self::Add9 => &[0, 4, 7, 14],
        }
    }

    /// What follows the root's name, as in "Am7".
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Major => "",
            Self::Minor => "m",
            Self::Diminished => "dim",
            Self::Augmented => "aug",
            Self::Sus2 => "sus2",
            Self::Sus4 => "sus4",
            Self::Sixth => "6",
            Self::Minor6 => "m6",
            Self::Major7 => "maj7",
            Self::Seventh => "7",
            Self::Minor7 => "m7",
            Self::HalfDiminished => "m7♭5",
            Self::Diminished7 => "dim7",
            Self::Major9 => "maj9",
            Self::Ninth => "9",
            Self::Minor9 => "m9",
            Self::Add9 => "add9",
        }
    }

    /// What a menu calls it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Major => "Major",
            Self::Minor => "Minor",
            Self::Diminished => "Diminished",
            Self::Augmented => "Augmented",
            Self::Sus2 => "Suspended 2nd",
            Self::Sus4 => "Suspended 4th",
            Self::Sixth => "6th",
            Self::Minor6 => "Minor 6th",
            Self::Major7 => "Major 7th",
            Self::Seventh => "7th",
            Self::Minor7 => "Minor 7th",
            Self::HalfDiminished => "Half diminished",
            Self::Diminished7 => "Diminished 7th",
            Self::Major9 => "Major 9th",
            Self::Ninth => "9th",
            Self::Minor9 => "Minor 9th",
            Self::Add9 => "Added 9th",
        }
    }

    /// The pitch classes of a chord of this kind on `root`, as bits.
    fn classes(self, root: u8) -> u16 {
        let intervals = self.intervals().iter();
        intervals.fold(0, |bits, interval| bits | 1 << ((root + interval) % 12))
    }
}

/// Whether the notes are packed together, or spread out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Spread {
    #[default]
    Close,
    /// Every second note from the bottom goes up an octave.
    Open,
}

/// The notes of a chord, from the lowest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Voicing {
    pitches: [u8; MOST],
    len: u8,
}

impl Voicing {
    /// Keeps the first [`MOST`], from the lowest.
    pub fn new(pitches: impl IntoIterator<Item = u8>) -> Self {
        let mut new = Self::default();
        for (place, pitch) in new.pitches.iter_mut().zip(pitches) {
            *place = pitch;
            new.len += 1;
        }
        new.pitches[..usize::from(new.len)].sort_unstable();
        new
    }

    pub fn pitches(&self) -> &[u8] {
        &self.pitches[..usize::from(self.len)]
    }
}

/// A root and a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    /// Semitones above C, under 12.
    pub root: u8,
    pub kind: ChordKind,
}

impl Chord {
    pub fn new(root: u8, kind: ChordKind) -> Self {
        Self {
            root: root % 12,
            kind,
        }
    }

    /// Such as "Am7", or "C/E" when `bass` is not the root. Notes are spelt for the key.
    pub fn name(self, key: Option<Key>, bass: Option<u8>) -> String {
        let note = |pitch| key.map_or_else(|| sharp_name(pitch).into(), |key| key.note_name(pitch));
        let mut name: String = note(self.root);
        name.push_str(self.kind.suffix());
        if let Some(bass) = bass.filter(|bass| bass % 12 != self.root) {
            name.push('/');
            name.push_str(&note(bass));
        }
        name
    }

    /// The chord that these notes make, if it is clear which. At least three different notes
    /// are needed, and they must be all of one chord's and no others. Where two chords have
    /// the same notes, the one whose root is lowest is meant, and neither if neither is.
    pub fn of(pitches: impl IntoIterator<Item = u8>) -> Option<Self> {
        let mut classes = 0u16;
        let mut bass = u8::MAX;
        for pitch in pitches {
            classes |= 1 << (pitch % 12);
            bass = bass.min(pitch);
        }
        let (chord, clear) = Self::read(classes, bass)?;
        clear.then_some(chord)
    }

    /// The likeliest chord of these pitch classes over this lowest note, and whether it is the
    /// only likely one. Everything that names chords reads them here, so that no two places
    /// call the same notes differently.
    pub(crate) fn read(classes: u16, bass: u8) -> Option<(Self, bool)> {
        if classes.count_ones() < 3 {
            return None;
        }
        let fits = |chord: &Self| chord.kind.classes(chord.root) == classes;
        let mut from_bass = ChordKind::LIKELIEST
            .map(|kind| Self::new(bass, kind))
            .into_iter();
        if let Some(chord) = from_bass.find(fits) {
            return Some((chord, true));
        }
        let mut found = ChordKind::LIKELIEST
            .into_iter()
            .flat_map(|kind| (0..12).map(move |root| Self { root, kind }))
            .filter(fits);
        let first = found.next()?;
        Some((first, found.next().is_none()))
    }

    /// The chord of the key that has `pitch` as its root: thirds stacked on the scale, with
    /// `size` notes, from 3 to 5. `None` if `pitch` is not one of the key's seven notes.
    pub fn in_key(key: Key, pitch: u8, size: usize) -> Option<Self> {
        let steps = key.seven();
        let above = (pitch % 12 + 12 - key.root()) % 12;
        let degree = steps.iter().position(|step| *step == above)?;
        Some(Self::on_degree(key, degree, size))
    }

    /// The same, by the place of the root in the scale, where the first note is 0.
    pub fn on_degree(key: Key, degree: usize, size: usize) -> Self {
        let steps = key.seven();
        let degree = degree % steps.len();
        let root = (key.root() + steps[degree]) % 12;
        let classes = |size: usize| {
            let thirds = (0..size).map(|n| steps[(degree + 2 * n) % steps.len()]);
            thirds.fold(0u16, |bits, step| bits | 1 << ((key.root() + step) % 12))
        };
        // Some stacks have no usual name, and then a smaller chord is meant.
        let mut sizes = (3..=size.clamp(3, MOST)).rev();
        let kind = sizes.find_map(|size| {
            let wanted = classes(size);
            let mut kinds = ChordKind::ALL.into_iter();
            kinds.find(|kind| kind.classes(root) == wanted)
        });
        Self {
            root,
            // Every third on a major or minor scale, and on the modes, makes a triad.
            kind: kind.unwrap_or(ChordKind::Major),
        }
    }

    /// The notes of the chord with its root at or above `low`. Each inversion puts the next
    /// note of the chord at the bottom, and the others close above it. `None` if a note
    /// would be past the highest pitch.
    pub fn voicing(self, low: u8, inversion: usize, spread: Spread) -> Option<Voicing> {
        let root = u16::from(low) + u16::from((self.root + 12 - low % 12) % 12);
        let intervals = self.kind.intervals();
        let mut pitches = [0u16; MOST];
        let pitches = &mut pitches[..intervals.len()];
        let inversion = inversion % intervals.len();
        let lowest = u16::from(intervals[inversion] % 12);
        for (pitch, interval) in pitches.iter_mut().zip(intervals) {
            let interval = u16::from(*interval);
            *pitch = root
                + match inversion {
                    0 => interval,
                    _ => lowest + (interval + 24 - lowest) % 12,
                };
        }
        pitches.sort_unstable();
        if spread == Spread::Open {
            for pitch in pitches.iter_mut().skip(1).step_by(2) {
                *pitch += 12;
            }
        }
        if pitches.iter().any(|pitch| *pitch > u16::from(MIDI_MAX)) {
            return None;
        }
        Some(Voicing::new(pitches.iter().map(|pitch| *pitch as u8)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scale;

    fn c() -> Key {
        Key::new(0, Scale::Major)
    }

    fn names(key: Key, size: usize) -> String {
        let chords = (0..7).map(|degree| Chord::on_degree(key, degree, size));
        let names: Vec<_> = chords.map(|chord| chord.name(Some(key), None)).collect();
        names.join(" ")
    }

    #[test]
    fn the_chords_of_a_key_are_the_usual_ones() {
        assert_eq!(names(c(), 3), "C Dm Em F G Am Bdim");
        assert_eq!(names(c(), 4), "Cmaj7 Dm7 Em7 Fmaj7 G7 Am7 Bm7♭5");
        // Em7 has no 9th with a usual name here, and nor has Bm7♭5.
        assert_eq!(names(c(), 5), "Cmaj9 Dm9 Em7 Fmaj9 G9 Am9 Bm7♭5");
        let a = Key::new(9, Scale::Minor);
        assert_eq!(names(a, 3), "Am Bdim C Dm Em F G");
        let f = Key::new(5, Scale::Major);
        assert_eq!(names(f, 3), "F Gm Am B♭ C Dm Edim");
        // A scale of five or six notes takes the chords of the one it is spelt as.
        assert_eq!(names(Key::new(0, Scale::MajorPentatonic), 3), names(c(), 3));
    }

    #[test]
    fn only_a_note_of_the_seven_has_a_chord_of_the_key() {
        assert_eq!(
            Chord::in_key(c(), 62, 3),
            Some(Chord::new(2, ChordKind::Minor))
        );
        assert_eq!(Chord::in_key(c(), 61, 3), None);
    }

    #[test]
    fn a_chord_is_named_from_its_notes() {
        let named = |pitches: &[u8]| {
            let bass = pitches.iter().min().copied();
            Chord::of(pitches.iter().copied()).map(|chord| chord.name(Some(c()), bass))
        };
        assert_eq!(named(&[60, 64, 67]).as_deref(), Some("C"));
        assert_eq!(named(&[64, 67, 72]).as_deref(), Some("C/E"));
        assert_eq!(named(&[48, 64, 67, 72]).as_deref(), Some("C"));
        assert_eq!(named(&[57, 60, 64, 67]).as_deref(), Some("Am7"));
        // The same notes are a sixth over C, as the lowest note says.
        assert_eq!(named(&[60, 64, 67, 69]).as_deref(), Some("C6"));
        // Two chords have these notes, and the lowest says which.
        assert_eq!(named(&[60, 62, 67]).as_deref(), Some("Csus2"));
        assert_eq!(named(&[67, 72, 74]).as_deref(), Some("Gsus4"));
    }

    #[test]
    fn an_unclear_chord_has_no_name() {
        // Too few notes, notes that make no chord, and two chords with neither root lowest.
        assert_eq!(Chord::of([60, 64]), None);
        assert_eq!(Chord::of([60, 72, 64]), None);
        assert_eq!(Chord::of([60, 61, 62]), None);
        assert_eq!(Chord::of([62, 67, 72]), None);
    }

    #[test]
    fn inversions_and_spread_move_notes_up_by_octaves() {
        let c = Chord::new(0, ChordKind::Major);
        let voiced = |inversion, spread| {
            let voicing = c.voicing(60, inversion, spread);
            voicing.map(|voicing| voicing.pitches().to_vec())
        };
        assert_eq!(voiced(0, Spread::Close), Some(vec![60, 64, 67]));
        assert_eq!(voiced(1, Spread::Close), Some(vec![64, 67, 72]));
        assert_eq!(voiced(2, Spread::Close), Some(vec![67, 72, 76]));
        assert_eq!(voiced(3, Spread::Close), Some(vec![60, 64, 67]));
        assert_eq!(voiced(0, Spread::Open), Some(vec![60, 67, 76]));
        // The root is at or above the note asked for, and nothing goes past the top.
        let g = Chord::new(7, ChordKind::Major).voicing(60, 0, Spread::Close);
        assert_eq!(g.map(|g| g.pitches()[0]), Some(67));
        assert_eq!(c.voicing(124, 0, Spread::Close), None);
    }

    #[test]
    fn every_inversion_has_its_own_note_at_the_bottom() {
        for kind in ChordKind::ALL {
            let chord = Chord::new(0, kind);
            for (inversion, interval) in kind.intervals().iter().enumerate() {
                let voicing = chord.voicing(60, inversion, Spread::Close).unwrap();
                let bottom = voicing.pitches()[0] % 12;
                assert_eq!(bottom, interval % 12, "{kind:?} {inversion}");
            }
        }
    }
}
