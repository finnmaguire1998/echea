//! The lane below the grid: loudness, the pedal and the wheels.

use super::*;

impl PianoRoll {
    /// Does what Louder and Quieter mean in the lane that shows. Not during a drag.
    pub fn change_lane(&mut self, up: bool, heard: bool) {
        match self.lane_for_keys().control() {
            None if self.lane_for_keys() == Lane::Chance => self.change_chance(up),
            None => self.change_loudness(up, heard),
            Some(_) if self.is_dragging() => {}
            Some(kind) if self.lane_place.is_some() => self.step_lane_value(kind, up, false),
            Some(MoveKind::Pedal) => self.hold_pedal(up),
            Some(kind) => self.move_wheel(kind, up),
        }
    }

    /// Asks for a change to the pedal or a wheel, unless it would do nothing.
    pub(super) fn change_moves(&mut self, kind: MoveKind, change: move_lane::Change) {
        let Some(clip) = self.clip else { return };
        let old = self.points(kind);
        let mut new = change.applied(old);
        // A value that repeats the one before it is no movement.
        let mut last = 0;
        new.retain(|(_, value)| std::mem::replace(&mut last, *value) != *value);
        if new != old {
            let move_lane::Change { range, points } = change;
            let command = Command::SetMoves(clip, kind, range, points);
            self.commands.push(command);
        }
    }

    /// Holds the pedal under the chosen notes, or lifts it.
    pub(super) fn hold_pedal(&mut self, down: bool) {
        let group = self.targets();
        let Some((_, first)) = earliest(&group) else {
            return;
        };
        let end = group.iter().map(|(_, note)| note.end()).max();
        let end = end.unwrap_or_default().min(self.length);
        let start = if !down {
            first.start
        } else if first.length > AFTER_NOTE {
            first.start + AFTER_NOTE
        } else {
            first.start + first.length / 2
        };
        if start < end {
            let points = vec![(start, down.into())];
            let range = start..end;
            self.change_moves(MoveKind::Pedal, move_lane::Change { range, points });
        }
    }

    /// Moves a wheel under the chosen notes by one step, as far as it can go at each point.
    pub(super) fn move_wheel(&mut self, kind: MoveKind, up: bool) {
        let group = self.targets();
        let mut times: Vec<_> = group
            .iter()
            .map(|(_, note)| note.start..note.end().min(self.length))
            .collect();
        times.sort_by_key(|time| time.start);
        let mut first = None;
        for range in move_lane::joined(times) {
            let old = self.points(kind);
            let mut points = vec![(range.start, move_lane::value_at(old, range.start))];
            let inside = |(at, _): &&(i64, i16)| range.start < *at && *at < range.end;
            points.extend(old.iter().filter(inside));
            for (_, value) in &mut points {
                *value = move_lane::moved(kind, *value, up);
            }
            first = first.or(points.first().map(|(_, value)| *value));
            self.change_moves(kind, move_lane::Change { range, points });
        }
        let text = first.map(|value| move_lane::text(kind, value, self.bend_range));
        self.message = text.or(self.message.take());
    }

    /// Makes the chosen notes louder or softer by one step, each as far as it can go. Not
    /// during a drag.
    pub(super) fn change_loudness(&mut self, louder: bool, heard: bool) {
        if self.is_dragging() {
            return;
        }
        let by = if louder { LOUDER } else { -LOUDER };
        let group = self.targets();
        let Some((id, first)) = earliest(&group) else {
            return;
        };
        self.anchor = None;
        let louder = |note: Note| Note {
            velocity: velocity::louder(note.velocity, by),
            ..note
        };
        let changes = group.iter().map(|(id, note)| (*id, *note, louder(*note)));
        let changes = changes.filter(|(_, old, new)| old != new);
        let commands: Vec<_> = changes
            .map(|(id, _, new)| Command::ChangeNote(id, new))
            .collect();
        let first = louder(first);
        self.message = Some(loudness_text(first.velocity));
        self.last.1 = first.velocity;
        if heard && !commands.is_empty() {
            self.hear_of(id, first);
        }
        self.commands.extend(commands);
    }

    /// Makes the chosen notes more or less likely to play by one step, each as far as it can
    /// go. Not during a drag.
    pub(super) fn change_chance(&mut self, up: bool) {
        if self.is_dragging() {
            return;
        }
        let by = if up { LIKELIER } else { -LIKELIER };
        let group = self.targets();
        let Some((_, first)) = earliest_id(&group) else {
            return;
        };
        self.anchor = None;
        let stepped = |roll: &Self, id| velocity::Scale::Chance.stepped(roll.chance(id), by);
        let shown = stepped(self, first);
        let changes = group.iter().map(|(id, _)| (*id, stepped(self, *id)));
        let changes: Vec<_> = changes
            .filter(|(id, new)| *new != self.chance(*id))
            .map(|(id, new)| Command::SetChance(id, new))
            .collect();
        self.message = Some(chance_text(shown));
        self.commands.extend(changes);
    }

    /// A note's chance of playing, in percent.
    pub(super) fn chance(&self, id: NoteId) -> u8 {
        let moves = self.moves.get(&id);
        moves.map_or(NoteMoves::ALWAYS, |moves| moves.chance())
    }

    /// What the bars stand for.
    pub(super) fn bar_scale(&self) -> velocity::Scale {
        match self.lane() {
            Lane::Chance => velocity::Scale::Chance,
            _ => velocity::Scale::Loudness,
        }
    }

    /// The bars of the notes in sight, in the order to draw them.
    pub(super) fn loudness_bars(&self, area: Rect) -> Vec<velocity::Bar> {
        let shown = self.shown().filter(|(.., look)| *look != Look::Removed);
        // As in `reachable`.
        let shown = shown
            .filter(|(_, note, _)| note.start < self.length && self.rows.row(note.pitch).is_some());
        let scale = self.bar_scale();
        let bars = shown.map(|(id, note, look)| velocity::Bar {
            id,
            scale,
            value: match scale {
                velocity::Scale::Loudness => note.velocity,
                velocity::Scale::Chance => self.chance(id),
            },
            chosen: look == Look::Chosen,
            // Where the note itself is drawn.
            x: self.x(area, note.start) + NOTE_GAP,
        });
        let in_sight = |bar: &velocity::Bar| {
            let bar = bar.rect(area);
            bar.x + bar.w > area.x && bar.x < area.x + area.w
        };
        let mut bars: Vec<_> = bars.filter(in_sight).collect();
        velocity::sort(&mut bars);
        bars
    }

    /// Holds a bar, or begins to set each one that the pointer passes.
    pub(super) fn press_loudness(&mut self, size: Size, point: [f32; 2]) {
        let area = self.lane_area(size.area());
        let before = self.before();
        let held = velocity::held(area, &self.loudness_bars(area), point);
        let held = held.and_then(|bar| self.notes.iter().find(|(id, _)| *id == bar.id));
        let scale = self.bar_scale();
        let drag = if let Some((id, note)) = held.copied() {
            self.anchor = None;
            self.pasted_to_end = false;
            (self.pitch, self.tick) = (note.pitch, self.grid.before(note.start));
            if !self.chosen.contains(&id) {
                self.chosen = BTreeSet::from([id]);
            }
            let group = self.group().into_iter();
            let value = |(id, note): (NoteId, Note)| match scale {
                velocity::Scale::Loudness => (id, note.velocity),
                velocity::Scale::Chance => (id, self.chance(id)),
            };
            let group = group.map(value).collect();
            velocity::Drag::hold(scale, id, group, point[1])
        } else {
            velocity::Drag::sweep(scale, point)
        };
        self.loudness = Some((drag, before));
        self.drag_loudness(size, point);
    }

    pub(super) fn drag_loudness(&mut self, size: Size, point: [f32; 2]) {
        let area = self.lane_area(size.area());
        let bars = self.loudness_bars(area);
        let Some((drag, _)) = &mut self.loudness else {
            return;
        };
        drag.move_to(area, &bars, point);
        let scale = drag.scale;
        let shown = drag.last().and_then(|id| drag.value(id));
        if let Some(value) = shown {
            self.message = Some(match scale {
                velocity::Scale::Loudness => loudness_text(value),
                velocity::Scale::Chance => chance_text(value),
            });
        }
    }

    /// Asks for the loudness that the drag has shown, and plays the last note once.
    pub(super) fn finish_loudness(&mut self) {
        let Some((drag, _)) = self.loudness.take() else {
            return;
        };
        let last = self.notes.iter().find(|(id, _)| Some(*id) == drag.last());
        let last = last.copied();
        if drag.scale == velocity::Scale::Chance {
            for (id, _) in &self.notes {
                let new = drag.value(*id).filter(|new| *new != self.chance(*id));
                let command = new.map(|new| Command::SetChance(*id, new));
                self.commands.extend(command);
            }
            // A click means only this one, as it does in the grid.
            if let Some((id, note)) = last.filter(|(id, _)| drag.value(*id).is_none()) {
                self.choose(id, note);
            }
            return;
        }
        for (id, note) in &self.notes {
            let new = drag.value(*id);
            if let Some(velocity) = new.filter(|velocity| *velocity != note.velocity) {
                let note = Note { velocity, ..*note };
                self.commands.push(Command::ChangeNote(*id, note));
            }
        }
        let Some((id, note)) = last else { return };
        if let Some(velocity) = drag.value(id) {
            self.last.1 = velocity;
            self.hear_of(id, Note { velocity, ..note });
        } else {
            // A click means only this one, as it does in the grid.
            self.choose(id, note);
        }
    }

    /// Where the pedal is down, in what repeats.
    pub(super) fn presses(&self) -> Vec<Range<i64>> {
        move_lane::away(self.points(MoveKind::Pedal), self.length)
    }

    /// The press of the pedal that would be held here, and by which part.
    pub(super) fn held_press(&self, at: f64) -> Option<(Range<i64>, move_lane::Part)> {
        let scale = self.across.scale();
        move_lane::held(&self.presses(), at, EDGE / scale, LEAST_EDGE / 2.0 / scale)
    }

    pub(super) fn press_lane(&mut self, kind: MoveKind, size: Size, point: [f32; 2], free: bool) {
        let area = self.lane_area(size.area());
        let at = self.across.at(point[0] - area.x);
        if at >= self.length as f64 {
            return;
        }
        let drag = if kind == MoveKind::Pedal {
            let held = self.held_press(at);
            let press = move_lane::Press::new(self.presses(), held, at, self.length);
            move_lane::Drag::Press(press)
        } else {
            let value = move_lane::value(area, kind, point[1]);
            let line = move_lane::Line::new(at, value, self.move_step, self.length);
            move_lane::Drag::Line(line)
        };
        self.lane_drag = Some(LaneDrag {
            drag,
            from: point,
            point,
            moved: false,
            free,
        });
    }

    pub(super) fn drag_lane(&mut self, size: Size, point: [f32; 2]) {
        let area = self.lane_area(size.area());
        let Some(kind) = self.lane().control() else {
            return;
        };
        // Only what can be seen changes.
        let x = point[0].clamp(area.x, area.x + area.w);
        let at = self.across.at(x - area.x);
        let unit = self.grid.ticks();
        let snap = self.snap;
        let Some(held) = &mut self.lane_drag else {
            return;
        };
        held.point = point;
        let [across, down] = [0, 1].map(|i| f64::from(point[i] - held.from[i]));
        let down = if kind == MoveKind::Pedal { 0.0 } else { down };
        held.moved |= across.hypot(down) >= SLACK;
        if !held.moved {
            return;
        }
        match &mut held.drag {
            move_lane::Drag::Press(press) => {
                press.move_to(at, if held.free || !snap { 1 } else { unit });
            }
            move_lane::Drag::Line(line) => {
                line.move_to(at, move_lane::value(area, kind, point[1]));
                let text = move_lane::text(kind, line.value(), self.bend_range);
                self.message = Some(text);
            }
        }
    }

    /// Asks for what the drag in the lane has shown.
    pub(super) fn finish_lane(&mut self) {
        let drag = self.lane_drag.take().filter(|held| held.moved);
        let change = drag.and_then(|held| held.drag.change());
        if let (Some(kind), Some(change)) = (self.lane().control(), change) {
            self.change_moves(kind, change);
        }
    }

    /// Puts the pedal or a wheel at rest where it is away from it. Returns whether it was.
    pub(super) fn clear_lane(&mut self, kind: MoveKind, size: Size, point: [f32; 2]) -> bool {
        let area = self.lane_area(size.area());
        let at = self.across.at(point[0] - area.x).floor() as i64;
        let change = move_lane::remove(self.points(kind), self.length, at);
        let found = change.is_some();
        if let Some(change) = change {
            self.change_moves(kind, change);
        }
        found
    }

    pub(super) fn paint_lane(&self, area: Rect, right: f32, theme: Theme, scene: &mut Scene) {
        if area.is_empty() {
            return;
        }
        let place = Lane::ALL.iter().position(|lane| *lane == self.lane());
        if let Some(name) = place.and_then(|place| self.lane_names.get(place)) {
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [
                    area.x - name.width() - 10.0,
                    area.y + (area.h - name.height()) / 2.0,
                ],
                color: theme.faint_text(),
            });
        }
        let bottom = area.y + area.h;
        for (tick, color) in self.lines(theme) {
            let line = Rect::new(self.x(area, tick) - 0.5, area.y, 1.0, area.h);
            scene.fill(line, 0.0, color);
        }
        let edge = Rect::new(area.x, area.y - 0.5, right - area.x, 1.0);
        scene.fill(edge, 0.0, theme.bar_line());
        // The last bar can be wider than what is left of the clip.
        scene.push_clip(Rect::new(area.x, area.y, area.w, bottom - area.y));
        if let Some(kind) = self.lane().control() {
            self.paint_moves(area, kind, right, theme, scene);
        } else {
            velocity::paint(area, &self.loudness_bars(area), self.color, theme, scene);
        }
        scene.pop_clip();
    }

    /// The pointer's shape over the lane below the notes, for a pointer that holds nothing.
    pub(super) fn lane_shape(&self, roll: Rect, point: [f32; 2]) -> PointerShape {
        use move_lane::Part;
        let area = self.lane_area(roll);
        let Some(kind) = self.lane().control() else {
            let bar = velocity::held(area, &self.loudness_bars(area), point);
            return if bar.is_some() {
                PointerShape::UpDown
            } else {
                PointerShape::Usual
            };
        };
        let at = self.across.at(point[0] - area.x);
        if at >= self.length as f64 {
            return PointerShape::Usual;
        }
        let part = (kind == MoveKind::Pedal).then(|| self.held_press(at));
        match part.flatten() {
            Some((_, Part::Start | Part::End)) => PointerShape::Sideways,
            _ => PointerShape::Cross,
        }
    }

    /// Draws what is in sight of what the pedal or a wheel does.
    pub(super) fn paint_moves(
        &self,
        area: Rect,
        kind: MoveKind,
        right: f32,
        theme: Theme,
        scene: &mut Scene,
    ) {
        let mut points = Cow::Borrowed(self.points(kind));
        let drag = self.lane_drag.as_ref().filter(|held| held.moved);
        if let Some(change) = drag.and_then(|held| held.drag.change()) {
            points = Cow::Owned(change.applied(&points));
        }
        let seen = self.across.visible();
        // The one before says where it is at the left edge.
        let first = points.partition_point(|(at, _)| (*at as f64) < seen.start);
        let points = points[first.saturating_sub(1)..].iter();
        let points = points.take_while(|(at, _)| (*at as f64) <= seen.end);
        let points = points.map(|(at, value)| (self.x(area, *at), *value));
        move_lane::paint(area, kind, points, right, self.color, theme, scene);
    }
}

/// The control for how many semitones the pitch wheel bends this kind of instrument, and its
/// usual value.
pub(super) fn bend_control(kind: &str) -> Option<(ControlId, f32)> {
    let device = fq_devices::create(kind)?.descriptor();
    let mut controls = device.parameters.iter();
    let range = controls.find(|control| control.name == "Bend range")?;
    Some((ControlId(range.id.0), range.default_value()))
}

pub(super) fn loudness_text(velocity: u8) -> String {
    format!("Loudness {velocity}")
}

/// How much a key changes a note's chance of playing, in percent.
const LIKELIER: i32 = 10;

fn chance_text(percent: u8) -> String {
    format!("Chance {percent}%")
}

/// The first of some notes in time.
fn earliest_id(group: &[(NoteId, Note)]) -> Option<(Note, NoteId)> {
    let first = group.iter().min_by_key(|(_, note)| (note.start, note.pitch));
    first.map(|(id, note)| (*note, *id))
}
