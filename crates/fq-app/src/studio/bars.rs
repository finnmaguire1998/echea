//! Adds empty bars to the whole song, or takes bars out. The loop marks which.

use fq_gfx::TextSystem;
use fq_model::{EditError, LoopRange};
use fq_time::{bar_at, bar_start};

use super::*;

impl<O: Output> Studio<O> {
    /// Whether the loop marks bars to add or take out, and why not if it does not.
    pub(super) fn marks_bars(&self) -> (bool, &'static str) {
        let on = self.song().loop_range().on;
        (on, "Turn the loop on to mark the bars.")
    }

    /// Adds as many empty bars as the loop is long, at its start, as one undo step.
    pub(super) fn add_bars(&mut self, text: &mut TextSystem) {
        let LoopRange { start, length, .. } = self.song().loop_range();
        let commands = self.song().add_time(start, length);
        self.change_bars(commands, "Added", text);
    }

    /// Takes out what the loop marks, and closes the gap, as one undo step.
    pub(super) fn remove_bars(&mut self, text: &mut TextSystem) {
        let LoopRange { start, length, .. } = self.song().loop_range();
        let commands = self.song().remove_time(start, length);
        self.change_bars(commands, "Removed", text);
    }

    fn change_bars(
        &mut self,
        commands: Result<Vec<Command>, EditError>,
        done: &str,
        text: &mut TextSystem,
    ) {
        if !self.marks_bars().0 {
            return;
        }
        let LoopRange { start, length, .. } = self.song().loop_range();
        let commands = match commands {
            Ok(commands) => commands,
            Err(error) => return self.refused_bars(error),
        };
        // A drag would go on with what has moved.
        self.cancel_drag(text);
        self.history.end_step();
        if let Err(error) = self.history.apply_to(None, &commands) {
            return self.refused_bars(error);
        }
        self.history.end_step();
        self.show_song();
        let whole = bar_start(1);
        let count = if length % whole == 0 && start % whole == 0 {
            let bars = length / whole;
            let s = if bars == 1 { "" } else { "s" };
            format!("{bars} bar{s} at bar {}", bar_at(start) + 1)
        } else {
            "the looped part".to_owned()
        };
        self.note_message = Some(format!("{done} {count}."));
    }

    fn refused_bars(&mut self, error: EditError) {
        let why = match error {
            EditError::TooManyClips => "The song has no room for more clips.",
            EditError::TooManyNotes => "The song has no room for more notes.",
            EditError::BadTimes => "The song would be too long.",
            _ => "The bars could not be changed.",
        };
        self.note_message = Some(why.to_owned());
    }
}
