//! Draw movement: one note opens up, with a line across it for how its pitch, brightness or
//! loudness moves.

use super::{shape_draw::paint_line, *};
use crate::note_line::{self, Node, Points};

/// How near a press must be to a point or to the line, in points.
const REACH: f32 = 7.0;
const HANDLE: f32 = 8.0;
/// Brightness and loudness reach this many rows above and below the note.
const ROWS_EACH_WAY: f64 = 4.0;
/// How much of the grid's width the note fills once it is open.
const OPEN_WIDTH: f64 = 0.7;
/// The keyboard moves along a note in this many steps, and moves a point by finer ones.
const STEPS: i64 = 16;
const FINE_STEPS: i64 = 64;
/// How near a free drawing is kept: in cents for pitch, and in percent for the others.
const NEAR_PITCH: f64 = 4.0;
const NEAR_PERCENT: f64 = 2.0;

pub const OPENS_ONE: &str = "Choose one note to draw its movement.";

/// The note that is open.
pub struct Movement {
    id: NoteId,
    kind: NoteMoveKind,
    /// The time in the note that the keyboard is at.
    cursor: i64,
    held: Option<Held>,
    /// The view across, as it was before the note was opened.
    view: Axis,
}

struct Held {
    /// The line as it would be if the button were released now.
    draft: Vec<Node>,
    /// The line as it was.
    old: Points,
    from: [f32; 2],
    moved: bool,
    grip: Grip,
}

#[derive(Clone)]
enum Grip {
    Point(usize),
    /// A press on the line: a click adds a point there, and a drag bends it.
    Line {
        /// The point that the bent line starts at, if the press was between two.
        start: Option<usize>,
        tick: i64,
    },
    /// A free drawing.
    Free(Points),
}

/// What is drawn while a note is open, beside its line.
struct Shown {
    note: Note,
    nodes: Vec<Node>,
}

impl PianoRoll {
    /// The kind of movement that is being drawn, if a note is open.
    pub fn movement(&self) -> Option<NoteMoveKind> {
        self.movement.as_ref().map(|open| open.kind)
    }

    /// Whether a press on the grid or the keys is still held.
    #[cfg(test)]
    pub fn is_pressed(&self) -> bool {
        self.pressed
    }

    /// The note that would open: the one that is chosen, or under the keyboard.
    pub fn note_to_open(&self) -> Option<(NoteId, Note)> {
        if self.is_drums() {
            return None;
        }
        match self.targets()[..] {
            [one] => Some(one),
            _ => None,
        }
    }

    pub fn open_movement(&mut self) {
        let Some((id, note)) = self.note_to_open() else {
            return;
        };
        self.cancel_drag();
        self.chosen = BTreeSet::from([id]);
        self.anchor = None;
        self.lane_place = None;
        self.movement = Some(Movement {
            id,
            kind: NoteMoveKind::Pitch,
            cursor: 0,
            held: None,
            view: self.across.clone(),
        });
        // Wide enough to draw on.
        let width = self.across.visible().end - self.across.visible().start;
        let width = width * self.across.scale();
        let scale = width * OPEN_WIDTH / note.length.max(1) as f64;
        let most = LONGEST_QUARTER / TICKS_PER_QUARTER as f64;
        self.across.set_scale(scale.min(most));
        self.across.scroll_by(f32::NEG_INFINITY);
        let middle = (note.start + note.length / 2) as f64 * self.across.scale();
        self.across.scroll_by((middle - width / 2.0) as f32);
        self.moved(true, false);
        if let Some(row) = self.rows.row(note.pitch) {
            let row = row as f64;
            let room = self.down.visible().end - self.down.visible().start;
            let top = (row + 0.5 - room / 2.0) - self.down.visible().start;
            self.down.scroll_by((top * self.down.scale()) as f32);
        }
    }

    pub fn close_movement(&mut self) {
        if let Some(open) = self.movement.take() {
            self.across = open.view;
            self.across.set_content(self.length as f64);
        }
    }

    /// Closes the note if it is no longer there.
    pub(super) fn follow_movement(&mut self) {
        let gone = self
            .movement
            .as_ref()
            .is_some_and(|open| self.open_note(open.id).is_none());
        if gone {
            self.close_movement();
        } else if let Some(open) = &mut self.movement {
            open.held = None;
        }
    }

    pub fn choose_movement(&mut self, kind: NoteMoveKind) {
        if kind == NoteMoveKind::Brightness && !self.brightens {
            return;
        }
        if let Some(open) = &mut self.movement {
            (open.kind, open.held) = (kind, None);
        }
    }

    /// Notes to play briefly as they are at a point of their movement, since the last call:
    /// pitch, velocity, and the value of each kind.
    pub fn take_heard_moving(&mut self) -> Vec<(u8, u8, [f32; 3])> {
        std::mem::take(&mut self.heard_moving)
    }

    fn open_note(&self, id: NoteId) -> Option<Note> {
        let found = self.reachable().find(|(other, _)| *other == id);
        found.map(|(_, note)| *note)
    }

    fn stored(&self, id: NoteId, kind: NoteMoveKind) -> Points {
        let moves = self.moves.get(&id);
        moves.map_or(Vec::new(), |moves| moves.points(kind).to_vec())
    }

    fn shown_movement(&self) -> Option<Shown> {
        let open = self.movement.as_ref()?;
        let note = self.open_note(open.id)?;
        let nodes = match &open.held {
            Some(held) => match &held.grip {
                Grip::Free(drawing) => note_line::nodes(&self.freed(&held.old, drawing, note)),
                _ => held.draft.clone(),
            },
            None => note_line::nodes(&self.stored(open.id, open.kind)),
        };
        Some(Shown { note, nodes })
    }

    fn freed(&self, old: &[(i64, i16)], drawing: &[(i64, i16)], note: Note) -> Points {
        let near = match self.movement() {
            Some(NoteMoveKind::Pitch) => NEAR_PITCH,
            _ => NEAR_PERCENT,
        };
        note_line::drawn(old, drawing, note.length, near)
    }

    /// The height of one whole unit of a value: a semitone, or all of brightness or loudness.
    fn unit(&self, kind: NoteMoveKind) -> f64 {
        match kind {
            NoteMoveKind::Pitch => self.down.scale(),
            _ => self.down.scale() * ROWS_EACH_WAY,
        }
    }

    /// Where the value 0 is: the middle of the note's row.
    fn rest(&self, grid: Rect, note: Note) -> f32 {
        let row = self.rows.row(note.pitch).unwrap_or(0);
        self.y(grid, row) + self.down.scale() as f32 / 2.0
    }

    fn movement_point(&self, grid: Rect, note: Note, tick: f64, value: f64) -> [f32; 2] {
        let kind = self.movement().unwrap_or(NoteMoveKind::Pitch);
        let x = f64::from(grid.x) + self.across.place(note.start as f64 + tick);
        let y = f64::from(self.rest(grid, note)) - value / 100.0 * self.unit(kind);
        [x as f32, y as f32]
    }

    /// The time in the note and the value under a point. Pitch keeps to semitones unless
    /// `free`.
    fn movement_at(&self, grid: Rect, note: Note, [x, y]: [f32; 2], free: bool) -> (i64, i16) {
        let kind = self.movement().unwrap_or(NoteMoveKind::Pitch);
        let tick = self.across.at(x - grid.x) - note.start as f64;
        let tick = (tick.round() as i64).clamp(0, note.length);
        let mut value = f64::from(self.rest(grid, note) - y) / self.unit(kind) * 100.0;
        if kind == NoteMoveKind::Pitch && !free {
            value = (value / 100.0).round() * 100.0;
        }
        let values = kind.values();
        let value = value.round() as i32;
        let value = value.clamp((*values.start()).into(), (*values.end()).into());
        (tick, value as i16)
    }

    #[cfg(test)]
    pub fn movement_grid_in(&self, roll: Rect) -> Rect {
        self.grid(roll)
    }

    /// Where the points are drawn.
    #[cfg(test)]
    pub fn movement_nodes_in(&self, roll: Rect) -> Vec<[f32; 2]> {
        let grid = self.grid(roll);
        let Some(Shown { note, nodes }) = self.shown_movement() else {
            return Vec::new();
        };
        let at = |n: &Node| self.movement_point(grid, note, n.tick as f64, n.value.into());
        nodes.iter().map(at).collect()
    }

    /// Where the line is at a share of the way along the note, as it is drawn.
    #[cfg(test)]
    pub fn movement_line_in(&self, roll: Rect, share: f64) -> [f32; 2] {
        let grid = self.grid(roll);
        let shown = self.shown_movement().expect("a note is open");
        let tick = (shown.note.length as f64 * share) as i64;
        let value = note_line::value_at(&note_line::points(&shown.nodes), tick);
        self.movement_point(grid, shown.note, tick as f64, value)
    }

    fn hear_value(&mut self, note: Note, points: &[(i64, i16)], tick: i64) {
        let Some(open) = &self.movement else { return };
        let mut values = NoteMoveKind::ALL.map(|kind| {
            let moves = self.moves.get(&open.id);
            moves.map_or(0.0, |moves| moves.at(kind, tick)) as f32 / 100.0
        });
        let place = NoteMoveKind::ALL.iter().position(|kind| *kind == open.kind);
        values[place.unwrap_or(0)] = note_line::value_at(points, tick) as f32 / 100.0;
        self.heard_moving.push((note.pitch, note.velocity, values));
    }

    /// Asks for the line to be these points, if the song has room.
    fn set_line(&mut self, points: Points) {
        let Some(open) = &self.movement else { return };
        let (id, kind) = (open.id, open.kind);
        let old = self.stored(id, kind).len();
        if points == self.stored(id, kind) {
            return;
        }
        let all = self.moves.get(&id).map_or(0, |moves| moves.count()) - old + points.len();
        if all > NoteMoves::MOST || points.len().saturating_sub(old) > self.spare_moves {
            self.message = Some(FULL_OF_MOVES.into());
            return;
        }
        self.commands.push(Command::SetNoteMoves(id, kind, points));
    }

    /// Takes the events of an open note. `None` for those that are not about it.
    pub(super) fn movement_event(&mut self, size: Size, event: &Event) -> Option<Handled> {
        self.movement.as_ref()?;
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => self.press_movement(size, point, clicks, modifiers),
            Event::PointerMove { point } => {
                self.pointer = point;
                self.drag_movement(size, point, None)
            }
            Event::ModifiersChanged(modifiers) => {
                self.drag_movement(size, self.pointer, Some(modifiers.command))
            }
            // A press on the keys or a scroll bar is let go where every other one is.
            Event::PointerUp { .. } => {
                self.movement.as_ref()?.held.as_ref()?;
                self.release_movement();
                Some(Handled::Yes)
            }
            Event::PointerCancel => {
                self.movement.as_mut()?.held.take()?;
                Some(Handled::Yes)
            }
            Event::KeyDown { key, modifiers, .. } => self.movement_key(key, modifiers),
            _ => None,
        }
    }

    fn press_movement(
        &mut self,
        size: Size,
        point: [f32; 2],
        clicks: u32,
        modifiers: Modifiers,
    ) -> Option<Handled> {
        let grid = self.grid(size.area());
        // The scroll bars, the keys and the lane work as ever.
        if !grid.contains(point) {
            return None;
        }
        self.pointer = point;
        let Shown { note, mut nodes } = self.shown_movement()?;
        let kind = self.movement()?;
        let old = note_line::points(&nodes);
        let at = |roll: &Self, tick: i64, value: f64| {
            roll.movement_point(grid, note, tick as f64, value)
        };
        let near = |[x, y]: [f32; 2]| (x - point[0]).hypot(y - point[1]);
        let handle = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (near(at(self, n.tick, n.value.into())), i))
            .filter(|(away, _)| *away <= REACH)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let (tick, value) = self.movement_at(grid, note, point, modifiers.command);
        let [left, _] = at(self, 0, 0.0);
        let [right, _] = at(self, note.length, 0.0);
        let inside = (left - REACH..=right + REACH).contains(&point[0]);
        let line = note_line::value_at(&old, tick);
        let [_, line_y] = at(self, tick, line);
        let grip = if let Some((_, i)) = handle {
            if clicks >= 2 {
                note_line::remove(&mut nodes, i);
                self.set_line(note_line::points(&nodes));
                return Some(Handled::Yes);
            }
            Grip::Point(i)
        } else if modifiers.word && inside {
            Grip::Free(vec![(tick, value)])
        } else if inside && (line_y - point[1]).abs() <= REACH {
            let after = nodes.partition_point(|node| node.tick <= tick);
            let start = after.checked_sub(1).filter(|_| after < nodes.len());
            Grip::Line { start, tick }
        } else {
            if !inside {
                self.close_movement();
            }
            return Some(Handled::Yes);
        };
        // Command may already be down.
        self.movement_free = modifiers.command;
        let open = self.movement.as_mut()?;
        open.cursor = tick;
        open.held = Some(Held {
            draft: nodes,
            old,
            from: point,
            moved: false,
            grip,
        });
        if kind == NoteMoveKind::Pitch || handle.is_some() {
            let heard = self.shown_movement().map(|s| note_line::points(&s.nodes))?;
            self.hear_value(note, &heard, tick);
        }
        Some(Handled::Yes)
    }

    fn drag_movement(
        &mut self,
        size: Size,
        point: [f32; 2],
        command: Option<bool>,
    ) -> Option<Handled> {
        let grid = self.grid(size.area());
        let open = self.movement.as_ref()?;
        let held = open.held.as_ref()?;
        let (id, kind) = (open.id, open.kind);
        let note = self.open_note(id)?;
        let moved = held.moved
            || (f64::from(point[0] - held.from[0])).hypot(f64::from(point[1] - held.from[1]))
                >= SLACK;
        // Moving the pointer says nothing about Command, so it is as it was last told, even
        // before the drag has gone far enough to count.
        let free = command.unwrap_or(self.movement_free);
        self.movement_free = free;
        if !moved {
            return Some(Handled::Yes);
        }
        let (tick, value) = self.movement_at(grid, note, point, free);
        let values = kind.values();
        let mut draft = note_line::nodes(&held.old);
        let mut grip = held.grip.clone();
        let mut heard_at = tick;
        match &mut grip {
            Grip::Point(i) => {
                note_line::move_to(&mut draft, *i, tick, value, note.length, &values);
            }
            Grip::Line {
                start: Some(start), ..
            } => {
                let (from, to) = (draft[*start], draft[*start + 1]);
                let middle = (from.tick + to.tick) / 2;
                let straight = (f64::from(from.value) + f64::from(to.value)) / 2.0;
                // The middle of the line follows the pointer up and down.
                let pulled = f64::from(held.from[1] - point[1]) / self.unit(kind) * 100.0;
                let mut target = straight + f64::from(from.bend) + pulled;
                if kind == NoteMoveKind::Pitch && !free {
                    target = (target / 100.0).round() * 100.0;
                }
                note_line::set_bend(
                    &mut draft,
                    *start,
                    (target - straight).round() as i32,
                    &values,
                );
                heard_at = middle;
            }
            Grip::Line {
                start: None,
                tick: from,
            } => {
                // Beyond the ends of the line, there is no line to bend, so a point is taken
                // from it.
                let i = note_line::add(&mut draft, *from, value);
                note_line::move_to(&mut draft, i, tick, value, note.length, &values);
            }
            Grip::Free(drawing) => {
                let mut last = drawing.last().copied().unwrap_or((tick, value));
                // Every time on the way, so that none of the old line shows through.
                let steps = (tick - last.0).abs() / (note.length / 256).max(1);
                for step in 1..steps {
                    let share = step as f64 / steps as f64;
                    let between =
                        f64::from(last.1) + (f64::from(value) - f64::from(last.1)) * share;
                    let time = last.0 + ((tick - last.0) as f64 * share) as i64;
                    drawing.push((time, between.round() as i16));
                }
                last = (tick, value);
                drawing.push(last);
            }
        }
        let heard = match &grip {
            Grip::Free(drawing) => self.freed(&held.old, drawing, note),
            _ => note_line::points(&draft),
        };
        let was = match &held.grip {
            Grip::Free(drawing) => self.freed(&held.old, drawing, note),
            _ => note_line::points(&held.draft),
        };
        // A new note is heard each time the value under the pointer is another one.
        let step = match kind {
            NoteMoveKind::Pitch if !free => 100.0,
            NoteMoveKind::Pitch => 25.0,
            _ => 10.0,
        };
        let place = |points: &[(i64, i16)]| (note_line::value_at(points, heard_at) / step).round();
        let changed = place(&heard) != place(&was);
        let held = self.movement.as_mut()?.held.as_mut()?;
        (held.draft, held.grip, held.moved) = (draft, grip, true);
        if changed {
            self.hear_value(note, &heard, heard_at);
        }
        Some(Handled::Yes)
    }

    fn release_movement(&mut self) {
        self.movement_free = false;
        let Some(open) = &mut self.movement else {
            return;
        };
        let Some(mut held) = open.held.take() else {
            return;
        };
        let id = open.id;
        let Some(note) = self.open_note(id) else {
            return;
        };
        let points = match &held.grip {
            Grip::Line { tick, .. } if !held.moved => {
                let value = note_line::value_at(&held.old, *tick).round() as i16;
                note_line::add(&mut held.draft, *tick, value);
                note_line::points(&held.draft)
            }
            Grip::Free(drawing) if held.moved => self.freed(&held.old, drawing, note),
            _ if held.moved => note_line::points(&held.draft),
            _ => return,
        };
        self.set_line(points);
    }

    fn movement_key(&mut self, key: Key, modifiers: Modifiers) -> Option<Handled> {
        if key == Key::Escape {
            let open = self.movement.as_mut()?;
            if open.held.take().is_none() {
                self.close_movement();
            }
            return Some(Handled::Yes);
        }
        let Shown { note, mut nodes } = self.shown_movement()?;
        let open = self.movement.as_ref()?;
        // Edits wait until the drag has ended.
        if open.held.is_some() {
            return is_edit(key).then_some(Handled::Yes);
        }
        let (kind, cursor) = (open.kind, open.cursor.min(note.length));
        let values = kind.values();
        let (step, fine) = match kind {
            NoteMoveKind::Pitch => (100, 1),
            _ => (5, 1),
        };
        let by: i32 = if modifiers.command { fine } else { step };
        let here = nodes.iter().position(|node| node.tick == cursor);
        let line = note_line::value_at(&note_line::points(&nodes), cursor).round() as i16;
        let clamped =
            |value: i32| value.clamp((*values.start()).into(), (*values.end()).into()) as i16;
        let mut cursor = cursor;
        match key {
            Key::Left | Key::Right if modifiers.shift => {
                let Some(i) = here else {
                    return Some(Handled::Yes);
                };
                let by = (note.length / FINE_STEPS).max(1);
                let to = cursor + if key == Key::Left { -by } else { by };
                let value = nodes[i].value;
                note_line::move_to(&mut nodes, i, to, value, note.length, &values);
                cursor = nodes[i].tick;
            }
            Key::Left | Key::Right => {
                let grid = (note.length / STEPS).max(1);
                let ticks = nodes.iter().map(|node| node.tick);
                cursor = if key == Key::Left {
                    let line = (cursor - 1).div_euclid(grid) * grid;
                    ticks.filter(|t| *t < cursor).fold(line, i64::max)
                } else {
                    let line = (cursor.div_euclid(grid) + 1) * grid;
                    ticks.filter(|t| *t > cursor).fold(line, i64::min)
                }
                .clamp(0, note.length);
            }
            Key::Home => cursor = 0,
            Key::End => cursor = note.length,
            Key::Up | Key::Down if modifiers.shift => {
                let after = nodes.partition_point(|node| node.tick <= cursor);
                let Some(start) = after.checked_sub(1).filter(|_| after < nodes.len()) else {
                    return Some(Handled::Yes);
                };
                let by = if key == Key::Up { by } else { -by };
                let bend = nodes[start].bend + by;
                note_line::set_bend(&mut nodes, start, bend, &values);
            }
            Key::Up | Key::Down => {
                let by = if key == Key::Up { by } else { -by };
                let i = here.unwrap_or_else(|| note_line::add(&mut nodes, cursor, line));
                let value = i32::from(nodes[i].value) + by;
                note_line::move_to(&mut nodes, i, cursor, clamped(value), note.length, &values);
            }
            Key::Enter => match here {
                Some(i) => note_line::remove(&mut nodes, i),
                None => {
                    note_line::add(&mut nodes, cursor, line);
                }
            },
            // With no point there, nothing is removed, and never the note itself.
            Key::Delete | Key::Backspace => match here {
                Some(i) => note_line::remove(&mut nodes, i),
                None => return Some(Handled::Yes),
            },
            _ => return None,
        }
        let points = note_line::points(&nodes);
        let value = note_line::value_at(&points, cursor);
        if matches!(key, Key::Up | Key::Down) {
            self.hear_value(note, &points, cursor);
        }
        self.message = Some(said(kind, cursor, note.length, value));
        self.movement.as_mut()?.cursor = cursor;
        self.set_line(points);
        self.reveal_value(note, kind, cursor, value);
        Some(Handled::Yes)
    }

    /// Scrolls just far enough to show a point of the open note, so that the keyboard never
    /// leaves the view.
    fn reveal_value(&mut self, note: Note, kind: NoteMoveKind, tick: i64, value: f64) {
        let Some(row) = self.rows.row(note.pitch) else {
            return;
        };
        let rows_each = self.unit(kind) / self.down.scale();
        let place = row as f64 + 0.5 - value / 100.0 * rows_each;
        let time = (note.start + tick) as f64;
        let across = self.across.show(time..time + 1.0);
        let down = self.down.show(place - 0.5..place + 0.5);
        self.moved(across, down);
    }

    /// The open note: its ground, the line and its points.
    pub(super) fn paint_movement(&self, grid: Rect, ring: bool, theme: Theme, scene: &mut Scene) {
        let Some(Shown { note, nodes }) = self.shown_movement() else {
            return;
        };
        let Some(open) = &self.movement else { return };
        let [left, rest] = self.movement_point(grid, note, 0.0, 0.0);
        let [right, _] = self.movement_point(grid, note, note.length as f64, 0.0);
        let row = self.down.scale() as f32;
        let (top, height) = match open.kind {
            // The rows are the semitones.
            NoteMoveKind::Pitch => (rest - row / 2.0, row),
            _ => {
                let reach = self.unit(open.kind) as f32;
                (rest - reach, 2.0 * reach)
            }
        };
        let ground = Rect::new(left, top, right - left, height);
        scene.fill(ground, 0.0, theme.accent().with_opacity(0.15));
        for edge in [left, right] {
            scene.fill(
                Rect::new(edge - 0.5, grid.y, 1.0, grid.h),
                0.0,
                theme.beat_line(),
            );
        }
        scene.fill(
            Rect::new(left, rest - 0.5, right - left, 1.0),
            0.0,
            theme.faint_text(),
        );
        let points = note_line::points(&nodes);
        let place = |tick: i64, value: f64| self.movement_point(grid, note, tick as f64, value);
        let ends = [0, note.length].map(|tick| (tick, note_line::value_at(&points, tick)));
        let inside = points.iter().filter(|(t, _)| (1..note.length).contains(t));
        let line = [ends[0]]
            .into_iter()
            .chain(inside.map(|&(t, v)| (t, f64::from(v))))
            .chain([ends[1]]);
        let line: Vec<_> = line.map(|(t, v)| place(t, v)).collect();
        for pair in line.windows(2) {
            paint_line(pair[0], pair[1], 2.0, theme.text(), scene);
        }
        for node in &nodes {
            let [x, y] = place(node.tick, node.value.into());
            scene.push(Primitive::Quad {
                rect: Rect::new(x - HANDLE / 2.0, y - HANDLE / 2.0, HANDLE, HANDLE),
                radius: HANDLE / 2.0,
                fill: theme.panel(),
                border: 2.0,
                border_color: theme.accent(),
            });
        }
        if ring {
            let cursor = open.cursor.min(note.length);
            let [x, y] = place(cursor, note_line::value_at(&points, cursor));
            let around = Rect::new(x - HANDLE / 2.0, y - HANDLE / 2.0, HANDLE, HANDLE);
            scene.fill(
                Rect::new(x - 0.5, grid.y, 1.0, grid.h),
                0.0,
                theme.focus_ring(),
            );
            look::ring(scene, theme, around, HANDLE / 2.0);
        }
    }

    /// The value that the keyboard is at, for screen readers and the grid's own words.
    pub(super) fn movement_words(&self) -> Option<String> {
        let open = self.movement.as_ref()?;
        let note = self.open_note(open.id)?;
        let points = self.stored(open.id, open.kind);
        let value = note_line::value_at(&points, open.cursor);
        Some(said(open.kind, open.cursor, note.length, value))
    }
}

/// Where the keyboard is on the line, and the value there.
fn said(kind: NoteMoveKind, tick: i64, length: i64, value: f64) -> String {
    let along = (tick * 100 + length / 2) / length.max(1);
    let value = match kind {
        NoteMoveKind::Pitch => format!("Pitch {:+} semitones", value.round() / 100.0),
        NoteMoveKind::Brightness => format!("Brightness {:+}%", value.round()),
        NoteMoveKind::Loudness => format!("Loudness {:+}%", value.round()),
    };
    format!("{value}, {along}% along the note.")
}
