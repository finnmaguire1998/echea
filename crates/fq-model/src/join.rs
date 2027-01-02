//! Joining clips of notes on one track into one clip.

use std::collections::BTreeSet;

use crate::{Clip, ClipId, ClipTimes, Command, MoveKind, NoteId, Song};

impl Song {
    /// The commands that put one clip where these were, with every note and movement that
    /// they played, each repeat written out and any timing applied. It begins where the first
    /// begins and ends where the last ends, and takes the key of the first. `None` unless they
    /// are two or more clips of notes on one track.
    pub fn join(&self, clips: &BTreeSet<ClipId>) -> Option<Vec<Command>> {
        let mut chosen: Vec<(ClipId, &Clip)> = Vec::new();
        let mut track = None;
        for &id in clips {
            let on = self.track_of(id)?;
            if track.is_some_and(|track| track != on) {
                return None;
            }
            track = Some(on);
            chosen.push((id, self.clip(id)?));
        }
        let track = track?;
        if chosen.len() < 2 {
            return None;
        }
        chosen.sort_by_key(|(_, clip)| clip.times().start);
        let start = chosen.first()?.1.times().start;
        let end = chosen.iter().map(|(_, clip)| clip.times().end()).max()?;

        let mut next = self.new_note_id().number();
        let mut notes = Vec::new();
        let mut moves: [Vec<(i64, i16)>; MoveKind::ALL.len()] = Default::default();
        let mut moving = Vec::new();
        for (_, clip) in &chosen {
            let mut heard = clip.heard_notes();
            // Those that are switched off are not heard, but they are not thrown away.
            heard.extend(clip.notes().filter(|(id, _)| !clip.is_on(*id)));
            for pass in clip.times().passes() {
                let content = pass.content.clone();
                let place = |tick: i64| pass.at - start + (tick - content.start);
                for &(id, mut note) in &heard {
                    if !content.contains(&note.start) {
                        continue;
                    }
                    // A note is cut where its pass ends.
                    note.length = note.length.min(content.end - note.start);
                    note.start = place(note.start);
                    let new = NoteId::new(next);
                    next += 1;
                    notes.push((new, note));
                    if let Some(moved) = clip.note_moves(id) {
                        moving.push((new, moved.clone()));
                    }
                }
                for (moves, kind) in moves.iter_mut().zip(MoveKind::ALL) {
                    // Where each control stands as the pass begins, then what it does.
                    moves.push((place(content.start), clip.move_at(kind, content.start)));
                    let during = clip.moves(kind);
                    let during = during.filter(|(at, _)| *at > content.start && *at < content.end);
                    moves.extend(during.map(|(at, value)| (place(at), value)));
                }
            }
        }
        let mut joined = Clip::new(ClipTimes::new(0, end - start))
            .with_key(chosen.first()?.1.own_key())
            .with_notes(notes);
        joined.times.start = start;
        for (kind, mut points) in MoveKind::ALL.into_iter().zip(moves) {
            points.sort_by_key(|(at, _)| *at);
            // A later clip's value at a place wins over an earlier clip's.
            points.dedup_by(|later, earlier| {
                let same = later.0 == earlier.0;
                if same {
                    earlier.1 = later.1;
                }
                same
            });
            // At rest from the start says nothing.
            if points.iter().any(|(_, value)| *value != 0) {
                joined = joined.with_moves(kind, points);
            }
        }
        for (id, moved) in moving {
            joined = joined.with_note_moves(id, moved);
        }
        let removed = chosen.iter().map(|(id, _)| Command::RemoveClip(*id));
        let add = Command::AddClip(track, self.new_clip_id(), Box::new(joined));
        Some(removed.chain(std::iter::once(add)).collect())
    }
}

#[cfg(test)]
mod tests {
    use fq_time::bar_start;

    use super::*;
    use crate::{Note, TrackId};

    fn note(pitch: u8, start: i64, length: i64) -> Note {
        Note {
            pitch,
            start,
            length,
            velocity: 100,
        }
    }

    /// A clip of one bar that repeats twice, and one bar later a clip of one bar.
    fn song() -> (Song, TrackId, [ClipId; 2]) {
        let mut song = Song::default();
        let (track, t) = song.tracks().next().unwrap();
        let old = t.clips().next().unwrap().0;
        song.apply(Command::RemoveClip(old)).unwrap();
        let bar = bar_start(1);
        let mut first = ClipTimes::new(0, 2 * bar);
        first.loop_length = bar;
        let ids = [ClipId::new(10), ClipId::new(11)];
        let clips = [
            Clip::new(first)
                .with_notes([(NoteId::new(0), note(60, 100, bar))])
                .with_moves(MoveKind::Bend, [(200, 500)]),
            Clip::new(ClipTimes::new(3 * bar, bar)).with_notes([(NoteId::new(1), note(64, 0, 50))]),
        ];
        for (id, clip) in ids.into_iter().zip(clips) {
            song.apply(Command::AddClip(track, id, Box::new(clip)))
                .unwrap();
        }
        (song, track, ids)
    }

    #[test]
    fn joined_clips_play_the_same_notes_and_movements_and_undo_whole() {
        let (mut song, track, ids) = song();
        let before = song.clone();
        let bar = bar_start(1);
        let commands = song.join(&ids.into()).unwrap();
        let mut undo: Vec<_> = commands
            .into_iter()
            .map(|command| song.apply(command).unwrap())
            .collect();
        let clips: Vec<_> = song.track(track).unwrap().clips().collect();
        let [(_, clip)] = clips[..] else {
            panic!("one clip")
        };
        assert_eq!((clip.times().start, clip.times().length), (0, 4 * bar));
        let mut heard: Vec<_> = clip
            .notes()
            .map(|(_, n)| (n.pitch, n.start, n.length))
            .collect();
        heard.sort_by_key(|n| n.1);
        // Each repeat is written out, and a note is cut where its pass ends.
        let expected = [
            (60, 100, bar - 100),
            (60, bar + 100, bar - 100),
            (64, 3 * bar, 50),
        ];
        assert_eq!(heard, expected);
        assert_eq!(clip.move_at(MoveKind::Bend, 300), 500);
        assert_eq!(clip.move_at(MoveKind::Bend, bar + 100), 0);
        assert_eq!(clip.move_at(MoveKind::Bend, bar + 300), 500);
        assert_eq!(clip.move_at(MoveKind::Bend, 3 * bar + 10), 0);
        while let Some(command) = undo.pop() {
            song.apply(command).unwrap();
        }
        assert_eq!(song, before);
    }

    #[test]
    fn one_clip_or_clips_of_two_tracks_cannot_be_joined() {
        let (song, _, ids) = song();
        assert_eq!(song.join(&[ids[0]].into()), None);
        assert_eq!(song.join(&[ids[0], ClipId::new(99)].into()), None);
    }
    #[test]
    fn a_note_that_is_switched_off_stays_and_stays_off() {
        let (mut song, _, ids) = song();
        let (id, _) = song.clip(ids[1]).unwrap().notes().next().unwrap();
        song.apply(Command::SwitchNote(id, false)).unwrap();
        for command in song.join(&ids.into_iter().collect()).unwrap() {
            song.apply(command).unwrap();
        }
        let off = song.notes().filter(|(id, _)| !song.is_on(*id));
        assert_eq!(off.count(), 1);
    }
}
