//! A box for each part of a split note, to switch it on or off, or to make it long.

use fq_gfx::{Primitive, Rect, Scene};
use fq_ui::{
    accesskit, look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

use crate::reshape::patterns::BOXES;

const IN_A_ROW: u32 = 8;
const GAP: f32 = 4.0;
const HEIGHT: f32 = 22.0;

/// Sends [`Action::Chosen`] with a box's place to switch it, and with that place plus
/// [`BOXES`] to make it long or not. It never changes itself.
#[derive(Default)]
pub struct Boxes {
    count: u32,
    on: u16,
    long: u16,
    /// The box that the keyboard is on.
    pub at: u32,
}

impl Boxes {
    pub fn show(&mut self, count: u32, on: u16, long: u16) {
        (self.count, self.on, self.long) = (count, on, long);
        self.at = self.at.min(count.saturating_sub(1));
    }

    fn rect(width: f32, i: u32) -> Rect {
        let across = (width - GAP * (IN_A_ROW - 1) as f32) / IN_A_ROW as f32;
        Rect::new(
            (i % IN_A_ROW) as f32 * (across + GAP),
            (i / IN_A_ROW) as f32 * (HEIGHT + GAP),
            across,
            HEIGHT,
        )
    }

    fn under(&self, width: f32, point: [f32; 2]) -> Option<u32> {
        (0..self.count).find(|i| Self::rect(width, *i).contains(point))
    }

    fn is_long(&self, i: u32) -> bool {
        self.long >> i & 1 == 1
    }
}

impl Widget for Boxes {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let rows = self.count.div_ceil(IN_A_ROW).max(1);
        Size::new(max.w, rows as f32 * (HEIGHT + GAP) - GAP)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let toggle = |i: u32, long: bool| {
            let place = if long { i + BOXES } else { i };
            Action::Chosen(place as usize)
        };
        match *event {
            Event::PointerDown {
                point, modifiers, ..
            } => {
                ctx.request_focus();
                if let Some(i) = self.under(ctx.size().w, point) {
                    self.at = i;
                    ctx.emit(toggle(i, modifiers.word));
                }
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                match key {
                    Key::Left => self.at = self.at.saturating_sub(1),
                    Key::Right => self.at = (self.at + 1).min(self.count.saturating_sub(1)),
                    Key::Space | Key::Enter => ctx.emit(toggle(self.at, false)),
                    Key::Up if !self.is_long(self.at) => ctx.emit(toggle(self.at, true)),
                    Key::Down if self.is_long(self.at) => ctx.emit(toggle(self.at, true)),
                    Key::Up | Key::Down => {}
                    _ => return Handled::No,
                }
                ctx.redraw();
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.under(at.size.w, at.point).is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        for i in 0..self.count {
            let r = Self::rect(area.w, i);
            let r = Rect::new(area.x + r.x, area.y + r.y, r.w, r.h);
            let on = self.on >> i & 1 == 1;
            let fill = if on { theme.accent() } else { theme.control() };
            scene.fill(r, 3.0, fill);
            // A long part has a line along its foot.
            if self.is_long(i) {
                let line = Rect::new(r.x + 3.0, r.y + r.h - 6.0, r.w - 6.0, 3.0);
                scene.push(Primitive::Quad {
                    rect: line,
                    radius: 1.5,
                    fill: theme.text(),
                    border: 0.0,
                    border_color: theme.text(),
                });
            }
            if i == self.at && ctx.shows_ring() {
                look::ring(scene, theme, r, 3.0);
            }
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Parts to play");
        node.add_action(accesskit::Action::Focus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_a_hand_and_the_gap_between_boxes_the_arrow() {
        let mut boxes = Boxes::default();
        boxes.show(4, 0, 0);
        let size = Size::new(176.0, HEIGHT);
        let shape = |point| {
            boxes.pointer_shape(Pointing {
                size,
                point,
                popup: None,
            })
        };
        let first = Boxes::rect(size.w, 0);
        assert_eq!(shape([first.w / 2.0, first.h / 2.0]), PointerShape::Hand);
        assert_eq!(
            shape([first.w + GAP / 2.0, first.h / 2.0]),
            PointerShape::Usual
        );
    }
}
