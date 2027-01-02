//! Making a part longer, in whole bars, when a note is put past its end.

use fq_model::{ClipTimes, LoopRange};

use super::*;

const REPEATS: &str = "This part repeats, so it keeps its length.";
const NEXT_PART: &str = "The next part begins here.";

/// What there is to know to make the part that is shown longer.
#[derive(Clone, Copy)]
pub(super) struct Growth {
    times: ClipTimes,
    /// The longest that the part can be.
    reach: i64,
    /// Another part is what stops it there.
    next: bool,
    /// The loop, if it grows with the part: this is the only part, and they end together.
    looped: Option<LoopRange>,
}

impl Growth {
    /// `None` if the part of this clip cannot grow: a part that repeats keeps its length, or
    /// its repeats would move.
    pub(super) fn of(song: &Song, track: TrackId, clip: ClipId) -> Option<Self> {
        let times = song.clip(clip)?.times();
        if !part_length::can_change(times) || times.length != times.loop_length {
            return None;
        }
        let others = song.track(track)?.clips();
        let next = others
            .map(|(_, other)| other.times().start)
            .filter(|start| *start > times.start)
            .min();
        let furthest = next.unwrap_or(Song::LONGEST).min(Song::LONGEST);
        let parts: usize = song
            .tracks()
            .map(|(_, track)| track.clips().count() + track.sound_clips().count())
            .sum();
        let range = song.loop_range();
        let ends_together = range.start + range.length == times.end();
        Some(Self {
            times,
            reach: (furthest - times.start).max(times.length),
            next: next.is_some(),
            looped: (parts == 1 && ends_together).then_some(range),
        })
    }
}

impl PianoRoll {
    /// The furthest that a note can end: the end of the part, once it has grown.
    pub(super) fn reach(&self) -> i64 {
        self.growth
            .map_or(self.length, |growth| growth.reach.max(self.length))
    }

    /// Where a new note can be put by the pointer or the keyboard. Past the end, that is
    /// only just past it, so that a stray click does not make the part much longer.
    pub(super) fn add_end(&self) -> i64 {
        self.reach().min(self.length + bar_start(1))
    }

    /// Lets the view reach just past the end of a part that can grow, without moving it.
    pub(super) fn see_past_end(&mut self) {
        if self.add_end() > self.length {
            self.sees_past_end = true;
            let scale = self.across.scale();
            self.across.set_content(self.add_end() as f64);
            self.across.set_scale(scale);
        }
    }

    /// How long the part is with a note that ends here: whole bars, unless the next part
    /// begins sooner.
    pub(super) fn grown(&self, end: i64) -> i64 {
        if end <= self.length {
            return self.length;
        }
        let bar = bar_start(1);
        let whole = (end + bar - 1) / bar * bar;
        whole.min(self.reach()).max(self.length)
    }

    /// The commands that make the part this long, if it is longer than it is.
    pub(super) fn growth_to(&self, length: i64) -> Vec<Command> {
        let (Some(growth), Some(clip)) = (self.growth, self.clip) else {
            return Vec::new();
        };
        if length <= self.length {
            return Vec::new();
        }
        let times = ClipTimes {
            length,
            loop_length: length,
            ..growth.times
        };
        let mut commands = vec![Command::ChangeClip(clip, self.track, times)];
        if let Some(range) = growth.looped {
            let length = times.end() - range.start;
            commands.push(Command::SetLoop(LoopRange { length, ..range }));
        }
        commands
    }

    /// The length that the part would have if the button were released now, if a drag
    /// would make it longer.
    pub(super) fn growing_to(&self) -> Option<i64> {
        let drag = self.drag.as_ref().map(|drag| &drag.commands);
        let step = self.step_drag.as_ref().map(|step| &step.commands);
        let mut commands = drag.or(step)?.iter();
        commands.find_map(|command| match command {
            Command::ChangeClip(_, _, times) => Some(times.loop_length),
            _ => None,
        })
    }

    /// Sets how fast the view scrolls under a dragged note or hit, from how near a side the
    /// pointer is. Only towards where it is being taken, from the tick `from`.
    pub(super) fn follow_side(&mut self, size: Size, x: f32, at: f64, from: f64) {
        let grid = self.grid(size.area());
        let [left, right] = edge_scroll::speeds(x - grid.x, grid.w);
        // The side of a fitted view is the part's last step, where fills are put. So the view
        // goes on past the end only once the pointer is past it.
        let length = self.length as f64;
        let on = self.across.visible().end < length - 0.5 || at >= length;
        self.side_speed = if left > 0.0 && at < from && self.across.visible().start > 0.0 {
            -left
        } else if right > 0.0 && at > from && on {
            right
        } else {
            0.0
        };
    }

    /// Scrolls for a note or a hit that is held near a side. Returns whether the view moved.
    pub(super) fn scroll_side(&mut self, size: Size, now: Instant) -> bool {
        let speed = self.side_speed;
        if speed == 0.0 {
            self.side_scrolled_at = None;
            return false;
        }
        let points = speed * edge_scroll::step(&mut self.side_scrolled_at, now);
        if !self.across.scroll_by(points) {
            // At the end of the part, there can be more to see past it.
            if points <= 0.0 {
                return points == 0.0;
            }
            self.see_past_end();
            if !self.across.scroll_by(points) {
                return false;
            }
        }
        // Or the next frame would take the view back to the playhead.
        self.following = false;
        match &self.drag {
            Some(drag) => self.drag_to(size, drag.point),
            None => self.drag_steps(size, self.pointer),
        }
        true
    }

    /// A drag is over, so the next one says what it does afresh. One that was given up takes
    /// its words away.
    pub(super) fn end_growth(&mut self, given_up: bool) {
        self.side_speed = 0.0;
        if self.growth_label.take().is_some() && given_up {
            self.message = Some(String::new());
        }
    }

    /// Says what a drag does to the part's length, with the pointer this far along, and
    /// makes room to see where it is going.
    pub(super) fn follow_growth(&mut self, at: f64, end: i64) {
        let past = at >= self.length as f64;
        let next = self.growth.is_some_and(|growth| growth.next);
        let label = match self.growing_to() {
            _ if past && next && at >= self.reach() as f64 => Some(NEXT_PART.into()),
            Some(length) => Some(format!("Part grows to {}.", part_length::words(length))),
            None if past && self.repeats => Some(REPEATS.into()),
            None => None,
        };
        if label != self.growth_label {
            // An empty one takes the last away.
            self.message = Some(label.clone().unwrap_or_default());
            self.growth_label = label;
        }
        if past && self.reach() > self.length {
            let content = (end.max(self.length) + bar_start(1)).min(self.reach());
            let scale = self.across.scale();
            self.across.set_content(content as f64);
            self.across.set_scale(scale);
        }
    }

    /// The new end of the part, as a faint line while a drag would make it longer.
    pub(super) fn paint_growth(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        if let Some(length) = self.growing_to() {
            let x = self.x(grid, length);
            let line = Rect::new(x - END_POLE / 2.0, grid.y, END_POLE, grid.h);
            scene.fill(line, 0.0, theme.accent().with_opacity(0.5));
        }
    }
}
