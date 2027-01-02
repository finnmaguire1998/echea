//! The limiter's card: a sentence that says what it does, the picture of the last four
//! seconds with a line at the ceiling, and its dials.

use fq_devices::limiter::{AUTO_RECOVER, CEILING, ID, RECOVER};
use fq_engine::device::{DeviceDescriptor, ParameterId};
use fq_model::{Command, DeviceId, Sound};
use fq_ui::{
    dial::ARROW,
    tree::{Action, LayoutCtx, Size, Tree, WidgetId},
};

use crate::{
    control::{CELL, CONTROL_GAP, Cell, dial_range, drop_in, shown},
    label::Label,
    sound_history::{FLOOR_DB, HistoryPicture},
    sound_panel::Shown,
};

/// How far above full level the picture reaches, in dB, to show what is held back.
const HEADROOM: f32 = 12.0;
/// More than this held back, in dB, may sound squashed.
const SQUASHED_DB: f32 = 6.0;
const SQUASHED: &str = "This may sound squashed";

/// The width of the card.
const WIDTH: f32 = 360.0;
/// Of the words and the picture in a low panel.
const LOW_COLUMN: f32 = 228.0;
const SIDE: f32 = 16.0;
const WORDS: f32 = 20.0;
const GAP: f32 = 8.0;
/// The lowest picture that is still worth having above the dials.
const LEAST_PICTURE: f32 = 76.0;
/// The width of each dial in a low panel, which has two across.
const LOW_DIAL: f32 = 83.0;

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub words: WidgetId,
    pub picture: WidgetId,
    /// Each dial or list, with its name if that is a widget of its own.
    pub cells: Vec<(Option<WidgetId>, WidgetId)>,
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
        let picture = tree.add(card, HistoryPicture::with_line("Ceiling", HEADROOM));
        let cells = device.parameters.iter().map(|parameter| {
            let (cell, control) = Cell::new(tree, card, ID, parameter);
            let name = match cell {
                Cell::Menu { name, .. } => Some(name),
                _ => None,
            };
            let id = control.id;
            shown.controls.push(control);
            (name, id)
        });
        Self {
            words,
            picture,
            cells: cells.collect(),
        }
    }

    /// Makes the words, the picture and Recover agree with the sound. The dials are shown
    /// with other devices'. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, shown: &Shown, sound: &Sound, color: u8) -> bool {
        let mut changed = picture_of(tree, self.picture).show(shown.value(sound, CEILING), color);
        changed |= self.follow_picture(tree);
        let is_auto = shown.value(sound, AUTO_RECOVER) >= 0.5;
        let recover = shown.controls.iter().find(|c| c.parameter.id == RECOVER);
        changed |= recover.is_some_and(|recover| recover.set_faint(tree, is_auto));
        changed
    }

    /// Makes the sentence agree with what the picture holds. Returns whether that is a
    /// change.
    pub fn follow_picture(&self, tree: &mut Tree) -> bool {
        let picture = picture_of(tree, self.picture);
        let words = says(picture.line(), picture.history.furthest_db());
        let label = tree.get_mut::<Label>(self.words);
        label.expect("this widget is the sentence").set(&words)
    }

    /// The edit that the picture asks for. `usual` is what Ceiling goes back to.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        (shown, sound): (&Shown, &Sound),
        device: DeviceId,
        usual: impl Fn(ParameterId) -> Option<f32>,
    ) -> Option<Command> {
        (id == self.picture).then_some(())?;
        let value = match *action {
            Action::PointMoved(_, [_, y]) => {
                ((HEADROOM + FLOOR_DB * (1.0 - y)) * 10.0).round() / 10.0
            }
            Action::PointReset(_) => usual(CEILING)?,
            Action::PointStepped(_, [_, way]) => {
                let range = dial_range(shown.parameter(CEILING)?)?;
                let value = shown.value(sound, CEILING).into();
                range.stepped(value, f64::from(way) * ARROW) as f32
            }
            _ => return None,
        };
        shown.set(CEILING, value, device)
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        let stacked = inside - (WORDS + GAP + GAP + CELL);
        let is_low = stacked < LEAST_PICTURE;
        let (column, picture) = if is_low {
            (LOW_COLUMN, (inside - (WORDS + GAP)).max(0.0))
        } else {
            (WIDTH - 2.0 * SIDE, stacked)
        };
        let mut y = top;
        drop_in(ctx, self.words, Size::new(column, WORDS), SIDE, y);
        y += WORDS + GAP;
        drop_in(ctx, self.picture, Size::new(column, picture), SIDE, y);
        let (left, each, across, mut y) = if is_low {
            (SIDE + column + SIDE, LOW_DIAL, 2, top)
        } else {
            (SIDE, column / 4.0, 4, y + picture + GAP)
        };
        for line in self.cells.chunks(across) {
            for (i, (name, id)) in line.iter().enumerate() {
                let x = left + i as f32 * each;
                let cell = match *name {
                    Some(name) => Cell::Menu { name, id: *id },
                    None => Cell::Dial(*id),
                };
                let inset = CONTROL_GAP / 4.0;
                cell.lay_out(ctx, each - 2.0 * inset, x + inset, y);
            }
            y += CELL + GAP;
        }
        if is_low {
            left + across as f32 * each + SIDE
        } else {
            WIDTH
        }
    }
}

fn picture_of(tree: &mut Tree, id: WidgetId) -> &mut HistoryPicture {
    let picture = tree.get_mut::<HistoryPicture>(id);
    picture.expect("this widget is the picture")
}

/// The sentence above the picture, for a ceiling and the most held back in the picture.
fn says(ceiling: f32, held_db: f32) -> String {
    if held_db > SQUASHED_DB {
        SQUASHED.into()
    } else {
        let level = shown(ceiling.into(), "dB", false);
        format!("Nothing goes above {level}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_it_does() {
        for (ceiling, held, expected) in [
            (-1.0, 0.0, "Nothing goes above −1.0 dB"),
            (-12.0, 6.0, "Nothing goes above −12.0 dB"),
            (-1.0, 6.1, "This may sound squashed"),
        ] {
            assert_eq!(says(ceiling, held), expected);
        }
    }
}
