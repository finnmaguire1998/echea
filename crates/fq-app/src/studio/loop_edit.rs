//! Where the loop goes when it is moved or resized without the mouse.

use fq_model::{ClipTimes, Command, LoopRange, Song};
use fq_time::grid::GridSize;

use super::Studio;
use crate::{actions::LoopEdit, sound::Output};

/// The loop after an edit. `place` is a grid line, for the edits that use one. Whether the
/// loop is on does not change.
fn edited(old: LoopRange, edit: LoopEdit, place: i64) -> LoopRange {
    let LoopRange { start, length, .. } = old;
    let end = start + length;
    let shortest = ClipTimes::SHORTEST;
    let (start, length) = match edit {
        LoopEdit::Later if end + length <= Song::LONGEST => (end, length),
        LoopEdit::Later => (start, length),
        LoopEdit::Earlier => ((start - length).max(0), length),
        LoopEdit::Longer => (start, (length * 2).min(Song::LONGEST - start)),
        LoopEdit::Shorter => (start, (length / 2).max(shortest)),
        // Past the end, the whole loop goes there.
        LoopEdit::StartHere if place >= end => (place.min(Song::LONGEST - length), length),
        LoopEdit::StartHere => {
            let start = place.min(end - shortest);
            (start, end - start)
        }
        // Before the start, likewise, as far as the song allows.
        LoopEdit::EndHere if place <= start => ((place - length).max(0), length),
        LoopEdit::EndHere => {
            let length = (place.min(Song::LONGEST) - start).max(shortest);
            (start, length)
        }
    };
    LoopRange {
        start,
        length,
        ..old
    }
}

impl<O: Output> Studio<O> {
    /// Why this edit would do nothing now.
    pub(super) fn why_not_loop(&self, edit: LoopEdit) -> Option<&'static str> {
        let reason = match edit {
            LoopEdit::Earlier => "The loop is at the start of the song.",
            LoopEdit::Later => "The loop is at the end of the song.",
            LoopEdit::Longer => "The loop cannot be any longer.",
            LoopEdit::Shorter => "The loop is as short as it can be.",
            // It depends on the place, which moves while the song plays.
            LoopEdit::StartHere | LoopEdit::EndHere => return None,
        };
        let range = self.song().loop_range();
        (edited(range, edit, 0) == range).then_some(reason)
    }

    /// Moves or resizes the loop, as one undo step.
    pub(super) fn edit_loop(&mut self, edit: LoopEdit) {
        // Where the song is, unless it is still counting in. While stopped, the cursor.
        let playing = self
            .sound
            .position()
            .filter(|_| self.sound.count_left().is_none());
        let timeline = self.tracks.list.timeline();
        let place = playing.unwrap_or_else(|| timeline.cursor());
        let grid: GridSize = timeline.grid();
        drop(timeline);
        let range = edited(self.song().loop_range(), edit, grid.nearest(place));
        self.history.end_step();
        self.apply(Command::SetLoop(range));
        self.history.end_step();
    }
}
