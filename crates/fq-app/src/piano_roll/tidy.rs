//! Showing and mending doubled and very short notes. [`note_edits::untidy`] finds them.

use super::*;
use crate::note_edits::Untidy;

/// The width of the line around a note that would change.
const OUTLINE: f32 = 2.0;

impl PianoRoll {
    /// What tidying would find among the chosen notes, or all of them if none are chosen.
    pub fn untidy(&self) -> Untidy {
        let all = self.chosen.is_empty();
        let targets = self.reachable();
        let targets = targets.filter(|(id, _)| all || self.chosen.contains(id));
        note_edits::untidy(&targets.copied().collect::<Vec<_>>())
    }

    /// Which notes to outline. Returns whether that changed.
    pub fn mark_untidy(&mut self, ids: BTreeSet<NoteId>) -> bool {
        let changed = ids != self.untidy;
        self.untidy = ids;
        changed
    }

    /// Removes these notes.
    pub fn remove(&mut self, ids: &BTreeSet<NoteId>) {
        let there = self.reachable().filter(|(id, _)| ids.contains(id));
        let removed: Vec<_> = there.map(|(id, _)| Command::RemoveNote(*id)).collect();
        self.commands.extend(removed);
    }

    pub(super) fn paint_untidy(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        for (id, note) in self.reachable() {
            if !self.untidy.contains(id) {
                continue;
            }
            let end = if self.shows_steps() {
                note.start + self.grid.ticks()
            } else {
                note.end()
            };
            let start = if self.shows_steps() {
                self.grid.before(note.start)
            } else {
                note.start
            };
            let area = self.area(
                grid_to_roll(grid, self.rows.names()),
                note.pitch,
                start..end,
            );
            // A very short note would be too thin to see.
            let wide = area.w.max(3.0 * OUTLINE);
            scene.push(Primitive::Quad {
                rect: Rect::new(area.x - OUTLINE, area.y, wide + 2.0 * OUTLINE, area.h),
                radius: CORNER,
                fill: Color::TRANSPARENT,
                border: OUTLINE,
                border_color: theme.text(),
            });
        }
    }
}

/// The roll whose grid this is, as far as [`PianoRoll::area`] needs it.
fn grid_to_roll(grid: Rect, names: f32) -> Rect {
    Rect::new(
        grid.x - names,
        grid.y - NUMBERS,
        grid.w + names + INSET,
        grid.h + NUMBERS + INSET,
    )
}
