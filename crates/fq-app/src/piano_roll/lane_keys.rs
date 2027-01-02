//! The pedal and the wheels from the keyboard. Arrows move one stretch of the pedal, or one
//! movement of a wheel, and change its length and value. Enter adds one where there is none.
//! On the pedal it also removes one, and on a wheel it goes inside a movement, to change one
//! step of it.

use fq_time::bar_at;

use super::*;

impl PianoRoll {
    /// Where the keyboard is in the lane, if it works there.
    pub fn lane_place(&self) -> Option<i64> {
        let control = self.lane_for_keys().control();
        self.lane_place.filter(|_| control.is_some())
    }

    /// Each stretch in the lane.
    fn stretches(&self, kind: MoveKind) -> Vec<Range<i64>> {
        move_lane::away(self.points(kind), self.length)
    }

    /// The one that the keyboard is on, which is then the chosen one.
    fn chosen_stretch(&self, kind: MoveKind) -> Option<Range<i64>> {
        let place = self.lane_place?;
        self.stretches(kind)
            .into_iter()
            .find(|part| part.contains(&place))
    }

    /// Takes the keyboard to the lane, on to the first stretch from where it was in the grid.
    pub(super) fn enter_lane(&mut self) {
        let Some(kind) = self.lane_for_keys().control() else {
            return;
        };
        let stretches = self.stretches(kind);
        let next = stretches.iter().find(|part| part.end > self.tick);
        let here = next.or(stretches.last()).map(|part| part.start);
        self.lane_step = None;
        self.lane_place = Some(here.unwrap_or(self.tick));
        self.show_lane_place(kind);
    }

    /// Whether a key means something else while the keyboard is in the lane.
    pub(super) fn takes_lane_key(&self, key: Key, modifiers: Modifiers) -> bool {
        use Key::*;
        let ours = matches!(
            key,
            Left | Right
                | Up
                | Down
                | PageUp
                | PageDown
                | Home
                | End
                | Enter
                | Delete
                | Backspace
                | Escape
        );
        ours && !modifiers.command && self.lane_place().is_some() && !self.is_dragging()
    }

    pub(super) fn lane_key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        let Some(kind) = self.lane_for_keys().control() else {
            return;
        };
        let (shift, option) = (modifiers.shift, modifiers.word);
        // Delete and undo can take away the movement that the keyboard was inside.
        if self.inside(kind).is_none() {
            self.lane_step = None;
        }
        match key {
            // Out of a movement first, and then out of the lane.
            Key::Escape => {
                if self.lane_step.take().is_none() {
                    self.lane_place = None;
                }
            }
            Key::Enter if self.lane_step.is_some() && !repeat => self.lane_step = None,
            Key::Left | Key::Right if self.lane_step.is_some() => {
                self.move_inside(kind, key == Key::Right);
            }
            Key::Left | Key::Right if option && !shift => self.choose_stretch(kind, key),
            Key::Left | Key::Right => self.lane_sideways(key == Key::Right, shift, option, false),
            Key::Home | Key::End => self.choose_stretch(kind, key),
            Key::Up | Key::Down if kind != MoveKind::Pedal => {
                self.step_lane_value(kind, key == Key::Up, true);
            }
            Key::PageUp | Key::PageDown if kind != MoveKind::Pedal => {
                self.step_lane_value(kind, key == Key::PageUp, false);
            }
            // Holding the key down must not add and remove one repeatedly.
            Key::Enter if !repeat => match self.chosen_stretch(kind) {
                Some(part) if kind == MoveKind::Pedal => self.remove_stretch(kind, part),
                Some(part) => self.go_inside(kind, part.start),
                None => self.add_stretch(kind),
            },
            Key::Delete | Key::Backspace => {
                if let Some(part) = self.chosen_stretch(kind) {
                    self.remove_stretch(kind, part);
                }
            }
            _ => {}
        }
    }

    /// The step of a movement that the keyboard is inside, if it is.
    fn inside(&self, kind: MoveKind) -> Option<Range<i64>> {
        let step = self.lane_step?;
        let part = self.chosen_stretch(kind)?;
        let end = self.grid.before(step) + self.grid.ticks();
        part.contains(&step).then(|| step..end.min(part.end))
    }

    fn go_inside(&mut self, kind: MoveKind, step: i64) {
        self.lane_step = Some(step);
        if let Some(step) = self.inside(kind) {
            self.say_stretch(kind, step, self.points(kind).to_vec());
        }
    }

    /// On to the next step of the movement, or back to the one before.
    fn move_inside(&mut self, kind: MoveKind, later: bool) {
        let (Some(step), Some(part)) = (self.lane_step, self.chosen_stretch(kind)) else {
            return;
        };
        let to = self.stepped(step, later, false).max(part.start);
        if to < part.end {
            self.go_inside(kind, to);
            self.show_lane_place(kind);
        }
    }

    /// From a stretch to the empty place beside it, one step clear where there is room. From
    /// an empty place, on to the next stretch. Home and End go to the first and last.
    fn choose_stretch(&mut self, kind: MoveKind, key: Key) {
        let stretches = self.stretches(kind);
        if let Some(part) = self.chosen_stretch(kind)
            && matches!(key, Key::Left | Key::Right)
        {
            let room = self.lane_room(kind, &part);
            let later = key == Key::Right;
            let empty = if later {
                (part.end < room.end).then(|| {
                    let clear = self.stepped(part.end, true, false);
                    if clear < room.end { clear } else { part.end }
                })
            } else {
                (room.start < part.start).then(|| {
                    let clear = self.stepped(self.stepped(part.start, false, false), false, false);
                    clear.max(room.start)
                })
            };
            if let Some(place) = empty {
                self.lane_place = Some(place);
                self.message = Some(format!(
                    "{}: nothing at {}",
                    kind_name(kind),
                    position(place)
                ));
                self.show_lane_place(kind);
                return;
            }
        }
        let here = self.lane_place.unwrap_or(0);
        let now = self.chosen_stretch(kind).map_or(here, |part| part.start);
        let found = match key {
            Key::Left => stretches.iter().rev().find(|part| part.start < now),
            Key::Right => stretches.iter().find(|part| part.start > here),
            Key::Home => stretches.first(),
            _ => stretches.last(),
        };
        if let Some(part) = found {
            self.lane_step = None;
            self.lane_place = Some(part.start);
            self.say_stretch(kind, part.clone(), self.points(kind).to_vec());
            self.show_lane_place(kind);
        }
    }

    /// The next line of the grid, or 1/128 on if `fine`.
    fn stepped(&self, at: i64, later: bool, fine: bool) -> i64 {
        match (fine, later) {
            (true, true) => at + SHORTEST,
            (true, false) => at - SHORTEST,
            (false, true) => self.grid.before(at) + self.grid.ticks(),
            (false, false) => self.grid.before(at - 1),
        }
    }

    /// The room between the stretches before and after one.
    fn lane_room(&self, kind: MoveKind, part: &Range<i64>) -> Range<i64> {
        let stretches = self.stretches(kind);
        let before = stretches.iter().rev().find(|other| other.end <= part.start);
        let after = stretches.iter().find(|other| other.start >= part.end);
        before.map_or(0, |other| other.end)..after.map_or(self.length, |other| other.start)
    }

    /// Left or Right: moves the chosen stretch, or its end with `shift`, or its start with
    /// `option` too. With none chosen, moves along the lane.
    pub(super) fn lane_sideways(&mut self, later: bool, shift: bool, option: bool, fine: bool) {
        let Some(kind) = self.lane_for_keys().control() else {
            return;
        };
        let Some(part) = self.chosen_stretch(kind) else {
            let here = self.lane_place.unwrap_or(0);
            let mut to = self.stepped(here, later, fine);
            to = to.clamp(0, (self.length - 1).max(0));
            // Only Option chooses a stretch, so the keyboard steps over them.
            let over = self.stretches(kind);
            if let Some(part) = over.into_iter().find(|part| part.contains(&to)) {
                to = if later && part.end < self.length {
                    part.end
                } else if !later && part.start > 0 {
                    self.stepped(part.start, false, fine).max(0)
                } else {
                    here
                };
            }
            self.lane_place = Some(to);
            self.show_lane_place(kind);
            return;
        };
        let room = self.lane_room(kind, &part);
        let length = part.end - part.start;
        let least = SHORTEST.min(length);
        let new = if shift && option {
            let start = self.stepped(part.start, later, fine);
            start.clamp(room.start, part.end - least)..part.end
        } else if shift {
            let end = self.stepped(part.end, later, fine);
            part.start..end.clamp(part.start + least, room.end.max(part.start + least))
        } else {
            let start = self.stepped(part.start, later, fine);
            let start = start.clamp(room.start, (room.end - length).max(room.start));
            start..start + length
        };
        if new == part {
            return;
        }
        let change = move_lane::retimed(self.points(kind), &part, new.clone());
        self.change_stretch(kind, new, change);
    }

    /// Moves the value of the chosen movement up or down. The pedal is only down or up, so
    /// there it adds a stretch or takes it away.
    pub(super) fn step_lane_value(&mut self, kind: MoveKind, up: bool, fine: bool) {
        let chosen = self.chosen_stretch(kind);
        match chosen {
            None if kind == MoveKind::Pedal && up => self.add_stretch(kind),
            Some(part) if kind == MoveKind::Pedal => {
                if !up {
                    self.remove_stretch(kind, part);
                }
            }
            Some(part) => {
                let step = self.inside(kind);
                let changed = step.clone().unwrap_or(part.clone());
                let change = move_lane::revalued(self.points(kind), &changed, kind, up, fine);
                let points = change.applied(self.points(kind));
                self.change_moves(kind, change);
                self.say_stretch(kind, changed, points);
                self.lane_place = Some(part.start);
                self.show_lane_place(kind);
            }
            None => {}
        }
    }

    /// One step of the grid long, where the keyboard is.
    fn add_stretch(&mut self, kind: MoveKind) {
        let start = self.lane_place.unwrap_or(0);
        let room = self.lane_room(kind, &(start..start));
        let end = self.stepped(start, true, false).min(room.end);
        if start >= end {
            return;
        }
        let value = if kind == MoveKind::Pedal {
            1
        } else {
            // The swell can only go down from where it rests.
            move_lane::moved(kind, 0, kind != MoveKind::Swell)
        };
        let change = move_lane::Change {
            range: start..end,
            points: vec![(start, value)],
        };
        self.change_stretch(kind, start..end, change);
    }

    fn remove_stretch(&mut self, kind: MoveKind, part: Range<i64>) {
        if let Some(change) = move_lane::remove(self.points(kind), self.length, part.start) {
            self.lane_place = Some(part.start);
            self.change_moves(kind, change);
            self.message = Some(format!("{}: removed", kind_name(kind)));
        }
    }

    /// Asks for a change, keeps the keyboard on the stretch and says what it is now.
    fn change_stretch(&mut self, kind: MoveKind, part: Range<i64>, change: move_lane::Change) {
        let points = change.applied(self.points(kind));
        self.lane_place = Some(part.start);
        self.change_moves(kind, change);
        self.say_stretch(kind, part, points);
        self.show_lane_place(kind);
    }

    fn say_stretch(&mut self, kind: MoveKind, part: Range<i64>, points: Vec<(i64, i16)>) {
        let value = move_lane::value_at(&points, part.start);
        let what = move_lane::text(kind, value, self.bend_range);
        let [from, to] = [part.start, part.end].map(position);
        self.message = Some(format!("{what}, {from} to {to}"));
    }

    fn show_lane_place(&mut self, kind: MoveKind) {
        let here = self.lane_outline(kind);
        let moved = self.across.show(here.start as f64..here.end as f64);
        self.moved(moved, false);
    }

    /// What the mark in the lane goes around.
    fn lane_outline(&self, kind: MoveKind) -> Range<i64> {
        if let Some(step) = self.inside(kind) {
            return step;
        }
        let place = self.lane_place.unwrap_or(0);
        self.chosen_stretch(kind)
            .unwrap_or(place..place + self.grid.ticks())
    }

    /// A ring around the chosen stretch, or around the step where one would be added.
    pub(super) fn paint_lane_place(&self, area: Rect, theme: Theme, scene: &mut Scene) {
        let kind = self.lane_for_keys().control();
        let (Some(kind), Some(_)) = (kind, self.lane_place) else {
            return;
        };
        let part = self.lane_outline(kind);
        let [left, right] = [self.x(area, part.start), self.x(area, part.end)];
        let here = Rect::new(left, area.y + 3.0, (right - left).max(4.0), area.h - 6.0);
        scene.push_clip(area);
        // The edges, in the window's colour, keep the ring visible on top of a bar.
        for (border, color) in [(4.5, theme.window()), (1.5, theme.focus_ring())] {
            let outside = (border - 1.5) / 2.0;
            scene.push(Primitive::Quad {
                rect: Rect::new(
                    here.x - outside,
                    here.y - outside,
                    here.w + 2.0 * outside,
                    here.h + 2.0 * outside,
                ),
                radius: look::NOTE_RADIUS + outside,
                fill: Color::TRANSPARENT,
                border,
                border_color: color,
            });
        }
        scene.pop_clip();
    }
}

fn kind_name(kind: MoveKind) -> &'static str {
    match kind {
        MoveKind::Pedal => "Pedal",
        MoveKind::Bend => "Bend",
        MoveKind::Wheel => "Wheel",
        MoveKind::Pressure => "Pressure",
        MoveKind::Swell => "Swell",
    }
}

/// A place as its bar, beat and sixteenth, each counted from 1.
fn position(tick: i64) -> String {
    let bar = bar_at(tick);
    let into = tick - bar_start(bar);
    let beat = into / TICKS_PER_QUARTER;
    let sixteenth = into % TICKS_PER_QUARTER / TICKS_PER_SIXTEENTH;
    format!("{}.{}.{}", bar + 1, beat + 1, sixteenth + 1)
}
