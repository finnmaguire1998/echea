//! "Tuning: A = 440 Hz…" in the key's menu: a field in the key's place, to type the A that the
//! whole song is tuned to.

use fq_gfx::TextSystem;
use fq_model::{Command, Song};
use fq_ui::{
    text_field::TextField,
    tree::{Action, Event, Key, Modifiers, Services, Widget, WidgetId},
};

use super::*;

const HOW: &str = "Type A from 415 to 466 Hz, such as 442, or cents from 440 Hz, such as -20c.";

/// Such as "A = 442.5 Hz".
pub(crate) fn text(hertz: f32) -> String {
    format!("A = {} Hz", number(hertz))
}

/// With one decimal, unless that is 0.
fn number(hertz: f32) -> String {
    let text = format!("{hertz:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

/// Hertz such as "442" or "442.5 Hz", or cents from 440 Hz such as "-20c" or "+5 cents". A
/// number with a sign and no unit is in cents. `None` if it is not that, or out of range.
fn parse(typed: &str) -> Option<f32> {
    let typed = typed.trim().to_lowercase().replace('−', "-");
    let (amount, cents) = ["cents", "cent", "ct", "c"]
        .iter()
        .find_map(|unit| Some((typed.strip_suffix(unit)?, true)))
        .or_else(|| Some((typed.strip_suffix("hz")?, false)))
        .unwrap_or((&typed, typed.starts_with(['+', '-'])));
    let amount: f32 = amount.trim().parse().ok()?;
    let hertz = if cents {
        Song::USUAL_TUNING * (amount / 1_200.0).exp2()
    } else {
        amount
    };
    (Song::LOWEST_TUNING..=Song::HIGHEST_TUNING)
        .contains(&hertz)
        .then_some(hertz)
}

/// The field has opened.
#[derive(Default)]
pub struct Typing {
    /// Whether the field has had the keyboard yet.
    focused: bool,
    /// What the field held when it opened.
    shown: String,
}

impl<O: Output> Studio<O> {
    /// Puts a field with the song's A, all of it selected, in place of the key.
    pub(super) fn start_typing_tuning(&mut self, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        self.finish_typing_length(true);
        let shown = number(self.song().tuning());
        self.set_typing_tuning(true);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let field = self.ids.tuning_field;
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
        self.typing_tuning = Some(Typing {
            focused: false,
            shown,
        });
    }

    fn set_typing_tuning(&mut self, typing: bool) {
        let slot = self.tree.get_mut::<LengthSlot>(self.ids.key_slot);
        slot.expect("this widget is the key's place").set(typing);
        self.shell().set_typing_tuning(typing);
    }

    /// Puts the key back, and uses what was typed if `keep`. Returns whether a tuning was
    /// being typed.
    pub(super) fn finish_typing_tuning(&mut self, keep: bool) -> bool {
        let Some(typing) = self.typing_tuning.take() else {
            return false;
        };
        self.set_typing_tuning(false);
        let field = self.tree.get::<TextField>(self.ids.tuning_field);
        let typed = field.expect("this widget is a field").text().to_owned();
        // What was only shown has been rounded.
        if keep && typed != typing.shown {
            match parse(&typed) {
                Some(hertz) => {
                    self.apply(Command::SetTuning(hertz));
                    self.show_song();
                }
                None => self.note_message = Some(HOW.into()),
            }
        }
        true
    }

    /// Acts on Enter, Tab or Escape in the field. Returns whether this was one of them.
    pub(super) fn answer_typed_tuning(&mut self, id: WidgetId, action: &Action) -> bool {
        let keep = match action {
            Action::Submitted if id == self.ids.tuning_field => true,
            Action::Submitted if id == self.ids.key_slot => true,
            Action::Pressed if id == self.ids.key_slot => false,
            _ => return false,
        };
        if self.finish_typing_tuning(keep) {
            self.tracks.to_focus = Some(self.ids.key);
        }
        true
    }

    /// Uses a typed tuning if this event was meant for something else.
    pub(super) fn follow_typing_tuning(&mut self, event: &Event) {
        let field = Some(self.ids.tuning_field);
        let has_keyboard = self.tree.focused() == field;
        let Some(typing) = &mut self.typing_tuning else {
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
            self.finish_typing_tuning(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hertz_and_cents_are_read() {
        for (typed, hertz) in [
            ("442", 442.0),
            (" 432.5 Hz", 432.5),
            ("415", 415.0),
            ("466", 466.0),
            ("0c", 440.0),
        ] {
            assert_eq!(parse(typed), Some(hertz), "{typed}");
        }
        for (typed, cents) in [
            ("-20c", -20.0),
            ("+5 cents", 5.0),
            ("−31", -31.0),
            ("12 ct", 12.0),
        ] {
            let heard = parse(typed).unwrap();
            let off = 1_200.0 * (heard / 440.0).log2();
            assert!((off - cents).abs() < 0.001, "{typed}: {off}");
        }
        for typed in [
            "", "414", "467", "-102c", "+101c", "a", "NaN", "inf", "440 440",
        ] {
            assert_eq!(parse(typed), None, "{typed}");
        }
    }

    #[test]
    fn it_is_shown_with_a_decimal_only_if_there_is_one() {
        assert_eq!(text(440.0), "A = 440 Hz");
        assert_eq!(text(442.46), "A = 442.5 Hz");
    }
}
