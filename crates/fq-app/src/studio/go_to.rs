//! Where the song is, in the top bar. A click turns it into a box for where to go.

use std::borrow::Cow;

use fq_gfx::{Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_ui::{
    accesskit,
    help::Help,
    look,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, Services, Size,
        Widget, WidgetId,
    },
};

use super::*;
use crate::go_to;

/// How far the box behind the words reaches past them.
const AROUND: f32 = 4.0;

/// Holds the position, or the field while a place is being typed. Sends
/// [`Action::Pressed`] to open the field, or on Escape to close it.
pub struct Position {
    text: String,
    shaped: Option<TextLayout>,
    /// What its help says.
    about: String,
    typing: bool,
    /// The mouse button is down.
    pressed: bool,
}

impl Position {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            shaped: None,
            about: String::new(),
            typing: false,
            pressed: false,
        }
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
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

    /// Says how long the song is, in its help. Returns whether that is a change.
    pub fn set_length(&mut self, length: &str) -> bool {
        let about = format!(
            "Click, then type a bar such as 17 or 17.3.2, or a time such as 1:05. The song \
             lasts {length}."
        );
        let changed = self.about != about;
        self.about = about;
        changed
    }
}

impl Widget for Position {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let size = Size::new(max.w, look::CONTROL_HEIGHT.min(max.h));
        self.shaped
            .get_or_insert_with(|| ctx.text.layout(&self.text, look::POSITION_TEXT, None));
        if !self.typing {
            ctx.accept_focus();
        } else if let [field] = ctx.children()[..] {
            let field_size = ctx.layout_child(field, size);
            ctx.place_child(field, 0.0, (size.h - field_size.h) / 2.0);
        }
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.typing {
            // What the field does not use.
            let escape = matches!(
                event,
                Event::KeyDown {
                    key: Key::Escape,
                    ..
                }
            );
            if escape {
                ctx.emit(Action::Pressed);
                return Handled::Yes;
            }
            return Handled::No;
        }
        match *event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                self.pressed = true;
                ctx.redraw();
            }
            Event::PointerUp { point } => {
                if std::mem::take(&mut self.pressed) && ctx.contains(point) {
                    ctx.emit(Action::Pressed);
                }
                ctx.redraw();
            }
            Event::PointerCancel => {
                self.pressed = false;
                ctx.redraw();
            }
            Event::KeyDown {
                key: Key::Enter | Key::Space,
                modifiers,
                repeat,
            } if !modifiers.command => {
                if !repeat {
                    ctx.emit(Action::Pressed);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if self.typing {
            return;
        }
        let theme = ctx.theme();
        let rect = ctx.rect();
        let around = Rect::new(rect.x - AROUND, rect.y, rect.w + 2.0 * AROUND, rect.h);
        if ctx.hovered() || self.pressed {
            scene.fill(around, look::RADIUS, theme.control_hovered());
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, around, look::RADIUS);
        }
        if let Some(layout) = &self.shaped {
            scene.push_clip(rect);
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [rect.x, rect.y + (rect.h - layout.height()) / 2.0],
                color: theme.text(),
            });
            scene.pop_clip();
        }
    }

    fn help(&self) -> Option<Help> {
        (!self.typing).then(|| Help {
            name: "Go to a bar".into(),
            about: Cow::Owned(self.about.clone()),
            ..Help::default()
        })
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label("Go to a bar");
        node.set_value(self.text.as_str());
    }
}

/// A place is being typed.
pub struct Going {
    /// What the field held when it opened.
    shown: String,
    /// Whether the field has had the keyboard yet.
    focused: bool,
}

impl<O: Output> Studio<O> {
    /// Puts a field in the position's place, with the position in it, all chosen.
    pub(super) fn start_going(&mut self, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        self.finish_typing_length(true);
        let shown = position_text(Some(self.shown_place()));
        self.position().typing = true;
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let field = self.ids.position_field;
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(&shown, ctx);
                let all = Event::KeyDown {
                    key: Key::Character('a'),
                    modifiers: Modifiers {
                        command: true,
                        ..Modifiers::default()
                    },
                    repeat: false,
                };
                let _ = field.event(ctx, &all);
            });
        self.tracks.to_focus = Some(field);
        self.going = Some(Going {
            shown,
            focused: false,
        });
    }

    /// Where the song is, or where it would start.
    pub(super) fn shown_place(&self) -> i64 {
        let cursor = self.tracks.list.timeline().cursor();
        self.sound.position().unwrap_or(cursor)
    }

    pub(super) fn position(&mut self) -> &mut Position {
        let position = self.tree.get_mut(self.ids.position);
        position.expect("this widget is the position")
    }

    /// Puts the position back, and goes to what was typed if `go`.
    fn finish_going(&mut self, go: bool) {
        let Some(going) = self.going.take() else {
            return;
        };
        self.position().typing = false;
        if !go {
            return;
        }
        let field = self.tree.get::<TextField>(self.ids.position_field);
        let typed = field.expect("this widget is a field").text().trim();
        // Return alone must not take a playing song back to where the box opened.
        if typed.is_empty() || typed == going.shown {
            return;
        }
        match go_to::read(typed, self.song().tempo()) {
            Ok(at) => {
                let carries_on =
                    self.is_playing() && self.sound.count_left().is_none() && !self.plays_from(at);
                self.move_cursor(at);
                // With a bar after it, so that the cursor is not at the very edge.
                self.tracks.list.timeline().reveal(at..at + bar_start(1));
                if carries_on {
                    self.note_message =
                        Some("Nothing plays there, so the song carries on where it is.".into());
                }
            }
            Err(why) => self.note_message = Some(why.into()),
        }
    }

    /// Acts on a click on the position, and on Return or Escape in its field. Returns
    /// whether this was one of them.
    pub(super) fn answer_going(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        let go = match action {
            Action::Pressed if id == self.ids.position && self.going.is_none() => {
                self.start_going(text);
                return true;
            }
            Action::Pressed if id == self.ids.position => false,
            Action::Submitted if id == self.ids.position_field => true,
            _ => return false,
        };
        self.finish_going(go);
        // So that Space plays from there.
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.clear_focus(&mut services);
        true
    }

    /// Closes the field, and changes nothing, once the keyboard has left it.
    pub(super) fn follow_going(&mut self) {
        let has_keyboard = self.tree.focused() == Some(self.ids.position_field);
        let Some(going) = &mut self.going else {
            return;
        };
        let left = going.focused && !has_keyboard;
        going.focused |= has_keyboard;
        if left {
            self.finish_going(false);
        }
    }
}
