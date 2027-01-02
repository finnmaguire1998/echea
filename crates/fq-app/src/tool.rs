//! A button of the Sound tab that is part of something larger, so it has no box of its own
//! until the pointer is over it.

use fq_gfx::{Color, Primitive, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    help::Help,
    look,
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};

/// At each side of a word.
const PADDING: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// ‹
    Before,
    /// ›
    After,
    /// ▷
    Hear,
    /// Its label.
    Word,
}

pub struct Tool {
    face: Face,
    label: String,
    /// Why it does nothing now, if so.
    refusal: Option<&'static str>,
    /// Knows when it is pressed.
    button: Button,
    shaped: Option<TextLayout>,
}

impl Tool {
    pub fn new(face: Face, label: impl Into<String>) -> Self {
        let label = label.into();
        Self {
            face,
            button: Button::new(label.as_str()),
            label,
            refusal: None,
            shaped: None,
        }
    }

    /// Makes it faint and say why it does nothing now, or puts it back. Returns whether that is a
    /// change.
    pub fn refuse(&mut self, why: Option<&'static str>) -> bool {
        std::mem::replace(&mut self.refusal, why) != why
    }

    fn has_words(&self) -> bool {
        self.face == Face::Word
    }
}

impl Widget for Tool {
    /// A word is as wide as it needs. A picture takes all the room.
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if !self.has_words() {
            return max;
        }
        let shaped = self
            .shaped
            .get_or_insert_with(|| ctx.text.layout(&self.label, look::STRONG_TEXT, None));
        Size::new((shaped.width() + 2.0 * PADDING).min(max.w), max.h)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let hovered = ctx.hovered() && self.refusal.is_none();
        let pressed = self.button.pressed(ctx);
        if hovered || pressed > 0.0 && self.refusal.is_none() {
            let fill = theme
                .control_hovered()
                .mix(theme.control_pressed(), pressed);
            scene.fill(area, look::RADIUS, fill);
        }
        let bright = hovered || self.face == Face::Word && self.refusal.is_none();
        let color = if bright {
            theme.text()
        } else {
            theme.faint_text()
        };
        let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        match self.face {
            Face::Before => join(
                scene,
                middle,
                &[[2.0, -4.0], [-2.0, 0.0], [2.0, 4.0]],
                color,
            ),
            Face::After => join(
                scene,
                middle,
                &[[-2.0, -4.0], [2.0, 0.0], [-2.0, 4.0]],
                color,
            ),
            Face::Hear => {
                let corners = [[-3.0, -4.5], [4.5, 0.0], [-3.0, 4.5], [-3.0, -4.5]];
                join(scene, middle, &corners, color);
            }
            Face::Word => {
                if let Some(text) = &self.shaped {
                    scene.push(Primitive::Text {
                        layout: text.clone(),
                        origin: [
                            middle[0] - text.width() / 2.0,
                            middle[1] - text.height() / 2.0,
                        ],
                        color,
                    });
                }
            }
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn help(&self) -> Option<Help> {
        let name = match self.refusal {
            Some(why) => why.to_owned(),
            None if self.has_words() => return None,
            None => self.label.clone(),
        };
        Some(Help {
            name,
            ..Help::default()
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        self.button.pointer_shape(at)
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}

/// Lines from each point to the next, measured from `middle`.
fn join(scene: &mut Scene, [x, y]: [f32; 2], points: &[[f32; 2]], color: Color) {
    for ends in points.windows(2) {
        let [from, to] = [ends[0], ends[1]].map(|[right, down]| [x + right, y + down]);
        scene.push(Primitive::Line {
            from,
            to,
            width: 1.25,
            color,
        });
    }
}
