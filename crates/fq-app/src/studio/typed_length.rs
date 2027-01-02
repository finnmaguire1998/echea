//! "Other…" in the length menu: a field in the button's place, to type any length.

use fq_gfx::TextSystem;
use fq_model::ClipId;
use fq_ui::{
    accesskit,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, Services, Size, Widget,
        WidgetId,
    },
};

use super::*;
use crate::part_length;

/// Holds the length button, or the field while a length is being typed.
#[derive(Default)]
pub struct LengthSlot {
    typing: bool,
}

pub struct Typing {
    /// The clip the field was opened for.
    clip: ClipId,
    /// Whether the field has had the keyboard yet.
    focused: bool,
}

impl LengthSlot {
    /// Whether the field shows, instead of the button.
    pub(super) fn set(&mut self, typing: bool) {
        self.typing = typing;
    }
}

impl Widget for LengthSlot {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if let [button, field] = ctx.children()[..] {
            let shown = if self.typing { field } else { button };
            let size = ctx.layout_child(shown, Size::new(max.w, max.h));
            ctx.place_child(shown, 0.0, (max.h - size.h) / 2.0);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.typing => ctx.emit(Action::Pressed),
            Event::KeyDown {
                key: Key::Tab,
                modifiers,
                ..
            } if self.typing && !modifiers.command => ctx.emit(Action::Submitted),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

impl<O: Output> Studio<O> {
    /// Puts a field with the chosen part's length, all of it selected, in place of the
    /// button.
    pub(super) fn start_typing_length(&mut self, text: &mut TextSystem) {
        let (Some(clip), Some(times)) = (self.tracks.clip, self.chosen_times()) else {
            return;
        };
        self.cancel_drag(text);
        if !self.shows_notes() {
            self.shell().show_panel(0);
        }
        self.set_typing_length(true);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let field = self.ids.length_field;
        let typed = part_length::typed(times.loop_length);
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(&typed, ctx);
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
        self.typing_length = Some(Typing {
            clip,
            focused: false,
        });
    }

    fn set_typing_length(&mut self, typing: bool) {
        let slot = self.tree.get_mut::<LengthSlot>(self.ids.length_slot);
        slot.expect("this widget is the length's place").set(typing);
    }

    /// Puts the button back, and uses what was typed if `keep`. Returns whether a length
    /// was being typed.
    pub(super) fn finish_typing_length(&mut self, keep: bool) -> bool {
        // Whatever ends the typing of a length ends that of a tuning too.
        let tuned = self.finish_typing_tuning(keep);
        let Some(typing) = self.typing_length.take() else {
            return tuned;
        };
        self.set_typing_length(false);
        if keep {
            let field = self.tree.get::<TextField>(self.ids.length_field);
            let typed = field.expect("this widget is a field").text();
            match part_length::parse(typed) {
                Some(length) => self.set_part_length(typing.clip, length),
                None => {
                    self.note_message =
                        Some("Type the length as bars.beats.sixteenths, such as 2.3.0.".into());
                }
            }
        }
        true
    }

    /// Acts on Enter, Tab or Escape in the field. Returns whether this was one of them.
    pub(super) fn answer_typed_length(&mut self, id: WidgetId, action: &Action) -> bool {
        let keep = match action {
            Action::Submitted if id == self.ids.length_field => true,
            Action::Submitted if id == self.ids.length_slot => true,
            Action::Pressed if id == self.ids.length_slot => false,
            _ => return false,
        };
        if self.finish_typing_length(keep) {
            self.tracks.to_focus = Some(self.ids.roll);
        }
        true
    }

    /// Uses a typed length if this event was meant for something else.
    pub(super) fn follow_typing_length(&mut self, event: &Event) {
        let field = Some(self.ids.length_field);
        let has_keyboard = self.tree.focused() == field;
        let Some(typing) = &mut self.typing_length else {
            return;
        };
        let left = typing.focused && !has_keyboard;
        typing.focused |= has_keyboard;
        let elsewhere = match event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                self.tree.hit_test(*point) != field
            }
            _ => false,
        };
        if left || elsewhere {
            self.finish_typing_length(true);
        }
    }
}
