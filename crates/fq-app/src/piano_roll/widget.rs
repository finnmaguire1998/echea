//! How the roll takes events, lays itself out and is drawn.

use super::*;

/// What moves by itself: the playhead as it leaves.
const LEAVING: u8 = 0;

impl Widget for PianoRoll {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.names.is_empty() {
            let shape = |row| {
                let name = self.row_name(row);
                shorten(&name, look::TINY_TEXT, self.rows.names() - 8.0, ctx.text).1
            };
            self.names = (0..self.rows.len()).map(shape).collect();
        }
        if self.lane_names.is_empty() {
            let names = Lane::ALL.map(|lane| match lane {
                // The whole word does not fit.
                Lane::Loudness => "Loud",
                _ => lane.name(),
            });
            let names = names.map(|name| ctx.text.layout(name, look::TINY_TEXT, None));
            self.lane_names = names.into();
        }
        self.set_size(max);
        self.shape_chord_names(ctx.text);
        shape_numbers(&self.across, &mut self.numbers, ctx.text);
        self.no_clip
            .get_or_insert_with(|| ctx.text.layout(NO_CLIP, look::TEXT, None));
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.clip.is_none() {
            // There is nothing to change, but the keyboard may still be here.
            return if let Event::PointerDown { .. } = event {
                ctx.request_focus();
                Handled::Yes
            } else {
                Handled::No
            };
        }
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                // The pointer takes over from the keyboard.
                self.lane_place = None;
                (self.pointer, self.pressed) = (point, true);
                self.press(ctx.size(), point, clicks, modifiers);
            }
            Event::PointerMove { point } => {
                let shown = |roll: &Self| (roll.outline(ctx.size()), roll.pointed_row(ctx.size()));
                let old = shown(self);
                self.pointer = point;
                if self.drag.is_some() {
                    self.drag_to(ctx.size(), point);
                } else if self.flag_drag.is_some() {
                    self.drag_flag(ctx.size(), point);
                } else if self.end_drag.is_some() {
                    self.drag_end(ctx.size(), point);
                } else if self.step_drag.is_some() {
                    self.drag_steps(ctx.size(), point);
                } else if self.choice_box.is_some() {
                    self.drag_box(ctx.size(), point);
                } else if self.loudness.is_some() {
                    self.drag_loudness(ctx.size(), point);
                } else if self.lane_drag.is_some() {
                    self.drag_lane(ctx.size(), point);
                } else if let Some(bar) = self.held_bar {
                    self.drag_bar(bar, ctx.size(), point);
                } else if shown(self) == old {
                    return Handled::No;
                }
            }
            Event::ModifiersChanged(modifiers) if self.end_drag.is_some() => {
                let Some(drag) = &mut self.end_drag else {
                    return Handled::No;
                };
                drag.free = modifiers.command;
                let point = [drag.point, 0.0];
                self.drag_end(ctx.size(), point);
            }
            Event::ModifiersChanged(modifiers) if self.lane_drag.is_some() => {
                let Some(held) = &mut self.lane_drag else {
                    return Handled::No;
                };
                held.free = modifiers.command;
                let point = held.point;
                self.drag_lane(ctx.size(), point);
            }
            Event::ModifiersChanged(modifiers) => {
                let Some(drag) = &mut self.drag else {
                    return Handled::No;
                };
                (drag.free, drag.copy) = (modifiers.command, modifiers.word);
                let point = drag.point;
                self.drag_to(ctx.size(), point);
            }
            Event::PointerUp { .. } => {
                self.finish_drag();
                (self.pressed, self.held_bar) = (false, None);
            }
            Event::PointerCancel => {
                self.cancel_drag();
                (self.pressed, self.held_bar) = (false, None);
            }
            // Not during a drag, which would then be about something else.
            Event::SecondaryDown { point, .. }
                if self.lane_area(ctx.size().area()).contains(point) =>
            {
                let kind = self.lane().control().filter(|_| !self.is_dragging());
                if !kind.is_some_and(|kind| self.clear_lane(kind, ctx.size(), point)) {
                    return Handled::No;
                }
            }
            Event::SecondaryDown { point, .. } if self.row_at_name(ctx.size(), point).is_some() => {
                self.point_at_row(ctx.size(), point);
            }
            Event::SecondaryDown { point, .. } if self.shows_steps() => {
                let step = self.step_at(ctx.size(), point);
                let hits = step.map_or(Vec::new(), |(pitch, step)| self.in_step(pitch, step));
                let hits: Vec<_> = hits.into_iter().map(|(id, _)| id).collect();
                let Some(&under) = hits.first() else {
                    return Handled::No;
                };
                if !hits.iter().any(|id| self.chosen.contains(id)) {
                    self.chosen = hits.into_iter().collect();
                    self.anchor = None;
                }
                let tick = self.place(ctx.size(), point).1.floor() as i64;
                self.point_out(under, tick, true);
            }
            Event::SecondaryDown { point, .. }
                if !self.is_dragging()
                    && self.chord_name_at(ctx.size().area(), point).is_some() =>
            {
                if let Some(ids) = self.chord_name_at(ctx.size().area(), point) {
                    self.ask_about(ids, point);
                }
            }
            Event::SecondaryDown { point, modifiers } => {
                let (row, tick) = self.place(ctx.size(), point);
                let pitch = usize::try_from(row).ok();
                let pitch = pitch.and_then(|row| self.rows.pitch(row));
                let inside = self.grid(ctx.size().area()).contains(point);
                let note = pitch.and_then(|pitch| self.note_at(pitch, tick.floor() as i64));
                let Some((id, note)) = note.filter(|_| inside) else {
                    return Handled::No;
                };
                if modifiers.word {
                    self.cut_here(id, note, tick.floor() as i64, modifiers.command);
                } else {
                    if !self.chosen.contains(&id) {
                        self.chosen = BTreeSet::from([id]);
                        self.anchor = None;
                    }
                    self.point_out(id, tick.floor() as i64, false);
                }
            }
            Event::Scroll { delta: [x, y], .. } => {
                let mut across = self.across.scroll_by(x);
                // A swipe that can go no further goes on past the end.
                if !across && x > 0.0 {
                    self.see_past_end();
                    across = self.across.scroll_by(x);
                }
                let down = self.down.scroll_by(y);
                if !self.moved(across, down) {
                    return Handled::No;
                }
            }
            Event::Zoom {
                point: [x, y],
                amount: [wider, higher],
            } => {
                let x = x - self.rows.names();
                let mut across = self.across.zoom(wider, x);
                // Zoomed out as far as the part goes, it goes on to what is past it.
                if !across && wider < 1.0 {
                    self.see_past_end();
                    across = self.across.zoom(wider, x);
                }
                // The drums always share the height.
                let down = !self.is_drums() && self.down.zoom(higher, y - NUMBERS);
                if !self.moved(across, down) {
                    return Handled::No;
                }
            }
            Event::KeyDown {
                key,
                modifiers,
                repeat,
            } if self.takes_lane_key(key, modifiers) => {
                self.lane_key(key, modifiers, repeat);
            }
            Event::KeyDown {
                key: Key::Escape, ..
            } => {
                if !self.cancel_drag() {
                    return Handled::No;
                }
            }
            // Edits wait until the drag has ended. Other keys still work, such as Space.
            Event::KeyDown { key, .. } if self.is_dragging() && is_edit(key) => {}
            // While keys give pitches, these go along the notes to give them to.
            Event::KeyDown {
                key: key @ (Key::Left | Key::Right),
                modifiers:
                    Modifiers {
                        word: true,
                        shift: true,
                        ..
                    },
                ..
            } if self.from_keys => {
                self.anchor = None;
                self.choose_near(key);
            }
            // Where one key is both Option and Command, arrows go by the first.
            Event::KeyDown {
                key:
                    key @ (Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown),
                modifiers: Modifiers {
                    word: true, shift, ..
                },
                ..
            } => {
                self.anchor = None;
                match key {
                    Key::Left | Key::Right if shift => {
                        if !self.chosen.is_empty() {
                            self.key_place = true;
                            self.nudge_time(if key == Key::Left { -1 } else { 1 }, true, false);
                        }
                    }
                    Key::Left | Key::Right | Key::Up | Key::Down if !shift => {
                        self.choose_near(key);
                    }
                    _ => return Handled::No,
                }
            }
            // Holding the key down must not add and remove a note repeatedly.
            Event::KeyDown {
                key: Key::Enter,
                repeat: true,
                ..
            } => {}
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                if !self.key(key, modifiers.shift) {
                    return Handled::No;
                }
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let roll = ctx.rect();
        let grid = self.grid(roll);
        if grid.is_empty() {
            return;
        }
        if self.clip.is_none() {
            if let Some(text) = &self.no_clip {
                let x = roll.x + (roll.w - text.width()) / 2.0;
                let y = roll.y + (roll.h - text.height()) / 2.0;
                scene.push(Primitive::Text {
                    layout: text.clone(),
                    origin: [x, y],
                    color: theme.faint_text(),
                });
                if ctx.shows_ring() {
                    let around =
                        Rect::new(x - 8.0, y - 4.0, text.width() + 16.0, text.height() + 8.0);
                    look::ring(scene, theme, around, look::NOTE_RADIUS);
                }
            }
            return;
        }
        let [right, bottom] = [roll.x + roll.w, roll.y + roll.h];
        let panel = Rect::new(grid.x, grid.y, right - grid.x, bottom - grid.y);
        scene.fill(panel, 0.0, theme.panel());
        let size = Size::new(roll.w, roll.h);
        let keyboard = self.rows.row(self.pitch).filter(|_| ctx.shows_ring());
        let pointer = self
            .pointed_row(size)
            .filter(|_| ctx.hovered() || self.drag.is_some());
        self.paint_names(roll, [keyboard, pointer], theme, scene);
        self.paint_numbers(roll, theme, scene);
        // Under the end of the part, so that its flag stays in sight.
        self.paint_handles(roll, theme, scene);
        self.paint_end(roll, ctx.hovered(), theme, scene);
        // What there is to see can end before the grid does.
        let right = self.x(grid, self.length).min(grid.x + grid.w);
        let last = self.y(grid, self.rows.len());
        let bottom = last.min(grid.y + grid.h);
        // Lines at either end are half outside.
        scene.push_clip(Rect::new(grid.x - 1.0, grid.y, grid.w + 2.0, grid.h));
        for row in self.rows_seen() {
            let color = if self.is_lit(row) {
                theme.lit_row()
            } else if self.is_dark_row(row) && !self.shows_steps() {
                theme.black_keys()
            } else {
                continue;
            };
            let height = self.down.scale() as f32;
            let row = Rect::new(grid.x, self.y(grid, row), right - grid.x, height);
            scene.fill(row, 0.0, color);
        }
        for row in self.rows_seen().filter(|row| self.is_root_row(*row)) {
            let y = self.y(grid, row + 1) - LINE / 2.0;
            let line = Rect::new(grid.x, y, right - grid.x, LINE);
            scene.fill(line, 0.0, theme.beat_line());
        }
        for (tick, color) in self.lines(theme) {
            // The boxes show the rest.
            if self.shows_steps() && tick != bar_start(bar_at(tick)) {
                continue;
            }
            let line = Rect::new(self.x(grid, tick) - 0.5, grid.y, 1.0, bottom - grid.y);
            scene.fill(line, 0.0, color);
        }
        let lane = self.lane_area(roll);
        let outline = self.outline(size);
        let outline = outline.filter(|_| ctx.hovered() && !self.places_chords());
        self.paint_behind(grid, theme, scene);
        self.paint_ghosts(grid, theme, scene);
        if self.shows_steps() {
            self.paint_steps(grid, outline, theme, scene);
            self.paint_repeats(grid, theme, scene);
            self.paint_flags(grid, theme, scene);
        } else {
            self.paint_repeats(grid, theme, scene);
            self.paint_notes(grid, outline, theme, scene);
        }
        if self.shows_steps() {
            self.paint_untidy(grid, theme, scene);
        } else {
            let preview = self.chord_preview(size, ctx.hovered(), ctx.shows_ring());
            self.paint_chords(grid, &preview, theme, scene);
        }
        if let Some(choice) = self.choice_box.as_ref().filter(|choice| choice.drawn) {
            self.paint_box(grid, choice, theme, scene);
        }
        self.paint_growth(grid, theme, scene);
        scene.pop_clip();
        self.paint_lane(lane, right, theme, scene);
        let [left, top] = [grid.x - LINE, grid.y - LINE];
        for edge in [
            Rect::new(left, top, LINE, panel.h + LINE),
            Rect::new(left, top, panel.w + LINE, LINE),
        ] {
            scene.fill(edge, 0.0, theme.field_edge());
        }
        self.paint_lane_place(lane, theme, scene);
        if ctx.shows_ring() && self.lane_place().is_none() {
            let step = self.tick..self.grid.after(self.tick);
            let here = self.area(roll, self.pitch, step);
            // Room for the whole ring at the edges, but only if the step shows.
            let shown = !here.intersect(grid).is_empty();
            let around = Rect::new(grid.x - 5.0, grid.y - 5.0, grid.w + 10.0, grid.h + 10.0);
            scene.push_clip(if shown { around } else { grid.intersect(here) });
            // The edges, in the window's colour, keep the ring visible on top of a note.
            for (border, color) in [(4.5, theme.window()), (1.5, theme.focus_ring())] {
                let outside = (border - 1.5) / 2.0;
                scene.push(Primitive::Quad {
                    rect: Rect::new(
                        here.x - outside,
                        here.y - outside,
                        here.w + 2.0 * outside,
                        here.h + 2.0 * outside,
                    ),
                    radius: look::NOTE_RADIUS + 1.5 + outside,
                    fill: Color::TRANSPARENT,
                    border,
                    border_color: color,
                });
            }
            scene.pop_clip();
        }
        let seen = self.across.visible();
        let (strength, time) = movement::playhead(self.playhead.is_some());
        let leaving = ctx.ease(LEAVING, strength, time);
        let playhead = self
            .playhead
            .or(self.left_at)
            .filter(|_| leaving > 0.0)
            .filter(|at| (seen.start..=seen.end).contains(&(*at as f64)));
        if let Some(position) = playhead {
            let x = self.x(grid, position);
            for (top, bottom) in [(grid.y, bottom), (lane.y, lane.y + lane.h)] {
                let line = Rect::new(x - 0.75, top, 1.5, bottom - top);
                scene.fill(line, 0.0, theme.playhead().with_opacity(leaving));
            }
        }
        let gap = (INSET - BAR) / 2.0;
        if let Some((start, length)) = self.across.bar() {
            let bar = Rect::new(grid.x + start, lane.y + lane.h + gap, length, BAR);
            scene.fill(bar, BAR / 2.0, theme.scroll_bar());
        }
        if let Some((start, length)) = self.down.bar() {
            let bar = Rect::new(grid.x + grid.w + gap, grid.y + start, BAR, length);
            scene.fill(bar, BAR / 2.0, theme.scroll_bar());
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let Pointing { size, point, .. } = at;
        if self.clip.is_none() {
            return PointerShape::Usual;
        }
        if self.pressed || self.is_dragging() {
            return self.held_shape();
        }
        let roll = size.area();
        if self.handle_at(roll, point).is_some()
            || self.flag_at(size, point).is_some()
            || self.is_on_end(roll, point)
            || self.is_on_side(size, point)
        {
            PointerShape::Sideways
        } else if self.lane_area(roll).contains(point) {
            self.lane_shape(roll, point)
        } else if self.shows_steps() {
            match self.step_at(size, point) {
                Some(_) => PointerShape::Hand,
                None => PointerShape::Usual,
            }
        } else {
            match self.target(size, point, false).map(|target| target.kind) {
                Some(DragKind::Start | DragKind::End) => PointerShape::Sideways,
                Some(DragKind::Move) => PointerShape::Grab,
                Some(DragKind::Draw) if self.draws => PointerShape::Cross,
                Some(DragKind::Draw | DragKind::Paint | DragKind::Stretch(_)) | None => {
                    PointerShape::Usual
                }
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        let bar = bar_at(self.tick);
        node.set_role(accesskit::Role::Grid);
        node.set_label("Piano roll");
        node.set_description(
            "Arrow keys move around the grid. Enter adds or removes a note. Space plays and stops.",
        );
        node.set_value(format!(
            "{}, bar {}, step {}, {}",
            self.rows
                .row(self.pitch)
                .map_or(String::new(), |row| self.row_name(row)),
            bar + 1,
            self.grid.index(self.tick) - self.grid.index(bar_start(bar)) + 1,
            if self.note_here().is_some() {
                "note"
            } else {
                "empty"
            }
        ));
        node.add_action(accesskit::Action::Focus);
    }
}
