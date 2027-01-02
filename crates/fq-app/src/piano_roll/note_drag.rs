//! Dragging notes with the pointer, and the box that chooses them.

use super::*;

impl PianoRoll {
    /// Keeps the keyboard on the part of the note that is being dragged, and the view with
    /// it if the pointer has left the grid.
    pub(super) fn follow_drag(&mut self) {
        let Some(drag) = &self.drag else { return };
        let (now, kind, outside) = (drag.now, drag.kind, drag.outside);
        if let DragKind::Stretch(fixed) = kind {
            // The notes are not what is held, so only the held end of them is followed.
            let span = note_edits::span(&drag.placed);
            let end = match fixed {
                Edge::Start => span.end,
                Edge::End => span.start,
            };
            if outside {
                let moved = self.across.show(end as f64..end as f64);
                self.moved(moved, false);
            }
            return;
        }
        let held = drag.tick as i64;
        let held = match kind {
            DragKind::Move => held - drag.note.start + now.start,
            _ => held,
        };
        let held = held.clamp(now.start, now.end() - 1);
        self.pitch = now.pitch;
        self.tick = self.grid.before(held);
        if !outside {
            return;
        }
        // The part that the pointer holds, because the whole note may not fit.
        // Then the note stays under the pointer rather than running away.
        let part = self.grid.ticks().min(TICKS_PER_SIXTEENTH).min(now.length);
        let start = match kind {
            DragKind::Move => now.start + (held - now.start) / part * part,
            DragKind::Start | DragKind::Paint => now.start,
            DragKind::End | DragKind::Draw | DragKind::Stretch(_) => now.end() - part,
        };
        self.reveal(now.pitch, start..(start + part).min(now.end()));
        // At either end a moved note can go no further, so the rest of it can show too.
        // Not while stretching: the pointer would then be over another place.
        let at_end = now.start == 0 || now.end() == self.length;
        let seen = self.across.visible();
        if kind == DragKind::Move && at_end && now.length as f64 <= seen.end - seen.start {
            let moved = self.across.show(now.start as f64..now.end() as f64);
            self.moved(moved, false);
        }
    }

    /// Asks for what the drag has shown.
    pub(super) fn finish_drag(&mut self) {
        if self.flag_drag.is_some() {
            return self.finish_flag();
        }
        if let Some(drag) = self.end_drag.take() {
            self.fit_content();
            if drag.now != self.length {
                self.new_length = Some(drag.now);
            }
            return;
        }
        let behind = self.behind_press.take();
        if let Some(choice) = self.choice_box.take() {
            if !choice.drawn {
                self.asked_part = behind;
            }
            self.finish_box(&choice);
        }
        self.finish_loudness();
        self.finish_lane();
        self.finish_steps();
        let Some(drag) = self.drag.take() else {
            self.end_growth(false);
            return;
        };
        self.end_growth(false);
        if !self.has_room(&drag.commands) {
            return self.go_back(drag.before);
        }
        if drag.kind == DragKind::Paint {
            self.commands.extend(drag.commands);
            // The new notes can be moved together.
            self.chosen = drag.placed.iter().map(|(id, _)| *id).collect();
            return;
        }
        if drag.removes && !drag.changed {
            return self.commands.push(Command::RemoveNote(drag.id));
        }
        // They are already where the drag showed them.
        if !drag.commands.is_empty() {
            self.expect(Cause::Still);
        }
        self.commands.extend(drag.commands);
        if matches!(drag.kind, DragKind::Stretch(_)) {
            // The same notes stay chosen.
            if drag.changed {
                self.chosen = drag.placed.iter().map(|(id, _)| *id).collect();
            }
            return;
        }
        // A copy leaves the note where it was.
        if !drag.copy {
            self.say_moved(drag.note.pitch, drag.now.pitch);
        }
        // A click means only this one, even if others were chosen with it.
        self.choose(drag.id, drag.now);
        if drag.changed {
            self.chosen = drag.placed.iter().map(|(id, _)| *id).collect();
        }
    }

    /// A click on empty space moves the keyboard there, so that this is where Paste goes.
    pub(super) fn finish_box(&mut self, choice: &ChoiceBox) {
        let (row, tick) = choice.from;
        if choice.drawn || !(0.0..self.length as f64).contains(&tick) {
            return;
        }
        if let Some(pitch) = self.rows.pitch(row as usize) {
            (self.pitch, self.tick) = (pitch, self.grid.before(tick as i64));
            self.pasted_to_end = false;
        }
    }

    /// The room between the notes before and after a tick, not counting one that covers it.
    pub(super) fn room(&self, pitch: u8, tick: i64) -> Range<i64> {
        let mut room = 0..self.reach();
        for (_, note) in self.notes.iter().filter(|(_, note)| note.pitch == pitch) {
            if note.start > tick {
                room.end = room.end.min(note.start);
            } else if note.end() <= tick {
                room.start = room.start.max(note.end());
            }
        }
        room
    }

    /// The note that would be added at an empty place, with its id. Add it with
    /// [`note_edits::place`], because a hit can start before the last one ends.
    pub(super) fn new_note(&self, pitch: u8, tick: i64) -> Option<(NoteId, Note)> {
        if self.spare == 0 {
            return None;
        }
        let room = self.room(pitch, tick);
        let line = if self.snap {
            self.grid.before(tick)
        } else {
            tick
        };
        let (length, velocity) = self.last;
        let (start, length) = if self.is_drums() {
            let in_step = |(_, note): &(NoteId, Note)| {
                note.pitch == pitch && (line..=tick).contains(&note.start)
            };
            if self.notes.iter().any(in_step) {
                return None;
            }
            // One that was played late in the step before can cover the line. It is shortened.
            (line, (self.grid.after(line) - line).min(HIT))
        } else {
            // One step of a dotted grid at the end of a bar is shorter than the others.
            let on_line = self.snap && self.grid.line(self.grid.index(line)) == line;
            let length = if on_line && length == self.grid.ticks() {
                self.grid.after(line) - line
            } else {
                length
            };
            // Only a note that is put past the end of the part makes it longer.
            let start = line.max(room.start);
            let length = if tick < self.length {
                length.min(self.length - start)
            } else {
                length
            };
            // A shorter note can cover the line.
            (start, length)
        };
        let note = Note {
            pitch,
            start,
            length: length.min(room.end - start),
            velocity,
        };
        Some((self.new_id, note))
    }

    /// What a press at a point would hold: a note, an edge or a new note.
    pub(super) fn target(&self, size: Size, point: [f32; 2], free: bool) -> Option<Target> {
        if !self.grid(size.area()).contains(point) {
            return None;
        }
        let (row, at) = self.place(size, point);
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        // The view can be larger than what there is to see.
        if !(0.0..self.add_end() as f64).contains(&at) {
            return None;
        }
        // How far across the edges of a note can be held inside it, in ticks.
        let scale = self.across.scale();
        let edge = |note: Note| (EDGE / scale).min(note.length as f64 / 3.0);
        let tick = at as i64;
        if let Some((id, note)) = self.note_at(pitch, tick) {
            let kind = if self.is_drums() {
                DragKind::Move
            } else if note.end() as f64 - at <= edge(note) {
                DragKind::End
            } else if at - note.start as f64 <= edge(note) {
                DragKind::Start
            } else {
                DragKind::Move
            };
            return Some(Target { id, note, kind });
        }
        // Beside a note, its edge can still be held, but a hit has none.
        let notes = self.reachable().filter(|_| !self.is_drums());
        let on_pitch = notes.filter(|(_, note)| note.pitch == pitch);
        let beside = on_pitch.filter_map(|(id, note)| {
            let (away, kind) = if note.start > tick {
                (note.start as f64 - at, DragKind::Start)
            } else {
                (at - note.end() as f64, DragKind::End)
            };
            let (id, note) = (*id, *note);
            (away < LEAST_EDGE / scale - edge(note)).then_some((away, Target { id, note, kind }))
        });
        if let Some((_, target)) = beside.min_by(|(a, _), (b, _)| a.total_cmp(b)) {
            return Some(target);
        }
        if self.is_by_side(size.area(), point) {
            return None;
        }
        let kept = if free { pitch } else { self.kept(pitch) };
        if kept != pitch && self.note_at(kept, tick).is_some() {
            return None;
        }
        let (id, note) = self.new_note(kept, tick)?;
        let kind = DragKind::Draw;
        Some(Target { id, note, kind })
    }

    pub(super) fn press(&mut self, size: Size, point: [f32; 2], clicks: u32, held: Modifiers) {
        let grid = self.grid(size.area());
        if let Some(fixed) = self.handle_at(size.area(), point) {
            return self.press_handle(size, point, fixed, held.command);
        }
        if self.lane_area(size.area()).contains(point) {
            match self.lane().control() {
                Some(kind) => self.press_lane(kind, size, point, held.command),
                None => self.press_loudness(size, point),
            }
            return;
        }
        if !held.shift
            && let Some(pitch) = self.flag_at(size, point)
        {
            return self.press_flag(pitch, clicks);
        }
        let by_side = !held.shift && self.is_on_side(size, point);
        if by_side || self.is_on_end(size.area(), point) {
            self.end_drag = Some(EndDrag {
                now: self.length,
                from: point[0],
                point: point[0],
                width: grid.w,
                scale: self.across.scale(),
                free: held.command,
                moved: false,
                scrolled_at: None,
            });
            return;
        }
        if !grid.contains(point) {
            self.press_bar(size.area(), point, held.shift);
            return;
        }
        self.anchor = None;
        self.key_place = false;
        let mut row = self.chord_row(grid).into_iter();
        if let Some((degree, _)) = row.find(|(_, chip)| chip.contains(point)) {
            return self.try_chord(degree);
        }
        if !held.shift
            && self.places_chords()
            && let Some(ids) = self.chord_name_at(size.area(), point)
        {
            return self.ask_about(ids, point);
        }
        if self.shows_steps() {
            return self.press_step(size, point, held);
        }
        let target = self.target(size, point, held.command);
        let old = target.filter(|target| target.kind != DragKind::Draw);
        // Beside a note its edge can be held, but that is not a click on it.
        let tick = self.place(size, point).1;
        let on = old.filter(|Target { note, .. }| {
            !held.shift && (note.start as f64..note.end() as f64).contains(&tick)
        });
        let on = on.map(|target| target.id);
        // Two quick clicks can be on different things, which is not a double click.
        let is_double = clicks == 2 && self.pressed_note == on;
        self.pressed_note = on;
        // A faint note is not there to be changed. A click goes to its part, and a drag
        // from it draws a box.
        if old.is_none() && !held.shift {
            let (row, tick) = self.place(size, point);
            let pitch = usize::try_from(row).ok();
            let pitch = pitch.and_then(|row| self.rows.pitch(row));
            let behind = pitch.and_then(|pitch| self.behind_at(pitch, tick.floor() as i64));
            if behind.is_some() {
                self.press_box(size, point, false);
                self.behind_press = behind;
                return;
            }
        }
        // A chord takes one click, with Draw or without.
        let adds = self.draws || is_double || self.places_chords();
        match old {
            Some(target) if held.shift => {
                self.pasted_to_end = false;
                return self.toggle(target.id, target.note);
            }
            None if held.shift || !adds => {
                return self.press_box(size, point, held.shift);
            }
            _ => {}
        }
        self.pasted_to_end = false;
        let Some(Target { id, note, mut kind }) = target else {
            return;
        };
        if kind == DragKind::Draw && self.places_chords() {
            self.place_chord(note.pitch, note.start);
            return;
        }
        let (row, tick) = self.place(size, point);
        let removes = !self.draws && is_double && on.is_some();
        let before = self.before();
        let mut commands = Vec::new();
        let mut group = Vec::new();
        if kind == DragKind::Draw && held.word && self.draws {
            kind = DragKind::Paint;
        }
        if matches!(kind, DragKind::Draw | DragKind::Paint) {
            self.hear(note);
            commands = self.place_notes(&[(id, note)]);
            self.glides.grow(id);
            self.chosen.clear();
        } else {
            if !self.chosen.contains(&id) {
                self.chosen = BTreeSet::from([id]);
            }
            group = self.group();
            if held.word {
                // A short note is mostly edges, and copies are moved, not stretched.
                kind = DragKind::Move;
            }
        }
        let placed = if group.is_empty() {
            vec![(id, note)]
        } else {
            group.clone()
        };
        self.drag = Some(Drag {
            id,
            note,
            now: note,
            group,
            beneath: beneath(&commands, &placed),
            placed,
            commands,
            kind,
            row,
            tick,
            point,
            outside: false,
            moved: false,
            changed: false,
            removes,
            free: held.command,
            copy: held.word,
            run: (kind == DragKind::Paint)
                .then(|| Run::new(note.start, held.command || !self.snap, row)),
            before,
        });
        self.follow_drag();
    }

    /// Begins a box to choose notes. `keeps` is whether those that are chosen stay so.
    pub(super) fn press_box(&mut self, size: Size, point: [f32; 2], keeps: bool) {
        let grid = self.grid(size.area());
        let from = (self.down.at(point[1] - grid.y), self.place(size, point).1);
        let before = self.before();
        if !keeps {
            self.chosen.clear();
        }
        self.choice_box = Some(ChoiceBox {
            from,
            to: from,
            point,
            drawn: keeps,
            kept: self.chosen.clone(),
            before,
        });
    }

    /// Adds a note to the chosen ones, or takes it out.
    pub(super) fn toggle(&mut self, id: NoteId, note: Note) {
        if !self.chosen.remove(&id) {
            self.chosen.insert(id);
            self.remember(note);
        }
        (self.pitch, self.tick) = (note.pitch, self.grid.before(note.start));
    }

    /// Chooses what is in the box, with the pointer here.
    pub(super) fn drag_box(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let row = self.down.at(point[1] - grid.y);
        let row = row.clamp(0.0, self.rows.len() as f64);
        let tick = self.place(size, point).1.clamp(0.0, self.length as f64);
        let Some(choice) = &mut self.choice_box else {
            return;
        };
        let [across, down] = [0, 1].map(|i| f64::from(point[i] - choice.point[i]));
        choice.drawn |= across.hypot(down) >= SLACK;
        if !choice.drawn {
            return;
        }
        choice.to = (row, tick);
        let rows = choice.rows();
        let time = choice.time();
        let mut chosen = choice.kept.clone();
        chosen.extend(self.touched(rows, time));
        self.chosen = chosen;
        if !grid.contains(point) {
            // The box carries on past what is in sight.
            let across = self.across.show(tick..tick);
            let down = self.down.show(row..row);
            self.moved(across, down);
        }
    }

    /// The notes that are even partly in these rows and this time. A hit in a step fills it.
    pub(super) fn touched(&self, rows: RangeInclusive<usize>, time: Range<f64>) -> Vec<NoteId> {
        let fills = |note: &Note| {
            let start = self.grid.before(note.start);
            if self.shows_steps() && !self.is_long(note) {
                start..self.grid.after(start)
            } else {
                note.start..note.end()
            }
        };
        let notes = self.reachable().filter(|(_, note)| {
            let row = self.rows.row(note.pitch);
            row.is_some_and(|row| rows.contains(&row))
                && (fills(note).start as f64) < time.end
                && fills(note).end as f64 > time.start
        });
        notes.map(|(id, _)| *id).collect()
    }

    /// Works out what the drag does with the pointer here.
    pub(super) fn drag_to(&mut self, size: Size, point: [f32; 2]) {
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        let (row, at) = self.place(size, point);
        drag.point = point;
        drag.outside = !self.grid(size.area()).contains(point);
        if drag.kind == DragKind::Paint {
            self.paint_run(&mut drag, size, point);
            self.follow_side(size, point[0], at, drag.tick);
            let end = drag.placed.iter().map(|(_, note)| note.end()).max();
            self.drag = Some(drag);
            self.follow_growth(at, end.unwrap_or(0));
            return self.follow_drag();
        }
        if let DragKind::Stretch(fixed) = drag.kind {
            // The handle is above the grid, so only the sides count.
            let grid = self.grid(size.area());
            drag.outside = !(grid.x..=grid.x + grid.w).contains(&point[0]);
            self.stretch_to(&mut drag, fixed, size, point[0]);
            self.follow_side(size, point[0], at, drag.tick);
            let end = drag.placed.iter().map(|(_, note)| note.end()).max();
            self.drag = Some(drag);
            // What the part does is said in place of the new size.
            let size_said = self.message.clone();
            self.follow_growth(at, end.unwrap_or(0));
            self.message = self.growth_label.clone().or(size_said);
            return self.follow_drag();
        }
        self.follow_side(size, point[0], at, drag.tick);
        let by = at - drag.tick;
        let far = (by * self.across.scale()).abs() >= SLACK;
        drag.moved |= far;
        let (note, kind) = (drag.note, drag.kind);
        let free = drag.free || !self.snap;
        // Near where it was held, a note keeps its times. Only without the grid can it come
        // back by less than that.
        let changes_time = far || drag.moved && (free || kind == DragKind::Draw);
        let by = if changes_time { by.round() as i64 } else { 0 };
        let placed = match kind {
            DragKind::Draw => {
                let mut now = note;
                if changes_time && !self.is_drums() {
                    let at = (at as i64).clamp(note.start, self.reach() - 1);
                    // The step under the pointer belongs to it.
                    let step = self.grid.after(at);
                    now = self.end_at(note, if free { at } else { step }, free);
                }
                vec![(drag.id, now)]
            }
            DragKind::Move => {
                let rows = (row - drag.row) as isize;
                let ticks = if changes_time {
                    self.ticks_to_move(&drag.group, note, by, free)
                } else {
                    0
                };
                let mut placed = self.shift(&drag.group, note.pitch, rows, ticks);
                if rows != 0 && !drag.free {
                    for (_, note) in &mut placed {
                        note.pitch = self.kept(note.pitch);
                    }
                    if let Some(key) = self.keeping()
                        && !keep_apart(&mut placed, &drag.group, key, rows < 0)
                    {
                        // There is no room, so it stays where it was.
                        placed.clone_from(&drag.group);
                    }
                }
                placed
            }
            DragKind::Start if changes_time => {
                self.stretch(&drag.group, (drag.id, note), Edge::Start, by, free)
            }
            DragKind::End if changes_time => {
                self.stretch(&drag.group, (drag.id, note), Edge::End, by, free)
            }
            DragKind::Start | DragKind::End | DragKind::Stretch(_) | DragKind::Paint => {
                drag.group.clone()
            }
        };
        let held = placed.iter().find(|(id, _)| *id == drag.id);
        let now = held.map_or(note, |(_, note)| *note);
        if now.pitch != drag.now.pitch {
            self.hear_of(drag.id, now);
        }
        drag.now = now;
        // A copy that has not moved would only take the place of the note itself.
        let copies = drag.copy && kind == DragKind::Move && now != note;
        let placed = if copies {
            let ids = (self.new_id.number()..).map(NoteId::new);
            ids.zip(placed.into_iter().map(|(_, note)| note)).collect()
        } else {
            placed
        };
        if placed != drag.placed {
            drag.commands = self.place_notes(&placed);
            drag.beneath = beneath(&drag.commands, &placed);
            if copies {
                let ids = drag.group.iter().map(|(id, _)| id).zip(&placed);
                let moves = ids.filter_map(|(old, (new, _))| Some((*new, self.moves.get(old)?)));
                let moves: BTreeMap<_, _> = moves.collect();
                note_edits::add_moves(&mut drag.commands, |id, _| {
                    moves.get(&id).map(|moves| NoteMoves::clone(moves))
                });
            }
            drag.placed = placed;
            drag.changed = true;
        }
        drag.changed |= drag.moved;
        let end = drag.placed.iter().map(|(_, note)| note.end()).max();
        self.drag = Some(drag);
        self.follow_growth(at, end.unwrap_or(0));
        self.follow_drag();
    }

    /// Moves a group this many rows down and this much later, as far as they can all go.
    /// `held` is the pitch of the one that is moved.
    pub(super) fn shift(
        &self,
        group: &[(NoteId, Note)],
        held: u8,
        rows: isize,
        ticks: i64,
    ) -> Vec<(NoteId, Note)> {
        if !self.is_drums() {
            let semitones = self.semitones(held, rows);
            return note_edits::shift(group, semitones, ticks, self.reach());
        }
        // Drums are not evenly spaced, so they move by rows.
        let places = || {
            group
                .iter()
                .filter_map(|(_, note)| self.rows.row(note.pitch))
        };
        let up = places().min().unwrap_or(0) as isize;
        let down = (self.rows.len() - 1 - places().max().unwrap_or(0)) as isize;
        let rows = rows.clamp(-up, down);
        let mut placed = note_edits::shift(group, 0, ticks, self.reach());
        for (_, note) in &mut placed {
            let row = self.rows.row(note.pitch);
            let row = row.and_then(|row| row.checked_add_signed(rows));
            let pitch = row.and_then(|row| self.rows.pitch(row));
            note.pitch = pitch.unwrap_or(note.pitch);
        }
        placed
    }

    /// How many semitones up a pitch is from this many rows further down.
    pub(super) fn semitones(&self, pitch: u8, rows: isize) -> i16 {
        let new = self.rows.pitch(self.row_from(pitch, rows));
        i16::from(new.unwrap_or(pitch)) - i16::from(pitch)
    }

    /// How far to move a group so that `held`, which is one of them, lands on the line
    /// nearest to where it is asked to go, or goes exactly there if `free`.
    pub(super) fn ticks_to_move(
        &self,
        group: &[(NoteId, Note)],
        held: Note,
        by: i64,
        free: bool,
    ) -> i64 {
        let limits = note_edits::time_to_move(group, self.reach());
        let (first, last) = (held.start + limits.start(), held.start + limits.end());
        let start = held.start.saturating_add(by).clamp(first, last);
        if free {
            return start - held.start;
        }
        let first_line = self.grid.at_or_after(first);
        let last_line = self.grid.before(last);
        if first_line > last_line {
            // There is no line that it can reach.
            return 0;
        }
        self.grid.nearest(start).clamp(first_line, last_line) - held.start
    }

    /// Moves one edge of every note in a group by the same amount. `held` is one of them,
    /// and its edge lands on a line unless `free`.
    pub(super) fn stretch(
        &self,
        group: &[(NoteId, Note)],
        held: (NoteId, Note),
        edge: Edge,
        by: i64,
        free: bool,
    ) -> Vec<(NoteId, Note)> {
        let (id, note) = held;
        let old = match edge {
            Edge::Start => note.start,
            Edge::End => note.end(),
        };
        let asked = old.saturating_add(by);
        // This can be past the end of the loop, which stops each note separately.
        let line = if free {
            asked
        } else {
            let far = self.reach();
            self.grid.nearest(asked.clamp(-far, 2 * far))
        };
        let shortest = self.shortest(free);
        let (all, length) = (&self.notes, self.reach());
        let mut placed = note_edits::stretch(all, group, edge, line - old, shortest, length);
        // This one also stops on a line.
        let now = match edge {
            Edge::Start => self.start_at(note, asked, free),
            Edge::End => self.end_at(note, asked, free),
        };
        if let Some((_, placed)) = placed.iter_mut().find(|(other, _)| *other == id) {
            *placed = now;
        }
        placed
    }

    /// The least that stretching leaves of a note. One that is shorter already stays so.
    pub(super) fn shortest(&self, free: bool) -> i64 {
        if free { SHORTEST } else { self.grid.ticks() }
    }

    /// The note with another start, but the same end. It stops at the note before.
    pub(super) fn start_at(&self, note: Note, start: i64, free: bool) -> Note {
        let last = note.end() - self.shortest(free);
        let start = if free {
            start.min(last.max(note.start))
        } else {
            let start = start.clamp(0, self.length);
            let last = self.grid.before(last).max(note.start);
            self.grid.nearest(start).min(last)
        };
        let start = start.max(self.room(note.pitch, note.start).start);
        Note {
            start,
            length: note.end() - start,
            ..note
        }
    }

    /// The note with another end. It stops at the note after.
    pub(super) fn end_at(&self, note: Note, end: i64, free: bool) -> Note {
        let first = note.start + self.shortest(free);
        let end = if free {
            end.max(first.min(note.end()))
        } else {
            let end = end.clamp(0, self.reach());
            // The first line that leaves enough.
            let first = self.grid.at_or_after(first);
            self.grid.nearest(end).max(first.min(note.end()))
        };
        let end = end.min(self.room(note.pitch, note.start).end);
        Note {
            length: end - note.start,
            ..note
        }
    }
}

/// The time that notes take up on each pitch: the end, by the pitch and the start. No two of
/// one pitch overlap.
#[derive(Default)]
pub(super) struct Taken(BTreeMap<(u8, i64), i64>);

impl Taken {
    pub(super) fn add(&mut self, note: &Note) {
        self.0.insert((note.pitch, note.start), note.end());
    }

    pub(super) fn is_free(&self, note: &Note) -> bool {
        // The last that starts before the end of the note is the only one that can reach it.
        let mut before = self
            .0
            .range((note.pitch, i64::MIN)..(note.pitch, note.end()));
        before.next_back().is_none_or(|(_, end)| *end <= note.start)
    }
}

/// Notes that the key has brought on to one pitch at one time go on to the next note of the
/// key, up or down, so that they stay as many and in the same order. `from` is where they were,
/// in the same order. Returns whether there is room for all.
pub(super) fn keep_apart(
    placed: &mut [(NoteId, Note)],
    from: &[(NoteId, Note)],
    key: SongKey,
    up: bool,
) -> bool {
    let mut order: Vec<_> = (0..placed.len()).collect();
    order.sort_by_key(|i| from.get(*i).map(|(_, note)| note.pitch));
    if !up {
        order.reverse();
    }
    let mut taken = Taken::default();
    for i in order {
        let note = &mut placed[i].1;
        while !taken.is_free(note) {
            let Some(pitch) = key.step(note.pitch, up) else {
                return false;
            };
            note.pitch = pitch;
        }
        taken.add(note);
    }
    true
}

impl ChoiceBox {
    pub(super) fn rows(&self) -> RangeInclusive<usize> {
        let (a, b) = (self.from.0, self.to.0);
        a.min(b) as usize..=a.max(b) as usize
    }

    pub(super) fn time(&self) -> Range<f64> {
        let (a, b) = (self.from.1, self.to.1);
        a.min(b)..a.max(b)
    }
}

/// The notes that these commands change, apart from the placed ones, and what each becomes,
/// if anything.
pub(super) fn beneath(
    commands: &[Command],
    placed: &[(NoteId, Note)],
) -> BTreeMap<NoteId, Option<Note>> {
    let changes = commands.iter().filter_map(|command| match command {
        Command::RemoveNote(id) => Some((*id, None)),
        Command::ChangeNote(id, note) => Some((*id, Some(*note))),
        _ => None,
    });
    let placed: BTreeSet<_> = placed.iter().map(|(id, _)| *id).collect();
    changes.filter(|(id, _)| !placed.contains(id)).collect()
}

pub(super) fn earliest(notes: &[(NoteId, Note)]) -> Option<(NoteId, Note)> {
    let first = notes
        .iter()
        .min_by_key(|(_, note)| (note.start, note.pitch));
    first.copied()
}
