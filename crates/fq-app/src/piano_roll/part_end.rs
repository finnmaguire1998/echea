//! Dragging the end of the part to change its length.

use super::*;

impl PianoRoll {
    /// Takes the changes that the user has asked for since the last call.
    pub fn take_length(&mut self) -> Option<i64> {
        self.new_length.take()
    }

    /// The length that a drag of the end would give, while it lasts.
    pub fn dragged_end(&self) -> Option<i64> {
        let drag = self.end_drag.as_ref().filter(|drag| drag.moved)?;
        (drag.now != self.length).then(|| self.repeat_ending_at(drag.now))
    }

    /// How long the repeat is if the notes of the clip end at `end`.
    pub(super) fn repeat_ending_at(&self, end: i64) -> i64 {
        end - self.repeat_start()
    }

    fn repeat_start(&self) -> i64 {
        self.times.map_or(0, |times| times.loop_start)
    }

    /// Where the end of the part is drawn.
    pub(super) fn end_shown(&self) -> i64 {
        if let Some(drag) = &self.end_drag {
            return drag.now;
        }
        self.dragged_times()
            .map_or(self.length, |times| times.content_end())
    }

    /// Whether a press here would take hold of the end of the part.
    pub(super) fn is_on_end(&self, roll: Rect, [x, y]: [f32; 2]) -> bool {
        let grid = self.grid(roll);
        let end = self.x(grid, self.length);
        self.resizable
            && (roll.y..grid.y).contains(&y)
            && (grid.x..=grid.x + grid.w + END_GRAB).contains(&x)
            && (end - END_GRAB - END_FLAG..=end + END_GRAB).contains(&x)
    }

    /// Whether a point of the grid is at the side where the part ends.
    pub(super) fn is_by_side(&self, roll: Rect, [x, y]: [f32; 2]) -> bool {
        let grid = self.grid(roll);
        let end = self.x(grid, self.length);
        self.resizable
            && (grid.y..grid.y + grid.h).contains(&y)
            && (grid.x..=grid.x + grid.w).contains(&end)
            && (end - SIDE_INSIDE..=end + SIDE_OUTSIDE).contains(&x)
    }

    /// Whether a press here would take hold of the end of the part by the side of the grid.
    /// Notes and hits there come first.
    pub(super) fn is_on_side(&self, size: Size, point: [f32; 2]) -> bool {
        if !self.is_by_side(size.area(), point) {
            return false;
        }
        if !self.shows_steps() {
            return self.target(size, point, false).is_none();
        }
        let step = self.step_at(size, point);
        step.is_none_or(|(pitch, step)| self.hits_in(pitch, step).next().is_none())
    }

    /// Follows the pointer with the end of the part, to a bar line unless `free`.
    pub(super) fn drag_end(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let at = self.across.at(point[0] - grid.x);
        let (length, repeat_start) = (self.length, self.repeat_start());
        let Some(drag) = &mut self.end_drag else {
            return;
        };
        drag.point = point[0];
        drag.moved |= f64::from((point[0] - drag.from).abs()) >= SLACK;
        if !drag.moved {
            return;
        }
        let unit = if drag.free {
            TICKS_PER_SIXTEENTH
        } else {
            bar_start(1)
        };
        let units = (at / unit as f64).round() as i64;
        // The repeat stays at least this long.
        let first = repeat_start / unit + 1;
        drag.now = units.clamp(first, (Song::LONGEST / unit).max(first)) * unit;
        // Room for one more bar, so that there is somewhere to scroll to.
        let content = drag.now.max(length) + bar_start(1);
        let scale = drag.scale;
        self.across.set_content(content as f64);
        self.across.set_scale(scale);
    }

    /// How fast the view scrolls under the end of the part, in points a second.
    pub(super) fn end_speed(&self) -> f32 {
        let Some(drag) = self.end_drag.as_ref().filter(|drag| drag.moved) else {
            return 0.0;
        };
        let x = drag.point - self.rows.names();
        let [left, right] = edge_scroll::speeds(x, drag.width);
        // Only towards where it is being taken. The end is often already near a side when it
        // is picked up.
        if left > 0.0 && drag.point < drag.from && self.across.visible().start > 0.0 {
            -left
        } else if right > 0.0 && drag.point > drag.from {
            right
        } else {
            0.0
        }
    }

    /// Whether the view is scrolling under a drag, so another frame must follow.
    pub fn is_auto_scrolling(&self) -> bool {
        self.end_speed() != 0.0
    }

    /// Scrolls for a drag of the end near a side. Returns whether the view moved.
    pub fn auto_scroll(&mut self, size: Size, now: Instant) -> bool {
        let speed = self.end_speed();
        let Some(drag) = &mut self.end_drag else {
            return false;
        };
        if speed == 0.0 {
            drag.scrolled_at = None;
            return false;
        }
        let seconds = edge_scroll::step(&mut drag.scrolled_at, now);
        let x = drag.point;
        if !self.across.scroll_by(speed * seconds) {
            return false;
        }
        // Or the next frame would take the view back to the playhead.
        self.following = false;
        self.drag_end(size, [x, 0.0]);
        true
    }

    /// Sets how much there is to see back to the part.
    pub(super) fn fit_content(&mut self) {
        self.set_length(self.length);
    }

    /// The end of the part: a flag in the bar numbers, and a line down the grid while it is
    /// dragged or the pointer is where it could be.
    pub(super) fn paint_end(&self, roll: Rect, hovered: bool, theme: Theme, scene: &mut Scene) {
        if !self.resizable {
            return;
        }
        let grid = self.grid(roll);
        let x = self.x(grid, self.end_shown());
        scene.push_clip(Rect::new(grid.x, roll.y, grid.w + END_GRAB, roll.h));
        let pole = Rect::new(x - END_POLE, roll.y + 3.0, END_POLE, NUMBERS - 3.0);
        scene.fill(pole, 0.0, theme.accent());
        let flag = Rect::new(x - END_FLAG, roll.y + 3.0, END_FLAG, END_FLAG - END_POLE);
        scene.fill(flag, 1.0, theme.accent());
        let size = Size::new(roll.w, roll.h);
        let pointed = hovered && !self.pressed && self.is_on_side(size, self.pointer);
        if self.end_drag.is_some() || pointed {
            let line = Rect::new(x - END_POLE, grid.y, END_POLE, grid.h);
            scene.fill(line, 0.0, theme.accent());
        }
        scene.pop_clip();
    }
}
