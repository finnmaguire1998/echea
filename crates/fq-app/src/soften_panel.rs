//! The card of Soften S: a sentence that says what it does, a picture of the last two seconds
//! with the sharp moments marked, "Hear what goes", and a line of dials.

use fq_devices::soften_s::{AMOUNT, HEAR_WHAT_GOES, WHERE};
use fq_engine::device::DeviceDescriptor;
use fq_model::Sound;
use fq_ui::{
    button::Button,
    tree::{LayoutCtx, Size, Tree, WidgetId},
};

use crate::{
    control::{CELL, CONTROL_GAP, Cell, drop_in, shown},
    label::Label,
    sound_history::HistoryPicture,
    sound_panel::Shown,
};

/// The width of the card, and of the card of a low panel.
const WIDTH: f32 = 300.0;
const LOW_WIDTH: f32 = 488.0;
/// Of the words, the picture and the button in a low panel.
const LOW_COLUMN: f32 = 228.0;
const SIDE: f32 = 16.0;
const WORDS: f32 = 20.0;
const BUTTON: f32 = 28.0;
const GAP: f32 = 8.0;
/// The lowest picture that is still worth having above the dials.
const LEAST_PICTURE: f32 = 76.0;

const HEAR: &str = "Hear what goes";
const HEAR_HELP: &str = "Hear only what is being taken away";

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub words: WidgetId,
    pub picture: WidgetId,
    pub hear: WidgetId,
    pub dials: Vec<WidgetId>,
    /// "Hear what goes" is on.
    listening: bool,
}

fn hear_button(on: bool) -> Button {
    let button = Button::new(HEAR).width(f32::INFINITY).about(HEAR_HELP);
    if on { button.primary() } else { button }
}

/// What it does, for the line above the picture.
fn says(amount: f32, hertz: f32) -> String {
    // As the dial shows it.
    if amount < 0.05 {
        "Changes nothing at 0.0 dB".into()
    } else {
        let hertz = shown(hertz.into(), "Hz", false);
        format!("Calms sharp sounds above {hertz}")
    }
}

impl Parts {
    /// Adds the widgets below `card`, and their controls to `shown`.
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        shown: &mut Shown,
    ) -> Self {
        let words = tree.add(card, Label::heading(""));
        let picture = tree.add(card, HistoryPicture::of_sharp_moments());
        let hear = tree.add(card, hear_button(false));
        // "Hear what goes" is a button, and songs never store it.
        let parameters = device.parameters.iter().filter(|p| p.id != HEAR_WHAT_GOES);
        let dials = parameters.map(|parameter| {
            let (_, control) = Cell::new(tree, card, &device.id, parameter);
            let id = control.id;
            shown.controls.push(control);
            id
        });
        Self {
            words,
            picture,
            hear,
            dials: dials.collect(),
            listening: false,
        }
    }

    /// Makes the words and the picture agree with the sound. The dials are shown with other
    /// devices'. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, shown: &Shown, sound: &Sound, color: u8) -> bool {
        let words = says(shown.value(sound, AMOUNT), shown.value(sound, WHERE));
        let label = tree.get_mut::<Label>(self.words);
        let changed = label.expect("this widget is the sentence").set(&words);
        let picture = tree.get_mut::<HistoryPicture>(self.picture);
        let picture = picture.expect("this widget is the picture");
        picture.show(0.0, color) || changed
    }

    /// Makes the button blue while it is on. Returns whether that is a change.
    pub fn set_listening(&mut self, tree: &mut Tree, on: bool) -> bool {
        if self.listening == on {
            return false;
        }
        self.listening = on;
        let button = tree.get_mut::<Button>(self.hear);
        *button.expect("this widget is a button") = hear_button(on);
        true
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        let column = WORDS + GAP + GAP + BUTTON;
        let stacked = inside - column - GAP - CELL;
        let is_low = stacked < LEAST_PICTURE;
        let (width, across, picture) = if is_low {
            (LOW_WIDTH, LOW_COLUMN, (inside - column).max(0.0))
        } else {
            (WIDTH, WIDTH - 2.0 * SIDE, stacked)
        };
        let mut y = top;
        drop_in(ctx, self.words, Size::new(across, WORDS), SIDE, y);
        y += WORDS + GAP;
        drop_in(ctx, self.picture, Size::new(across, picture), SIDE, y);
        y += picture + GAP;
        drop_in(ctx, self.hear, Size::new(across, BUTTON), SIDE, y);
        let (left, room, y) = if is_low {
            let left = SIDE + LOW_COLUMN + SIDE;
            (left, LOW_WIDTH - left - SIDE, top)
        } else {
            (SIDE, across, y + BUTTON + GAP)
        };
        let each = room / self.dials.len().max(1) as f32;
        let inset = CONTROL_GAP / 4.0;
        for (i, dial) in self.dials.iter().enumerate() {
            let x = left + i as f32 * each;
            Cell::Dial(*dial).lay_out(ctx, each - 2.0 * inset, x + inset, y);
        }
        width
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_it_does() {
        for (amount, hertz, expected) in [
            (6.0, 6_000.0, "Calms sharp sounds above 6.0 kHz"),
            (0.1, 3_000.0, "Calms sharp sounds above 3.0 kHz"),
            (0.0, 6_000.0, "Changes nothing at 0.0 dB"),
        ] {
            assert_eq!(says(amount, hertz), expected);
        }
    }
}
