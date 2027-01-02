//! Going to the part behind, and playing only the chosen notes.

use fq_model::{Command, History, LoopRange, NoteId, Song};

use std::collections::BTreeSet;

use super::*;

/// Only some notes of a song are to be heard.
pub struct Only {
    pub notes: BTreeSet<NoteId>,
}

impl Only {
    /// A copy of the song with no other notes, no recordings, and no loop: going round would keep it from
    /// ever reaching the last of them. The song itself does not change.
    pub fn of(&self, song: &Song) -> Song {
        let others = song.notes().filter(|(id, _)| !self.notes.contains(id));
        let mut others: Vec<_> = others.map(|(id, _)| Command::RemoveNote(id)).collect();
        let recordings = song.tracks().flat_map(|(_, track)| track.sound_clips());
        others.extend(recordings.map(|(id, _)| Command::RemoveClip(id)));
        others.push(Command::SetLoop(LoopRange {
            on: false,
            ..song.loop_range()
        }));
        let mut copy = History::new(song.clone());
        // Taking notes and clips away and switching the loop off are always allowed.
        let _ = copy.apply_to(None, &others);
        copy.song().clone()
    }
}

impl<O: Output> Studio<O> {
    /// Shows the part that the note view asked for. Returns whether it did.
    pub(super) fn follow_asked_part(&mut self, text: &mut TextSystem) -> bool {
        let Some((track, clip)) = self.roll().take_asked_part() else {
            return false;
        };
        self.choose_clip(track, Some(clip), text);
        true
    }

    /// Plays the chosen notes and nothing else, from the first of them to the last.
    pub(super) fn play_chosen(&mut self) {
        let chosen = self.roll().chosen_ids().clone();
        let Some(clip) = self.tracks.clip.and_then(|id| self.song().clip(id)) else {
            return;
        };
        let times = clip.times();
        let notes = clip.notes().filter(|(id, _)| chosen.contains(id));
        let spans: Vec<_> = notes.map(|(_, note)| (note.start, note.end())).collect();
        let first = spans.iter().map(|(start, _)| *start).min();
        let last = spans.iter().map(|(_, end)| *end).max();
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        if self.live.is_recording() {
            self.note_message = Some("Stop recording first.".into());
            return;
        }
        // Where the content of the part begins in the song.
        let base = times.start - times.offset;
        let from = (base + first).clamp(times.start, times.end() - 1);
        let until = (base + last).clamp(from + 1, times.end());
        self.take_back_output();
        self.sound.set_only(Some(Only { notes: chosen }));
        self.sound.set_playing(Some(from), self.history.song());
        self.plays_chosen_until = Some(until);
    }

    /// Lets every note be heard again.
    pub(super) fn end_chosen(&mut self) {
        if self.plays_chosen_until.take().is_some() {
            self.sound.set_only(None);
        }
    }

    /// Stops once the last of the chosen notes has been heard. Every note is heard again as
    /// soon as the song has stopped.
    pub(super) fn follow_chosen(&mut self) {
        let Some(until) = self.plays_chosen_until else {
            return;
        };
        let done = self.sound.position().is_some_and(|at| at >= until);
        if done && self.sound.is_playing() {
            self.sound.set_playing(None, self.history.song());
        }
        if !self.sound.is_playing() {
            self.end_chosen();
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_model::{ClipId, SoundClip, SoundFile, SoundTimes, Track};

    use super::*;

    #[test]
    fn recordings_are_not_heard_with_the_chosen_notes() {
        let sound = SoundFile {
            file: "0123456789abcdef.wav".into(),
            name: "Take.wav".into(),
            sample_rate: 48_000,
            frames: 48_000,
        };
        let mut song = Song::default();
        let clip = SoundClip {
            times: SoundTimes::whole(0, &sound),
            sound,
        };
        let track = Track::new(song.new_track_info(), song.new_device_id())
            .with_kind(Track::SOUND)
            .with_sound_clip(ClipId::new(9), clip);
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
        let only = Only {
            notes: BTreeSet::new(),
        };
        assert!(only.of(&song).sound_clip(ClipId::new(9)).is_none());
        assert!(song.sound_clip(ClipId::new(9)).is_some());
    }
}
