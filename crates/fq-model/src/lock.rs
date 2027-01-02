//! Locks on tracks and clips. A lock stops edits made through [`History`](crate::History), and
//! not through [`Song::apply`], so that undo and opening a file never fail because of one.

use crate::{ClipId, Command, NoteId, Song, TrackId};

/// What a lock stopped, and the track that it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The track is locked.
    Track(TrackId),
    /// A clip on it is locked.
    Clip(TrackId),
    /// A clip on it is locked, so the track cannot go.
    ClipOnTrack(TrackId),
}

impl Song {
    /// Whether this clip is locked, by itself or with its track.
    pub fn clip_is_locked(&self, id: ClipId) -> bool {
        let track = self.track_of(id).and_then(|track| self.track(track));
        track.is_some_and(|track| track.is_locked())
            || self.clip(id).is_some_and(|clip| clip.is_locked())
    }

    /// The lock that stands in the way of this change, if one does. Sounds, effects, pads and
    /// the mix of a locked track can still change, and locks can always be taken off.
    pub fn lock_on(&self, command: &Command) -> Option<Refused> {
        let locked = |id: TrackId| self.track(id).is_some_and(|track| track.is_locked());
        let track = |id: TrackId| locked(id).then_some(Refused::Track(id));
        let clip = |id: ClipId| {
            let on = self.track_of(id)?;
            let own = self.clip(id).is_some_and(|clip| clip.is_locked());
            track(on).or(own.then_some(Refused::Clip(on)))
        };
        let note = |id: NoteId| clip(self.clip_with(id).ok()?);
        match command {
            Command::RemoveTrack(id) => track(*id).or_else(|| {
                let mut clips = self.track(*id)?.clips();
                let any = clips.any(|(_, clip)| clip.is_locked());
                any.then_some(Refused::ClipOnTrack(*id))
            }),
            Command::MoveTrack(id, _) => track(*id),
            Command::ChangeTrack(id, info) => {
                let old = self.track(*id)?.info();
                track(*id).filter(|_| old.name != info.name || old.color != info.color)
            }
            Command::AddClip(id, ..) | Command::AddSoundClip(id, ..) => track(*id),
            Command::ChangeClip(id, to, _) | Command::ChangeSoundClip(id, to, _) => {
                clip(*id).or_else(|| track(*to))
            }
            Command::AddNote(id, ..)
            | Command::AddMovingNote(id, ..)
            | Command::RemoveClip(id)
            | Command::SetMoves(id, ..)
            | Command::SetTiming(id, _)
            | Command::SetPartKey(id, _) => clip(*id),
            Command::RemoveNote(id)
            | Command::ChangeNote(id, _)
            | Command::SetNoteMoves(id, ..)
            | Command::SwitchNote(id, _) => note(*id),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{CLIP, add_track, note};
    use crate::{ClipTimes, EditError, History, Placed, TrackInfo, What};

    /// A history of a song with two tracks, each with a clip and a note in it.
    fn two() -> (History, [TrackId; 2], [ClipId; 2], [NoteId; 2]) {
        let mut song = Song::default();
        let first = song.tracks().next().unwrap().0;
        let (second, clip) = add_track(&mut song);
        let mut notes = [NoteId::new(0); 2];
        for (at, into) in [CLIP, clip].into_iter().enumerate() {
            notes[at] = song.new_note_id();
            song.apply(Command::AddNote(into, notes[at], note(60, 0, 4)))
                .unwrap();
        }
        (History::new(song), [first, second], [CLIP, clip], notes)
    }

    fn edits_of(song: &Song, track: TrackId, clip: ClipId, id: NoteId) -> Vec<Command> {
        let mut renamed = song.track(track).unwrap().info().clone();
        renamed.name = "Other".into();
        let mut recoloured = song.track(track).unwrap().info().clone();
        recoloured.color = (recoloured.color + 1) % TrackInfo::COLORS;
        let mut times = song.clip(clip).unwrap().times();
        times.start += ClipTimes::SHORTEST;
        let new = Box::new(crate::Clip::new(ClipTimes::new(fq_time::bar_start(8), 960)));
        vec![
            Command::AddNote(clip, song.new_note_id(), note(62, 0, 4)),
            Command::RemoveNote(id),
            Command::ChangeNote(id, note(64, 0, 4)),
            Command::SwitchNote(id, false),
            Command::RemoveClip(clip),
            Command::ChangeClip(clip, track, times),
            Command::SetTiming(
                clip,
                Some(crate::Timing {
                    grid: fq_time::grid::GridSize::Sixteenth,
                    strength: 50,
                }),
            ),
            Command::SetPartKey(clip, Some(None)),
            Command::AddClip(track, song.new_clip_id(), new),
        ]
    }

    #[test]
    fn a_locked_track_of_sound_keeps_its_clips() {
        use crate::sound_clip::tests::{add, clip, sound_track};

        let mut song = Song::default();
        let (locked, open) = (sound_track(&mut song), sound_track(&mut song));
        let held = add(&mut song, locked, clip(1, 4, 44_100)).unwrap();
        let free = add(&mut song, open, clip(2, 8, 44_100)).unwrap();
        let times = song.sound_clip(held).unwrap().times;
        song.apply(Command::LockTrack(locked, true)).unwrap();
        let mut history = History::new(song);
        let before = history.song().clone();
        let new = history.song().new_clip_id();
        for edit in [
            Command::AddSoundClip(locked, new, Box::new(clip(3, 12, 44_100))),
            Command::ChangeSoundClip(held, open, times),
            Command::ChangeSoundClip(free, locked, times),
            Command::RemoveClip(held),
        ] {
            assert_eq!(
                history.apply(edit.clone()),
                Err(EditError::Locked),
                "{edit:?}"
            );
        }
        assert_eq!(history.song(), &before);

        // A copy without clips is another empty track of sound, and is not locked.
        let copy = before.copy_track_without_clips(locked, "Copy".into(), times_of_a_bar());
        history.apply(copy.unwrap()).unwrap();
        let (_, copy) = history.song().tracks().nth(2).unwrap();
        assert!(copy.is_sound() && !copy.is_locked());
        assert_eq!(copy.sound_clips().count() + copy.clips().count(), 0);
    }

    fn times_of_a_bar() -> ClipTimes {
        ClipTimes::new(fq_time::bar_start(0), fq_time::bar_start(1))
    }

    #[test]
    fn a_locked_clip_refuses_every_edit() {
        let (mut history, [first, _], [clip, _], [id, _]) = two();
        history.apply(Command::LockClip(clip, true)).unwrap();
        let before = history.song().clone();
        let edits = edits_of(&before, first, clip, id);
        // The last one adds another clip, which the lock on this one does not stop.
        for edit in &edits[..edits.len() - 1] {
            assert_eq!(
                history.apply(edit.clone()),
                Err(EditError::Locked),
                "{edit:?}"
            );
            assert_eq!(
                history.take_refused(),
                Some(Refused::Clip(first)),
                "{edit:?}"
            );
            assert_eq!(*history.song(), before, "{edit:?}");
        }
        // The track itself can still go up and down, but not with this clip on it.
        history.apply(Command::MoveTrack(first, 1)).unwrap();
        assert_eq!(
            history.apply(Command::RemoveTrack(first)),
            Err(EditError::Locked)
        );
        assert_eq!(history.take_refused(), Some(Refused::ClipOnTrack(first)));
    }

    #[test]
    fn a_locked_track_refuses_every_edit_but_those_of_the_mix() {
        let (mut history, [first, second], [clip, other], [id, _]) = two();
        history.apply(Command::LockTrack(first, true)).unwrap();
        let before = history.song().clone();
        let mut edits = edits_of(&before, first, clip, id);
        let mut renamed = before.track(first).unwrap().info().clone();
        renamed.name = "Other".into();
        let mut recoloured = before.track(first).unwrap().info().clone();
        recoloured.color += 1;
        let onto = before.clip(other).unwrap().times();
        edits.extend([
            Command::ChangeTrack(first, renamed),
            Command::ChangeTrack(first, recoloured),
            Command::MoveTrack(first, 1),
            Command::RemoveTrack(first),
            Command::ChangeClip(other, first, onto),
        ]);
        for edit in edits {
            assert_eq!(
                history.apply(edit.clone()),
                Err(EditError::Locked),
                "{edit:?}"
            );
            assert_eq!(
                history.take_refused(),
                Some(Refused::Track(first)),
                "{edit:?}"
            );
            assert_eq!(*history.song(), before, "{edit:?}");
        }
        let mut mixed = before.track(first).unwrap().info().clone();
        (mixed.volume_db, mixed.pan, mixed.muted) = (-6.0, 0.5, true);
        history.apply(Command::ChangeTrack(first, mixed)).unwrap();
        // Another track can move past it.
        history.apply(Command::MoveTrack(second, 0)).unwrap();
    }

    #[test]
    fn a_drop_that_would_cut_a_locked_clip_makes_no_change_at_all() {
        let (mut history, [_, second], [clip, other], _) = two();
        history.apply(Command::LockClip(other, true)).unwrap();
        let before = history.song().clone();
        let placed = Placed {
            track: second,
            times: ClipTimes::new(0, fq_time::bar_start(1)),
            what: What::Move(clip),
        };
        let commands = before.place(&[placed]).unwrap();
        assert_eq!(history.apply_to(None, &commands), Err(EditError::Locked));
        assert_eq!(*history.song(), before);
    }

    #[test]
    fn undo_and_redo_are_never_stopped() {
        let (mut history, _, [clip, _], [id, _]) = two();
        history.apply(Command::RemoveNote(id)).unwrap();
        history.end_step();
        history.apply(Command::LockClip(clip, true)).unwrap();
        history.end_step();
        let locked = history.song().clone();
        assert!(history.undo());
        assert!(!history.song().clip_is_locked(clip));
        assert!(history.undo());
        assert!(history.redo());
        assert!(history.redo());
        assert_eq!(*history.song(), locked);
        // Locking what is locked leaves no step.
        history.apply(Command::LockClip(clip, true)).unwrap();
        assert!(history.undo());
        assert!(!history.song().clip_is_locked(clip));
    }

    #[test]
    fn a_copy_of_a_locked_track_or_clip_is_not_locked() {
        let (mut history, [first, _], [clip, _], _) = two();
        history.apply(Command::LockTrack(first, true)).unwrap();
        history.apply(Command::LockClip(clip, true)).unwrap();
        let copy = history.song().copy_track(first, "Copy".into()).unwrap();
        history.apply(copy).unwrap();
        let (_, copy) = history.song().tracks().nth(1).unwrap();
        assert!(!copy.is_locked());
        assert!(copy.clips().all(|(_, clip)| !clip.is_locked()));
    }

    #[test]
    fn a_copy_without_parts_has_one_empty_clip_and_is_heard() {
        let (mut history, [first, _], _, _) = two();
        let mut info = history.song().track(first).unwrap().info().clone();
        (info.muted, info.volume_db) = (true, -3.0);
        history
            .apply(Command::ChangeTrack(first, info.clone()))
            .unwrap();
        history.apply(Command::LockTrack(first, true)).unwrap();
        let times = ClipTimes::new(0, fq_time::bar_start(2));
        let copy = history
            .song()
            .copy_track_without_clips(first, "Copy".into(), times)
            .unwrap();
        history.apply(copy).unwrap();
        let (_, copy) = history.song().tracks().nth(1).unwrap();
        assert!(!copy.is_locked() && !copy.info().muted);
        assert_eq!(copy.info().volume_db, -3.0);
        let clips: Vec<_> = copy.clips().collect();
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].1.times(), times);
        assert_eq!(clips[0].1.notes().count(), 0);
    }
}
