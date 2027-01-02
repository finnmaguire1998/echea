//! Drawing a shape on the grid, for Follow a shape.

use super::*;
use crate::reshape::follow::Drawn;

/// While the tool waits for a drawing, a drag on the grid draws one.
#[derive(Default)]
pub struct ShapeDraw {
    wanted: bool,
    /// The drag that is going on.
    path: Option<Vec<Drawn>>,
    /// One that has ended, until it is taken.
    done: Option<Vec<Drawn>>,
}

impl PianoRoll {
    pub fn want_shape(&mut self, wanted: bool) {
        self.shape.wanted = wanted;
        if !wanted {
            self.shape.path = None;
        }
    }

    pub fn take_shape(&mut self) -> Option<Vec<Drawn>> {
        self.shape.done.take()
    }

    /// A time and a pitch under the pointer, with its part of a row.
    fn drawn_at(&self, size: Size, point: [f32; 2]) -> Option<Drawn> {
        let grid = self.grid(size.area());
        let within = [
            point[0].clamp(grid.x, grid.x + grid.w),
            point[1].clamp(grid.y, grid.y + grid.h - 1.0),
        ];
        let (row, tick) = self.place(size, within);
        let place = self.down.visible().start + f64::from(within[1] - grid.y) / self.down.scale();
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        // The middle of a row is its pitch.
        let part = 0.5 - (place - place.floor());
        Some((tick.round() as i64, f64::from(pitch) + part))
    }

    /// Takes the events of a drawing. `None` for those that are not about one.
    pub(super) fn shape_event(&mut self, size: Size, event: &Event) -> Option<Handled> {
        match *event {
            Event::PointerDown { point, .. }
                if self.shape.wanted && self.grid(size.area()).contains(point) =>
            {
                self.shape.path = Some(self.drawn_at(size, point).into_iter().collect());
            }
            Event::PointerMove { point } if self.shape.path.is_some() => {
                let at = self.drawn_at(size, point);
                self.shape.path.as_mut()?.extend(at);
            }
            Event::PointerUp { .. } if self.shape.path.is_some() => {
                // A click alone draws nothing.
                let path = self.shape.path.take()?;
                let moved = path.iter().any(|(tick, _)| *tick != path[0].0);
                self.shape.done = moved.then_some(path);
            }
            Event::PointerCancel if self.shape.path.is_some() => self.shape.path = None,
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.shape.path.is_some() => self.shape.path = None,
            _ => return None,
        }
        Some(Handled::Yes)
    }

    /// The line while it is drawn.
    pub(super) fn paint_shape(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        let Some(path) = &self.shape.path else {
            return;
        };
        let top = self.down.visible().start;
        let at = |(tick, pitch): Drawn| {
            let row = self.rows.row(pitch.round() as u8).unwrap_or(0) as f64;
            let row = row + 0.5 - (pitch - pitch.round());
            let y = grid.y + ((row - top) * self.down.scale()) as f32;
            [self.x(grid, tick), y]
        };
        let points: Vec<_> = path.iter().map(|drawn| at(*drawn)).collect();
        for pair in points.windows(2) {
            paint_line(pair[0], pair[1], 2.0, theme.accent(), scene);
        }
    }
}

/// A straight line, made of small pieces from side to side.
pub(super) fn paint_line(from: [f32; 2], to: [f32; 2], wide: f32, color: Color, scene: &mut Scene) {
    const STEP: f32 = 2.0;
    let [left, right] = if from[0] <= to[0] {
        [from, to]
    } else {
        [to, from]
    };
    let width = right[0] - left[0];
    if width < STEP {
        let top = left[1].min(right[1]);
        let tall = (left[1] - right[1]).abs() + wide;
        scene.fill(Rect::new(left[0], top - wide / 2.0, wide, tall), 0.0, color);
        return;
    }
    let y = |x: f32| left[1] + (right[1] - left[1]) * (x - left[0]) / width;
    let mut x = left[0];
    while x < right[0] {
        let next = (x + STEP).min(right[0]);
        let (a, b) = (y(x), y(next));
        let top = a.min(b) - wide / 2.0;
        scene.fill(
            Rect::new(x, top, next - x, (a - b).abs() + wide),
            0.0,
            color,
        );
        x = next;
    }
}
