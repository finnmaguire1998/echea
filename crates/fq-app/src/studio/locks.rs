//! Locking clips, and saying why something was not changed. Tracks are locked from their menu.

use fq_model::{ClipId, Command, Refused, Track, TrackId};

use super::*;
use crate::track_list::short_name;

impl<O: Output> Studio<O> {
    /// The clips that "Lock the chosen clips" is about.
    pub(super) fn chosen_for_lock(&self) -> Vec<ClipId> {
        let mut chosen = self.tracks.list.timeline().selection();
        if chosen.is_empty() {
            chosen = self.tracks.clip.into_iter().collect();
        }
        self.lockable(&chosen)
    }

    /// Those of these that have a lock of their own. A clip of sound is locked with its track.
    fn lockable(&self, clips: &[ClipId]) -> Vec<ClipId> {
        let song = self.song();
        let clips = clips.iter().copied();
        clips.filter(|id| song.sound_clip(*id).is_none()).collect()
    }

    /// Whether every one of these is locked, so that the choice is to unlock them.
    pub(super) fn all_locked(&self, clips: &[ClipId]) -> bool {
        let clips = self.lockable(clips);
        !clips.is_empty() && clips.iter().all(|id| self.song().clip_is_locked(*id))
    }

    /// Locks these, or unlocks them if all are locked, as one step to undo. A clip on a locked
    /// track is unlocked with its track.
    pub(super) fn toggle_clip_locks(&mut self, clips: &[ClipId], text: &mut TextSystem) {
        let clips = &self.lockable(clips);
        let lock = !self.all_locked(clips);
        let song = self.song();
        let mut commands: Vec<_> = clips
            .iter()
            .map(|id| Command::LockClip(*id, lock))
            .collect();
        if !lock {
            let tracks = song.tracks().filter(|(_, track)| {
                track.is_locked() && track.clips().any(|(id, _)| clips.contains(&id))
            });
            commands.extend(tracks.map(|(id, _)| Command::LockTrack(id, false)));
        }
        self.cancel_drag(text);
        self.history.end_step();
        let made = self.history.apply_to(None, &commands);
        self.history.end_step();
        if made.is_ok() {
            self.show_song();
        }
    }

    /// If the track is locked, says so and returns true.
    pub(super) fn say_if_locked(&mut self, track: TrackId) -> bool {
        let locked = self.song().track(track).is_some_and(Track::is_locked);
        if locked {
            self.note_message = self.locked_message(Refused::Track(track));
        }
        locked
    }

    /// Puts why the latest change was not made in the status line, if a lock stopped it.
    pub(super) fn say_what_was_refused(&mut self) {
        let Some(refused) = self.history.take_refused() else {
            return;
        };
        let chosen = self.tracks.list.timeline().selection();
        let locked = chosen.iter().filter(|id| self.song().clip_is_locked(**id));
        let locked = locked.count();
        self.note_message = match locked {
            1.. if chosen.len() > 1 => {
                let are = if locked == 1 { "is" } else { "are" };
                Some(format!(
                    "{locked} of the chosen clips {are} locked, so nothing changed."
                ))
            }
            _ => self.locked_message(refused),
        };
    }

    pub(super) fn locked_message(&self, refused: Refused) -> Option<String> {
        let (Refused::Track(id) | Refused::Clip(id) | Refused::ClipOnTrack(id)) = refused;
        let name = short_name(self.song().track(id)?.info());
        Some(match refused {
            Refused::ClipOnTrack(_) => {
                format!("A clip on “{name}” is locked. Right-click the clip to unlock it.")
            }
            _ => format!("“{name}” is locked. Right-click it to unlock it."),
        })
    }
}
