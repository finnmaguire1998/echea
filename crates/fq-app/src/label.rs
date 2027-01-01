//! A line of plain text.

use fq_gfx::{Color, Primitive, Scene, TextLayout, TextStyle};
use fq_ui::{
    accesskit,
    look::{self, Theme},
    tree::{LayoutCtx, PaintCtx, Size, Widget},
};

pub struct Label {
    text: String,
    style: TextStyle,
    color: fn(Theme) -> Color,
    faint: bool,
    shaped: Option<TextLayout>,
}

impl Label {
    /// A hint or a message.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            style: look::SMALL_TEXT,
            color: Theme::faint_text,
            faint: false,
            shaped: None,
        }
    }

    /// The name of a group. The same size as a hint, but in the main text colour.
    pub fn heading(text: impl Into<String>) -> Self {
        Self {
            color: Theme::text,
            ..Self::new(text)
        }
    }

    /// A value that people look for, such as the name of an instrument.
    pub fn value(text: impl Into<String>) -> Self {
        Self {
            style: look::STRONG_TEXT,
            color: Theme::text,
            ..Self::new(text)
        }
    }

    /// Where the song is.
    pub fn position(text: impl Into<String>) -> Self {
        Self {
            style: look::POSITION_TEXT,
            ..Self::value(text)
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Makes a name look faint, because what it names is off. Returns whether that is a change.
    pub fn set_faint(&mut self, faint: bool) -> bool {
        std::mem::replace(&mut self.faint, faint) != faint
    }

    /// Returns whether the text is different.
    pub fn set(&mut self, text: &str) -> bool {
        let changed = self.text != text;
        if changed {
            self.text = text.into();
            self.shaped = None;
        }
        changed
    }
}

impl Widget for Label {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let shaped = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(&self.text, self.style, None));
        // Without a limit, it is as wide as its words.
        let width = if max.w.is_finite() {
            max.w
        } else {
            shaped.width()
        };
        Size::new(width, shaped.height().min(max.h))
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if let Some(layout) = &self.shaped {
            scene.push_clip(ctx.rect());
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [ctx.rect().x, ctx.rect().y],
                color: if self.faint {
                    ctx.theme().faint_text()
                } else {
                    (self.color)(ctx.theme())
                },
            });
            scene.pop_clip();
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_value(self.text.as_str());
    }
}
