//! Clicking and dragging the steps of a drum track.

use super::*;

impl PianoRoll {
    /// The hits that start in a step, which is counted from the start of the loop.
    pub(super) fn hits_in(
        &self,
        pitch: u8,
        step: i64,
    ) -> impl Iterator<Item = (NoteId, Note)> + '_ {
        let time = self.grid.line(step)..self.grid.line(step + 1);
        let hits = self.reachable();
        let hits = hits.filter(move |(_, note)| note.pitch == pitch && time.contains(&note.start));
        hits.copied()
    }

    /// Whether a note lasts longer than a step, which steps leave as it is. Hits all do
    /// the same however long they are.
    pub(super) fn is_long(&self, note: &Note) -> bool {
        !self.is_drums() && note.length > self.grid.ticks()
    }

    /// The long note that sounds anywhere in a step.
    pub(super) fn covering(&self, pitch: u8, step: i64) -> Option<(NoteId, Note)> {
        let (from, to) = (self.grid.line(step), self.grid.line(step + 1));
        let mut notes = self.reachable();
        let covers = notes.find(|(_, note)| {
            note.pitch == pitch && self.is_long(note) && note.start < to && note.end() > from
        });
        covers.copied()
    }

    /// Whether a step has a long note that is on, and no shorter one to change.
    pub(super) fn is_longer_at(&self, pitch: u8, step: i64) -> bool {
        let mut short = self.hits_in(pitch, step);
        let has_short = short.any(|(_, note)| !self.is_long(&note));
        !has_short
            && self
                .covering(pitch, step)
                .is_some_and(|(id, _)| self.is_on(id))
    }

    /// The notes that a click on a step is about: those that start in it, and a long one
    /// that sounds in it.
    pub(super) fn in_step(&self, pitch: u8, step: i64) -> Vec<(NoteId, Note)> {
        let mut notes: Vec<_> = self.hits_in(pitch, step).collect();
        let long = self.covering(pitch, step);
        notes.extend(long.filter(|(id, _)| notes.iter().all(|(other, _)| other != id)));
        notes
    }

    /// Adds a note one step long with the keyboard, on the key if notes are kept in it.
    pub(super) fn add_step(&mut self, step: i64) {
        if self.spare == 0 {
            self.message = Some(FULL.into());
            return;
        }
        let pitch = self.kept(self.pitch);
        // The note may land on another row, which must not lose a longer note either.
        if self.covering(pitch, step).is_some() {
            self.message = Some(LONGER.into());
            return;
        }
        // Nor may a short note that is there already be written over.
        if self.hits_in(pitch, step).next().is_some() {
            return;
        }
        let note = self.new_hit(pitch, step);
        self.pitch = note.pitch;
        let commands = self.place_notes(&[(self.new_id, note)]);
        self.commands.extend(commands);
        self.chosen.clear();
        self.hear(note);
    }

    /// The hit to add to an empty step.
    pub(super) fn new_hit(&self, pitch: u8, step: i64) -> Note {
        let start = self.grid.line(step);
        let width = self.grid.line(step + 1) - start;
        // A hit is short. A melody's note lasts the whole step.
        let length = if self.is_drums() {
            width.min(HIT)
        } else {
            width
        };
        Note {
            pitch,
            start,
            length: length.min(self.reach() - start),
            velocity: self.last.1,
        }
    }

    /// The pitch and the step at a point in the grid, if there is one.
    pub(super) fn step_at(&self, size: Size, point: [f32; 2]) -> Option<(u8, i64)> {
        let (row, at) = self.place(size, point);
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        let inside =
            self.grid(size.area()).contains(point) && (0.0..self.add_end() as f64).contains(&at);
        inside.then(|| (pitch, self.grid.index(at as i64)))
    }

    pub(super) fn press_step(&mut self, size: Size, point: [f32; 2], held: Modifiers) {
        self.pressed_note = None;
        let place = self.step_at(size, point);
        let hits = place.map_or(Vec::new(), |(pitch, step)| self.in_step(pitch, step));
        if held.shift && hits.is_empty() {
            return self.press_box(size, point, true);
        }
        self.pasted_to_end = false;
        let Some((mut pitch, step)) = place else {
            return;
        };
        // A click on a step whose hits are all off switches them on, as they were.
        let is_off = !hits.is_empty() && hits.iter().all(|(id, _)| !self.is_on(*id));
        if !held.shift && is_off {
            for (id, note) in hits {
                self.commands.push(Command::SwitchNote(id, true));
                self.hear(note);
            }
            return;
        }
        if held.shift {
            let are_chosen = hits.iter().all(|(id, _)| self.chosen.contains(id));
            for (id, note) in hits {
                if self.chosen.contains(&id) == are_chosen {
                    self.toggle(id, note);
                }
            }
            return;
        }
        if !hits.is_empty() && self.is_longer_at(pitch, step) {
            (self.pitch, self.tick) = (pitch, self.grid.line(step));
            self.message = Some(LONGER.into());
            return;
        }
        if hits.is_empty() {
            pitch = self.kept(pitch);
            if self.covering(pitch, step).is_some() {
                (self.pitch, self.tick) = (pitch, self.grid.line(step));
                self.message = Some(LONGER.into());
                return;
            }
            if self.spare == 0 {
                self.message = Some(FULL.into());
                return;
            }
            self.hear(self.new_hit(pitch, step));
        }
        self.step_drag = Some(StepDrag {
            drag: steps::Drag::new(step, !hits.is_empty(), point),
            pitch,
            added: Vec::new(),
            beneath: BTreeMap::new(),
            velocities: BTreeMap::new(),
            commands: Vec::new(),
            before: self.before(),
        });
        self.show_step_drag();
        self.show_step_press();
    }

    /// Follows the pointer along the row where the drag began, whatever row it is on now.
    pub(super) fn drag_steps(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let at = self.across.at(point[0] - grid.x) as i64;
        let grid_size = self.grid;
        let step = grid_size.index(at.clamp(0, self.reach() - 1));
        let from = self.step_drag.as_ref().map(|held| held.drag.step());
        let Some(from) = from.map(|step| grid_size.line(step)) else {
            return;
        };
        self.follow_side(size, point[0], at as f64, from as f64);
        let Some(held) = &mut self.step_drag else {
            return;
        };
        held.drag.move_to(step, point);
        if !matches!(held.drag.change(), Change::Louder(_))
            && !(grid.x..grid.x + grid.w).contains(&point[0])
        {
            let end = grid_size.line(step + 1).min(self.reach());
            let moved = self.across.show(grid_size.line(step) as f64..end as f64);
            self.moved(moved, false);
        }
        self.show_step_drag();
        let added = self.step_drag.as_ref().map(|held| &held.added);
        let end = added
            .into_iter()
            .flatten()
            .map(|(_, note)| note.end())
            .max();
        self.follow_growth(at as f64, end.unwrap_or(0));
    }

    /// Works out what a drag across steps would do now.
    pub(super) fn show_step_drag(&mut self) {
        let Some(mut held) = self.step_drag.take() else {
            return;
        };
        let pitch = held.pitch;
        (self.pitch, self.tick) = (pitch, self.grid.line(held.drag.step()));
        held.added.clear();
        held.velocities.clear();
        held.commands.clear();
        match held.drag.change() {
            Change::Nothing => {}
            Change::Add(steps) => {
                let empty = steps.iter().filter(|step| {
                    let mut hits = self.hits_in(pitch, **step);
                    hits.next().is_none() && self.covering(pitch, **step).is_none()
                });
                let hits = empty.map(|step| self.new_hit(pitch, *step));
                let ids = (self.new_id.number()..).map(NoteId::new);
                held.added = ids.zip(hits).collect();
                if held.added.len() > self.spare {
                    held.added.truncate(self.spare);
                    self.message = Some(FULL.into());
                }
                self.chosen.clear();
                held.commands = self.place_notes(&held.added);
            }
            Change::Clear(steps) => {
                let hits = steps.iter().flat_map(|step| self.hits_in(pitch, *step));
                let short = hits.filter(|(_, note)| !self.is_long(note));
                held.commands = short.map(|(id, _)| Command::RemoveNote(id)).collect();
            }
            Change::Louder(by) => {
                let hits = self.hits_in(pitch, held.drag.step());
                let mut hits: Vec<_> = hits.filter(|(_, note)| !self.is_long(note)).collect();
                let loudest = hits.iter().map(|(_, note)| note.velocity).max();
                if hits.iter().any(|(id, _)| self.chosen.contains(id)) {
                    hits.extend(self.group());
                } else {
                    self.chosen.clear();
                }
                let new = hits
                    .into_iter()
                    .map(|(id, note)| (id, velocity::louder(note.velocity, by)));
                held.velocities = new.collect();
                if let Some(loudest) = loudest {
                    self.message = Some(loudness_text(velocity::louder(loudest, by)));
                }
            }
        }
        held.beneath = beneath(&held.commands, &held.added);
        self.step_drag = Some(held);
    }

    /// Asks for what a drag across steps has shown.
    pub(super) fn finish_steps(&mut self) {
        let Some(held) = &mut self.step_drag else {
            return;
        };
        // A click takes its hit out only now, and a drag has shown what it does already.
        let not_yet_shown = held.commands.is_empty();
        held.drag.release();
        self.show_step_drag();
        if not_yet_shown {
            self.fade_removed_step();
        }
        let Some(held) = self.step_drag.take() else {
            return;
        };
        if !held.commands.is_empty() {
            self.expect(Cause::Still);
        }
        self.commands.extend(held.commands);
        if held.velocities.is_empty() {
            self.chosen.clear();
            return;
        }
        for (id, note) in &self.notes {
            let new = held.velocities.get(id);
            if let Some(velocity) = new.filter(|velocity| **velocity != note.velocity) {
                let note = Note {
                    velocity: *velocity,
                    ..*note
                };
                self.commands.push(Command::ChangeNote(*id, note));
            }
        }
        let hits = self.hits_in(held.pitch, held.drag.step());
        let loudest = hits.max_by_key(|(_, note)| note.velocity);
        if let Some((id, note)) = loudest {
            let velocity = held.velocities.get(&id).copied();
            let velocity = velocity.unwrap_or(note.velocity);
            self.last.1 = velocity;
            self.hear_of(id, Note { velocity, ..note });
        }
    }

    /// Draws a box for each step, and what is in it.
    pub(super) fn paint_steps(
        &self,
        grid: Rect,
        outline: Option<Note>,
        theme: Theme,
        scene: &mut Scene,
    ) {
        let size = self.grid;
        let seen = self.across.visible();
        let first = self.grid.before(seen.start as i64);
        let end = seen.end.min(self.length as f64).ceil() as i64;
        let shown = self.shown().filter(|(_, _, look)| *look != Look::Removed);
        // A long note is drawn from end to end, over the boxes.
        let (long, shown): (Vec<_>, Vec<_>) = shown.partition(|(_, note, _)| self.is_long(note));
        let hits = shown
            .into_iter()
            .filter(|(_, note, _)| (first..end).contains(&note.start));
        // Those that are off light no step. A step with no other is a hollow box.
        let (hits, off_hits): (Vec<_>, Vec<_>) = hits.partition(|(id, ..)| self.is_on(*id));
        let mut hollow = BTreeMap::new();
        for (_, note, look) in off_hits {
            let step = (note.pitch, self.grid.before(note.start));
            *hollow.entry(step).or_insert(false) |= look == Look::Chosen;
        }
        // A step shows as strongly as the strongest of its hits.
        let mut strengths = BTreeMap::new();
        // A step moves as the first of its hits that moves.
        let mut moving = BTreeMap::new();
        // A step is marked if any of its hits may not play, and faint only if none of them
        // plays this time.
        let mut marked = BTreeSet::new();
        let mut heard = BTreeSet::new();
        let mut silent = BTreeSet::new();
        let hits = hits.into_iter().map(|(id, note, look)| {
            let step = (note.pitch, self.grid.before(note.start));
            if self.chance(id) < NoteMoves::ALWAYS {
                marked.insert(step);
            }
            if self.audible(id) < 1.0 {
                silent.insert(step);
            } else {
                heard.insert(step);
            }
            let drawn = self.moving_note(id);
            if drawn != Drawn::STILL {
                moving.entry(step).or_insert(drawn);
            }
            let strength = strengths.entry(step).or_insert(0.0_f32);
            *strength = strength.max(self.strength(id));
            (note, look == Look::Chosen)
        });
        let lit = steps::lit(hits, self.grid);
        let step = |row: usize, start: i64| {
            let x = self.x(grid, start);
            let end = self.x(grid, size.after(start).min(self.length));
            Rect::new(x, self.y(grid, row), end - x, self.down.scale() as f32)
        };
        let width = (size.ticks() as f64 * self.across.scale()) as f32;
        if width >= steps::LEAST_WIDTH {
            let lines = std::iter::successors(Some(first), |line| Some(size.after(*line)));
            for start in lines.take_while(|line| *line < end) {
                let is_between = steps::is_between(start, self.grid);
                for row in self.rows_seen() {
                    let pitch = self.rows.pitch(row);
                    if !pitch.is_some_and(|pitch| lit.contains_key(&(pitch, start))) {
                        steps::paint_empty(step(row, start), is_between, theme, scene);
                    }
                }
            }
        }
        for ((pitch, start), lit) in &lit {
            let Some(row) = self.rows.row(*pitch) else {
                continue;
            };
            let off: Vec<_> = lit.off.iter().map(|tick| self.x(grid, *tick)).collect();
            let strength = strengths.get(&(*pitch, *start)).copied();
            let mut strength = strength.unwrap_or(1.0);
            let row_note = Note {
                pitch: *pitch,
                start: *start,
                length: 1,
                velocity: 1,
            };
            strength *= self.in_row(&row_note);
            let at = (*pitch, *start);
            if silent.contains(&at) && !heard.contains(&at) {
                strength *= 0.3;
            }
            let place = step(row, *start);
            let drawn = moving.get(&(*pitch, *start)).copied();
            let drawn = drawn.unwrap_or(Drawn::STILL);
            if drawn != Drawn::STILL {
                steps::paint_empty(place, steps::is_between(*start, self.grid), theme, scene);
            }
            let across = (drawn.offset.start * self.across.scale()) as f32;
            let down = (drawn.offset.row * self.down.scale()) as f32;
            let place = Rect::new(
                place.x + across,
                place.y + down,
                place.w * drawn.length,
                place.h,
            );
            let color = self.color;
            steps::paint_lit(
                place,
                lit,
                &off,
                color,
                [strength, drawn.opacity],
                theme,
                scene,
            );
            if marked.contains(&(*pitch, *start)) {
                chances::paint_corner(place, theme, scene);
            }
            if drawn.outline > 0.0 {
                paint::paint_mark(place, theme, drawn.outline, scene);
            }
        }
        for ((pitch, start), chosen) in hollow {
            let row = self.rows.row(pitch);
            if let Some(row) = row.filter(|_| !lit.contains_key(&(pitch, start))) {
                steps::paint_off(step(row, start), chosen, self.color, theme, scene);
            }
        }
        for (id, note, look) in long {
            let Some(row) = self.rows.row(note.pitch) else {
                continue;
            };
            if note.start >= end || note.end() <= first {
                continue;
            }
            let x = self.x(grid, note.start);
            let width = self.x(grid, note.end().min(self.length)) - x;
            let drawn = self.moving_note(id);
            let across = (drawn.offset.start * self.across.scale()) as f32;
            let down = (drawn.offset.row * self.down.scale()) as f32;
            let area = Rect::new(
                x + across,
                self.y(grid, row) + down,
                width * drawn.length,
                self.down.scale() as f32,
            );
            let chosen = look == Look::Chosen;
            if self.is_on(id) {
                let lit = steps::Lit {
                    velocity: self.new_velocity(id).unwrap_or(note.velocity),
                    chosen,
                    off: Vec::new(),
                };
                let shows = [self.strength(id) * self.audible(id), drawn.opacity];
                steps::paint_lit(area, &lit, &[], self.color, shows, theme, scene);
                self.mark_chance(id, area, theme, scene);
            } else {
                steps::paint_off(area, chosen, self.color, theme, scene);
            }
            if drawn.outline > 0.0 {
                paint::paint_mark(area, theme, drawn.outline, scene);
            }
        }
        for &(note, offset, _, shows) in &self.removed {
            let start = self.grid.before(note.start);
            if let Some(row) = self.rows.row(note.pitch) {
                let color = theme.track_note(self.color, note.velocity);
                let mut place = step(row, start);
                if self.is_long(&note) {
                    place.x = self.x(grid, note.start);
                    place.w = self.x(grid, note.end().min(self.length)) - place.x;
                }
                place.x += (offset.start * self.across.scale()) as f32;
                place.y += (offset.row * self.down.scale()) as f32;
                steps::paint_faded(place, color.with_opacity(shows), scene);
            }
        }
        let pointed = outline.and_then(|note| Some((self.rows.row(note.pitch)?, note.start)));
        if let Some((row, start)) = pointed {
            steps::paint_pointed(step(row, start), self.color, theme, scene);
        }
    }
}
