//! What a pressed key plays when keys are kept to the song's key: one note of it, or a whole
//! chord that fits. The notes that come out are ordinary ones, so nothing after this needs to
//! know. Nothing here allocates, so it can run on the thread that listens to keyboards.

use crate::{Chord, ChordKind, Key, MIDI_MAX, Scale, Spread, Voicing, chord::MOST};

const MIDDLE_C: i32 = 60;
/// The chords start an octave below, where they are not shrill.
const CHORD_C: i32 = 48;
/// How far the lowest note of a smoothly moved chord may be from where it would be on its own.
const DRIFT: i32 = 12;
/// White keys in an octave.
const WHITES: i32 = 7;

/// How chords are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chords {
    /// From 3 to 5 notes.
    pub size: u8,
    pub spread: Spread,
    /// Each chord takes the inversion that moves least from the one before.
    pub smooth: bool,
}

impl Default for Chords {
    fn default() -> Self {
        Self {
            size: 3,
            spread: Spread::Close,
            smooth: false,
        }
    }
}

/// What keys do, once they are kept to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Play {
    pub key: Key,
    /// `None` for one note for each key.
    pub chords: Option<Chords>,
}

/// The white key at or to the left of a pitch, counting from middle C.
pub fn white_key(pitch: u8) -> i32 {
    const LEFT: [i32; 12] = [0, 0, 1, 1, 2, 3, 3, 4, 4, 5, 5, 6];
    let from = i32::from(pitch) - MIDDLE_C;
    from.div_euclid(12) * WHITES + LEFT[from.rem_euclid(12) as usize]
}

/// Semitones from C to the key's first note, the shorter way.
fn home(key: Key) -> i32 {
    let up = i32::from(key.root());
    if up > 6 { up - 12 } else { up }
}

/// The note of the key that the white key plays, counting from the one at middle C.
fn note_of(key: Key, white: i32) -> Option<u8> {
    let steps = key.scale_steps();
    let len = steps.len() as i32;
    let pitch = MIDDLE_C
        + home(key)
        + 12 * white.div_euclid(len)
        + i32::from(steps[white.rem_euclid(len) as usize]);
    u8::try_from(pitch).ok().filter(|pitch| *pitch <= MIDI_MAX)
}

impl Play {
    /// The chord that a pressed key plays, and the place of its root in the scale.
    pub fn chord(self, pitch: u8) -> Option<(Chord, usize)> {
        let size = self.chords?.size;
        let degree = white_key(pitch).rem_euclid(WHITES) as usize;
        Some((
            Chord::on_degree(self.key, degree, usize::from(size)),
            degree,
        ))
    }

    /// The lowest note that the chord of a pressed key has on its own.
    fn chord_low(self, pitch: u8) -> i32 {
        let white = white_key(pitch);
        let steps = self.key.seven();
        let step = steps[white.rem_euclid(WHITES) as usize];
        CHORD_C + home(self.key) + 12 * white.div_euclid(WHITES) + i32::from(step)
    }

    /// The numbers, for passing to another thread. See [`Play::unpack`].
    pub fn pack(play: Option<Self>) -> u32 {
        let Some(play) = play else {
            return 0;
        };
        let scale = Scale::ALL.iter().position(|scale| *scale == play.key.scale);
        let scale = scale.unwrap_or(0) as u32;
        let chords = play.chords.map_or(0, |chords| {
            1 | u32::from(chords.size) << 1
                | u32::from(chords.spread == Spread::Open) << 4
                | u32::from(chords.smooth) << 5
        });
        1 | u32::from(play.key.root()) << 1 | scale << 5 | chords << 9
    }

    pub fn unpack(packed: u32) -> Option<Self> {
        if packed & 1 == 0 {
            return None;
        }
        let scale = Scale::ALL.get((packed >> 5 & 0xF) as usize).copied();
        let chords = packed >> 9;
        Some(Self {
            key: Key::new((packed >> 1 & 0xF) as u8, scale.unwrap_or(Scale::Major)),
            chords: (chords & 1 == 1).then_some(Chords {
                size: (chords >> 1 & 7) as u8,
                spread: if chords >> 4 & 1 == 1 {
                    Spread::Open
                } else {
                    Spread::Close
                },
                smooth: chords >> 5 & 1 == 1,
            }),
        })
    }
}

/// Turns pressed keys into notes, and remembers the last chord for smooth movement.
#[derive(Clone, Copy, Debug, Default)]
pub struct Player {
    last: Voicing,
}

/// How far the notes of one chord move to another's: the furthest any voice moves, then all of
/// them together. Where one chord has more notes, a voice of the other splits, or two join.
/// The voices never cross, which is the pairing that moves least. It does not allocate.
fn movement(from: Voicing, to: Voicing) -> (u8, u32) {
    let (mut more, mut fewer) = (from.pitches(), to.pitches());
    if more.len() < fewer.len() {
        std::mem::swap(&mut more, &mut fewer);
    }
    if fewer.is_empty() {
        return (0, 0);
    }
    // The best way of pairing each number of notes from the bottom of both, first by the
    // furthest move alone.
    let best = |cost: &dyn Fn(u8) -> u32, join: fn(u32, u32) -> u32| {
        let mut row = [u32::MAX; MOST];
        for (place, &note) in more.iter().enumerate() {
            // From the top, so that each place still holds what the note below left there.
            for other in (0..fewer.len().min(place + 1)).rev() {
                let before = match (place, other) {
                    (0, _) => 0,
                    (_, 0) => row[0],
                    _ => row[other].min(row[other - 1]),
                };
                if before != u32::MAX {
                    row[other] = join(before, cost(note.abs_diff(fewer[other])));
                }
            }
        }
        row[fewer.len() - 1]
    };
    let most = best(&u32::from, u32::max);
    // Then by all of the moves, among the pairings that go no further than that.
    let all = best(
        &|far| {
            if u32::from(far) > most {
                u32::MAX
            } else {
                u32::from(far)
            }
        },
        u32::saturating_add,
    );
    (u8::try_from(most).unwrap_or(u8::MAX), all)
}

impl Player {
    /// The notes for a pressed key, and none if they would be past the ends. Without `play`,
    /// the key's own note.
    pub fn press(&mut self, play: Option<Play>, pitch: u8) -> Voicing {
        let Some(play) = play else {
            return Voicing::new([pitch]);
        };
        let (Some((chord, _)), Some(chords)) = (play.chord(pitch), play.chords) else {
            return Voicing::new(note_of(play.key, white_key(pitch)));
        };
        let low = play.chord_low(pitch);
        let voiced = |low: i32, inversion| {
            let low = u8::try_from(low).ok()?;
            chord.voicing(low, inversion, chords.spread)
        };
        let plain = voiced(low, 0).unwrap_or_default();
        let new = if chords.smooth && !self.last.pitches().is_empty() {
            let len = chord.kind.intervals().len().min(MOST);
            let near = [low - 12, low, low + 12]
                .into_iter()
                .flat_map(|low| (0..len).filter_map(move |inversion| voiced(low, inversion)))
                .filter(|voicing| (i32::from(voicing.pitches()[0]) - low).abs() <= DRIFT);
            near.min_by_key(|voicing| movement(self.last, *voicing))
                .unwrap_or(plain)
        } else {
            plain
        };
        self.last = new;
        new
    }
}

/// The places in the scale of the chords that most often follow the one at `degree`, likeliest
/// first. This is a small table of common moves, from basic theory.
pub fn follows(key: Key, degree: usize) -> &'static [usize] {
    const BRIGHT: [&[usize]; 7] = [
        &[3, 4, 5],
        &[4, 6],
        &[5, 3],
        &[4, 0, 1],
        &[0, 5],
        &[3, 1],
        &[0],
    ];
    const DARK: [&[usize]; 7] = [
        &[3, 5, 6],
        &[4, 0],
        &[5, 3],
        &[4, 6, 0],
        &[0, 5],
        &[2, 3, 6],
        &[2, 0],
    ];
    // A third of three semitones makes the home chord minor.
    let minor = matches!(
        Chord::on_degree(key, 0, 3).kind,
        ChordKind::Minor | ChordKind::Diminished
    );
    let table = if minor { DARK } else { BRIGHT };
    table[degree % 7]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(root: u8, scale: Scale) -> Key {
        Key::new(root, scale)
    }

    fn one(key: Key) -> Option<Play> {
        Some(Play { key, chords: None })
    }

    fn chords(key: Key, size: u8, smooth: bool) -> Option<Play> {
        let chords = Chords {
            size,
            smooth,
            ..Chords::default()
        };
        Some(Play {
            key,
            chords: Some(chords),
        })
    }

    fn pressed(play: Option<Play>, pitches: &[u8]) -> Vec<Vec<u8>> {
        let mut player = Player::default();
        let notes = pitches
            .iter()
            .map(|pitch| player.press(play, *pitch).pitches().to_vec());
        notes.collect()
    }

    fn flat(play: Option<Play>, pitches: &[u8]) -> Vec<u8> {
        pressed(play, pitches).concat()
    }

    #[test]
    fn without_play_a_key_is_its_own_note() {
        assert_eq!(flat(None, &[60, 61, 127]), [60, 61, 127]);
    }

    #[test]
    fn white_keys_walk_up_the_notes_of_the_key() {
        let whites = [60, 62, 64, 65, 67, 69, 71, 72];
        let c = key(0, Scale::Major);
        assert_eq!(flat(one(c), &whites), whites);
        assert_eq!(
            flat(one(key(2, Scale::Major)), &whites),
            [62, 64, 66, 67, 69, 71, 73, 74]
        );
        // A root above F sharp starts below middle C.
        assert_eq!(flat(one(key(9, Scale::Minor)), &whites[..3]), [57, 59, 60]);
        assert_eq!(
            flat(one(key(0, Scale::MajorPentatonic)), &whites[..6]),
            [60, 62, 64, 67, 69, 72]
        );
    }

    #[test]
    fn a_black_key_plays_what_the_white_one_to_its_left_does() {
        let d = one(key(2, Scale::Major));
        assert_eq!(flat(d, &[61, 70]), flat(d, &[60, 69]));
    }

    #[test]
    fn every_key_of_a_keyboard_lands_in_the_song_key() {
        for root in 0..12 {
            for scale in Scale::ALL {
                let key = key(root, scale);
                let pitches: Vec<u8> = (24..104).collect();
                for note in flat(one(key), &pitches) {
                    assert!(key.contains(note), "{root} {scale:?} {note}");
                }
            }
        }
    }

    #[test]
    fn a_key_plays_the_chord_of_its_place() {
        let c = key(0, Scale::Major);
        assert_eq!(
            pressed(chords(c, 3, false), &[60, 62, 71]),
            [[48, 52, 55], [50, 53, 57], [59, 62, 65]]
        );
        assert_eq!(pressed(chords(c, 4, false), &[67]), [[55, 59, 62, 65]]);
        // Past the ends, nothing is played.
        assert!(flat(chords(c, 3, false), &[0]).is_empty());
    }

    /// The furthest that any voice moves, for the best of every way of pairing them. Each
    /// note of the larger chord goes with one of the smaller, and each of those is used.
    fn best_of_every_order(from: &[u8], to: &[u8]) -> u8 {
        let (more, fewer) = if from.len() < to.len() {
            (to, from)
        } else {
            (from, to)
        };
        let ways = fewer.len().pow(more.len() as u32);
        let furthest = (0..ways).filter_map(|mut way| {
            let (mut used, mut furthest) = (0u8, 0);
            for &note in more {
                let other = way % fewer.len();
                way /= fewer.len();
                used |= 1 << other;
                furthest = furthest.max(note.abs_diff(fewer[other]));
            }
            (used.count_ones() as usize == fewer.len()).then_some(furthest)
        });
        furthest.min().unwrap()
    }

    #[test]
    fn smooth_movement_moves_no_voice_further_than_it_must() {
        let whites = [60, 62, 64, 65, 67, 69, 71];
        for (root, scale) in [
            (0, Scale::Major),
            (7, Scale::Major),
            (0, Scale::Minor),
            (9, Scale::Minor),
        ] {
            let key = key(root, scale);
            for (size, spread) in [3, 4, 5]
                .into_iter()
                .flat_map(|size| [(size, Spread::Close), (size, Spread::Open)])
            {
                let mut play = chords(key, size, true).unwrap();
                if let Some(chords) = &mut play.chords {
                    chords.spread = spread;
                }
                for (first, second) in whites
                    .into_iter()
                    .flat_map(|first| whites.map(|second| (first, second)))
                {
                    let mut player = Player::default();
                    let from = player.press(Some(play), first);
                    let to = player.press(Some(play), second);
                    let furthest = best_of_every_order(from.pitches(), to.pitches());
                    assert_eq!(movement(from, to).0, furthest);
                    // No other shape of the same chord near by moves less.
                    let (chord, _) = play.chord(second).unwrap();
                    let low = play.chord_low(second);
                    for octave in [-12, 0, 12] {
                        for inversion in 0..chord.kind.intervals().len() {
                            let low = (low + octave) as u8;
                            let Some(other) = chord.voicing(low, inversion, spread) else {
                                continue;
                            };
                            let drift = i32::from(other.pitches()[0]) - play.chord_low(second);
                            if drift.abs() <= DRIFT {
                                let other = best_of_every_order(from.pitches(), other.pitches());
                                assert!(
                                    furthest <= other,
                                    "{root} {scale:?} {size} {spread:?} {first} {second}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn smooth_movement_does_not_drift_away() {
        let play = chords(key(0, Scale::Major), 3, true);
        let mut player = Player::default();
        for pitch in [60, 65, 67, 60].into_iter().cycle().take(100) {
            let lowest = player.press(play, pitch).pitches()[0];
            assert!((36..=72).contains(&lowest), "{lowest}");
        }
    }

    #[test]
    fn settings_come_back_from_their_numbers() {
        assert_eq!(Play::unpack(Play::pack(None)), None);
        for root in 0..12 {
            for scale in Scale::ALL {
                for size in 3..=5 {
                    for (spread, smooth) in [(Spread::Close, true), (Spread::Open, false)] {
                        let chords = Some(Chords {
                            size,
                            spread,
                            smooth,
                        });
                        for chords in [None, chords] {
                            let play = Some(Play {
                                key: key(root, scale),
                                chords,
                            });
                            assert_eq!(Play::unpack(Play::pack(play)), play);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_chords_that_follow_depend_on_whether_home_is_minor() {
        assert_eq!(follows(key(0, Scale::Major), 4), [0, 5]);
        assert_eq!(follows(key(9, Scale::Minor), 0), [3, 5, 6]);
    }
}
