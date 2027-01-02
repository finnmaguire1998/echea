//! How notes that do not always play look: a small mark in the top left corner, and a fainter
//! note on a pass that leaves it out.

use super::*;

/// The side of the mark, in points. A smaller note gets a smaller one.
const MARK: f32 = 5.0;
/// The part of its colour that a note keeps on a pass on which it does not play.
const SILENT: f32 = 0.3;

impl PianoRoll {
    /// The notes that this time round leaves out. Returns whether that changed.
    pub fn set_silent(&mut self, silent: BTreeSet<NoteId>) -> bool {
        let changed = self.silent != silent;
        self.silent = silent;
        changed
    }

    /// The part of its colour that a note keeps while it may not be heard.
    pub(super) fn audible(&self, id: NoteId) -> f32 {
        if self.silent.contains(&id) {
            SILENT
        } else {
            1.0
        }
    }

    /// Marks the top left corner of a note's box, if the note does not always play.
    pub(super) fn mark_chance(&self, id: NoteId, area: Rect, theme: Theme, scene: &mut Scene) {
        if self.chance(id) < NoteMoves::ALWAYS {
            paint_corner(area, theme, scene);
        }
    }
}

/// The mark itself.
pub(super) fn paint_corner(area: Rect, theme: Theme, scene: &mut Scene) {
    let side = MARK.min(area.w).min(area.h);
    scene.fill(Rect::new(area.x, area.y, side, side), 1.0, theme.text());
}
