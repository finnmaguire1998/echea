//! An effect's card that is dragged on to another track in the list.

use fq_model::{DeviceId, TrackId};

use super::*;
use crate::{drop::Sign, track_list::Landing};

/// A card that is held over another track.
pub struct Held {
    effect: DeviceId,
    to: TrackId,
    place: usize,
    sign: Sign,
}

impl<O: Output> Studio<O> {
    /// Keeps up with whether Option is held. Returns whether the label changed.
    pub(super) fn follow_option(&mut self, event: &Event, text: &mut TextSystem) -> bool {
        let modifiers = match *event {
            Event::PointerDown { modifiers, .. } | Event::ModifiersChanged(modifiers) => modifiers,
            _ => return false,
        };
        let changed = std::mem::replace(&mut self.option_held, modifiers.word) != modifiers.word;
        if changed && self.mixer_drag.is_some() {
            self.say_where(text);
            return true;
        }
        match &self.effect_drag {
            Some(held) if changed => {
                let (effect, to, place) = (held.effect, held.to, held.place);
                self.hold_over(effect, to, place, text);
                true
            }
            _ => false,
        }
    }

    /// Follows a card that is dragged by its name, while it is over the list of tracks.
    /// Returns whether it was, and so the cards of its own row must not move.
    pub(super) fn follow_effect_drag(
        &mut self,
        id: WidgetId,
        action: &Action,
        event: &Event,
        text: &mut TextSystem,
    ) -> bool {
        let done = match *action {
            Action::Lifted(_) => None,
            Action::Dropped(done) => Some(done),
            _ => return false,
        };
        let Some(place) = self.sound_panel.dragged_place(id) else {
            return false;
        };
        let point = match *event {
            Event::PointerMove { point } | Event::PointerUp { point } => point,
            _ => return self.end_effect_drag(),
        };
        // The effects of a drum pad stay on their pad.
        let landing = self.tracks.list.drop_at(&self.tree, point, &[]);
        let Some(landing) = landing.filter(|_| !self.on_pad()) else {
            self.end_effect_drag();
            return false;
        };
        let to = match landing {
            Landing::Track(row) => self.track_at(row).map(|track| (track, row)),
            Landing::New => None,
        };
        let to = to.filter(|(track, _)| *track != self.tracks.chosen);
        let effect = self.effect_at(place);
        self.sound_panel.let_go(&mut self.tree);
        match (effect, to, done) {
            (Some(effect), Some((to, row)), None) => self.hold_over(effect, to, row, text),
            (Some(effect), Some((to, _)), Some(true)) => {
                self.end_effect_drag();
                self.send_effect(effect, to, self.option_held);
            }
            _ => {
                self.end_effect_drag();
            }
        }
        true
    }

    /// Marks the row of a track, and says what letting go would do.
    fn hold_over(&mut self, effect: DeviceId, to: TrackId, place: usize, text: &mut TextSystem) {
        let label = self.drop_label(effect, to, self.option_held);
        let landing = Landing::Track(place);
        let area = self.tracks.list.landing_area(&self.tree, landing);
        let mut sign = Sign::new(label, area);
        sign.shape(text);
        self.tracks.list.show_drop(&mut self.tree, Some(landing));
        self.effect_drag = Some(Held {
            effect,
            to,
            place,
            sign,
        });
    }

    /// Takes the label away. Returns false, for a drag that goes on elsewhere.
    fn end_effect_drag(&mut self) -> bool {
        if self.effect_drag.take().is_some() {
            self.tracks.list.show_drop(&mut self.tree, None);
        }
        false
    }

    pub(super) fn paint_effect_drag(&self, scene: &mut Scene) {
        // One that was cut short, such as by Undo, has nothing to say.
        let held = self
            .effect_drag
            .as_ref()
            .filter(|_| self.tree.is_dragging());
        if let Some(held) = held {
            held.sign.paint(self.tree.theme(), scene);
        }
    }

    #[cfg(test)]
    pub(super) fn effect_label(&self) -> Option<&str> {
        let held = self
            .effect_drag
            .as_ref()
            .filter(|_| self.tree.is_dragging());
        held.map(|held| held.sign.label.as_str())
    }
}
