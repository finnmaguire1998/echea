//! Changing what is inside a part and what of it repeats: time put in or taken out, and where
//! the part starts.

use fq_model::{ClipId, ClipTimes, Command, TimeEdit, edit_time};

use super::*;
use crate::actions::PartEdit;

impl<O: Output> Studio<O> {
    /// Why an edit of the part would do nothing now.
    pub(super) fn why_not_part_edit(&mut self, edit: PartEdit) -> Option<&'static str> {
        if self.tracks.clip.is_none() || self.chosen_times().is_none() {
            return Some("Choose a clip first.");
        }
        if self.live.is_recording() {
            return Some("Stop recording first.");
        }
        let needs_notes = edit == PartEdit::RepeatNotes;
        (needs_notes && self.roll().bars_of_chosen().is_none()).then_some("Choose a note first.")
    }

    pub(super) fn edit_part(&mut self, edit: PartEdit) {
        let Some(clip) = self.tracks.clip else { return };
        let Some(times) = self.chosen_times() else {
            return;
        };
        let step = self.roll().grid_size().ticks();
        let new = match edit {
            PartEdit::Time(edit) => return self.edit_part_time(clip, edit),
            PartEdit::RepeatNotes => {
                let Some(bars) = self.roll().bars_of_chosen() else {
                    return;
                };
                times.with_repeat(bars.start, bars.end - bars.start)
            }
            PartEdit::StartEarlier => times.starting_at(times.offset - step),
            PartEdit::StartLater => times.starting_at(times.offset + step),
            PartEdit::RepeatEarlier => {
                times.with_repeat(times.loop_start - step, times.loop_length)
            }
            PartEdit::RepeatLater => times.with_repeat(times.loop_start + step, times.loop_length),
        };
        match new {
            Some(new) => self.set_part_times(clip, new),
            None => self.note_message = Some("It cannot go further.".into()),
        }
    }

    /// Changes which content a clip plays, as one step to undo. Its place stays.
    pub(super) fn set_part_times(&mut self, clip: ClipId, times: ClipTimes) {
        let Some(track) = self.song().track_of(clip) else {
            return;
        };
        if self.live.is_recording() {
            self.note_message = Some("Stop recording first.".into());
            return;
        }
        self.apply_part(&[Command::ChangeClip(clip, track, times)], None);
    }

    fn edit_part_time(&mut self, clip: ClipId, edit: TimeEdit) {
        let time = self.roll().time_for_edit();
        let Some(change) = edit_time(self.song(), clip, edit, time) else {
            self.note_message = Some(
                match edit {
                    TimeEdit::Remove => "The clip cannot be that short.",
                    _ => "There is no such time in this clip.",
                }
                .into(),
            );
            return;
        };
        let stopped = change
            .stopped_short
            .then_some("The next clip is in the way, so this one stops there.");
        self.apply_part(&change.commands, stopped);
        if matches!(edit, TimeEdit::Remove | TimeEdit::Keep) {
            self.roll().choose_time(None);
        }
    }

    fn apply_part(&mut self, commands: &[Command], done: Option<&'static str>) {
        self.keep_reshape();
        self.history.end_step();
        let made = self.history.apply_to(None, commands);
        self.history.end_step();
        match made {
            Ok(_) => {
                if let Some(done) = done {
                    self.note_message = Some(done.into());
                }
            }
            Err(error) => {
                self.note_message = Some(format!("That was not done, because {error}."));
            }
        }
        self.show_song();
    }

    /// Makes the ghost copies on the timeline follow a drag of the ruler or of the part's end.
    pub(super) fn preview_part(&mut self) {
        let clip = self.tracks.clip;
        let dragged = clip.and_then(|clip| {
            if let Some(times) = self.roll().dragged_times() {
                return Some((clip, times));
            }
            let length = self.roll().dragged_end()?;
            let commands = part_length::drag_length(self.history.song(), clip, length);
            commands.into_iter().find_map(|command| match command {
                Command::ChangeClip(id, _, times) if id == clip => Some((clip, times)),
                _ => None,
            })
        });
        self.tracks.list.timeline().set_preview(dragged);
    }
}
