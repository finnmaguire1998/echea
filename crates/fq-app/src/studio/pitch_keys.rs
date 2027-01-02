//! "Pitch from keys": while it is on, each key that is played gives its pitch to the chosen
//! notes.

use super::*;

pub(super) const ON: &str = "Keys now change the chosen notes";
const RECORDING: &str = "Keys stopped changing notes, because you are recording.";

impl<O: Output> Studio<O> {
    /// Whether Shift is down, so that every chosen note takes the same pitch.
    pub fn set_shift(&mut self, shift: bool) {
        self.shift = shift;
    }

    /// Returns whether it was on.
    pub(super) fn stop_pitching(&mut self) -> bool {
        let was_on = self.roll().pitches_from_keys();
        // A popup or a text box has its own use for Escape.
        if !was_on || self.is_dragging() || self.tree.popup().is_some() || self.tree.takes_text() {
            return false;
        }
        self.roll().set_pitches_from_keys(false);
        true
    }

    /// Switches it off if a recording has begun.
    pub(super) fn stop_pitching_to_record(&mut self) {
        if self.live.is_recording() && self.roll().pitches_from_keys() {
            self.roll().set_pitches_from_keys(false);
            self.note_message = Some(RECORDING.into());
        }
    }

    /// A key was played. Gives its pitch to the chosen notes, if that is wanted.
    pub(super) fn pitch_from_key(&mut self, pitch: u8) {
        if self.live.is_recording() || !self.roll().takes_pitches() {
            return;
        }
        let continues = self.pitch_step;
        let continues = continues.is_some_and(|step| self.history.is_latest(step));
        let all = self.shift;
        let Some((commands, replaces)) = self.roll().pitch_from_key(pitch, all, continues) else {
            return;
        };
        let step = self.pitch_step.filter(|_| replaces);
        match self.history.replace_step(step, &commands) {
            Ok(step) => self.pitch_step = Some(step),
            Err(error) => {
                self.note_message = Some(format!("That was not done, because {error}."));
                return;
            }
        }
        self.show_notes();
        self.record();
    }
}
