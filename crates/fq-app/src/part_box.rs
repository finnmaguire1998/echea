//! The box that asks for a part's name. It covers the window, and nothing behind it hears
//! of anything.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    tree::{Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Widget},
};

use crate::song_area::draw_text;

const WIDTH: f32 = 320.0;
const HEIGHT: f32 = 156.0;
const MARGIN: f32 = 16.0;
const EDGE: f32 = 16.0;
const GAP: f32 = 12.0;

/// What the name is for, which the heading and the button say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Keep,
    Rename,
}

/// Its children are the field, the button that does it and Cancel.
///
/// It sends [`Action::Closed`] on Escape.
pub struct PartBox {
    purpose: Purpose,
    card: Rect,
    heading: Option<TextLayout>,
}

impl Default for PartBox {
    fn default() -> Self {
        Self {
            purpose: Purpose::Keep,
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            heading: None,
        }
    }
}

impl PartBox {
    pub fn ask(&mut self, purpose: Purpose) {
        self.purpose = purpose;
        self.heading = None;
    }
}

impl Widget for PartBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let w = WIDTH.min(max.w - 2.0 * MARGIN).max(0.0);
        let h = HEIGHT.min(max.h - 2.0 * MARGIN).max(0.0);
        self.card = Rect::new((max.w - w) / 2.0, (max.h - h) / 2.0, w, h);
        let words = match self.purpose {
            Purpose::Keep => "Keep this part",
            Purpose::Rename => "Rename the part",
        };
        self.heading
            .get_or_insert_with(|| ctx.text.layout(words, look::TEXT, None));
        if let [field, confirm, cancel] = ctx.children()[..] {
            let inside = w - 2.0 * EDGE;
            let x = self.card.x + EDGE;
            ctx.layout_child(field, Size::new(inside, f32::INFINITY));
            ctx.place_child(field, x, self.card.y + 40.0);
            let foot = self.card.y + h - EDGE - look::CONTROL_HEIGHT;
            let half = (inside - GAP) / 2.0;
            let size = Size::new(half, look::CONTROL_HEIGHT);
            ctx.layout_child(confirm, size);
            ctx.place_child(confirm, x + half + GAP, foot);
            ctx.layout_child(cancel, size);
            ctx.place_child(cancel, x, foot);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Closed),
            // The keyboard stays in the field.
            Event::KeyDown { key: Key::Tab, .. } => {}
            Event::PointerDown { .. }
            | Event::PointerUp { .. }
            | Event::PointerMove { .. }
            | Event::SecondaryDown { .. }
            | Event::Scroll { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let all = ctx.rect();
        scene.fill(all, 0.0, Color([0.0, 0.0, 0.0, 0.45]));
        let card = Rect::new(
            all.x + self.card.x,
            all.y + self.card.y,
            self.card.w,
            self.card.h,
        );
        scene.push(Primitive::Quad {
            rect: card,
            radius: look::RADIUS,
            fill: theme.panel(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        if let Some(heading) = &self.heading {
            let area = Rect::new(
                card.x + EDGE,
                card.y + EDGE,
                heading.width(),
                heading.height(),
            );
            draw_text(scene, heading, area, theme.text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Name of the part");
    }
}
