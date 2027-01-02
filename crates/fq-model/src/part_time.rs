//! Putting time into one part, or taking it out, with everything that happens in that time.
//!
//! Times are ticks of the part's content, which is what the numbers above its notes count.
//! Other parts and tracks stay where they are.

use std::ops::Range;

use crate::{
    Clip, ClipId, ClipTimes, Command, MoveKind, Note, NoteId, NoteMoveKind, NoteMoves, Song,
};

/// What to do with a stretch of time in a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TimeEdit {
    /// Empty time goes in where the stretch starts, as long as the stretch.
    Insert,
    /// The stretch goes, with what starts in it.
    Remove,
    /// A copy of the stretch follows straight after it.
    Repeat,
    /// Everything but the stretch goes.
    Keep,
}

/// The commands that make an edit of time, and what they ran into.
#[derive(Clone, Debug)]
pub struct TimeChange {
    pub commands: Vec<Command>,
    /// The part would have run into the next one on its track, so it stops there.
    pub stopped_short: bool,
}

/// Where a place in the content is once `range` has gone.
fn closed_up(place: i64, range: &Range<i64>) -> i64 {
    if place <= range.start {
        place
    } else if place >= range.end {
        place - (range.end - range.start)
    } else {
        range.start
    }
}

/// The times once empty time of this length is put in at `at`.
fn longer(mut times: ClipTimes, at: i64, by: i64) -> ClipTimes {
    let end = times.content_end();
    // The clip grows with its part, if the new time is where it plays first.
    if (times.offset..=times.offset + times.length).contains(&at) {
        times.length += by;
    }
    if times.offset > at {
        times.offset += by;
    }
    if at < times.loop_start {
        times.loop_start += by;
    } else if at <= end {
        times.loop_length += by;
    }
    times
}

/// The times once a stretch has gone. `None` if what repeats would be too short.
fn shorter(mut times: ClipTimes, range: &Range<i64>) -> Option<ClipTimes> {
    let end = times.content_end();
    let from = range.start.max(times.offset);
    let to = range.end.min(times.offset + times.length);
    times.length = (times.length - (to - from).max(0)).max(ClipTimes::SHORTEST);
    let start = closed_up(times.loop_start, range);
    times.loop_length = closed_up(end, range) - start;
    times.loop_start = start;
    if times.loop_length < ClipTimes::SHORTEST {
        return None;
    }
    times.offset = closed_up(times.offset, range);
    if times.offset >= times.content_end() {
        times.offset = times.loop_start;
    }
    Some(times)
}

/// The times of a part that is only this stretch.
fn only(mut times: ClipTimes, range: &Range<i64>) -> ClipTimes {
    let length = range.end - range.start;
    if times.length <= times.content_end() - times.offset {
        times.length = length;
    }
    (times.offset, times.loop_start, times.loop_length) = (0, 0, length);
    times
}

/// What a control does after an edit of time. Points that change nothing are left out later.
fn moves_after(clip: &Clip, kind: MoveKind, edit: TimeEdit, range: &Range<i64>) -> Vec<(i64, i16)> {
    let old: Vec<_> = clip.moves(kind).collect();
    let (start, end) = (range.start, range.end);
    let length = end - start;
    let mut new = Vec::new();
    match edit {
        TimeEdit::Insert => new.extend(
            old.iter()
                .map(|&(tick, value)| (if tick < start { tick } else { tick + length }, value)),
        ),
        TimeEdit::Remove => {
            new.extend(old.iter().filter(|(tick, _)| *tick < start));
            new.push((start, clip.move_at(kind, end)));
            let later = old.iter().filter(|(tick, _)| *tick > end);
            new.extend(later.map(|&(tick, value)| (tick - length, value)));
        }
        TimeEdit::Repeat => {
            new.extend(old.iter().filter(|(tick, _)| *tick < end));
            new.push((end, clip.move_at(kind, start)));
            let inside = old.iter().filter(|(tick, _)| *tick > start && *tick < end);
            new.extend(inside.map(|&(tick, value)| (tick + length, value)));
            if old.iter().any(|(tick, _)| *tick >= start) {
                new.push((end + length, clip.move_at(kind, end)));
            }
            let later = old.iter().filter(|(tick, _)| *tick > end);
            new.extend(later.map(|&(tick, value)| (tick + length, value)));
        }
        TimeEdit::Keep => {
            new.push((0, clip.move_at(kind, start)));
            let inside = old.iter().filter(|(tick, _)| *tick > start && *tick < end);
            new.extend(inside.map(|&(tick, value)| (tick - start, value)));
        }
    }
    new
}

/// A note's own movements as they are after the edit, so that they stay with the time they
/// were at.
fn note_moves_after(
    clip: &Clip,
    id: NoteId,
    moves: &NoteMoves,
    edit: TimeEdit,
    range: &Range<i64>,
) -> NoteMoves {
    let Some((_, note)) = clip.notes().find(|(other, _)| *other == id) else {
        return moves.clone();
    };
    let (start, end) = (range.start, range.end);
    let length = end - start;
    // Where the edit is, from the start of the note.
    let at = start - note.start;
    let held = |place: i64| note.start < place && note.end() > place;
    let shifted = |from: i64, by: i64, gone: Range<i64>| {
        let mut new = moves.clone();
        for kind in NoteMoveKind::ALL {
            let points = moves.points(kind).iter().copied();
            let lost = points.clone().any(|(tick, _)| gone.contains(&tick));
            let points = points.filter(|(tick, _)| !gone.contains(tick));
            let points = points.map(|(tick, value)| {
                let tick = if tick >= from { tick + by } else { tick };
                (tick, value)
            });
            let mut points: Vec<_> = points.collect();
            // The note goes on at the level that it reached in what is gone.
            if lost {
                let level = |tick| moves.at(kind, tick).round() as i16;
                let next = points.partition_point(|(tick, _)| *tick < gone.start);
                let before = gone.start - 1;
                if points[..next].last().is_none_or(|(tick, _)| *tick < before) {
                    points.insert(next, (before, level(before)));
                }
                let next = points.partition_point(|(tick, _)| *tick < gone.start);
                if points.get(next).is_none_or(|(tick, _)| *tick > gone.start) {
                    points.insert(next, (gone.start, level(gone.end)));
                }
            }
            new = new.with(kind, points);
        }
        new
    };
    match edit {
        TimeEdit::Insert if held(start) => shifted(at, length, 0..0),
        TimeEdit::Repeat if note.start < start && note.end() >= end => {
            shifted(end - note.start, length, 0..0)
        }
        TimeEdit::Remove if note.start < start && note.end() > end => {
            shifted(at + length, -length, at..at + length)
        }
        TimeEdit::Keep if held(start) => moves.split(start - note.start).1,
        _ => moves.clone(),
    }
}

/// The clip with its notes and movements as they are after the edit. `new_id` gives the ids
/// of notes that are copies. The times are not changed.
fn content_after(
    clip: &Clip,
    edit: TimeEdit,
    range: &Range<i64>,
    mut new_id: impl FnMut() -> NoteId,
) -> Clip {
    let (start, end) = (range.start, range.end);
    let length = end - start;
    let mut notes: Vec<(NoteId, Note)> = Vec::new();
    // The ids of copies, and of what they are copies of.
    let mut copies = Vec::new();
    for (id, note) in clip.notes() {
        let mut new = note;
        match edit {
            TimeEdit::Insert => {
                if note.start >= start {
                    new.start += length;
                } else if note.end() > start {
                    new.length += length;
                }
            }
            TimeEdit::Remove => {
                if range.contains(&note.start) {
                    continue;
                }
                if note.start >= end {
                    new.start -= length;
                } else if note.end() > start {
                    new.length -= note.end().min(end) - start;
                }
            }
            TimeEdit::Repeat => {
                if note.start >= end {
                    new.start += length;
                } else if range.contains(&note.start) {
                    let copy = new_id();
                    copies.push((copy, id));
                    notes.push((
                        copy,
                        Note {
                            start: note.start + length,
                            ..note
                        },
                    ));
                    // It would lie on its own copy.
                    new.length = new.length.min(end - note.start);
                } else if note.end() >= end {
                    new.length += length;
                }
            }
            TimeEdit::Keep => {
                let from = note.start.max(start);
                let to = note.end().min(end);
                if from >= to {
                    continue;
                }
                (new.start, new.length) = (from - start, to - from);
            }
        }
        notes.push((id, new));
    }
    // A note's own movements are timed from its start, so they move within it.
    let moved: Vec<_> = clip
        .moving_notes()
        .map(|(id, moves)| (id, note_moves_after(clip, id, moves, edit, range)))
        .collect();
    let mut after = clip.clone().with_notes(notes);
    for (id, moves) in moved {
        if after.notes().any(|(other, _)| other == id) {
            after = after.with_note_moves(id, moves);
        }
    }
    for (copy, original) in copies {
        if let Some(moves) = clip.note_moves(original) {
            after = after.with_note_moves(copy, moves.clone());
        }
    }
    for kind in MoveKind::ALL {
        after = after.with_moves(kind, moves_after(clip, kind, edit, range));
    }
    after
}

/// What makes this edit of time in a clip's part. `None` if there is no such clip or stretch,
/// or nothing is left that can repeat.
pub fn edit_time(song: &Song, id: ClipId, edit: TimeEdit, range: Range<i64>) -> Option<TimeChange> {
    let clip = song.clip(id)?;
    let track = song.track_of(id)?;
    let times = clip.times();
    let end = times.content_end();
    let (start, mut stop) = (range.start, range.end);
    if edit != TimeEdit::Insert {
        stop = stop.min(end);
    }
    let length = stop - start;
    if start < 0 || start > end || length <= 0 || stop > Song::LONGEST {
        return None;
    }
    let range = start..stop;
    let mut new_times = match edit {
        TimeEdit::Insert => longer(times, start, length),
        TimeEdit::Repeat => longer(times, stop, length),
        TimeEdit::Remove => shorter(times, &range)?,
        TimeEdit::Keep => only(times, &range),
    };
    if length < ClipTimes::SHORTEST && matches!(edit, TimeEdit::Keep) {
        return None;
    }
    let others = song.track(track)?.clips();
    let next = others
        .map(|(_, other)| other.times().start)
        .filter(|from| *from > times.start)
        .min();
    let mut stopped_short = false;
    if let Some(next) = next {
        // Straight before the next clip, what did not fit may be out of sight past the end.
        // Taking time out uses that up first, and a clip that repeats goes on filling its
        // place.
        if edit == TimeEdit::Remove && times.end() == next {
            let content = new_times.content_end() - new_times.offset;
            let repeats = times.length > times.content_end() - times.offset;
            new_times.length = if repeats {
                times.length
            } else {
                times.length.min(content)
            };
        }
        if new_times.end() > next {
            new_times.length = next - new_times.start;
            stopped_short = true;
        }
    }
    let mut number = song.new_note_id().number();
    let mut after = content_after(clip, edit, &range, || {
        number += 1;
        NoteId::new(number - 1)
    });
    after.times = new_times;
    Some(TimeChange {
        commands: vec![
            Command::RemoveClip(id),
            Command::AddClip(track, id, Box::new(after)),
        ],
        stopped_short,
    })
}

#[cfg(test)]
mod tests {
    use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

    use super::*;
    use crate::TrackId;
    use crate::tests::random_numbers;

    fn first(song: &Song) -> (TrackId, ClipId) {
        let (track, entry) = song.tracks().next().unwrap();
        (track, entry.clips().next().unwrap().0)
    }

    fn note(pitch: u8, start: i64, length: i64) -> Note {
        Note {
            pitch,
            velocity: 100,
            start: start * STEP,
            length: length * STEP,
        }
    }

    /// A song whose first clip has these times, notes, and a pedal.
    fn song_with(times: ClipTimes, notes: &[Note], pedal: &[(i64, i16)]) -> (Song, ClipId) {
        let mut song = Song::default();
        let (track, id) = first(&song);
        song.apply(Command::RemoveClip(id)).unwrap();
        let ids = (song.new_note_id().number()..).map(NoteId::new);
        let clip = Clip::new(times)
            .with_notes(ids.zip(notes.iter().copied()))
            .with_moves(MoveKind::Pedal, pedal.iter().map(|&(t, v)| (t * STEP, v)));
        song.apply(Command::AddClip(track, id, Box::new(clip)))
            .unwrap();
        (song, id)
    }

    fn apply(song: &mut Song, id: ClipId, edit: TimeEdit, steps: Range<i64>) -> TimeChange {
        let change = edit_time(song, id, edit, steps.start * STEP..steps.end * STEP).unwrap();
        for command in &change.commands {
            song.apply(command.clone()).unwrap();
        }
        change
    }

    /// The pitch, start and length of each note, in steps.
    fn notes(song: &Song, id: ClipId) -> Vec<(u8, i64, i64)> {
        let clip = song.clip(id).unwrap();
        let mut notes: Vec<_> = clip
            .notes()
            .map(|(_, n)| (n.pitch, n.start / STEP, n.length / STEP))
            .collect();
        notes.sort_unstable();
        notes
    }

    fn pedal(song: &Song, id: ClipId) -> Vec<(i64, i16)> {
        let moves = song.clip(id).unwrap().moves(MoveKind::Pedal);
        moves.map(|(t, v)| (t / STEP, v)).collect()
    }

    fn two_bars() -> (Song, ClipId) {
        let held = [
            note(48, 2, 20),
            note(60, 0, 4),
            note(62, 16, 4),
            note(64, 28, 4),
        ];
        song_with(
            ClipTimes::new(0, bar_start(2)),
            &held,
            &[(4, 1), (18, 0), (30, 1)],
        )
    }

    #[test]
    fn empty_space_moves_what_is_later_and_grows_the_part() {
        let (mut song, id) = two_bars();
        apply(&mut song, id, TimeEdit::Insert, 16..32);
        assert_eq!(
            notes(&song, id),
            [(48, 2, 36), (60, 0, 4), (62, 32, 4), (64, 44, 4)]
        );
        assert_eq!(pedal(&song, id), [(4, 1), (34, 0), (46, 1)]);
        assert_eq!(
            song.clip(id).unwrap().times(),
            ClipTimes::new(0, bar_start(3))
        );
    }

    #[test]
    fn taking_time_out_removes_what_starts_in_it() {
        let (mut song, id) = two_bars();
        apply(&mut song, id, TimeEdit::Remove, 12..24);
        assert_eq!(notes(&song, id), [(48, 2, 10), (60, 0, 4), (64, 16, 4)]);
        // The pedal went up in what was taken out.
        assert_eq!(pedal(&song, id), [(4, 1), (12, 0), (18, 1)]);
        assert_eq!(song.clip(id).unwrap().times(), ClipTimes::new(0, 20 * STEP));
    }

    #[test]
    fn repeating_copies_the_stretch_and_moves_the_rest() {
        let (mut song, id) = two_bars();
        apply(&mut song, id, TimeEdit::Repeat, 0..16);
        assert_eq!(
            notes(&song, id),
            [
                (48, 2, 14),
                (48, 18, 20),
                (60, 0, 4),
                (60, 16, 4),
                (62, 32, 4),
                (64, 44, 4)
            ]
        );
        assert_eq!(
            pedal(&song, id),
            [(4, 1), (16, 0), (20, 1), (32, 1), (34, 0), (46, 1)]
                .iter()
                .copied()
                .fold(Vec::new(), |mut list: Vec<(i64, i16)>, point| {
                    if list.last().map_or(0, |last| last.1) != point.1 {
                        list.push(point);
                    }
                    list
                })
        );
        assert_eq!(
            song.clip(id).unwrap().times(),
            ClipTimes::new(0, bar_start(3))
        );
    }

    #[test]
    fn keeping_only_a_stretch_cuts_what_goes_past_it() {
        let (mut song, id) = two_bars();
        apply(&mut song, id, TimeEdit::Keep, 16..32);
        assert_eq!(notes(&song, id), [(48, 0, 6), (62, 0, 4), (64, 12, 4)]);
        assert_eq!(pedal(&song, id), [(0, 1), (2, 0), (14, 1)]);
        assert_eq!(
            song.clip(id).unwrap().times(),
            ClipTimes::new(0, bar_start(1))
        );
    }

    #[test]
    fn a_copy_moves_as_its_note_does() {
        let (mut song, id) = song_with(ClipTimes::new(0, bar_start(1)), &[note(60, 0, 4)], &[]);
        let (note_id, _) = song.clip(id).unwrap().notes().next().unwrap();
        song.apply(Command::SetNoteMoves(
            note_id,
            NoteMoveKind::Pitch,
            vec![(0, 100)],
        ))
        .unwrap();
        apply(&mut song, id, TimeEdit::Repeat, 0..16);
        let clip = song.clip(id).unwrap();
        let moves: Vec<&NoteMoves> = clip.moving_notes().map(|(_, m)| &**m).collect();
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0], moves[1]);
    }

    #[test]
    fn it_stops_at_the_next_part() {
        let (mut song, id) = two_bars();
        let (track, _) = first(&song);
        let next = song.new_clip_id();
        let clip = Clip::new(ClipTimes::new(bar_start(3), bar_start(1)));
        song.apply(Command::AddClip(track, next, Box::new(clip)))
            .unwrap();
        let change = apply(&mut song, id, TimeEdit::Insert, 0..32);
        assert!(change.stopped_short);
        let times = song.clip(id).unwrap().times();
        assert_eq!(
            (times.length, times.loop_length),
            (bar_start(3), bar_start(4))
        );
    }

    /// Puts a clip on the first track, `gap` steps after the end of this one.
    fn follow(song: &mut Song, id: ClipId, gap: i64) {
        let (track, _) = first(song);
        let start = song.clip(id).unwrap().times().end() + gap * STEP;
        let next = song.new_clip_id();
        let clip = Clip::new(ClipTimes::new(start, bar_start(1)));
        song.apply(Command::AddClip(track, next, Box::new(clip)))
            .unwrap();
    }

    #[test]
    fn taking_out_what_did_not_fit_leaves_the_part_as_long_as_it_was() {
        // Played once, and repeating, each with the next clip straight after.
        for length in [bar_start(2), bar_start(6)] {
            let times = ClipTimes {
                length,
                ..ClipTimes::new(0, bar_start(2))
            };
            let (mut song, id) = song_with(times, &[note(60, 0, 4), note(62, 20, 4)], &[]);
            follow(&mut song, id, 0);
            let before = song.clip(id).unwrap().clone();
            assert!(apply(&mut song, id, TimeEdit::Insert, 16..20).stopped_short);
            apply(&mut song, id, TimeEdit::Remove, 16..20);
            assert_eq!(song.clip(id), Some(&before));
        }
    }

    #[test]
    fn adding_a_stretch_and_taking_it_out_gives_back_the_same_part() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        for round in 0..1_000 {
            let mut up_to = |most: i64| below(most as u64) as i64;
            let (loop_start, loop_length) = (up_to(2) * up_to(8), 4 + up_to(28));
            let times = ClipTimes {
                start: up_to(4) * STEP,
                length: (1 + up_to(64)) * STEP,
                offset: up_to(loop_start + loop_length) * STEP,
                loop_start: loop_start * STEP,
                loop_length: loop_length * STEP,
            };
            let mut held = Vec::new();
            for pitch in 60..63 {
                let mut at = up_to(8);
                while at < 40 {
                    let length = 1 + up_to(12);
                    held.push(note(pitch, at, length));
                    at += length + up_to(6);
                }
            }
            let mut moved = Vec::new();
            let mut at = up_to(6);
            while at < 40 {
                moved.push((at, i16::from(moved.len() % 2 == 0)));
                at += 1 + up_to(8);
            }
            let (mut song, id) = song_with(times, &held, &moved);
            // Often with a clip close after it: at any distance if the clip plays its notes
            // just once, straight after if it ends before they do. Otherwise far off. Where
            // only some of the new time fits, what the clip was before cannot be told.
            let all = times.content_end() - times.offset;
            if round % 2 == 0 {
                let gap = match times.length.cmp(&all) {
                    std::cmp::Ordering::Less => 0,
                    std::cmp::Ordering::Equal => up_to(24),
                    std::cmp::Ordering::Greater => 100,
                };
                follow(&mut song, id, gap);
            } else if round % 10 == 1 {
                // The plain case, which random times seldom give.
                let mut plain = song.clip(id).unwrap().times();
                plain.length = all;
                let (track, _) = first(&song);
                song.apply(Command::ChangeClip(id, track, plain)).unwrap();
                follow(&mut song, id, up_to(24));
            }
            let before = song.clip(id).unwrap().clone();
            let start = up_to(loop_start + loop_length + 1);
            let end = start + 1 + up_to(20);
            apply(&mut song, id, TimeEdit::Insert, start..end);
            apply(&mut song, id, TimeEdit::Remove, start..end);
            assert_eq!(
                song.clip(id),
                Some(&before),
                "round {round}: {times:?} {start}..{end}"
            );
        }
    }

    #[test]
    fn a_notes_own_movements_stay_with_the_music() {
        let (mut song, id) = song_with(ClipTimes::new(0, bar_start(2)), &[note(60, 8, 16)], &[]);
        let (note_id, _) = song.clip(id).unwrap().notes().next().unwrap();
        let pitch = NoteMoveKind::Pitch;
        // Level, then up between the 12th and 14th steps of the note.
        let points = [(0, 0), (12 * STEP, 0), (14 * STEP, 100)];
        song.apply(Command::SetNoteMoves(note_id, pitch, points.to_vec()))
            .unwrap();
        let moved = |song: &Song| {
            let clip = song.clip(id).unwrap();
            let moves = clip.note_moves(note_id).unwrap();
            moves.points(pitch).to_vec()
        };
        let before = song.clip(id).unwrap().clone();
        // Time put into the middle of the held note, and taken out again.
        apply(&mut song, id, TimeEdit::Insert, 16..20);
        assert_eq!(moved(&song), [(0, 0), (16 * STEP, 0), (18 * STEP, 100)]);
        apply(&mut song, id, TimeEdit::Remove, 16..20);
        assert_eq!(song.clip(id), Some(&before));
        // The start of the note is cut away.
        apply(&mut song, id, TimeEdit::Keep, 16..32);
        assert_eq!(moved(&song), [(0, 0), (4 * STEP, 0), (6 * STEP, 100)]);
    }

    #[test]
    fn a_note_keeps_the_level_it_reached_in_time_that_is_taken_out() {
        let (mut song, id) = song_with(ClipTimes::new(0, bar_start(2)), &[note(60, 0, 16)], &[]);
        let (note_id, _) = song.clip(id).unwrap().notes().next().unwrap();
        let pitch = NoteMoveKind::Pitch;
        // Up during the 6th step of the note, and there to the end.
        let points = vec![(5 * STEP, 0), (6 * STEP, 100)];
        song.apply(Command::SetNoteMoves(note_id, pitch, points))
            .unwrap();
        apply(&mut song, id, TimeEdit::Remove, 4..8);
        let moves = song.clip(id).unwrap().note_moves(note_id).unwrap();
        let at = |tick| moves.at(pitch, tick);
        assert_eq!((at(0), at(4 * STEP - 1)), (0.0, 0.0));
        assert_eq!((at(4 * STEP), at(11 * STEP)), (100.0, 100.0));
    }

    #[test]
    fn there_is_nothing_to_do_outside_the_part() {
        let (song, id) = two_bars();
        let bar = bar_start(1);
        for edit in [TimeEdit::Remove, TimeEdit::Repeat, TimeEdit::Keep] {
            assert!(edit_time(&song, id, edit, 2 * bar..3 * bar).is_none());
        }
        assert!(edit_time(&song, id, TimeEdit::Insert, 3 * bar..4 * bar).is_none());
        assert!(edit_time(&song, id, TimeEdit::Insert, bar..bar).is_none());
        // Nothing would be left to repeat.
        assert!(edit_time(&song, id, TimeEdit::Remove, 0..2 * bar).is_none());
    }
}
