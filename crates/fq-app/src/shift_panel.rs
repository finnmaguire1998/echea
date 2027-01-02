//! Shift's card: a line that says the interval, and its dials.

use fq_devices::shift::{FINE, ID, SEMITONES};
use fq_engine::device::DeviceDescriptor;
use fq_model::Sound;
use fq_ui::tree::{LayoutCtx, Size, Tree, WidgetId};

use crate::{
    control::{CONTROL_GAP, Cell, drop_in},
    label::Label,
    sound_panel::Shown,
};

const SIDE: f32 = 16.0;
const WORDS: f32 = 20.0;
const GAP: f32 = 12.0;

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub words: WidgetId,
    pub cells: Vec<Cell>,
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
        let cells = device.parameters.iter().map(|parameter| {
            let (cell, control) = Cell::new(tree, card, ID, parameter);
            shown.controls.push(control);
            cell
        });
        Self {
            words,
            cells: cells.collect(),
        }
    }

    /// Makes the words agree with the sound. The dials are shown with other devices'.
    /// Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, shown: &Shown, sound: &Sound) -> bool {
        let words = says(shown.value(sound, SEMITONES), shown.value(sound, FINE));
        let label = tree.get_mut::<Label>(self.words);
        label.expect("this widget is the sentence").set(&words)
    }

    /// Puts everything in place. Returns the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32) -> f32 {
        let mut x = SIDE;
        for cell in &self.cells {
            cell.lay_out(ctx, cell.width(), x, top + WORDS + GAP);
            x += cell.width() + CONTROL_GAP;
        }
        let width = x - CONTROL_GAP + SIDE;
        let words = Size::new(width - 2.0 * SIDE, WORDS);
        drop_in(ctx, self.words, words, SIDE, top);
        width
    }
}

/// The interval, such as "A fifth up".
fn says(semitones: f32, cents: f32) -> String {
    const NAMES: [&str; 12] = [
        "an octave",
        "a semitone",
        "a tone",
        "a minor third",
        "a major third",
        "a fourth",
        "six semitones",
        "a fifth",
        "a minor sixth",
        "a major sixth",
        "a minor seventh",
        "a major seventh",
    ];
    let (semitones, cents) = (semitones.round() as i32, cents.round() as i32);
    let way = |number: i32| if number < 0 { "down" } else { "up" };
    let far = semitones.unsigned_abs() as usize;
    if far == 0 {
        return match cents.unsigned_abs() {
            0 => "The same pitch".into(),
            1 => format!("1 cent {}", way(cents)),
            many => format!("{many} cents {}", way(cents)),
        };
    }
    let mut words = match (far / 12, far % 12) {
        (0, rest) => NAMES.get(rest).copied().unwrap_or_default().to_owned(),
        (1, 0) => "an octave".into(),
        (1, rest) => format!("an octave and {}", NAMES.get(rest).unwrap_or(&"")),
        (octaves, 0) => format!("{octaves} octaves").replace('2', "two"),
        (_, rest) => format!("two octaves and {}", NAMES.get(rest).unwrap_or(&"")),
    };
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words = format!("{words} {}", way(semitones));
    match cents {
        0 => words,
        1.. => format!("{words}, {cents} cents higher"),
        _ => format!("{words}, {} cents lower", -cents),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_the_interval() {
        for (semitones, cents, expected) in [
            (7.0, 0.0, "A fifth up"),
            (-12.0, 0.0, "An octave down"),
            (24.0, 0.0, "Two octaves up"),
            (16.0, 0.0, "An octave and a major third up"),
            (0.0, 0.0, "The same pitch"),
            (0.0, -7.0, "7 cents down"),
            (3.0, 12.0, "A minor third up, 12 cents higher"),
        ] {
            assert_eq!(says(semitones, cents), expected);
        }
    }
}
