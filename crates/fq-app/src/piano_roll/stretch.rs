//! Stretching the chosen notes by the ends of the thin bar above them, so that a phrase gets
//! longer or shorter with its spacing kept.

use super::*;

/// The height of the part of the ruler that the bar is in, below the bar numbers.
pub(super) const STRIP: f32 = 6.0;
const STRETCH_LINE: f32 = 2.0;
const HANDLE: f32 = 4.0;
/// How far from a handle, and how far up the ruler, a press still takes hold of it.
const HANDLE_REACH: f32 = 6.0;
const HANDLE_HEIGHT: f32 = STRIP + 2.0;

impl PianoRoll {
    /// The notes that can be stretched together: two or more chosen ones that start at
    /// different times. Steps have no bar.
    fn stretchable(&self) -> Option<Vec<(NoteId, Note)>> {
        if self.shows_steps() || self.chosen.len() < 2 {
            return None;
        }
        let group = self.group();
        let first = group.first()?.1.start;
        let apart = group.iter().any(|(_, note)| note.start != first);
        apart.then_some(group)
    }

    pub(super) fn can_stretch(&self, longer: bool) -> bool {
        self.stretched_by_step(longer).is_some()
    }

    /// Where the handles are, as ticks, while there is a bar.
    fn bar_span(&self) -> Option<Range<i64>> {
        if let Some(drag) = &self.drag {
            let stretching = matches!(drag.kind, DragKind::Stretch(_));
            return stretching.then(|| note_edits::span(&drag.placed));
        }
        let dragging = self.is_dragging();
        let group = self.stretchable().filter(|_| !dragging)?;
        Some(note_edits::span(&group))
    }

    /// The bar above the grid, and the two handles at its ends.
    fn stretch_rects(&self, roll: Rect) -> Option<[Rect; 3]> {
        let span = self.bar_span()?;
        let grid = self.grid(roll);
        let [left, right] = [self.x(grid, span.start), self.x(grid, span.end)];
        let top = roll.y + NUMBERS - STRIP;
        let line = Rect::new(
            left,
            top + (STRIP - STRETCH_LINE) / 2.0,
            right - left,
            STRETCH_LINE,
        );
        let handle = |x: f32| Rect::new(x, top, HANDLE, STRIP);
        Some([line, handle(left), handle(right - HANDLE)])
    }

    /// The end of the group that stays, if a press here would take hold of the other.
    pub(super) fn handle_at(&self, roll: Rect, [x, y]: [f32; 2]) -> Option<Edge> {
        let [_, left, right] = self.stretch_rects(roll)?;
        let grid = self.grid(roll);
        let height = grid.y - HANDLE_HEIGHT..grid.y;
        let across = grid.x..=grid.x + grid.w;
        if !height.contains(&y) || !across.contains(&x) {
            return None;
        }
        let away = |handle: Rect| (x - (handle.x + handle.w / 2.0)).abs();
        let (far, fixed) = if away(left) < away(right) {
            (away(left), Edge::End)
        } else {
            (away(right), Edge::Start)
        };
        (far <= HANDLE_REACH).then_some(fixed)
    }

    pub(super) fn press_handle(&mut self, size: Size, point: [f32; 2], fixed: Edge, free: bool) {
        let Some(group) = self.stretchable() else {
            return;
        };
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let tick = self.place(size, point).1;
        let before = self.before();
        (self.anchor, self.pasted_to_end) = (None, false);
        self.drag = Some(Drag {
            id,
            note,
            now: note,
            placed: group.clone(),
            group,
            commands: Vec::new(),
            beneath: BTreeMap::new(),
            kind: DragKind::Stretch(fixed),
            row: 0,
            tick,
            point,
            outside: false,
            moved: false,
            changed: false,
            removes: false,
            free,
            copy: false,
            run: None,
            before,
        });
    }

    /// Stretches the notes of the drag to where the pointer is.
    pub(super) fn stretch_to(&mut self, drag: &mut Drag, fixed: Edge, size: Size, x: f32) {
        let grid = self.grid(size.area());
        let at = self.across.at(x - grid.x);
        let by = at - drag.tick;
        drag.moved |= (by * self.across.scale()).abs() >= SLACK;
        if !drag.moved {
            return;
        }
        let span = note_edits::span(&drag.group);
        let (held, stays) = match fixed {
            Edge::Start => (span.end, span.start),
            Edge::End => (span.start, span.end),
        };
        let mut asked = held.saturating_add(by.round() as i64);
        if !drag.free && self.snap {
            // The nearest line, or back where it was if that is nearer.
            let line = self.grid.nearest(asked.clamp(0, self.reach()));
            asked = if (asked - held).abs() < (asked - line).abs() {
                held
            } else {
                line
            };
        }
        let wanted = match fixed {
            Edge::Start => asked - stays,
            Edge::End => stays - asked,
        };
        let (placed, percent) = self.stretched(&drag.group, fixed, wanted);
        self.message = Some(percent);
        if placed != drag.placed {
            drag.commands = self.place_notes(&placed);
            drag.beneath = beneath(&drag.commands, &placed);
            drag.placed = placed;
            drag.changed = true;
        }
    }

    /// The group at a size as near to `wanted` as it can go, and how that is said.
    fn stretched(
        &self,
        group: &[(NoteId, Note)],
        fixed: Edge,
        wanted: i64,
    ) -> (Vec<(NoteId, Note)>, String) {
        let sizes = note_edits::sizes(group, fixed, self.reach());
        let size = wanted.clamp(*sizes.start(), *sizes.end());
        let span = note_edits::span(group);
        let was = (span.end - span.start).max(1);
        let percent = (size as f64 * 100.0 / was as f64).round();
        let hit = self.is_drums().then_some(HIT);
        let placed = note_edits::scale(group, fixed, size, hit);
        (placed, format!("{percent}%"))
    }

    /// The chosen notes with their end one line of the grid later or earlier.
    fn stretched_by_step(&self, longer: bool) -> Option<(Vec<(NoteId, Note)>, String)> {
        let group = self.stretchable()?;
        let span = note_edits::span(&group);
        let line = if longer {
            self.grid.after(span.end)
        } else {
            self.grid.before(span.end - 1)
        };
        let (placed, percent) = self.stretched(&group, Edge::Start, line - span.start);
        (placed != group).then_some((placed, percent))
    }

    /// Makes the chosen notes a step of the grid longer or shorter, measured from the start.
    pub(super) fn stretch_by_step(&mut self, longer: bool) {
        let Some((placed, percent)) = self.stretched_by_step(longer) else {
            return;
        };
        let commands = self.place_notes(&placed);
        if !self.has_room(&commands) {
            return;
        }
        self.commands.extend(commands);
        self.message = Some(percent);
        self.pasted_to_end = false;
        if let Some((_, first)) = earliest(&placed) {
            (self.pitch, self.tick) = (first.pitch, self.grid.before(first.start));
        }
        self.reveal_notes(&placed);
    }

    pub(super) fn paint_handles(&self, roll: Rect, theme: Theme, scene: &mut Scene) {
        let Some(rects) = self.stretch_rects(roll) else {
            return;
        };
        let grid = self.grid(roll);
        scene.push_clip(Rect::new(grid.x, roll.y, grid.w, NUMBERS));
        for rect in rects {
            scene.fill(rect, 1.0, theme.faint_text());
        }
        scene.pop_clip();
    }

    /// The bar and its handles, as drawn.
    #[cfg(test)]
    pub fn stretch_bar(&self, roll: Rect) -> Option<[Rect; 3]> {
        self.stretch_rects(roll)
    }
}
