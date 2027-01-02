//! The small box above everything that a value is typed into, for a control with no room
//! to type in, such as a slider or a fader.

use fq_gfx::{Primitive, Scene, TextLayout};

use crate::{
    look,
    menu::raised,
    tree::{Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx},
};

/// Around the words.
const INSET: f32 = 10.0;
const LINE_GAP: f32 = 4.0;
/// No narrower than this, so that there is room to type.
const LEAST_WIDTH: f32 = 96.0;
/// A value that is longer than this is not one.
const LONGEST: usize = 12;

/// What an event did.
pub(crate) enum Typed {
    /// Typing carries on.
    Carry(Handled),
    /// It was given up.
    Close,
    /// Use what was typed. The box stays until [`ValueBox::refuse`] or it is dropped.
    Apply(String),
}

pub(crate) struct ValueBox {
    text: String,
    /// All of it is selected, so that typing takes its place.
    highlighted: bool,
    error: Option<String>,
    shaped: Option<(TextLayout, Option<TextLayout>)>,
}

impl ValueBox {
    pub(crate) fn new(shown: String) -> Self {
        Self {
            text: shown,
            highlighted: true,
            error: None,
            shaped: None,
        }
    }

    /// Nothing has been typed yet.
    pub(crate) fn is_untouched(&self) -> bool {
        self.highlighted
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Says why what was typed cannot be used.
    pub(crate) fn refuse(&mut self, why: String) {
        (self.error, self.shaped) = (Some(why), None);
    }

    /// Opens the box. Call it in every layout while typing.
    pub(crate) fn layout(&mut self, ctx: &mut LayoutCtx) {
        let (value, error) = self.shaped.get_or_insert_with(|| {
            let value = if self.highlighted {
                self.text.clone()
            } else {
                format!("{}|", self.text)
            };
            let value = ctx.text.layout(&value, look::TEXT, None);
            let error = self.error.as_deref();
            let error = error.map(|why| ctx.text.layout(why, look::SMALL_TEXT, None));
            (value, error)
        });
        let below = error.as_ref().map_or(0.0, |e| e.height() + LINE_GAP);
        let wide = value
            .width()
            .max(error.as_ref().map_or(0.0, TextLayout::width));
        let size = crate::tree::Size::new(
            (wide + 2.0 * INSET).ceil().max(LEAST_WIDTH),
            (value.height() + below + 2.0 * INSET).ceil(),
        );
        ctx.open_popup(size);
    }

    pub(crate) fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Typed {
        match *event {
            Event::Text(ref text) => {
                if std::mem::take(&mut self.highlighted) {
                    self.text.clear();
                }
                let room = LONGEST.saturating_sub(self.text.chars().count());
                let letters = text.chars().filter(|c| !c.is_control()).take(room);
                self.text.extend(letters);
                self.changed(ctx);
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => match key {
                Key::Enter => return Typed::Apply(self.text.clone()),
                Key::Escape => return Typed::Close,
                Key::Backspace => {
                    if std::mem::take(&mut self.highlighted) {
                        self.text.clear();
                    }
                    self.text.pop();
                    self.changed(ctx);
                }
                Key::Tab => return Typed::Carry(Handled::No),
                // The other keys are letters, which arrive as text.
                _ => {}
            },
            // A press elsewhere uses what was typed, and one in the box does nothing.
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                if !ctx.popup().is_some_and(|area| area.contains(point)) {
                    return Typed::Apply(self.text.clone());
                }
            }
            Event::FocusLost => return Typed::Apply(self.text.clone()),
            _ => {}
        }
        Typed::Carry(Handled::Yes)
    }

    fn changed(&mut self, ctx: &mut EventCtx) {
        (self.error, self.shaped) = (None, None);
        ctx.redraw();
    }

    pub(crate) fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        raised(scene, theme, rect);
        let Some((value, error)) = &self.shaped else {
            return;
        };
        let mut line = |layout: &TextLayout, y: f32, color| {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [rect.x + INSET, y],
                color,
            });
        };
        line(value, rect.y + INSET, theme.text());
        if let Some(error) = error {
            let y = rect.y + INSET + value.height() + LINE_GAP;
            line(error, y, theme.faint_text());
        }
    }
}
