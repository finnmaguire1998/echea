//! Putting clips where others may already be.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use crate::{
    Clip, ClipId, ClipTimes, Command, DeviceId, EditError, Note, NoteId, PadId, Song, TrackId,
};

/// Something to put in the song with [`Song::place`].
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub track: TrackId,
    pub times: ClipTimes,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A clip that is in the song.
    Move(ClipId),
    /// A new clip with these notes. They get new ids.
    Add(Vec<Note>),
    /// A new clip with the notes, movements and timing of this one, which can be in the song or not.
    /// Its notes get new ids, and its times are not used.
    Copy(Box<Clip>),
}

/// Where each clip that moves goes to.
type Moving = BTreeMap<ClipId, (TrackId, ClipTimes)>;

impl Song {
    /// The commands that put these here, and first trim, split or remove whatever is
    /// beneath. Nothing changes until they are applied.
    ///
    /// A clip that is split keeps its id on the left. Every piece gets all the notes and
    /// movements, so that each can be drawn out again.
    pub fn place(&self, items: &[Placed]) -> Result<Vec<Command>, EditError> {
        let mut ids = NewIds {
            clip: self.new_clip_id(),
            note: self.new_note_id(),
        };
        let mut moving = Moving::new();
        let mut added = Vec::new();
        let mut covered = BTreeMap::<TrackId, Vec<Range<i64>>>::new();
        for Placed { track, times, what } in items {
            if self.track(*track).is_none() {
                return Err(EditError::MissingTrack);
            }
            if !times.are_allowed() {
                return Err(EditError::BadTimes);
            }
            let covered = covered.entry(*track).or_default();
            covered.push(times.start..times.end());
            match what {
                What::Move(id) => {
                    if self.clip(*id).is_none() {
                        return Err(EditError::MissingClip);
                    }
                    if moving.insert(*id, (*track, *times)).is_some() {
                        return Err(EditError::IdInUse);
                    }
                }
                What::Add(notes) => {
                    let clip = ids.fill(Clip::new(*times), notes.iter().copied())?;
                    clip.check()?;
                    added.push(Command::AddClip(*track, ids.next_clip()?, Box::new(clip)));
                }
                What::Copy(clip) => {
                    let clip = ids.copy(clip, *times)?;
                    clip.check()?;
                    added.push(Command::AddClip(*track, ids.next_clip()?, Box::new(clip)));
                }
            }
        }
        for covered in covered.values_mut() {
            covered.sort_by_key(|range| range.start);
            if covered.windows(2).any(|pair| pair[1].start < pair[0].end) {
                return Err(EditError::ClipOverlap);
            }
        }

        let mut commands = Vec::new();
        let mut split_off = Vec::new();
        for (track, covered) in &covered {
            let clips = self.track(*track).into_iter().flat_map(|t| t.clips());
            for (id, clip) in clips.filter(|(id, _)| !moving.contains_key(id)) {
                let Some(left) = uncovered(&clip.times(), covered) else {
                    continue;
                };
                let mut left = left.into_iter();
                commands.push(match left.next() {
                    Some(times) => Command::ChangeClip(id, *track, times),
                    None => Command::RemoveClip(id),
                });
                for times in left {
                    let piece = ids.copy(clip, times)?;
                    let piece = Command::AddClip(*track, ids.next_clip()?, Box::new(piece));
                    split_off.push(piece);
                }
            }
        }

        let mut order = Order::default();
        for id in moving.keys() {
            order.visit(self, &moving, *id);
        }
        let mut moves = Vec::new();
        for id in order.done {
            let (track, times) = moving[&id];
            let clip = self.clip(id).ok_or(EditError::MissingClip)?;
            if order.lifted.contains(&id) {
                commands.push(Command::RemoveClip(id));
                let mut clip = clip.clone();
                clip.times = times;
                added.push(Command::AddClip(track, id, Box::new(clip)));
            } else if (self.track_of(id), clip.times()) != (Some(track), times) {
                moves.push(Command::ChangeClip(id, track, times));
            }
        }
        commands.extend(split_off);
        commands.extend(moves);
        commands.extend(added);
        Ok(commands)
    }
}

/// The parts of a clip that are not covered, without any that are too short. `None` if
/// nothing covers it. The ranges are in order, and do not overlap.
fn uncovered(times: &ClipTimes, covered: &[Range<i64>]) -> Option<Vec<ClipTimes>> {
    let mut left = Vec::new();
    let mut from = times.start;
    for range in covered {
        if range.start < times.end() && times.start < range.end {
            left.push(from..range.start);
            from = range.end;
        }
    }
    if left.is_empty() {
        return None;
    }
    left.push(from..times.end());
    // This also leaves out those that are empty.
    let left = left.into_iter();
    Some(
        left.filter_map(|r| times.with_edges(r.start, r.end))
            .collect(),
    )
}

/// The order to move clips in, so that each goes to a place that is already free.
#[derive(Default)]
struct Order {
    /// Those that were looked at, including what is in their way.
    seen: BTreeSet<ClipId>,
    done: Vec<ClipId>,
    /// These are in each other's way, as when two clips swap places. They have to be
    /// taken out first and put back last.
    lifted: BTreeSet<ClipId>,
}

impl Order {
    /// Puts whatever is in the way of a clip before it. When clips all move by the same
    /// amount, this moves the one that is furthest ahead first.
    fn visit(&mut self, song: &Song, moving: &Moving, id: ClipId) {
        if !self.seen.insert(id) {
            return;
        }
        let (track, times) = moving[&id];
        let clips = song.track(track).map_or(&[][..], |track| &track.clips);
        let first = clips.partition_point(|(_, clip)| clip.times().end() <= times.start);
        let clips = clips[first..].iter();
        for (other, _) in clips.take_while(|(_, clip)| clip.times().start < times.end()) {
            if *other == id || !moving.contains_key(other) {
                continue;
            }
            self.visit(song, moving, *other);
            if !self.done.contains(other) {
                // It is waiting for this one.
                self.lifted.insert(*other);
            }
        }
        self.done.push(id);
    }
}

impl Song {
    /// The command that adds, below this track, another like it under this name. Everything
    /// in the copy has an id of its own. Nothing changes until it is applied.
    pub fn copy_track(&self, id: TrackId, name: String) -> Result<Command, EditError> {
        let place = self.tracks().position(|(other, _)| other == id);
        let (Some(place), Some(track)) = (place, self.track(id)) else {
            return Err(EditError::MissingTrack);
        };
        let mut new = track.clone();
        new.info.name = name;
        let mut device = self.new_device_id().0;
        let mut next_device = || {
            let next = device.checked_add(1).ok_or(EditError::OutOfRange)?;
            Ok(DeviceId(std::mem::replace(&mut device, next)))
        };
        new.instrument_id = next_device()?;
        for (effect, _) in &mut new.effects {
            *effect = next_device()?;
        }
        // Pads name one another, so all their new ids come first.
        let pad_ids: BTreeMap<PadId, PadId> = (track.pads.iter())
            .zip(self.new_pad_id().0..)
            .map(|((old, _), new)| (*old, PadId(new)))
            .collect();
        for (pad_id, pad) in &mut new.pads {
            *pad_id = pad_ids[pad_id];
            pad.info.cut_by = pad.info.cut_by.iter().map(|cut| pad_ids[cut]).collect();
            pad.instrument_id = next_device()?;
            for (effect, _) in &mut pad.effects {
                *effect = next_device()?;
            }
        }
        let mut ids = NewIds {
            clip: self.new_clip_id(),
            note: self.new_note_id(),
        };
        for (clip_id, clip) in &mut new.clips {
            *clip_id = ids.next_clip()?;
            *clip = ids.copy(clip, clip.times)?;
        }
        let id = self.new_track_id();
        Ok(Command::AddTrack(id, place + 1, Box::new(new)))
    }

    /// Whether there is room for [`copy_track`](Self::copy_track).
    pub fn room_to_copy(&self, id: TrackId) -> Result<(), EditError> {
        let track = self.track(id).ok_or(EditError::MissingTrack)?;
        let all = || self.tracks().map(|(_, track)| track);
        if all().count() >= Self::MOST_TRACKS {
            return Err(EditError::TooManyTracks);
        }
        let clips: usize = all().map(|track| track.clips.len()).sum();
        if clips + track.clips.len() > Self::MOST_CLIPS {
            return Err(EditError::TooManyClips);
        }
        let count =
            |track: &crate::Track| track.clips().map(|(_, c)| c.notes().count()).sum::<usize>();
        if all().map(count).sum::<usize>() + count(track) > Self::MOST_NOTES {
            return Err(EditError::TooManyNotes);
        }
        let pads: usize = all().map(|track| track.pads.len()).sum();
        if pads + track.pads.len() > Self::MOST_PADS {
            return Err(EditError::TooManyPads);
        }
        let more = track.echoes_and_reverbs();
        if more > 0 && self.echoes_and_reverbs() + more > Self::MOST_ECHOES_AND_REVERBS {
            return Err(EditError::TooManyEchoesAndReverbs);
        }
        Ok(())
    }
}

/// Hands out ids that the song has not used.
struct NewIds {
    clip: ClipId,
    note: NoteId,
}

impl NewIds {
    fn next_clip(&mut self) -> Result<ClipId, EditError> {
        let next = self.clip.0.checked_add(1).ok_or(EditError::OutOfRange)?;
        Ok(std::mem::replace(&mut self.clip, ClipId(next)))
    }

    fn fill(&mut self, clip: Clip, notes: impl Iterator<Item = Note>) -> Result<Clip, EditError> {
        let mut with_ids = Vec::new();
        for note in notes {
            let next = self.note.0.checked_add(1).ok_or(EditError::OutOfRange)?;
            with_ids.push((std::mem::replace(&mut self.note, NoteId(next)), note));
        }
        Ok(clip.with_notes(with_ids))
    }

    /// A clip with everything that is in this one, at another place.
    fn copy(&mut self, clip: &Clip, times: ClipTimes) -> Result<Clip, EditError> {
        let new = Clip::new(times)
            .with_moves_of(clip)
            .with_timing(clip.timing)
            .with_key(clip.own_key());
        let first = self.note.0;
        let mut new = self.fill(new, clip.notes().map(|(_, note)| note))?;
        // The new ids count up in the same order.
        for (id, (old, _)) in (first..).zip(clip.notes()) {
            if let Some(moves) = clip.note_moves.get(old) {
                new.note_moves.set(NoteId(id), Arc::clone(moves));
            }
        }
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{CLIP, add_track, note, random_numbers};

    const SHORTEST: i64 = ClipTimes::SHORTEST;

    fn bar(bar: i64) -> i64 {
        fq_time::bar_start(bar)
    }

    /// A song with an empty clip at each of these places, in bars, on its only track.
    fn song_with(places: &[(i64, i64)]) -> (Song, TrackId, Vec<ClipId>) {
        let mut song = Song::default();
        song.apply(Command::RemoveClip(CLIP)).unwrap();
        let track = song.tracks().next().unwrap().0;
        let mut ids = Vec::new();
        for (start, length) in places {
            let clip = Clip::new(ClipTimes::new(bar(*start), bar(*length)));
            ids.push(song.new_clip_id());
            let add = Command::AddClip(track, song.new_clip_id(), Box::new(clip));
            song.apply(add).unwrap();
        }
        (song, track, ids)
    }

    /// Moves a clip to a place in bars.
    fn moved(song: &Song, id: ClipId, track: TrackId, start: i64) -> Placed {
        let times = ClipTimes {
            start: bar(start),
            ..song.clip(id).unwrap().times()
        };
        Placed {
            track,
            times,
            what: What::Move(id),
        }
    }

    /// Applies the commands, checks that they can be taken back, and returns them.
    fn place(song: &mut Song, items: &[Placed]) -> Vec<Command> {
        let before = song.clone();
        let commands = song.place(items).unwrap();
        let mut undo = Vec::new();
        for command in &commands {
            let inverse = song.apply(command.clone());
            undo.push(inverse.unwrap_or_else(|e| panic!("{e:?}: {command:?} of {commands:?}")));
        }
        let mut undone = song.clone();
        for command in undo.into_iter().rev() {
            undone.apply(command).unwrap();
        }
        assert_eq!(undone, before);
        commands
    }

    fn starts(song: &Song, track: TrackId) -> Vec<(ClipId, i64)> {
        let clips = song.track(track).unwrap().clips();
        clips
            .map(|(id, clip)| (id, fq_time::bar_at(clip.times().start)))
            .collect()
    }

    #[test]
    fn a_dropped_clip_splits_the_one_beneath_it() {
        let bar = bar(1);
        let mut song = Song::default();
        let track = song.tracks().next().unwrap().0;
        // Two bars of content, repeated until bar 8.
        let long = ClipTimes::new(0, 2 * bar).with_edges(0, 8 * bar).unwrap();
        song.apply(Command::ChangeClip(CLIP, track, long)).unwrap();
        let id = song.new_note_id();
        song.apply(Command::AddNote(CLIP, id, note(60, 0, 4)))
            .unwrap();
        let before = song.clone();

        let new = Placed {
            track,
            times: ClipTimes::new(2 * bar, bar),
            what: What::Add(vec![]),
        };
        let commands = song.place(&[new]).unwrap();
        assert_eq!(song, before, "nothing changes until they are applied");
        let mut undo = Vec::new();
        for command in commands {
            undo.push(song.apply(command).unwrap());
        }

        let clips: Vec<_> = song.track(track).unwrap().clips().collect();
        let edges = clips
            .iter()
            .map(|(_, c)| (c.times().start / bar, c.times().end() / bar));
        assert_eq!(edges.collect::<Vec<_>>(), [(0, 2), (2, 3), (3, 8)]);
        assert_eq!(clips[0].0, CLIP);
        // Bar 4 of the song is the second bar of the content, as it was before.
        assert_eq!(clips[2].1.times().offset, bar);
        assert_eq!(clips[2].1.notes().count(), 1);

        for command in undo.into_iter().rev() {
            song.apply(command).unwrap();
        }
        assert_eq!(song, before);
    }

    #[test]
    fn clips_that_touch_can_move_together() {
        for by in [-2, -1, 1, 2] {
            let (mut song, track, ids) = song_with(&[(2, 2), (4, 2), (6, 1), (7, 3)]);
            let items: Vec<_> = starts(&song, track)
                .into_iter()
                .map(|(id, start)| moved(&song, id, track, start + by))
                .collect();
            let commands = place(&mut song, &items);
            assert_eq!(commands.len(), 4, "only moves: {commands:?}");
            let expected = [2, 4, 6, 7].map(|start| start + by);
            let expected: Vec<_> = ids.into_iter().zip(expected).collect();
            assert_eq!(starts(&song, track), expected);
        }
    }

    #[test]
    fn clips_can_move_to_other_tracks_together() {
        let (mut song, first, ids) = song_with(&[(0, 2)]);
        let (second, below) = add_track(&mut song);
        let (third, _) = add_track(&mut song);
        // The one in the way is on the track below, not later in the song.
        let items = [
            moved(&song, ids[0], second, 0),
            moved(&song, below, third, 0),
        ];
        place(&mut song, &items);
        assert_eq!(starts(&song, first), []);
        assert_eq!(starts(&song, second), [(ids[0], 0)]);
        assert_eq!(starts(&song, third), [(below, 0)]);
    }

    #[test]
    fn clips_can_swap_places() {
        let (mut song, track, ids) = song_with(&[(0, 2), (2, 2), (4, 2)]);
        let id = song.new_note_id();
        song.apply(Command::AddNote(ids[1], id, note(60, 0, 4)))
            .unwrap();
        let items = [(0, 2), (1, 4), (2, 0)].map(|(i, to)| moved(&song, ids[i], track, to));
        place(&mut song, &items);
        let expected = [(ids[2], 0), (ids[0], 2), (ids[1], 4)];
        assert_eq!(starts(&song, track), expected);
        assert_eq!(song.clip(ids[1]).unwrap().notes().count(), 1);
    }

    #[test]
    fn what_is_left_too_short_is_removed() {
        let (mut song, track, ids) = song_with(&[(0, 1), (1, 1), (2, 1)]);
        let new = Placed {
            track,
            times: ClipTimes::new(SHORTEST - 1, bar(2)),
            what: What::Add(vec![note(60, 0, 1)]),
        };
        place(&mut song, &[new]);
        let clips: Vec<_> = song.track(track).unwrap().clips().collect();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].1.notes().count(), 1);
        // The last piece is the only one, so it keeps its id.
        assert_eq!(clips[1].0, ids[2]);
        assert_eq!(clips[1].1.times().start, bar(2) + SHORTEST - 1);
        assert_eq!(clips[1].1.times().offset, SHORTEST - 1);
    }

    #[test]
    fn what_cannot_be_placed_is_refused() {
        let (song, track, ids) = song_with(&[(0, 2), (2, 2)]);
        let new = |start, notes| Placed {
            track,
            times: ClipTimes::new(bar(start), bar(2)),
            what: What::Add(notes),
        };
        let missing_clip = Placed {
            what: What::Move(song.new_clip_id()),
            ..new(0, vec![])
        };
        let missing_track = Placed {
            track: song.new_track_id(),
            ..new(0, vec![])
        };
        for (items, error) in [
            (vec![new(-1, vec![])], EditError::BadTimes),
            (vec![new(1_000, vec![])], EditError::BadTimes),
            (vec![missing_clip], EditError::MissingClip),
            (vec![missing_track], EditError::MissingTrack),
            (vec![new(0, vec![]), new(1, vec![])], EditError::ClipOverlap),
            (
                vec![moved(&song, ids[0], track, 5), new(4, vec![])],
                EditError::ClipOverlap,
            ),
            (
                vec![
                    moved(&song, ids[0], track, 5),
                    moved(&song, ids[0], track, 8),
                ],
                EditError::IdInUse,
            ),
            (vec![new(0, vec![note(128, 0, 1)])], EditError::OutOfRange),
            (
                vec![new(0, vec![note(60, 0, 2), note(60, 1, 2)])],
                EditError::Overlap,
            ),
            (
                vec![new(0, vec![note(60, 0, 2), note(60, 0, 1)])],
                EditError::Overlap,
            ),
        ] {
            assert_eq!(song.place(&items), Err(error), "{items:?}");
        }
        assert_eq!(song.place(&[]), Ok(vec![]));
    }

    /// Places in the random songs are multiples of this, so that some pieces are too
    /// short to keep.
    const UNIT: i64 = SHORTEST / 2;
    const UNITS: i64 = 48;

    /// What is heard at each unit of a track: which clip's notes, and where in them. The
    /// velocity of its only note tells whose they are.
    fn heard(song: &Song, track: TrackId) -> Vec<Option<(u8, i64)>> {
        let mut heard = vec![None; UNITS as usize * 2];
        for (_, clip) in song.track(track).unwrap().clips() {
            let velocity = clip.notes().next().unwrap().1.velocity;
            for (unit, heard) in heard.iter_mut().enumerate() {
                let content = clip.times().content_at(unit as i64 * UNIT);
                if let Some(content) = content {
                    assert_eq!(*heard, None, "clips overlap");
                    *heard = Some((velocity, content));
                }
            }
        }
        heard
    }

    fn random_times(below: &mut impl FnMut(u64) -> u64) -> ClipTimes {
        let mut units = |from: i64, to: i64| (from + below((to - from) as u64) as i64) * UNIT;
        let content = ClipTimes {
            loop_start: units(0, 3),
            loop_length: units(2, 9),
            start: units(0, UNITS),
            length: units(2, 20),
            offset: 0,
        };
        let offset = units(0, content.content_end() / UNIT);
        ClipTimes { offset, ..content }
    }

    #[test]
    fn random_drops_change_only_what_they_cover() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        let (mut accepted, mut lifted) = (0, 0);
        for round in 0..10_000 {
            let mut song = Song::default();
            song.apply(Command::RemoveClip(CLIP)).unwrap();
            add_track(&mut song);
            let second = song.tracks().nth(1).unwrap().1.clips().next().unwrap().0;
            song.apply(Command::RemoveClip(second)).unwrap();
            let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
            for velocity in 1..14 {
                let only = Note {
                    velocity,
                    ..note(60, 0, 1)
                };
                let clip = Clip::new(random_times(&mut below));
                let clip = clip.with_notes([(song.new_note_id(), only)]);
                let track = tracks[below(2) as usize];
                // Some do not fit.
                let add = Command::AddClip(track, song.new_clip_id(), Box::new(clip));
                let _ = song.apply(add);
            }

            let clips: Vec<_> = tracks
                .iter()
                .flat_map(|t| song.track(*t).unwrap().clips())
                .map(|(id, clip)| (id, clip.clone()))
                .collect();
            let shift = below(9) as i64 - 4;
            let mut items = Vec::new();
            for (id, clip) in &clips {
                if below(3) > 0 {
                    continue;
                }
                let times = clip.times();
                // They move together in half of the rounds.
                let shift = if round % 2 == 0 {
                    shift
                } else {
                    below(17) as i64 - 8
                };
                let start = times.start + shift * UNIT;
                items.push(Placed {
                    track: tracks[below(2) as usize],
                    times: ClipTimes { start, ..times },
                    what: What::Move(*id),
                });
            }
            for velocity in 100..100 + below(3) as u8 {
                let only = Note {
                    velocity,
                    ..note(60, 0, 1)
                };
                items.push(Placed {
                    track: tracks[below(2) as usize],
                    times: random_times(&mut below),
                    what: What::Add(vec![only]),
                });
            }
            let before = song.clone();
            if let Err(error) = song.place(&items) {
                let expected = [EditError::ClipOverlap, EditError::BadTimes];
                assert!(expected.contains(&error), "{error:?}");
                continue;
            }
            accepted += 1;
            let commands = place(&mut song, &items);
            let gone =
                |c: &&Command| matches!(c, Command::RemoveClip(id) if song.clip(*id).is_some());
            lifted += commands.iter().filter(gone).count();

            // What a slow, obvious version gives: take the moved clips out, clear what is
            // covered, clear what is too short, and put everything in.
            for track in &tracks {
                let mut expected = vec![None; UNITS as usize * 2];
                for (id, clip) in before.track(*track).unwrap().clips() {
                    if items.iter().any(|item| item.what == What::Move(id)) {
                        continue;
                    }
                    let velocity = clip.notes().next().unwrap().1.velocity;
                    let mut run = Vec::new();
                    for unit in 0..=UNITS * 2 {
                        let tick = unit * UNIT;
                        let is_covered = items.iter().any(|item| {
                            item.track == *track && item.times.content_at(tick).is_some()
                        });
                        match clip.times().content_at(tick) {
                            Some(content) if !is_covered => run.push((unit, content)),
                            _ => {
                                if run.len() as i64 * UNIT >= SHORTEST {
                                    for (unit, content) in &run {
                                        expected[*unit as usize] = Some((velocity, *content));
                                    }
                                }
                                run.clear();
                            }
                        }
                    }
                }
                for item in items.iter().filter(|item| item.track == *track) {
                    let velocity = match &item.what {
                        What::Move(id) => before.clip(*id).unwrap().notes().next().unwrap().1,
                        What::Add(notes) => notes[0],
                        What::Copy(_) => unreachable!("this test makes none"),
                    }
                    .velocity;
                    for (unit, expected) in expected.iter_mut().enumerate() {
                        if let Some(content) = item.times.content_at(unit as i64 * UNIT) {
                            *expected = Some((velocity, content));
                        }
                    }
                }
                assert_eq!(heard(&song, *track), expected, "{items:?}\n{commands:?}");
            }
        }
        assert!(accepted > 2_000, "too few were accepted: {accepted}");
        assert!(lifted > 10, "too few swapped places: {lifted}");
    }
}
