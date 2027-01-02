//! Timing: how much closer to the grid a clip sounds than it was played.
//!
//! The notes of a clip stay where they were played. What is heard is worked out from them each
//! time, so that the timing can be changed, or taken off, at any time.

use std::collections::{BTreeMap, BTreeSet};

use fq_time::grid::GridSize;

use crate::{Clip, ClipId, Command, EditError, Note, NoteId, Song};

/// How much closer to the grid a clip sounds than it was played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub grid: GridSize,
    /// In percent of the way, from 1 to 100.
    pub strength: u8,
}

impl Timing {
    pub(crate) fn check(self) -> Result<(), EditError> {
        if (1..=100).contains(&self.strength) {
            Ok(())
        } else {
            Err(EditError::BadTiming)
        }
    }
}

impl Clip {
    /// `None` is as played.
    pub fn timing(&self) -> Option<Timing> {
        self.timing
    }

    /// Checked when the clip joins a song.
    pub fn with_timing(mut self, timing: Option<Timing>) -> Self {
        self.timing = timing;
        self
    }

    /// The notes as they sound, with the ids they have, in the order of [`notes`](Self::notes).
    /// In content time, as those are.
    ///
    /// With a [`Timing`], each goes part of the way to where [`quantised`] puts it. No note is
    /// lost or passes another of its pitch. Those that start after the end of the content are
    /// left as they are.
    pub fn heard_notes(&self) -> Vec<(NoteId, Note)> {
        // One that is off is not heard, and moves no other.
        let on = self.notes().filter(|(id, _)| self.is_on(*id));
        let mut notes: Vec<_> = on.collect();
        let Some(Timing { grid, strength }) = self.timing else {
            return notes;
        };
        let end = self.times.content_end();
        let inside: Vec<_> = (notes.iter().copied())
            .filter(|(_, note)| note.start < end)
            .collect();
        let lines: BTreeMap<_, _> = (quantised(&inside, grid, end).into_iter())
            .map(|(id, note)| (id, note.start))
            .collect();
        let mut in_order: Vec<_> = (0..notes.len()).collect();
        in_order.sort_unstable_by_key(|i| order(&notes[*i].1));
        for (id, note) in &mut notes {
            let Some(line) = lines.get(id) else { continue };
            // This division rounds towards where the note was played, so that no two that go
            // different ways can meet.
            let by = (line - note.start) * i64::from(strength) / 100;
            if by != 0 {
                note.start += by;
                note.length = note.length.min(end - note.start);
            }
        }
        // Every note is still before the same others, so only the next one can be in the way.
        for pair in in_order.windows(2) {
            let next = notes[pair[1]].1;
            let note = &mut notes[pair[0]].1;
            if note.pitch == next.pitch {
                note.length = note.length.min(next.start - note.start);
            }
        }
        notes
    }
}

impl Song {
    /// See [`Command::SetTiming`].
    pub(crate) fn set_timing(
        &mut self,
        id: ClipId,
        timing: Option<Timing>,
    ) -> Result<Command, EditError> {
        let clip = self.clip_mut(id)?;
        if let Some(timing) = timing {
            timing.check()?;
        }
        let old = std::mem::replace(&mut clip.timing, timing);
        Ok(Command::SetTiming(id, old))
    }
}

fn order(note: &Note) -> (u8, i64) {
    (note.pitch, note.start)
}

/// Moves the start of every note to the nearest line of the grid, and returns those that
/// change. Lengths stay, unless a note would run into the next one of its pitch or past
/// `end`.
///
/// No note is ever lost. If two of one pitch belong on the same line, the nearer one moves,
/// or the later one if they are equally near. The other stays as it was played, and so does
/// one whose nearest line is `end` itself.
pub fn quantised(notes: &[(NoteId, Note)], size: GridSize, end: i64) -> Vec<(NoteId, Note)> {
    let every = notes.iter().map(|(id, _)| *id).collect();
    quantised_among(notes, &every, size, end)
}

/// As [`quantised`], but moves only the chosen notes. One that would land on another note, or
/// have to pass it, stays. The others can only be shortened.
pub fn quantised_among(
    notes: &[(NoteId, Note)],
    chosen: &BTreeSet<NoteId>,
    size: GridSize,
    end: i64,
) -> Vec<(NoteId, Note)> {
    let mut old = notes.to_vec();
    old.sort_by_key(|(_, note)| order(note));
    // The nearest note on each side of every note that is not chosen, so that many close
    // together do not take long.
    let is_fixed = |i: &usize| !chosen.contains(&old[*i].0);
    let nearest_fixed = |places: &mut dyn Iterator<Item = usize>| {
        let mut last = None;
        let mut nearest = vec![None; old.len()];
        for i in places {
            nearest[i] = last;
            last = Some(i).filter(is_fixed).or(last);
        }
        nearest
    };
    let before = nearest_fixed(&mut (0..old.len()));
    let after = nearest_fixed(&mut (0..old.len()).rev());
    let in_the_way = |i: usize, line: i64| {
        let note = old[i].1;
        let between = note.start.min(line)..=note.start.max(line);
        let mut others = before[i].into_iter().chain(after[i]).map(|j| old[j].1);
        others.any(|other| other.pitch == note.pitch && between.contains(&other.start))
    };
    // The note that gets each line of each pitch, and how far away it is.
    let mut winners = BTreeMap::new();
    for (i, (id, note)) in old.iter().enumerate() {
        let line = size.nearest(note.start);
        if !chosen.contains(id) || line >= end || in_the_way(i, line) {
            continue;
        }
        let away = (note.start - line).abs();
        let winner = winners.entry((note.pitch, line)).or_insert((away, i));
        if away <= winner.0 {
            *winner = (away, i);
        }
    }
    let mut new = old.clone();
    for ((_, line), (_, i)) in winners {
        let note = &mut new[i].1;
        if note.start != line {
            note.start = line;
            note.length = note.length.min(end - line);
        }
    }
    // Every note is still before the same others, so only the next one can be in the way.
    for i in 1..new.len() {
        let next = new[i].1;
        let note = &mut new[i - 1].1;
        if note.pitch == next.pitch {
            note.length = note.length.min(next.start - note.start);
        }
    }
    let pairs = new.into_iter().zip(old);
    pairs
        .filter(|(new, old)| new != old)
        .map(|(new, _)| new)
        .collect()
}

#[cfg(test)]
mod tests {
    use fq_time::bar_start;

    use super::*;
    use crate::tests::{CLIP, random_numbers};
    use crate::{ClipTimes, Placed, TrackId, What};

    const LOOP: i64 = 645_120;

    fn note(pitch: u8, start: i64, end: i64) -> Note {
        Note {
            pitch,
            start,
            length: end - start,
            velocity: 100,
        }
    }

    #[test]
    fn timing_moves_a_note_part_of_the_way() {
        // 1,000 ticks after the second sixteenth.
        let played = Note {
            pitch: 60,
            start: 21_160,
            length: 5_000,
            velocity: 100,
        };
        let clip =
            Clip::new(ClipTimes::new(0, bar_start(1))).with_notes([(NoteId::new(0), played)]);
        let start = |strength| {
            let timing = Timing {
                grid: GridSize::Sixteenth,
                strength,
            };
            clip.clone().with_timing(Some(timing)).heard_notes()[0]
                .1
                .start
        };
        assert_eq!([50, 75, 100].map(start), [20_660, 20_410, 20_160]);
        let clip = clip.with_timing(None);
        assert_eq!(clip.heard_notes(), [(NoteId::new(0), played)]);
    }

    #[test]
    fn it_rounds_towards_where_the_note_was_played() {
        let step = GridSize::Sixteenth.ticks();
        for (away, strength, left) in [
            (1, 50, 1),
            (-1, 50, -1),
            (3, 50, 2),
            (-3, 50, -2),
            (3, 99, 1),
            (-3, 100, 0),
            (100, 1, 99),
        ] {
            let clip = Clip::new(ClipTimes::new(0, LOOP)).with_notes([sized(0, step + away, 9)]);
            let timing = Timing {
                grid: GridSize::Sixteenth,
                strength,
            };
            let heard = clip.with_timing(Some(timing)).heard_notes();
            assert_eq!(heard, [sized(0, step + left, 9)], "{away} {strength}");
        }
    }

    #[test]
    fn random_melodies_keep_every_note_in_order_at_any_strength() {
        let mut below = random_numbers(0x9E37_79B9_7F4A_7C15);
        let mut random = |limit: i64| below(limit as u64) as i64;
        let (mut moved, mut hidden) = (0, 0);
        for turn in 0..10_000 {
            let grid = GridSize::ALL[turn % GridSize::ALL.len()];
            let end = LOOP - random(2) * random(LOOP / 2);
            // Newer notes can come before older ones.
            let mut played = Vec::new();
            for pitch in [64, 60, 61] {
                let mut at = random(40_000);
                while at < LOOP {
                    let length = 1 + random(50_000);
                    // Some start after the end of the content, and none go past it.
                    let stop = if at < end {
                        (at + length).min(end)
                    } else {
                        at + length
                    };
                    played.push(sized_on(played.len() as u64, pitch, at, stop - at));
                    at += length + random(3) * random(20_000);
                }
            }
            let clip = Clip::new(ClipTimes::new(0, end)).with_notes(played.clone());
            assert_eq!(clip.check(), Ok(()));
            for strength in [50, 75, 100, 1 + random(100) as u8] {
                let clip = clip.clone().with_timing(Some(Timing { grid, strength }));
                assert!(clip.notes().eq(played.iter().copied()), "turn {turn}");
                let heard = clip.heard_notes();
                assert_eq!(heard.len(), played.len());
                for ((id, old), (new_id, new)) in played.iter().zip(&heard) {
                    let same = (id, old.pitch, old.velocity) == (new_id, new.pitch, new.velocity);
                    assert!(
                        same && (1..=old.length).contains(&new.length),
                        "turn {turn}"
                    );
                    if old.start >= end {
                        assert_eq!(old, new, "turn {turn}");
                        hidden += 1;
                    } else {
                        assert!(new.start >= 0 && new.end() <= end, "turn {turn}");
                        moved += usize::from(old.start != new.start);
                    }
                }
                // Also checks that none overlap.
                let as_heard = clip.clone().with_notes(heard.iter().copied());
                assert_eq!(as_heard.check(), Ok(()), "turn {turn}");
                let by_time = |notes: &[(NoteId, Note)]| -> Vec<_> {
                    let mut notes = notes.to_vec();
                    notes.sort_by_key(|(_, note)| order(note));
                    notes.into_iter().map(|(id, _)| id).collect()
                };
                assert_eq!(by_time(&heard), by_time(&played), "turn {turn}");
                if strength == 100 {
                    let inside = played.iter().filter(|(_, note)| note.start < end);
                    let inside: Vec<_> = inside.copied().collect();
                    let expected = with_changes(&played, &quantised(&inside, grid, end));
                    let mut heard = heard;
                    heard.sort_by_key(|(_, note)| order(note));
                    assert_eq!(heard, expected, "turn {turn}");
                }
            }
        }
        assert!(moved > 100_000 && hidden > 10_000, "{moved} {hidden}");
    }

    #[test]
    fn a_strength_outside_1_to_100_is_refused() {
        let mut song = Song::default();
        let set = |strength| {
            let grid = GridSize::Eighth;
            Command::SetTiming(CLIP, Some(Timing { grid, strength }))
        };
        for strength in [0, 101, 255] {
            assert_eq!(song.apply(set(strength)), Err(EditError::BadTiming));
            let timing = Timing {
                grid: GridSize::Bar,
                strength,
            };
            let clip = Clip::new(ClipTimes::new(bar_start(4), LOOP)).with_timing(Some(timing));
            let add = Command::AddClip(TrackId::new(0), song.new_clip_id(), Box::new(clip));
            assert_eq!(song.apply(add), Err(EditError::BadTiming));
        }
        let missing = Command::SetTiming(song.new_clip_id(), None);
        assert_eq!(song.apply(missing), Err(EditError::MissingClip));
        assert_eq!(song, Song::default());
        assert_eq!(song.apply(set(1)), Ok(Command::SetTiming(CLIP, None)));
        assert_eq!(song.apply(set(100)), Ok(set(1)));
    }

    #[test]
    fn moving_trimming_splitting_and_copying_a_clip_keep_its_timing() {
        let mut song = Song::default();
        let track = TrackId::new(0);
        let timing = Some(Timing {
            grid: GridSize::EighthTriplet,
            strength: 60,
        });
        song.apply(Command::AddNote(CLIP, NoteId::new(0), note(60, 900, 9_000)))
            .unwrap();
        song.apply(Command::SetTiming(CLIP, timing)).unwrap();
        let heard = song.clip(CLIP).unwrap().heard_notes()[0].1;
        assert_eq!(heard, note(60, 360, 8_460));
        let bar = bar_start(1);
        let long = song.clip(CLIP).unwrap().times().with_edges(0, 8 * bar);
        song.apply(Command::ChangeClip(CLIP, track, long.unwrap()))
            .unwrap();
        let place = |song: &mut Song, start, length, what| {
            let times = ClipTimes::new(start, length);
            let placed = Placed { track, times, what };
            for command in song.place(&[placed]).unwrap() {
                song.apply(command).unwrap();
            }
        };
        // It splits the long one in two.
        place(&mut song, 2 * bar, bar, What::Add(vec![]));
        let copied = Box::new(song.clip(CLIP).unwrap().clone());
        place(&mut song, 10 * bar, bar, What::Copy(copied));
        place(&mut song, 12 * bar, 2 * bar, What::Move(CLIP));
        let clips = song.track(track).unwrap().clips();
        let all: Vec<_> = clips
            .map(|(_, clip)| {
                let heard = clip.heard_notes().first().map(|(_, note)| *note);
                (clip.times().start / bar, clip.timing(), heard)
            })
            .collect();
        let same = |start| (start, timing, Some(heard));
        assert_eq!(all, [(2, None, None), same(3), same(10), same(12)]);
    }

    fn sized_on(id: u64, pitch: u8, start: i64, length: i64) -> (NoteId, Note) {
        (NoteId::new(id), note(pitch, start, start + length))
    }

    fn sized(id: u64, start: i64, length: i64) -> (NoteId, Note) {
        (NoteId::new(id), note(60, start, start + length))
    }

    /// Every note after the changes, by when it starts.
    fn with_changes(notes: &[(NoteId, Note)], changes: &[(NoteId, Note)]) -> Vec<(NoteId, Note)> {
        let mut notes = notes.to_vec();
        for (id, note) in changes {
            let old = notes.iter_mut().find(|(other, _)| other == id).unwrap();
            assert_ne!(old.1, *note, "only what changes is returned");
            old.1 = *note;
        }
        notes.sort_by_key(|(_, note)| order(note));
        notes
    }

    #[test]
    fn quantising_never_loses_a_note() {
        let step = GridSize::Sixteenth.ticks();
        let played = [sized(0, step - 900, 500), sized(1, step + 200, 4_000)];
        let result = quantised(&played, GridSize::Sixteenth, 32 * step);
        // The second is nearer, so it moves. The first stays.
        assert_eq!(result, [sized(1, step, 4_000)]);
        // The other way round.
        let played = [sized(0, step - 200, 300), sized(1, step + 900, 4_000)];
        let result = quantised(&played, GridSize::Sixteenth, 32 * step);
        assert_eq!(result, [sized(0, step, 300)]);
        // The later one, if they are equally near.
        let played = [sized(0, step - 300, 100), sized(1, step + 300, 4_000)];
        let result = quantised(&played, GridSize::Sixteenth, 32 * step);
        assert_eq!(result, [sized(1, step, 4_000)]);
    }

    #[test]
    fn quantising_is_exact_on_every_grid() {
        for size in GridSize::ALL {
            let step = size.ticks();
            let end = LOOP.max(4 * step);
            for (away, line) in [(1, 1), (step / 2 - 1, 1), (step / 2, 2), (-step / 2, 1)] {
                let played = [sized(0, step + away, 77)];
                let expected = [sized(0, line * step, 77)];
                assert_eq!(quantised(&played, size, end), expected, "{size:?} {away}");
            }
            // Dotted lines start again at every bar, so ask where they are.
            let on_lines = [(0, 0, 5), (1, 1, 7), (2, 3, 9)];
            let on_lines = on_lines.map(|(id, line, length)| sized(id, size.line(line), length));
            assert_eq!(quantised(&on_lines, size, end), []);
        }
    }

    #[test]
    fn quantising_keeps_lengths_until_something_is_in_the_way() {
        let step = GridSize::Sixteenth.ticks();
        let size = GridSize::Sixteenth;
        // The first now runs into the second, which moved towards it.
        let played = [sized(0, 0, step + 90), sized(1, step + 100, step)];
        let expected = [sized(0, 0, step), sized(1, step, step)];
        assert_eq!(quantised(&played, size, LOOP), expected);
        // Past the end of the loop.
        let last = LOOP - step;
        let played = [sized(0, last - 100, step + 100)];
        assert_eq!(quantised(&played, size, LOOP), [sized(0, last, step)]);
        // The nearest line is the end itself.
        let played = [sized(0, LOOP - 100, 50)];
        assert_eq!(quantised(&played, size, LOOP), []);
        // Other pitches are not in the way.
        let other = |start| (NoteId::new(1), note(61, start, start + step));
        let played = [sized(0, step - 100, 9_000), other(step + 100)];
        let expected = [sized(0, step, 9_000), other(step)];
        assert_eq!(quantised(&played, size, LOOP), expected);
    }

    #[test]
    fn quantising_some_notes_moves_none_of_the_others() {
        let (step, size) = (GridSize::Sixteenth.ticks(), GridSize::Sixteenth);
        let only = |played: &[(NoteId, Note)], id| {
            let chosen = BTreeSet::from([NoteId::new(id)]);
            quantised_among(played, &chosen, size, LOOP)
        };
        // One that is not chosen is on the line, or in the way of it.
        for other in [step, step - 100] {
            let played = [sized(0, step - 900, 50), sized(1, other, 4_000)];
            assert_eq!(only(&played, 0), []);
            let played = [sized(0, 2 * step - other, 200), sized(1, step + 900, 50)];
            assert_eq!(only(&played, 1), []);
        }
        // It is shortened if a note moves onto its end, like beneath any other edit.
        let played = [sized(0, 5, step + 90), sized(1, step + 100, step)];
        assert_eq!(
            only(&played, 1),
            [sized(0, 5, step - 5), sized(1, step, step)]
        );
    }

    #[test]
    fn quantising_random_melodies_keeps_every_note_in_order() {
        let mut below = random_numbers(0x1234_5678_9ABC_DEF1);
        let mut random = |limit: i64| below(limit as u64) as i64;
        for turn in 0..10_000 {
            let size = GridSize::ALL[random(GridSize::ALL.len() as i64) as usize];
            let mut played = Vec::new();
            for pitch in [60, 61, 64] {
                let mut at = 0;
                loop {
                    at += random(40_000);
                    let length = 1 + random(60_000);
                    if at + length > LOOP {
                        break;
                    }
                    let id = NoteId::new(played.len() as u64);
                    played.push((id, note(pitch, at, at + length)));
                    at += length;
                }
            }
            let some = played.iter().filter(|_| random(2) == 0);
            let some: BTreeSet<_> = some.map(|(id, _)| *id).collect();
            for chosen in [None, Some(some)] {
                let tidy = |notes: &[(NoteId, Note)]| match &chosen {
                    None => quantised(notes, size, LOOP),
                    Some(chosen) => quantised_among(notes, chosen, size, LOOP),
                };
                let changes = tidy(&played);
                let after = with_changes(&played, &changes);
                let ids = |notes: &[(NoteId, Note)]| -> Vec<_> {
                    notes.iter().map(|(id, note)| (*id, note.pitch)).collect()
                };
                assert_eq!(ids(&after), ids(&played), "turn {turn}");
                for pair in after.windows(2) {
                    let [(_, a), (_, b)] = pair else {
                        unreachable!()
                    };
                    assert!(a.pitch != b.pitch || a.end() <= b.start, "turn {turn}");
                }
                for ((id, old), (_, new)) in played.iter().zip(&after) {
                    assert!(new.length > 0 && new.length <= old.length && new.end() <= LOOP);
                    let moved = new.start != old.start;
                    assert!(
                        !moved || new.start == size.nearest(old.start),
                        "turn {turn}"
                    );
                    let is_chosen = chosen.as_ref().is_none_or(|chosen| chosen.contains(id));
                    assert!(is_chosen || !moved, "turn {turn}");
                }
                assert_eq!(tidy(&after), [], "again changes nothing, turn {turn}");
                let clip = Clip::new(ClipTimes::new(0, LOOP)).with_notes(after);
                assert_eq!(clip.check(), Ok(()), "turn {turn}");
            }
        }
    }

    /// This is very slow if each note is compared with every other one near it.
    #[test]
    fn a_full_clip_of_close_notes_does_not_take_long() {
        let note = |i| Note {
            pitch: 60,
            start: i,
            length: 1,
            velocity: 100,
        };
        let notes: Vec<_> = (0..16_384)
            .map(|i| (NoteId::new(i as u64), note(i)))
            .collect();
        let end = bar_start(2);
        // Only the first can get to its line without passing another.
        let moved = quantised(&notes, GridSize::Bar, end);
        assert_eq!(moved, []);
        let last = [notes[16_383].0].into();
        assert_eq!(quantised_among(&notes, &last, GridSize::Bar, end), []);
        // On its own it goes there.
        let alone = quantised_among(&notes[16_383..], &last, GridSize::Bar, end);
        assert_eq!(alone[0].1.start, 0);
    }
}
