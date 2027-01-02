//! A line with points that can be moved, added and taken away, by mouse or by keyboard.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    graph::{self, Drawing},
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

use crate::reshape::curves::Points;

const HEIGHT: f32 = 100.0;
/// Room for the words below.
const WORDS: f32 = 20.0;
const POINT: f32 = 10.0;
/// How far from its middle a point can be grabbed.
const REACH: f32 = 12.0;
/// How far an arrow key moves a point, and with Shift.
const STEP: f32 = 0.05;
const FINE: f32 = 0.01;

/// Shows the points that it was last given, and asks for changes. It never changes them
/// itself.
pub struct Picture {
    name: &'static str,
    /// What the heights mean, from the bottom to the top.
    words: fn(f32) -> String,
    /// A line across, such as for 1 times, from where the drawn line then starts.
    start: Option<f32>,
    points: Vec<[f32; 2]>,
    /// The point that the keyboard moves.
    pub chosen: usize,
    dragged: bool,
    shaped: Option<(String, TextLayout)>,
}

impl Picture {
    /// The speed of Bend time, whose line starts at 1 times.
    pub fn speeds() -> Self {
        let words = |y: f32| format!("{:.2} times as fast", (y * 4.0 - 2.0).exp2());
        Self::new("Speed", words, Some(0.5))
    }

    /// The loudness of Shape loudness.
    pub fn loudnesses() -> Self {
        let words = |y: f32| format!("{:.0}% of the way to Loudest", y * 100.0);
        Self::new("Loudness shape", words, None)
    }

    /// Your own shape of Follow a shape.
    pub fn outline() -> Self {
        let words = |y: f32| format!("{:.0}% of the way to Highest note", y * 100.0);
        Self::new("Your shape", words, None)
    }

    fn new(name: &'static str, words: fn(f32) -> String, start: Option<f32>) -> Self {
        Self {
            name,
            words,
            start,
            points: Vec::new(),
            chosen: 0,
            dragged: false,
            shaped: None,
        }
    }

    pub fn show(&mut self, points: Points) {
        let part = |v: u16| f32::from(v) / 1000.0;
        let places = points.places().iter();
        self.points = places.map(|&[x, y]| [part(x), part(y)]).collect();
        self.chosen = self.chosen.min(self.points.len().saturating_sub(1));
    }

    fn value_words(&self) -> String {
        let point = self.points.get(self.chosen);
        point.map_or_else(String::new, |point| (self.words)(point[1]))
    }

    /// Where the line is drawn, which leaves room for a whole point at each edge.
    fn inner(area: Rect) -> Rect {
        let edge = POINT / 2.0;
        Rect::new(
            area.x + edge,
            area.y + edge,
            (area.w - 2.0 * edge).max(0.0),
            (area.h - WORDS - 2.0 * edge).max(0.0),
        )
    }

    fn on_screen(area: Rect, [x, y]: [f32; 2]) -> [f32; 2] {
        let inner = Self::inner(area);
        [inner.x + x * inner.w, inner.y + (1.0 - y) * inner.h]
    }

    /// Where a place on the screen is in the picture.
    fn in_picture(area: Rect, [x, y]: [f32; 2]) -> [f32; 2] {
        let inner = Self::inner(area);
        let part = |v: f32, size: f32| (v / size.max(1.0)).clamp(0.0, 1.0);
        [part(x - inner.x, inner.w), 1.0 - part(y - inner.y, inner.h)]
    }

    fn nearest(&self, size: Size, place: [f32; 2]) -> Option<usize> {
        let area = size.area();
        let points = self.points.iter().map(|p| Self::on_screen(area, *p));
        graph::nearest(points, place, REACH)
    }

    /// Moves a point, without passing the points beside it.
    fn move_to(&self, i: usize, [x, y]: [f32; 2], ctx: &mut EventCtx) {
        let left = i.checked_sub(1).and_then(|i| self.points.get(i));
        let right = self.points.get(i + 1);
        let x = x.max(left.map_or(0.0, |p| p[0]));
        let x = x.min(right.map_or(1.0, |p| p[0]));
        ctx.emit(Action::PointMoved(i, [x, y.clamp(0.0, 1.0)]));
    }

    /// Asks for a point, and lets the keyboard have it once it is there.
    fn add(&mut self, at: [f32; 2], ctx: &mut EventCtx) {
        self.chosen = self.points.partition_point(|other| other[0] <= at[0]);
        ctx.emit(Action::PointAdded(at));
    }

    /// Halfway to the next point, or to the end.
    fn beside_chosen(&self) -> [f32; 2] {
        let from = self.points.get(self.chosen).copied();
        let from = from.unwrap_or([0.5, 0.5]);
        let to = self.points.get(self.chosen + 1).copied();
        let to = to.unwrap_or(if from[0] < 1.0 {
            [1.0, from[1]]
        } else {
            let before = self.chosen.checked_sub(1).and_then(|i| self.points.get(i));
            before.copied().unwrap_or([0.0, from[1]])
        });
        [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0]
    }
}

impl Widget for Picture {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let words = self.value_words();
        if self.shaped.as_ref().is_none_or(|(old, _)| *old != words) {
            let shaped = ctx.text.layout(&words, look::SMALL_TEXT, None);
            self.shaped = Some((words, shaped));
        }
        Size::new(max.w, HEIGHT + WORDS)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let size = ctx.size();
        let area = size.area();
        match *event {
            Event::PointerDown { point, clicks, .. } => {
                ctx.request_focus();
                match self.nearest(size, point) {
                    Some(i) if clicks == 2 => {
                        self.dragged = false;
                        ctx.emit(Action::PointReset(i));
                    }
                    Some(i) => (self.chosen, self.dragged) = (i, true),
                    None if clicks == 2 => self.add(Self::in_picture(area, point), ctx),
                    None => {}
                }
                ctx.redraw();
            }
            Event::PointerMove { point } if self.dragged => {
                self.move_to(self.chosen, Self::in_picture(area, point), ctx);
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.dragged => {
                self.dragged = false;
                ctx.redraw();
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let Some(&[x, y]) = self.points.get(self.chosen) else {
                    return Handled::No;
                };
                let step = if modifiers.shift { FINE } else { STEP };
                match key {
                    Key::Left if modifiers.word => self.chosen = self.chosen.saturating_sub(1),
                    Key::Right if modifiers.word => {
                        self.chosen = (self.chosen + 1).min(self.points.len() - 1);
                    }
                    Key::Left => self.move_to(self.chosen, [x - step, y], ctx),
                    Key::Right => self.move_to(self.chosen, [x + step, y], ctx),
                    Key::Up => self.move_to(self.chosen, [x, y + step], ctx),
                    Key::Down => self.move_to(self.chosen, [x, y - step], ctx),
                    Key::Character('+' | '=') => self.add(self.beside_chosen(), ctx),
                    Key::Delete | Key::Backspace => ctx.emit(Action::PointReset(self.chosen)),
                    _ => return Handled::No,
                }
                ctx.redraw();
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.dragged {
            PointerShape::Grabbing
        } else if self.nearest(at.size, at.point).is_some() {
            PointerShape::Grab
        } else {
            PointerShape::Usual
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let boxed = Rect::new(area.x, area.y, area.w, (area.h - WORDS).max(0.0));
        scene.fill(boxed, 4.0, theme.control());
        let inner = Self::inner(area);
        if let Some(height) = self.start {
            let [_, y] = Self::on_screen(area, [0.0, height]);
            scene.fill(Rect::new(inner.x, y, inner.w, 1.0), 0.0, theme.field_edge());
        }
        // Level before the first point and after the last.
        let first = self.points.first().copied();
        let from = self.start.map(|height| [0.0, height]);
        let from = from.or(first.map(|[_, y]| [0.0, y]));
        let to = self.points.last().map(|&[_, y]| [1.0, y]);
        let from = from.filter(|_| first.is_none_or(|[x, _]| x > 0.0));
        let line = from
            .into_iter()
            .chain(self.points.iter().copied())
            .chain(to);
        let drawing = Drawing::Line(line.collect());
        let fill = theme.accent().with_opacity(0.2);
        graph::draw(scene, &drawing, inner, theme.accent(), fill);
        for (i, point) in self.points.iter().enumerate() {
            let [x, y] = Self::on_screen(area, *point);
            let chosen = i == self.chosen;
            let quad = Rect::new(x - POINT / 2.0, y - POINT / 2.0, POINT, POINT);
            scene.push(Primitive::Quad {
                rect: quad,
                radius: POINT / 2.0,
                fill: if chosen {
                    theme.accent()
                } else {
                    theme.control()
                },
                border: 2.0,
                border_color: theme.accent(),
            });
            if chosen && ctx.shows_ring() {
                look::ring(scene, theme, quad, POINT / 2.0);
            }
        }
        if let Some((_, words)) = &self.shaped {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [area.x, boxed.y + boxed.h + (WORDS - words.height()) / 2.0],
                color: theme.faint_text(),
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label(self.name);
        node.set_value(self.value_words());
        node.add_action(accesskit::Action::Focus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_can_be_picked_up() {
        let mut picture = Picture::speeds();
        picture.points = vec![[0.0, 0.5], [1.0, 0.5]];
        let size = Size::new(176.0, HEIGHT + WORDS);
        let area = size.area();
        let shape = |picture: &Picture, point| {
            picture.pointer_shape(Pointing {
                size,
                point,
                popup: None,
            })
        };
        let point = Picture::on_screen(area, [0.0, 0.5]);
        let empty = Picture::on_screen(area, [0.5, 0.5]);
        assert_eq!(shape(&picture, point), PointerShape::Grab);
        assert_eq!(shape(&picture, empty), PointerShape::Usual);
        picture.dragged = true;
        assert_eq!(shape(&picture, empty), PointerShape::Grabbing);
    }
}
