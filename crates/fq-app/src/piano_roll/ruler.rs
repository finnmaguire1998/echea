//! The ruler above the notes: a bar over the bit of the part that repeats, a flag where the
//! part starts, and a stretch of time chosen along the bar numbers.

use super::*;

/// The height of the strip at the top of the ruler, which the bar and the flag are in.
pub(super) const REPEAT_STRIP: f32 = 6.0;
const LINE_HEIGHT: f32 = 2.0;
const HANDLE: f32 = 3.0;
const FLAG_POLE: f32 = 1.5;
const FLAG: f32 = 6.0;
/// How far from a handle a press still takes hold of it.
const REACH: f32 = 5.0;

/// What a press on the ruler took hold of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hold {
    /// The flag where the part starts.
    Start,
    /// The left end of the bar. Its right end is the end of the part.
    RepeatStart,
    /// The whole bar.
    Repeat,
    /// The bar numbers, to choose a stretch of time.
    Time,
}

pub(super) struct RulerDrag {
    pub(super) hold: Hold,
    old: ClipTimes,
    pub(super) now: ClipTimes,
    /// Where the pointer went down.
    tick: f64,
    from: f32,
    pub(super) point: f32,
    /// Ignore the grid.
    pub(super) free: bool,
    moved: bool,
}

/// A right click on the ruler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointedTime;

/// The content before and after all that a clip ever plays, of content this long.
fn never_played(times: ClipTimes, length: i64) -> [Range<i64>; 2] {
    let end = times.content_end();
    // One that ends before its content does never goes round.
    let stops = times.offset.saturating_add(times.length);
    let first = if stops <= end {
        times.offset
    } else {
        times.offset.min(times.loop_start)
    };
    [0..first, stops.min(end)..length.max(end)]
}

impl PianoRoll {
    /// The stretch of time that is chosen along the bar numbers.
    pub fn chosen_time(&self) -> Option<Range<i64>> {
        self.chosen_time.clone()
    }

    pub fn choose_time(&mut self, time: Option<Range<i64>>) {
        let fits = |time: &Range<i64>| 0 <= time.start && time.start < time.end;
        self.chosen_time = time.filter(fits);
    }

    /// What an action on a stretch of time is about: the chosen one, else the bars around the
    /// chosen notes, else the bar that the keyboard is in.
    pub fn time_for_edit(&self) -> Range<i64> {
        self.chosen_time()
            .or_else(|| self.bars_of_chosen())
            .unwrap_or_else(|| {
                let bar = bar_at(self.tick);
                bar_start(bar)..bar_start(bar + 1)
            })
    }

    /// The whole bars around the chosen notes.
    pub fn bars_of_chosen(&self) -> Option<Range<i64>> {
        let chosen = self.notes.iter();
        let mut chosen = chosen.filter(|(id, _)| self.chosen.contains(id));
        let (_, first) = chosen.next()?;
        let (mut from, mut to) = (first.start, first.end());
        for (_, note) in chosen {
            (from, to) = (from.min(note.start), to.max(note.end()));
        }
        Some(bar_start(bar_at(from))..bar_start(bar_at(to - 1) + 1))
    }

    /// The times that the drag of the bar or the flag would give, while it lasts.
    pub fn dragged_times(&self) -> Option<ClipTimes> {
        let drag = self.ruler.as_ref()?;
        (drag.hold != Hold::Time && drag.now != drag.old).then_some(drag.now)
    }

    /// The times that a drag asked for since the last call.
    pub fn take_times(&mut self) -> Option<ClipTimes> {
        self.new_times.take()
    }

    pub fn take_pointed_time(&mut self) -> Option<PointedTime> {
        self.pointed_time.take()
    }

    /// What a press here would take hold of.
    pub(super) fn ruler_at(&self, roll: Rect, [x, y]: [f32; 2]) -> Option<Hold> {
        let times = self.times?;
        let grid = self.grid(roll);
        if !(roll.y..grid.y).contains(&y) || !(grid.x - REACH..=grid.x + grid.w).contains(&x) {
            return None;
        }
        if y >= roll.y + REPEAT_STRIP {
            return (x >= grid.x).then_some(Hold::Time);
        }
        let flag = self.x(grid, times.offset);
        let left = self.x(grid, times.loop_start);
        let right = self.x(grid, times.content_end());
        if (flag + FLAG_POLE..=flag + FLAG + REACH / 2.0).contains(&x) {
            Some(Hold::Start)
        } else if (left - REACH..=left + FLAG_POLE).contains(&x) {
            Some(Hold::RepeatStart)
        } else if x > left && x < right - REACH {
            Some(Hold::Repeat)
        } else {
            None
        }
    }

    pub(super) fn press_ruler(&mut self, size: Size, hold: Hold, point: [f32; 2], free: bool) {
        let Some(times) = self.times else { return };
        let grid = self.grid(size.area());
        self.ruler = Some(RulerDrag {
            hold,
            old: times,
            now: times,
            tick: self.across.at(point[0] - grid.x),
            from: point[0],
            point: point[0],
            free,
            moved: false,
        });
    }

    /// The nearest line of the grid, or the very place while Command is held.
    fn line(&self, at: f64, free: bool) -> i64 {
        let at = at.round() as i64;
        if free || !self.snap {
            at
        } else {
            self.grid.nearest(at.max(0))
        }
    }

    pub(super) fn drag_ruler(&mut self, size: Size, point: [f32; 2]) {
        let grid = self.grid(size.area());
        let at = self.across.at(point[0] - grid.x);
        let Some(mut drag) = self.ruler.take() else {
            return;
        };
        drag.point = point[0];
        drag.moved |= f64::from((point[0] - drag.from).abs()) >= SLACK;
        if drag.moved {
            let old = drag.old;
            let shortest = ClipTimes::SHORTEST;
            let end = old.content_end();
            match drag.hold {
                Hold::Start => {
                    let offset = self.line(at, drag.free).clamp(0, end - shortest);
                    drag.now = old.starting_at(offset).unwrap_or(drag.now);
                }
                Hold::RepeatStart => {
                    let start = self.line(at, drag.free).clamp(0, end - shortest);
                    drag.now = old.with_repeat(start, end - start).unwrap_or(drag.now);
                }
                Hold::Repeat => {
                    let wanted = old.loop_start as f64 + at - drag.tick;
                    let start = self.line(wanted.max(0.0), drag.free);
                    let start = start.min(Song::LONGEST - old.loop_length);
                    let moved = old.with_repeat(start, old.loop_length);
                    drag.now = moved.unwrap_or(drag.now);
                    // Room for one more bar, so that there is somewhere to scroll to.
                    let content = drag.now.content_end().max(self.length) + bar_start(1);
                    let scale = self.across.scale();
                    self.across.set_content(content as f64);
                    self.across.set_scale(scale);
                }
                Hold::Time => {
                    let [a, b] = [drag.tick, at].map(|at| (at as i64).clamp(0, self.length - 1));
                    let from = self.grid.before(a.min(b));
                    let to = self.grid.before(a.max(b)) + self.grid.ticks();
                    self.chosen_time = Some(from..to.min(self.length));
                }
            }
        }
        self.ruler = Some(drag);
    }

    /// Returns whether there was a drag of the ruler.
    pub(super) fn finish_ruler(&mut self) -> bool {
        let Some(drag) = self.ruler.take() else {
            return false;
        };
        self.fit_content();
        if drag.hold == Hold::Time {
            if !drag.moved {
                self.chosen_time = None;
            }
        } else if drag.now != drag.old {
            self.new_times = Some(drag.now);
        }
        true
    }

    /// A right click on the ruler chooses the bar under it, unless it is in the chosen time.
    pub(super) fn point_out_time(&mut self, size: Size, [x, y]: [f32; 2]) -> bool {
        let grid = self.grid(size.area());
        if self.times.is_none()
            || !(size.area().y..grid.y).contains(&y)
            || !(grid.x..=grid.x + grid.w).contains(&x)
        {
            return false;
        }
        let at = self.across.at(x - grid.x) as i64;
        if !(0..self.length).contains(&at) {
            return false;
        }
        if !self.chosen_time.as_ref().is_some_and(|t| t.contains(&at)) {
            let bar = bar_at(at);
            self.chosen_time = Some(bar_start(bar)..bar_start(bar + 1).min(self.length));
        }
        self.pointed_time = Some(PointedTime);
        true
    }

    /// The times on screen, which a drag may be about to change.
    fn shown_times(&self) -> Option<ClipTimes> {
        self.ruler.as_ref().map(|drag| drag.now).or(self.times)
    }

    /// Dims what never plays, and shades the chosen time.
    pub(super) fn paint_time(&self, roll: Rect, theme: Theme, scene: &mut Scene) {
        let Some(times) = self.shown_times() else {
            return;
        };
        let grid = self.grid(roll);
        scene.push_clip(Rect::new(grid.x, roll.y, grid.w, grid.y + grid.h - roll.y));
        for dim in never_played(times, self.length) {
            if dim.start < dim.end {
                let [a, b] = [dim.start, dim.end].map(|tick| self.x(grid, tick));
                let area = Rect::new(a, grid.y, b - a, grid.h);
                scene.fill(area, 0.0, theme.window().with_opacity(0.6));
            }
        }
        if let Some(time) = &self.chosen_time {
            let [a, b] = [time.start, time.end].map(|tick| self.x(grid, tick));
            let top = roll.y + REPEAT_STRIP;
            let numbers = Rect::new(a, top, b - a, grid.y - top);
            scene.fill(numbers, 0.0, theme.accent().with_opacity(0.35));
            let below = Rect::new(a, grid.y, b - a, grid.h);
            scene.fill(below, 0.0, theme.accent().with_opacity(0.12));
        }
        scene.pop_clip();
    }

    /// The bar over what repeats, and the flag where the part starts.
    pub(super) fn paint_repeat(&self, roll: Rect, theme: Theme, scene: &mut Scene) {
        let Some(times) = self.shown_times() else {
            return;
        };
        let grid = self.grid(roll);
        scene.push_clip(Rect::new(grid.x - HANDLE, roll.y, grid.w + HANDLE, NUMBERS));
        let left = self.x(grid, times.loop_start);
        let right = self.x(grid, times.content_end());
        let top = roll.y + 1.0;
        let line = Rect::new(left, top, right - left, LINE_HEIGHT);
        scene.fill(line, 0.0, theme.faint_text());
        let handle = Rect::new(left, top, HANDLE, REPEAT_STRIP - 1.0);
        scene.fill(handle, 0.0, theme.faint_text());
        let flag = self.x(grid, times.offset);
        let pole = Rect::new(flag, top, FLAG_POLE, REPEAT_STRIP);
        scene.fill(pole, 0.0, theme.text());
        let pennant = Rect::new(flag, top, FLAG, LINE_HEIGHT + 1.0);
        scene.fill(pennant, 1.0, theme.text());
        scene.pop_clip();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_clip_never_reaches_is_dimmed() {
        let times = |offset, length| ClipTimes {
            offset,
            length,
            ..ClipTimes::new(0, 200)
        };
        // All of it plays, once or over and over.
        assert_eq!(never_played(times(0, 200), 200), [0..0, 200..200]);
        assert_eq!(never_played(times(0, 900), 200), [0..0, 200..200]);
        // It ends halfway through its notes.
        assert_eq!(never_played(times(0, 100), 200), [0..0, 100..200]);
        // The right half of a clip that was cut in two.
        assert_eq!(never_played(times(100, 100), 200), [0..100, 200..200]);
        // There are notes past what repeats.
        assert_eq!(never_played(times(0, 900), 300), [0..0, 200..300]);
    }
}
