//! Copying and pasting the value of a dial or a slider, and putting it back to its usual
//! value. The change is made in the one way that the control already has.

use fq_engine::device::ParameterKind;
use fq_ui::{slider::Slider, tree::WidgetId};

use super::*;
use crate::{
    dial_value::{self, Kind},
    knobs::Target,
    piano_roll,
};

const CHOOSE_CONTROL: &str = "Choose a dial or a slider first.";

/// A dial or a slider, and what it means.
pub(super) struct Dial {
    pub widget: WidgetId,
    pub target: Target,
    /// The place of its track, if it is about one.
    pub place: Option<usize>,
}

impl<O: Output> Studio<O> {
    /// The dial or slider that has the keyboard, or had it before the box that finds
    /// actions.
    pub(super) fn dial_at_focus(&mut self) -> Option<Dial> {
        let widget = match self.shell().is_finder_open() {
            true => self.finding.back,
            false => self.tree.focused(),
        }?;
        let (target, place) = self.knob_target(widget)?;
        Some(Dial {
            widget,
            target,
            place,
        })
    }

    /// Whether Copy or Paste is about the dial that has the keyboard. On a drum pad's dial
    /// that was only clicked or turned, they still mean the pad.
    pub(super) fn acts_on_dial(&mut self, action: ActionId) -> bool {
        let copies = matches!(action, ActionId::Note(NoteAction::Copy | NoteAction::Paste));
        let Some(dial) = self.dial_at_focus().filter(|_| copies) else {
            return false;
        };
        // The Mixer's dials are never a pad's.
        let of_a_pad = !matches!(
            dial.target,
            Target::TrackVolume | Target::TrackPan | Target::MainVolume
        );
        self.tree.shows_ring() || !of_a_pad || self.pad_with_keys(action).is_none()
    }

    /// Why "Back to the usual value" would do nothing now.
    pub(super) fn usual_refusal(&mut self) -> Option<&'static str> {
        let Some(dial) = self.dial_at_focus() else {
            return Some(CHOOSE_CONTROL);
        };
        let usual = self.tree.turn(dial.widget).and_then(|turn| turn.usual());
        usual.is_none().then_some("It has no usual value.")
    }

    /// What the number of a dial means.
    fn kind_of(&mut self, dial: &Dial) -> Kind {
        let unit = match &dial.target {
            Target::Instrument { kind, control } | Target::Effect { kind, control } => {
                let device = fq_devices::create(kind);
                let parameters = device.map(|device| device.descriptor().parameters.clone());
                let parameter = parameters
                    .into_iter()
                    .flatten()
                    .find(|parameter| parameter.id.0 == *control);
                parameter.and_then(|parameter| match parameter.kind {
                    ParameterKind::Number { unit, .. } => Some(unit.into_owned()),
                    _ => None,
                })
            }
            Target::PadPan | Target::TrackPan => return Kind::Pan,
            Target::PadVolume
            | Target::TrackVolume
            | Target::MainVolume
            | Target::PreviewVolume => return Kind::Decibels,
            Target::Reshape(_) => {
                let slider = self.tree.get::<Slider>(dial.widget);
                slider.map(|slider| slider.unit().to_owned())
            }
        };
        let kind = Kind::of_unit(unit.as_deref().unwrap_or_default());
        // Some plain numbers are shown as the names of keys.
        match self.tree.turn(dial.widget) {
            Some(turn) if kind == Kind::Plain => {
                let number = turn.number().round().clamp(0.0, 127.0);
                if turn.words() == piano_roll::name(number as u8) {
                    Kind::Note
                } else {
                    kind
                }
            }
            _ => kind,
        }
    }

    pub(super) fn copy_value(&mut self, dial: &Dial) {
        let kind = self.kind_of(dial);
        let Some(turn) = self.tree.turn(dial.widget) else {
            return;
        };
        let (number, words) = (turn.number(), turn.words());
        // A pan says the same in each place.
        let words = match kind {
            Kind::Pan => dial_value::write(number, kind),
            _ => words,
        };
        match self.clipboard.write(&dial_value::write(number, kind)) {
            Ok(()) => self.note_message = Some(format!("{words} copied.")),
            Err(error) => self.clipboard_error = Some(error),
        }
    }

    /// The value that Paste would give this dial, or why it would give none.
    pub(super) fn value_to_paste(&mut self, dial: &Dial) -> Result<f64, &'static str> {
        let text = self.clipboard.read().ok().flatten().unwrap_or_default();
        let kind = self.kind_of(dial);
        dial_value::read(&text, kind)
    }

    pub(super) fn paste_value(&mut self, dial: &Dial) {
        let value = match self.value_to_paste(dial) {
            Ok(value) => value,
            Err(why) => {
                self.note_message = Some(format!("{why}."));
                return;
            }
        };
        let Some(turn) = self.tree.turn(dial.widget) else {
            return;
        };
        let (low, high) = turn.ends();
        let beyond = value < low || value > high;
        let end = if value < low { "lowest" } else { "highest" };
        self.put_value(dial, value.clamp(low, high));
        if beyond && let Some(turn) = self.tree.turn(dial.widget) {
            let words = turn.words();
            self.note_message = Some(format!(
                "That is beyond this dial, so it is at its {end}, {words}."
            ));
        }
    }

    pub(super) fn back_to_usual(&mut self, dial: &Dial) {
        let usual = self.tree.turn(dial.widget).and_then(|turn| turn.usual());
        if let Some(usual) = usual {
            self.put_value(dial, usual);
        }
    }

    /// Moves a dial to this value, as one step to undo.
    fn put_value(&mut self, dial: &Dial, value: f64) {
        // A volume or a pan is that of the chosen track.
        if let Some(place) = dial.place {
            self.choose_knob_track(place);
        }
        let Some(turn) = self.tree.turn(dial.widget) else {
            return;
        };
        let Some(action) = turn.put(value) else {
            return;
        };
        let number = turn.number() as f32;
        // A sound that is being tried is kept, as it is by any other change.
        self.keep_tried();
        self.history.end_step();
        match (&dial.target, dial.place) {
            // A row of the list of tracks has no strip in the Mixer to answer for it.
            (Target::TrackVolume, Some(place)) => self.set_volume(place, number),
            (Target::TrackPan, Some(place)) => self.set_pan(place, number / 100.0),
            (target, _) => self.follow_turned(target, dial.widget, &action),
        }
        self.history.end_step();
        self.tracks.end_volume();
    }
}
