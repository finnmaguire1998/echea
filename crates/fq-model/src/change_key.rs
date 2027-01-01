//! Moving the notes of a song, or of one clip, when its key changes.

use std::collections::BTreeMap;

use crate::{ClipId, Command, Key, MIDI_MAX, Note, NoteId, Song, TrackId};

/// A note would go past the highest or lowest pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfRange {
    pub track: TrackId,
}

/// How many semitones the first note moves from one key to another, the shorter way: from
/// 5 down to 6 up.
pub fn semitones(from: Key, to: Key) -> i16 {
    let up = (i16::from(to.root()) - i16::from(from.root())).rem_euclid(12);
    if up > 6 { up - 12 } else { up }
}

/// Everything to change so that the song, or one clip, goes from its key to `to`. Without a
/// key to come from, only the key changes. Tracks that `stays` says so are left alone.
/// Refused if a note would leave the range from 0 to 127.
///
/// With the whole song, a clip with a key of its own moves as far as the song does and keeps
/// its scale, and one whose own key is none moves too.
pub fn change_key(
    song: &Song,
    only: Option<ClipId>,
    to: Key,
    stays: impl Fn(TrackId) -> bool,
) -> Result<Vec<Command>, OutOfRange> {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut keys = Vec::new();
    let from = match only {
        Some(clip) => {
            keys.push(Command::SetPartKey(clip, Some(Some(to))));
            song.key_of(clip)
        }
        None => {
            keys.push(Command::SetKey(Some(to)));
            song.key()
        }
    };
    let Some(from) = from else { return Ok(keys) };
    let by = semitones(from, to);
    for (track, contents) in song.tracks() {
        if stays(track) {
            continue;
        }
        for (id, clip) in contents.clips() {
            if only.is_some_and(|only| only != id) {
                continue;
            }
            // The scales that its notes go from and to, if it has any.
            let scales = match clip.own_key() {
                Some(Some(own)) if only.is_none() => {
                    let root = (i16::from(own.root()) + by).rem_euclid(12) as u8;
                    let new = Key::new(root, own.scale);
                    keys.push(Command::SetPartKey(id, Some(Some(new))));
                    None
                }
                Some(None) if only.is_none() => None,
                _ => Some((from, to)),
            };
            let notes: Vec<_> = clip.notes().collect();
            let pitches = moved(&notes, by, scales);
            for ((note_id, note), pitch) in notes.into_iter().zip(pitches) {
                let pitch = u8::try_from(pitch).ok().filter(|pitch| *pitch <= MIDI_MAX);
                let pitch = pitch.ok_or(OutOfRange { track })?;
                if pitch == note.pitch {
                    continue;
                }
                let note = Note { pitch, ..note };
                removed.push(Command::RemoveNote(note_id));
                added.push(match clip.note_moves(note_id) {
                    Some(moves) => {
                        Command::AddMovingNote(id, note_id, note, Box::new(moves.clone()))
                    }
                    None => Command::AddNote(id, note_id, note),
                });
            }
        }
    }
    // All go before any comes back, so that none is in the way of another.
    removed.append(&mut added);
    removed.append(&mut keys);
    Ok(removed)
}

/// Where each note of a clip goes: `by` semitones, and from one scale to the other if they
/// have as many notes. A note that would then sound together with another of its pitch only
/// goes the semitones.
fn moved(notes: &[(NoteId, Note)], by: i16, scales: Option<(Key, Key)>) -> Vec<i16> {
    let plain: Vec<_> = notes
        .iter()
        .map(|(_, note)| i16::from(note.pitch) + by)
        .collect();
    let Some((from, to)) = scales else {
        return plain;
    };
    let (old, new) = (from.scale.steps(), to.scale.steps());
    if old.len() != new.len() {
        return plain;
    }
    let mut pitches: Vec<_> = notes
        .iter()
        .zip(&plain)
        .map(|((_, note), plain)| {
            let above = (note.pitch % 12 + 12 - from.root()) % 12;
            let degree = old.iter().position(|step| *step == above);
            let change = degree.map_or(0, |i| i16::from(new[i]) - i16::from(old[i]));
            plain + change
        })
        .collect();
    let mut in_order: Vec<_> = (0..notes.len()).collect();
    in_order.sort_unstable_by_key(|i| notes[*i].1.start);
    // Notes that only go the semitones cannot meet each other, so this comes to an end.
    loop {
        let mut again = false;
        // For each pitch, the note so far that ends last.
        let mut last = BTreeMap::<i16, usize>::new();
        for &i in &in_order {
            let note = notes[i].1;
            if let Some(&before) = last.get(&pitches[i])
                && note.start < notes[before].1.end()
            {
                for meets in [i, before] {
                    again |= pitches[meets] != plain[meets];
                    pitches[meets] = plain[meets];
                }
                continue;
            }
            last.insert(pitches[i], i);
        }
        if !again {
            return pitches;
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_time::TICKS_PER_SIXTEENTH as STEP;

    use super::*;
    use crate::tests::{CLIP, note};
    use crate::{NoteMoveKind, Scale};

    const MAJOR: Scale = Scale::Major;
    const MINOR: Scale = Scale::Minor;

    fn key(root: u8, scale: Scale) -> Key {
        Key::new(root, scale)
    }

    /// A song in this key with these notes, given as pitch and step, each one step long.
    fn song(from: Key, notes: &[(u8, i64)]) -> Song {
        let mut song = Song::default();
        song.apply(Command::SetKey(Some(from))).unwrap();
        for (pitch, step) in notes {
            let add = Command::AddNote(CLIP, song.new_note_id(), note(*pitch, *step, 1));
            song.apply(add).unwrap();
        }
        song
    }

    fn run(song: &mut Song, only: Option<ClipId>, to: Key) {
        for command in change_key(song, only, to, |_| false).unwrap() {
            song.apply(command).unwrap();
        }
    }

    /// In the order that the notes were added.
    fn pitches(song: &Song) -> Vec<u8> {
        song.notes().map(|(_, note)| note.pitch).collect()
    }

    #[test]
    fn every_pair_of_first_notes_moves_the_shorter_way() {
        for from in 0..12 {
            for to in 0..12 {
                let mut song = song(key(from, MAJOR), &[(60 + from, 0), (64 + from, 4)]);
                run(&mut song, None, key(to, MAJOR));
                let by = semitones(key(from, MAJOR), key(to, MAJOR));
                assert!((-5..=6).contains(&by), "{from} to {to}: {by}");
                assert_eq!((i16::from(from) + by).rem_euclid(12), i16::from(to));
                let moved = |pitch: u8| (i16::from(pitch) + by) as u8;
                assert_eq!(pitches(&song), [moved(60 + from), moved(64 + from)]);
                assert_eq!(song.key(), Some(key(to, MAJOR)));
            }
        }
    }

    #[test]
    fn to_minor_and_back_gives_the_same_song() {
        let scale: Vec<_> = [60, 62, 64, 65, 67, 69, 71, 72]
            .into_iter()
            .zip(0..)
            .collect();
        let mut song = song(key(0, MAJOR), &scale);
        let original = song.clone();
        run(&mut song, None, key(0, MINOR));
        assert_eq!(pitches(&song), [60, 62, 63, 65, 67, 68, 70, 72]);
        run(&mut song, None, key(0, MAJOR));
        assert_eq!(song, original);
    }

    #[test]
    fn a_note_outside_the_scale_keeps_its_distance_from_the_first_note() {
        let mut song = song(key(0, MAJOR), &[(61, 0), (66, 4)]);
        run(&mut song, None, key(2, MINOR));
        assert_eq!(pitches(&song), [63, 68]);
    }

    #[test]
    fn two_notes_never_become_one() {
        // E would land on the E♭ that sounds with it, so it stays. The later E moves.
        let mut song = song(key(0, MAJOR), &[(63, 0), (64, 0), (64, 4)]);
        run(&mut song, None, key(0, MINOR));
        assert_eq!(pitches(&song), [63, 64, 63]);
        // Counted from the new first note.
        let mut song = self::song(key(0, MAJOR), &[(63, 0), (64, 0)]);
        run(&mut song, None, key(2, MINOR));
        assert_eq!(pitches(&song), [65, 66]);
    }

    #[test]
    fn scales_with_different_numbers_of_notes_only_move() {
        let mut song = song(key(0, MAJOR), &[(64, 0), (71, 4)]);
        run(&mut song, None, key(0, Scale::Blues));
        assert_eq!(pitches(&song), [64, 71]);
        run(&mut song, None, key(2, MAJOR));
        assert_eq!(pitches(&song), [66, 73]);
    }

    #[test]
    fn hidden_notes_move_and_a_note_keeps_its_movements() {
        let mut song = song(key(0, MAJOR), &[(60, 0), (64, 200)]);
        let ids: Vec<_> = song.notes().map(|(id, _)| id).collect();
        song.apply(Command::SetNoteMoves(
            ids[0],
            NoteMoveKind::Pitch,
            vec![(0, 5)],
        ))
        .unwrap();
        song.apply(Command::SwitchNote(ids[1], false)).unwrap();
        run(&mut song, None, key(2, MAJOR));
        assert_eq!(pitches(&song), [62, 66]);
        let moves = song.note_moves(ids[0]).unwrap();
        assert_eq!(moves.points(NoteMoveKind::Pitch), [(0, 5)]);
        assert!(!song.is_on(ids[1]));
        assert_eq!(song.note(ids[1]).unwrap().start, 200 * STEP);
    }

    #[test]
    fn a_part_with_a_key_of_its_own_moves_as_far_and_keeps_its_scale() {
        for (own, after) in [(Some(key(9, MINOR)), Some(key(11, MINOR))), (None, None)] {
            let mut song = song(key(0, MAJOR), &[(64, 0)]);
            song.apply(Command::SetPartKey(CLIP, Some(own))).unwrap();
            run(&mut song, None, key(2, MINOR));
            assert_eq!(pitches(&song), [66]);
            assert_eq!(song.clip(CLIP).unwrap().own_key(), Some(after));
            assert_eq!(song.key(), Some(key(2, MINOR)));
        }
    }

    #[test]
    fn only_one_part_moves_when_asked() {
        let mut song = song(key(0, MAJOR), &[(64, 0)]);
        song.apply(Command::SetPartKey(CLIP, Some(Some(key(0, MAJOR)))))
            .unwrap();
        run(&mut song, Some(CLIP), key(0, MINOR));
        assert_eq!(pitches(&song), [63]);
        assert_eq!(song.key(), Some(key(0, MAJOR)));
        assert_eq!(
            song.clip(CLIP).unwrap().own_key(),
            Some(Some(key(0, MINOR)))
        );
    }

    #[test]
    fn a_track_that_stays_is_left_alone() {
        let song = song(key(0, MAJOR), &[(64, 0)]);
        let track = song.tracks().next().unwrap().0;
        let commands = change_key(&song, None, key(2, MAJOR), |id| id == track).unwrap();
        assert_eq!(commands, [Command::SetKey(Some(key(2, MAJOR)))]);
    }

    #[test]
    fn a_note_that_would_leave_the_range_refuses_everything() {
        let track = Song::default().tracks().next().unwrap().0;
        for (pitch, to) in [(127, 2), (2, 7)] {
            let song = song(key(0, MAJOR), &[(60, 0), (pitch, 4)]);
            let refused = change_key(&song, None, key(to, MAJOR), |_| false);
            assert_eq!(refused, Err(OutOfRange { track }));
        }
    }

    #[test]
    fn without_a_key_to_come_from_only_the_key_changes() {
        let mut song = song(key(0, MAJOR), &[(64, 0)]);
        song.apply(Command::SetKey(None)).unwrap();
        run(&mut song, None, key(2, MAJOR));
        assert_eq!(pitches(&song), [64]);
        assert_eq!(song.key(), Some(key(2, MAJOR)));
    }

    #[test]
    fn a_full_song_can_be_moved() {
        let many: Vec<_> = (0..Song::MOST_NOTES as i64 / 2)
            .map(|step| (64, step))
            .collect();
        let mut song = song(key(0, MAJOR), &many);
        run(&mut song, None, key(1, MAJOR));
        assert!(
            song.notes()
                .all(|(_, note): (NoteId, Note)| note.pitch == 65)
        );
    }
}
