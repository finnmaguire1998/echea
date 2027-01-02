//! The compressor's card: a sentence that says what it does, the picture of the last four
//! seconds, Listen and Match loudness, and two lines of dials.

use fq_devices::compressor::{
    ATTACK, AUTO_RELEASE, ID, KEEP_BASS_OUT, LEVEL, LISTEN, RELEASE, STARTS_AT, STRENGTH,
};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor, ParameterId};
use fq_model::{Command, DeviceId, Sound};
use fq_ui::{
    button::Button,
    dial::{ARROW, Dial},
    tree::{Action, LayoutCtx, Size, Tree, WidgetId},
};

use crate::{
    control::{CELL, CONTROL_GAP, Cell, Control, dial_range, drop_in, shown},
    label::Label,
    sound_history::{FLOOR_DB, HistoryPicture},
    sound_panel::Shown,
    usual_names::also_called,
};

/// The width of the card, and of the card of a low panel.
const WIDTH: f32 = 360.0;
const LOW_WIDTH: f32 = 600.0;
/// Of the words, the picture and the buttons in a low panel.
const LOW_COLUMN: f32 = 228.0;
const SIDE: f32 = 16.0;
const WORDS: f32 = 20.0;
const BUTTONS: f32 = 28.0;
const GAP: f32 = 8.0;
/// The lowest picture that is still worth having above everything else.
const LEAST_PICTURE: f32 = 76.0;
const DIALS_ACROSS: usize = 4;
/// Both lines of dials.
const DIALS: f32 = 2.0 * CELL + GAP;
/// The most that Match loudness turns Level, up or down, in dB.
const MOST_MATCHED_DB: f64 = 12.0;

const LISTEN_HELP: &str = "Hear only the sound that sets it off";
const MATCH_HELP: &str = "Set Level so that it is as loud as without the compressor";
const NOT_YET: &str = "Play the song first";

/// What a press on one of the buttons asks for.
#[derive(Debug)]
pub enum Press {
    /// Hear this control of the effect, or stop if it is heard.
    Listen(ParameterId),
    /// Set Level to this.
    Match(Command),
}

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub words: WidgetId,
    pub picture: WidgetId,
    pub listen: WidgetId,
    pub matching: WidgetId,
    /// Each dial or list, with its name if that is a widget of its own.
    pub cells: Vec<(Option<WidgetId>, WidgetId)>,
    /// Listen is on.
    listening: bool,
    /// The picture holds a sound, so Match loudness can be pressed.
    ready: bool,
}

fn listen_button(on: bool) -> Button {
    let button = Button::new("Listen")
        .width(f32::INFINITY)
        .about(LISTEN_HELP);
    if on { button.primary() } else { button }
}

fn match_button(ready: bool) -> Button {
    let button = Button::new("Match loudness").width(f32::INFINITY);
    if ready {
        button.about(MATCH_HELP)
    } else {
        button.about(NOT_YET).disabled()
    }
}

/// A value of Starts at, such as "−20 dB".
fn decibels(value: f64) -> String {
    let text = shown(value, "dB", false);
    text.replace(".0 dB", " dB")
}

/// Such as "3:1", or "1.5:1" below 10 when it is not whole.
fn ratio(value: f64) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    if tenths < 10.0 && tenths.fract() != 0.0 {
        format!("{tenths:.1}:1")
    } else {
        format!("{value:.0}:1")
    }
}

/// With one decimal below 10 ms, such as "0.5 ms".
fn attack(value: f64) -> String {
    if (value * 10.0).round() < 100.0 {
        format!("{value:.1} ms")
    } else {
        shown(value, "ms", false)
    }
}

fn bass(value: f64) -> String {
    if value <= 20.0 {
        "Off".into()
    } else {
        shown(value, "Hz", false)
    }
}

/// How the values of this control read, if not as other controls' do.
fn own_words(id: ParameterId) -> Option<fn(f64) -> String> {
    match id {
        STARTS_AT => Some(decibels),
        STRENGTH => Some(ratio),
        ATTACK => Some(attack),
        KEEP_BASS_OUT => Some(bass),
        _ => None,
    }
}

/// What it does, for the line above the picture.
fn says(starts_at: f32, strength: f32) -> String {
    if ratio(strength.into()) == "1:1" {
        "Changes nothing at 1:1".into()
    } else {
        let level = decibels(starts_at.into());
        format!("Turns down what is louder than {level}")
    }
}

/// The Level that makes the sound as loud as it came in, from the energy of both.
pub fn matched([before, after]: [f64; 2]) -> Option<f32> {
    (before > 0.0 && after > 0.0).then(|| {
        let db = 10.0 * (before / after).log10();
        let db = db.clamp(-MOST_MATCHED_DB, MOST_MATCHED_DB);
        ((db * 10.0).round() / 10.0) as f32
    })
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
        let picture = tree.add(card, HistoryPicture::default());
        let listen = tree.add(card, listen_button(false));
        let matching = tree.add(card, match_button(false));
        // Listen is a button, and songs never store it.
        let parameters = device.parameters.iter().filter(|p| p.id != LISTEN);
        let cells = parameters.map(|parameter| {
            let (name, control) = cell(tree, card, parameter);
            let id = control.id;
            shown.controls.push(control);
            (name, id)
        });
        Self {
            words,
            picture,
            listen,
            matching,
            cells: cells.collect(),
            listening: false,
            ready: false,
        }
    }

    /// Makes the words, the picture and Release agree with the sound. The dials are shown
    /// with other devices'. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, shown: &Shown, sound: &Sound, color: u8) -> bool {
        let starts_at = shown.value(sound, STARTS_AT);
        let words = says(starts_at, shown.value(sound, STRENGTH));
        let label = tree.get_mut::<Label>(self.words);
        let mut changed = label.expect("this widget is the sentence").set(&words);
        changed |= picture_of(tree, self.picture).show(starts_at, color);
        let is_auto = shown.value(sound, AUTO_RELEASE) >= 0.5;
        let release = shown.controls.iter().find(|c| c.parameter.id == RELEASE);
        changed |= release.is_some_and(|release| release.set_faint(tree, is_auto));
        changed
    }

    /// Makes Listen blue while it is on. Returns whether that is a change.
    pub fn set_listening(&mut self, tree: &mut Tree, on: bool) -> bool {
        if self.listening == on {
            return false;
        }
        self.listening = on;
        let button = tree.get_mut::<Button>(self.listen);
        *button.expect("this widget is a button") = listen_button(on);
        true
    }

    /// Lets Match loudness be pressed once the picture holds a sound. Returns whether that is
    /// a change.
    pub fn follow_picture(&mut self, tree: &mut Tree) -> bool {
        let picture = picture_of(tree, self.picture);
        let ready = matched(picture.history.energies()).is_some();
        if self.ready == ready {
            return false;
        }
        self.ready = ready;
        let button = tree.get_mut::<Button>(self.matching);
        *button.expect("this widget is a button") = match_button(ready);
        true
    }

    /// What a press on a button asks for.
    pub fn press(
        &self,
        tree: &Tree,
        id: WidgetId,
        action: &Action,
        shown: &Shown,
        device: DeviceId,
    ) -> Option<Press> {
        (*action == Action::Pressed).then_some(())?;
        if id == self.listen {
            return Some(Press::Listen(LISTEN));
        }
        (id == self.matching).then_some(())?;
        let picture = tree.get::<HistoryPicture>(self.picture)?;
        let level = matched(picture.history.energies())?;
        shown.set(LEVEL, level, device).map(Press::Match)
    }

    /// The edit that the picture asks for. `usual` is what Starts at goes back to.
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
            Action::PointMoved(_, [_, y]) => ((FLOOR_DB * (1.0 - y)) * 10.0).round() / 10.0,
            Action::PointReset(_) => usual(STARTS_AT)?,
            Action::PointStepped(_, [_, way]) => {
                let range = dial_range(shown.parameter(STARTS_AT)?)?;
                let value = shown.value(sound, STARTS_AT).into();
                range.stepped(value, f64::from(way) * ARROW) as f32
            }
            _ => return None,
        };
        shown.set(STARTS_AT, value, device)
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        let stacked = inside - (WORDS + GAP + GAP + BUTTONS + GAP + DIALS);
        let is_low = stacked < LEAST_PICTURE;
        let (width, column, picture) = if is_low {
            let picture = inside - (WORDS + GAP + GAP + BUTTONS);
            (LOW_WIDTH, LOW_COLUMN, picture.max(0.0))
        } else {
            (WIDTH, WIDTH - 2.0 * SIDE, stacked)
        };
        let mut y = top;
        drop_in(ctx, self.words, Size::new(column, WORDS), SIDE, y);
        y += WORDS + GAP;
        drop_in(ctx, self.picture, Size::new(column, picture), SIDE, y);
        y += picture + GAP;
        let button = (column - GAP) / 2.0;
        let size = Size::new(button, BUTTONS);
        drop_in(ctx, self.listen, size, SIDE, y);
        drop_in(ctx, self.matching, size, SIDE + button + GAP, y);
        let (left, room, mut y) = if is_low {
            let left = SIDE + LOW_COLUMN + SIDE;
            (left, LOW_WIDTH - left - SIDE, top)
        } else {
            (SIDE, column, y + BUTTONS + GAP)
        };
        let each = room / DIALS_ACROSS as f32;
        for line in self.cells.chunks(DIALS_ACROSS) {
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
        width
    }
}

fn picture_of(tree: &mut Tree, id: WidgetId) -> &mut HistoryPicture {
    let picture = tree.get_mut::<HistoryPicture>(id);
    picture.expect("this widget is the picture")
}

/// A control's widget, and that of its name if it is a list.
fn cell(
    tree: &mut Tree,
    card: WidgetId,
    parameter: &ParameterDescriptor,
) -> (Option<WidgetId>, Control) {
    let own = own_words(parameter.id).zip(dial_range(parameter));
    if let Some((words, range)) = own {
        let about = parameter.help.clone().unwrap_or_default();
        let also = also_called(ID, parameter.id).unwrap_or_default();
        let dial = Dial::new(&*parameter.name, range, words, range.default);
        let id = tree.add(card, dial.about(about).also(also).small());
        return (None, Control::new(id, parameter));
    }
    let (cell, control) = Cell::new(tree, card, ID, parameter);
    let name = match cell {
        Cell::Menu { name, .. } => Some(name),
        _ => None,
    };
    (name, control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_say_what_it_does() {
        for (starts_at, strength, expected) in [
            (-20.0, 3.0, "Turns down what is louder than −20 dB"),
            (-23.4, 1.5, "Turns down what is louder than −23.4 dB"),
            (0.0, 20.0, "Turns down what is louder than 0 dB"),
            (-20.0, 1.0, "Changes nothing at 1:1"),
        ] {
            assert_eq!(says(starts_at, strength), expected);
        }
    }

    #[test]
    fn values_read_as_the_ticket_says() {
        for (value, expected) in [(1.0, "1:1"), (1.5, "1.5:1"), (3.0, "3:1"), (20.0, "20:1")] {
            assert_eq!(ratio(value), expected);
        }
        assert_eq!(ratio(2.98), "3:1");
        assert_eq!(ratio(12.4), "12:1");
        for (value, expected) in [(0.1, "0.1 ms"), (9.9, "9.9 ms"), (10.0, "10 ms")] {
            assert_eq!(attack(value), expected);
        }
        assert_eq!(attack(9.97), "10 ms");
        assert_eq!((bass(20.0), bass(21.0)), ("Off".into(), "21 Hz".into()));
    }

    #[test]
    fn match_loudness_gives_back_what_was_taken() {
        assert_eq!(matched([2.0, 1.0]), Some(3.0));
        assert_eq!(matched([1.0, 2.0]), Some(-3.0));
        assert_eq!(matched([1_000.0, 1.0]), Some(12.0));
        assert_eq!(matched([1.0, 1_000.0]), Some(-12.0));
        assert_eq!(matched([0.0, 0.0]), None);
        assert_eq!(matched([1.0, 0.0]), None);
    }
}
