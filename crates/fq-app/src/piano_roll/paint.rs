//! Drawing the grid, the notes and what is around them.

use super::*;

/// The space between a note and the line around it.
const MARK_ROOM: f32 = 2.0;
const MARK_STRENGTH: f32 = 0.7;

impl PianoRoll {
    pub(super) fn paint_ghosts(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        let color = theme.faint_text().with_opacity(0.35);
        for &note in &self.ghosts {
            if self.rows.row(note.pitch).is_some() {
                self.paint_note(grid, note, color, scene);
            }
        }
    }

    /// The lines of the grid in sight, each with its tick and colour.
    pub(super) fn lines(&self, theme: Theme) -> Vec<(i64, Color)> {
        grid_lines(&self.across, self.grid.ticks(), LINE_GAP, theme)
    }

    /// Names the rows that always have names, and these others.
    pub(super) fn paint_names(
        &self,
        roll: Rect,
        others: [Option<usize>; 2],
        theme: Theme,
        scene: &mut Scene,
    ) {
        let grid = self.grid(roll);
        let names = self.names.iter().enumerate();
        let seen = names
            .take(self.rows_seen().end)
            .skip(self.rows_seen().start);
        let (lit, unlit): (Vec<_>, Vec<_>) = seen.partition(|(row, _)| self.is_lit(*row));
        scene.push_clip(Rect::new(roll.x, grid.y, self.rows.names(), grid.h));
        for (row, name) in unlit {
            let here = others.contains(&Some(row));
            if !here && !self.is_named_row(row) {
                continue;
            }
            let height = self.down.scale() as f32;
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [
                    grid.x - name.width() - 10.0,
                    self.y(grid, row) + (height - name.height()) / 2.0,
                ],
                color: if here || self.is_root_row(row) {
                    theme.text()
                } else {
                    theme.faint_text()
                },
            });
        }
        // On top, because they can be higher than the lowest rows.
        for (row, name) in lit {
            let row_height = self.down.scale() as f32;
            let height = row_height.max(name.height());
            let [x, y] = [
                grid.x - name.width() - 10.0,
                self.y(grid, row) + (row_height - height) / 2.0,
            ];
            let behind = Rect::new(x - 4.0, y, name.width() + 8.0, height);
            scene.fill(behind, look::NOTE_RADIUS, theme.accent());
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [x, y + (height - name.height()) / 2.0],
                color: theme.on_accent(),
            });
        }
        scene.pop_clip();
    }

    pub(super) fn paint_numbers(&self, roll: Rect, theme: Theme, scene: &mut Scene) {
        let grid = self.grid(roll);
        scene.push_clip(Rect::new(grid.x, roll.y, grid.w, NUMBERS));
        for (bar, number) in &self.numbers {
            scene.push(Primitive::Text {
                layout: number.clone(),
                origin: [
                    self.x(grid, bar_start(*bar)) + 4.0,
                    // Above the bar that stretches notes.
                    roll.y + (NUMBERS - stretch::STRIP - number.height()) / 2.0,
                ],
                color: theme.faint_text(),
            });
        }
        scene.pop_clip();
    }

    /// A thin line under each marked note. Steps have none.
    pub(super) fn crowded_lines(&self, grid: Rect) -> Vec<Rect> {
        let marked = self.crowding.marked();
        if !self.marks_crowded || self.shows_steps() || marked.is_empty() {
            return Vec::new();
        }
        let shown = self.shown();
        let shown = shown.filter(|(id, _, look)| *look != Look::Removed && marked.contains(id));
        // A line would not be under a note that is on its way.
        let shown = shown.filter(|(id, ..)| self.moving_note(*id).offset == Offset::default());
        let lines = shown.filter_map(|(_, note, _)| {
            let area = self.note_area(grid, note)?;
            let line = Rect::new(area.x, area.y + area.h, area.w, CROWDED_LINE);
            (!line.intersect(grid).is_empty()).then_some(line)
        });
        lines.collect()
    }

    pub(super) fn paint_notes(
        &self,
        grid: Rect,
        outline: Option<Note>,
        theme: Theme,
        scene: &mut Scene,
    ) {
        let faint = theme.faint_track_note(self.color);
        for (id, note, look) in self.shown() {
            let fill = match look {
                Look::Usual => {
                    let color = theme.track_note(self.color, note.velocity);
                    theme.resting(color, self.strength(id))
                }
                Look::Chosen => theme.chosen_note_at(note.velocity),
                Look::Shortened | Look::Removed => faint,
            };
            let drawn = self.moving_note(id);
            let Some(area) = self.drawn_area(grid, note, drawn) else {
                continue;
            };
            if self.is_on(id) {
                let shows = drawn.opacity * self.audible(id) * self.in_row(&note);
                paint_box_of_note(area, fill.with_opacity(shows), scene);
            } else {
                let color = match look {
                    Look::Chosen => theme.chosen_note_at(note.velocity),
                    _ => theme.track_note(self.color, note.velocity),
                };
                paint_hollow(area, color.with_opacity(drawn.opacity), scene);
            }
            self.mark_chance(id, area, theme, scene);
            if drawn.outline > 0.0 {
                paint_mark(area, theme, drawn.outline, scene);
            }
        }
        for &(note, offset, _, shows) in &self.removed {
            let color = theme.track_note(self.color, note.velocity);
            let drawn = Drawn {
                offset,
                ..Drawn::STILL
            };
            if let Some(area) = self.drawn_area(grid, note, drawn) {
                paint_box_of_note(area, color.with_opacity(shows), scene);
            }
        }
        self.paint_untidy(grid, theme, scene);
        for line in self.crowded_lines(grid) {
            scene.fill(line, 0.0, theme.faint_text());
        }
        for line in self.heard_lines(grid) {
            scene.fill(line, 0.0, theme.text());
        }
        let [line, dots] = self.marks(grid);
        for mark in line {
            scene.fill(mark, 0.0, theme.text());
        }
        for mark in dots {
            scene.fill(mark, mark.w / 2.0, theme.text());
        }
        if let Some(note) = outline {
            self.paint_note(grid, note, faint, scene);
        }
    }

    pub(super) fn paint_box(
        &self,
        grid: Rect,
        choice: &ChoiceBox,
        theme: Theme,
        scene: &mut Scene,
    ) {
        let edge = |from: f32, view: f32, axis: &Axis, a: f64, b: f64| {
            let place = |at| f64::from(from) + axis.place(at);
            crop(place(a.min(b))..place(a.max(b)), from..from + view)
        };
        let x = edge(grid.x, grid.w, &self.across, choice.from.1, choice.to.1);
        let y = edge(grid.y, grid.h, &self.down, choice.from.0, choice.to.0);
        scene.push(Primitive::Quad {
            rect: Rect::new(x.start, y.start, x.end - x.start, y.end - y.start),
            radius: 0.0,
            fill: theme.accent().with_opacity(0.15),
            border: 1.0,
            border_color: theme.accent(),
        });
    }

    /// A note that is switched off, where it ends up.
    pub(super) fn paint_hollow(&self, grid: Rect, note: Note, color: Color, scene: &mut Scene) {
        if let Some(area) = self.note_area(grid, note) {
            paint_hollow(area, color, scene);
        }
    }

    pub(super) fn paint_note(&self, grid: Rect, note: Note, fill: Color, scene: &mut Scene) {
        if let Some(area) = self.note_area(grid, note) {
            paint_box_of_note(area, fill, scene);
        }
    }

    /// Where a note is drawn, if any of it is in sight.
    pub(super) fn note_area(&self, grid: Rect, note: Note) -> Option<Rect> {
        let seen = self.across.visible();
        let in_time = (note.start as f64) < seen.end && note.end() as f64 > seen.start;
        let row = self.rows.row(note.pitch);
        let row = row.filter(|row| self.rows_seen().contains(row));
        let (Some(row), true) = (row, in_time) else {
            return None;
        };
        let left = f64::from(grid.x);
        let start = left + self.across.place(note.start as f64) + f64::from(NOTE_GAP);
        let end = left + self.across.place(note.end() as f64) - f64::from(NOTE_GAP);
        let edges = crop(start..end, grid.x..grid.x + grid.w);
        Some(Rect::new(
            edges.start,
            self.y(grid, row) + NOTE_GAP,
            (edges.end - edges.start).max(1.0),
            self.down.scale() as f32 - 2.0 * NOTE_GAP,
        ))
    }

    /// What shows that notes move by themselves: the pieces of a thin line across each note
    /// for pitch, and a small dot for the other kinds.
    pub(super) fn marks(&self, grid: Rect) -> [Vec<Rect>; 2] {
        let (mut line, mut dots) = (Vec::new(), Vec::new());
        if self.moves.is_empty() {
            return [line, dots];
        }
        for (id, note, look) in self.shown() {
            let Some(moves) = self.moves.get(&id).filter(|_| look != Look::Removed) else {
                continue;
            };
            if self.moving_note(id).offset != Offset::default() {
                continue;
            }
            let Some(area) = self.note_area(grid, note) else {
                continue;
            };
            let pitch = moves.points(NoteMoveKind::Pitch);
            if !pitch.is_empty() {
                // A semitone, or the furthest that it goes, reaches the edge of the note.
                let furthest = pitch.iter().map(|(_, cents)| cents.unsigned_abs()).max();
                let furthest = f64::from(furthest.unwrap_or(0).max(100));
                let left = f64::from(grid.x) + self.across.place(note.start as f64);
                let y = |x: f32| {
                    let ticks = (f64::from(x) - left) / self.across.scale();
                    let cents = moves.at(NoteMoveKind::Pitch, ticks as i64);
                    let up = (cents / furthest) as f32 * (area.h - MOVE_LINE) / 2.0;
                    area.y + (area.h - MOVE_LINE) / 2.0 - up
                };
                let mut x = area.x;
                while x < area.x + area.w {
                    let wide = MARK_STEP.min(area.x + area.w - x);
                    let (from, to) = (y(x), y(x + wide));
                    let top = from.min(to);
                    line.push(Rect::new(x, top, wide, (from - to).abs() + MOVE_LINE));
                    x += MARK_STEP;
                }
            }
            if moves.count() > pitch.len() {
                let size = DOT.min(area.w).min(area.h);
                dots.push(Rect::new(area.x + 1.0, area.y + 1.0, size, size));
            }
        }
        [line, dots]
    }

    /// A thin upright line where each note is heard, if the clip's timing puts that far enough
    /// from its start to see. A note that is being dragged has none.
    pub(super) fn heard_lines(&self, grid: Rect) -> Vec<Rect> {
        if self.heard_starts.is_empty() {
            return Vec::new();
        }
        let placed = self.drag.as_ref().map_or(&[][..], |drag| &drag.placed);
        let dragged: BTreeSet<_> = placed.iter().map(|(id, _)| *id).collect();
        let lines = self.shown().filter_map(|(id, note, look)| {
            let (start, heard) = *self.heard_starts.get(&id)?;
            let away = (heard - start) as f64 * self.across.scale();
            // One that would change beneath a drag no longer starts where it was played.
            let still = note.start == start && look != Look::Removed && !dragged.contains(&id);
            let row = self.rows.row(note.pitch)?;
            if !still || away.abs() < 1.0 || !self.rows_seen().contains(&row) {
                return None;
            }
            let line = Rect::new(
                self.x(grid, heard) - HEARD_LINE / 2.0,
                self.y(grid, row) + NOTE_GAP,
                HEARD_LINE,
                self.down.scale() as f32 - 2.0 * NOTE_GAP,
            );
            (!line.intersect(grid).is_empty()).then_some(line)
        });
        lines.collect()
    }

    /// The lines that are drawn. Steps have none.
    #[cfg(test)]
    pub fn heard_lines_in(&self, roll: Rect) -> Vec<Rect> {
        if self.shows_steps() {
            return Vec::new();
        }
        self.heard_lines(self.grid(roll))
    }

    #[cfg(test)]
    pub fn marks_in(&self, roll: Rect) -> [Vec<Rect>; 2] {
        self.marks(self.grid(roll))
    }

    /// The rows in sight, even if only in part.
    pub(super) fn rows_seen(&self) -> Range<usize> {
        let seen = self.down.visible();
        seen.start as usize..seen.end.ceil() as usize
    }
}

/// How a note is drawn.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Look {
    Usual,
    Chosen,
    /// A dragged note would shorten it to this.
    Shortened,
    /// A dragged note would remove it.
    Removed,
}

/// Keeps the numbers of the bars in sight, with each bar counted from 0.
pub fn shape_numbers(across: &Axis, numbers: &mut Vec<(i64, TextLayout)>, text: &mut TextSystem) {
    let every = spread(1, NUMBER_GAP / across.scale(), 2);
    let seen = across.visible();
    let first = bar_at(seen.start as i64).div_euclid(every) * every;
    let bars = (first..).step_by(every as usize);
    let bars = bars.take_while(|bar| (bar_start(*bar) as f64) < seen.end);
    let old = std::mem::take(numbers);
    *numbers = bars
        .map(|bar| {
            let shaped = old.iter().find(|(other, _)| *other == bar).cloned();
            shaped.unwrap_or_else(|| {
                let number = (bar + 1).to_string();
                (bar, text.layout(&number, look::TINY_TEXT, None))
            })
        })
        .collect();
}

/// The lines of a grid in sight, each with its tick and colour. Those of bars and beats show
/// even if the finest are closer than this.
pub fn grid_lines(across: &Axis, finest: i64, least_gap: f64, theme: Theme) -> Vec<(i64, Color)> {
    let seen = across.visible();
    let gap = least_gap / across.scale();
    // Beats can still show when the chosen lines are too close. A bar has its own. The last
    // step of a bar of dotted lines is shorter than the others.
    let shortest = match bar_start(1) % finest {
        0 => finest,
        left => left,
    };
    let step = if shortest as f64 >= gap {
        Some(finest)
    } else {
        // Dotted lines do not fall on the beats, so the beats are drawn in their place.
        let beats = if bar_start(1) % finest == 0 {
            TICKS_PER_QUARTER.max(finest)
        } else {
            TICKS_PER_QUARTER
        };
        Some(beats).filter(|ticks| *ticks as f64 >= gap)
    };
    let every = spread(1, gap, 4);
    let first = bar_at(seen.start as i64).div_euclid(every) * every;
    let mut lines = Vec::new();
    for bar in (first..).step_by(every as usize) {
        let start = bar_start(bar);
        if start as f64 > seen.end {
            break;
        }
        lines.push((start, theme.bar_line()));
        let Some(step) = step else { continue };
        for tick in (start..bar_start(bar + 1)).step_by(step as usize).skip(1) {
            let color = if (tick - start) % TICKS_PER_QUARTER == 0 {
                theme.beat_line()
            } else {
                theme.step_line()
            };
            lines.push((tick, color));
        }
    }
    lines.retain(|(tick, _)| (seen.start..=seen.end).contains(&(*tick as f64)));
    lines
}

/// Multiplies `count` bars by `by` until they last at least `ticks`.
pub(super) fn spread(mut count: i64, ticks: f64, by: i64) -> i64 {
    while (bar_start(count) as f64) < ticks {
        count *= by;
    }
    count
}

fn paint_box_of_note(area: Rect, fill: Color, scene: &mut Scene) {
    scene.fill(area, CORNER.min(area.w / 2.0).min(area.h / 2.0), fill);
}

/// A note that is switched off: faint, with only its edge clear.
fn paint_hollow(area: Rect, color: Color, scene: &mut Scene) {
    scene.push(Primitive::Quad {
        rect: area,
        radius: CORNER.min(area.w / 2.0).min(area.h / 2.0),
        fill: color.with_opacity(OFF_FILL),
        border: OFF_EDGE,
        border_color: color.with_opacity(OFF_BORDER),
    });
}

/// The thin line around what Undo or Redo changed.
pub(super) fn paint_mark(area: Rect, theme: Theme, shows: f32, scene: &mut Scene) {
    let around = Rect::new(
        area.x - MARK_ROOM,
        area.y - MARK_ROOM,
        area.w + 2.0 * MARK_ROOM,
        area.h + 2.0 * MARK_ROOM,
    );
    scene.push(Primitive::Quad {
        rect: around,
        radius: CORNER + MARK_ROOM,
        fill: Color::TRANSPARENT,
        border: 1.0,
        border_color: theme.text().with_opacity(MARK_STRENGTH * shows),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotted_lines_are_never_closer_than_asked() {
        let sizes = [
            GridSize::QuarterDotted,
            GridSize::EighthDotted,
            GridSize::SixteenthDotted,
        ];
        for size in sizes {
            for bar in 4..200 {
                let scale = f64::from(bar) / bar_start(1) as f64;
                let mut across = Axis::new(bar_start(4) as f64, scale..=scale);
                across.set_view(4.0 * bar as f32);
                let lines = grid_lines(&across, size.ticks(), 6.0, Theme::Charcoal);
                for pair in lines.windows(2) {
                    let gap = (pair[1].0 - pair[0].0) as f64 * scale;
                    assert!(gap > 5.99, "{size:?} at {bar} points a bar: {gap}");
                }
            }
        }
    }
}
