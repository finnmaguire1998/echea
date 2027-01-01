//! A line of text showing the last thing that happened.

use fq_gfx::{Color, Primitive, Scene, TextLayout, TextStyle};
use fq_ui::tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, Size, Widget};

const STYLE: TextStyle = TextStyle {
    size: 13.0,
    weight: 400.0,
};

pub struct Status {
    text: String,
    shaped: Option<TextLayout>,
}

impl Status {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.into(),
            shaped: None,
        }
    }

    pub fn set(&mut self, text: String) {
        self.text = text;
        self.shaped = None;
    }
}

impl Widget for Status {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let shaped = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(&self.text, STYLE, Some(max.w)));
        Size::new(max.w, shaped.height().min(max.h))
    }

    fn event(&mut self, _: &mut EventCtx, _: &Event) -> Handled {
        Handled::No
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if let Some(layout) = &self.shaped {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [ctx.rect().x, ctx.rect().y],
                color: Color::hex(0x9AA0AA),
            });
        }
    }

    fn access(&self, node: &mut fq_ui::accesskit::Node) {
        node.set_role(fq_ui::accesskit::Role::Label);
        node.set_value(self.text.as_str());
    }
}
