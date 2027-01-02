//! Choosing, adding and changing the effects on the chosen track.

use fq_devices::equaliser;
use fq_model::Effect;

use super::*;
use crate::effect_row::{Choice, ON_NOTES, Request as Asked, names, on_notes, place_of, standing};

impl<O: Output> Studio<O> {
    /// The effects whose cards show, those of the chosen pad or of the whole track.
    fn row(&self) -> Vec<(DeviceId, &Effect)> {
        self.sound_panel.row(self.song())
    }

    /// The effect at this place in the row.
    pub(super) fn effect_at(&self, place: usize) -> Option<DeviceId> {
        self.row().get(place).map(|(id, _)| *id)
    }

    /// The effects in the row, in its order.
    pub(super) fn effect_ids(&self) -> Vec<DeviceId> {
        self.row().iter().map(|(id, _)| *id).collect()
    }

    /// Where the effect is that changes the notes, if there is one.
    pub(super) fn effect_on_notes(&self) -> Option<usize> {
        on_notes(&self.row())
    }

    /// Where an effect is among those that it can change places with, and how many those are.
    pub(super) fn standing(&self, place: usize) -> (usize, usize) {
        standing(&self.row(), place)
    }

    /// Whether the song has room for an effect like this one. A track has one that changes the
    /// notes.
    pub(super) fn room_for_another(&self, id: DeviceId) -> bool {
        let effect = self.song().effect(id);
        let kind = effect.map(Effect::kind).unwrap_or_default();
        kind != ON_NOTES.1 && self.effect_ids().len() < Track::MOST_EFFECTS && self.room_for(kind)
    }

    /// Whether the song has room for an effect of this type.
    pub(super) fn room_for(&self, kind: &str) -> bool {
        !Effect::kind_is_echo_or_reverb(kind)
            || self.song().echoes_and_reverbs() < Song::MOST_ECHOES_AND_REVERBS
    }

    pub(super) fn effect_name(&self, id: DeviceId) -> String {
        let row = self.row();
        let place = place_of(&row, id).unwrap_or(usize::MAX);
        names(&row, self.sound_panel.is_synth())
            .into_iter()
            .nth(place)
            .unwrap_or_default()
    }

    /// Where the effect is whose controls show, if it is not the instrument.
    pub(super) fn chosen_effect(&self) -> Option<usize> {
        place_of(&self.row(), self.sound_panel.chosen()?)
    }

    /// Does what the row of devices asks for. Without an `event`, the box that finds actions
    /// asks, and the keyboard stays where it was.
    pub(super) fn change_effects(
        &mut self,
        asked: Asked,
        event: Option<&Event>,
        text: &mut TextSystem,
    ) {
        // A widget belongs to a place, so a drag in one would go on with another effect.
        self.cancel_drag(text);
        let mut next = None;
        match asked {
            Asked::ShowInstrument => self.show_device(None),
            Asked::Show(place) => self.show_device(self.effect_at(place)),
            Asked::Add(kind) if kind == ON_NOTES.1 => {
                if let Some(place) = self.effect_on_notes() {
                    self.show_device(self.effect_at(place));
                } else if self.sound_panel.is_synth() {
                    let id = self.song().new_device_id();
                    let effect = Box::new(Effect::new(kind));
                    let add = Command::AddEffect(self.sound_panel.row_chain(), id, 0, effect);
                    self.change_row(add, Some(id));
                }
            }
            Asked::Add(kind) => {
                let id = self.song().new_device_id();
                let effect = Box::new(Effect::new(kind));
                let last = self.effect_ids().len();
                let add = Command::AddEffect(self.sound_panel.row_chain(), id, last, effect);
                let is_full = last + 1 == Track::MOST_EFFECTS && !self.sound_panel.is_synth();
                if self.change_row(add, Some(id)) && is_full {
                    // "+ Effect" cannot keep the keyboard now.
                    next = Some(self.sound_panel.name(Some(last)));
                }
            }
            Asked::ShowPanel(panel) => {
                self.sound_panel.go_to_panel(panel);
                self.show_sound();
            }
            Asked::AddPanel(panel) | Asked::SwitchPanel(panel) | Asked::RemovePanel(panel) => {
                let place = (self.song(), self.tracks.chosen);
                let edits = self.sound_panel.panel_edits(asked, place);
                self.history.end_step();
                match asked {
                    Asked::AddPanel(_) => self.sound_panel.go_to_panel(panel),
                    Asked::RemovePanel(_) => next = Some(self.sound_panel.name(None)),
                    _ => {}
                }
                if !self.change_sound(edits) {
                    // It is there already, and only has to come into view.
                    self.show_sound();
                }
                self.history.end_step();
            }
            Asked::Move(from, to) => {
                if let Some(id) = self.effect_at(from) {
                    self.change_row(Command::MoveEffect(id, to), Some(id));
                }
            }
            Asked::Do(place, choice) => {
                let Some(id) = self.effect_at(place) else {
                    return;
                };
                let chosen = self.sound_panel.chosen();
                match choice {
                    Choice::Switch => {
                        let effect = self.song().effect(id);
                        let on = effect.is_some_and(Effect::is_on);
                        self.change_row(Command::SwitchEffect(id, !on), chosen);
                    }
                    Choice::Duplicate => {
                        let Some(effect) = self.song().effect(id) else {
                            return;
                        };
                        let copy = Box::new(effect.clone());
                        let new = self.song().new_device_id();
                        let chain = self.sound_panel.row_chain();
                        let add = Command::AddEffect(chain, new, place + 1, copy);
                        if self.change_row(add, Some(new)) {
                            next = Some(self.sound_panel.menu(place + 1));
                        }
                    }
                    Choice::Earlier | Choice::Later => {
                        let (among, count) = self.standing(place);
                        let can = match choice {
                            Choice::Earlier => among > 0,
                            _ => among + 1 < count,
                        };
                        if !can {
                            return;
                        }
                        let to = if choice == Choice::Earlier {
                            place.saturating_sub(1)
                        } else {
                            place + 1
                        };
                        if self.change_row(Command::MoveEffect(id, to), chosen) {
                            next = Some(self.sound_panel.menu(to));
                        }
                    }
                    Choice::Remove => {
                        // The effect on notes is before the instrument.
                        let (among, _) = self.standing(place);
                        let before = place.checked_sub(1).filter(|_| among > 0);
                        let device = before.and_then(|place| self.effect_at(place));
                        self.change_row(Command::RemoveEffect(id), device);
                        next = Some(self.sound_panel.name(before));
                    }
                }
            }
        }
        let Some(event) = event else { return };
        if matches!(event, Event::KeyDown { .. }) {
            self.tracks.to_focus = next;
        }
        self.free_space(event, text);
    }

    /// Chooses, adds, changes or takes away a point of an equaliser. Returns the edits, or
    /// `None` if this is about something else.
    pub(super) fn follow_points(&mut self, id: WidgetId, action: &Action) -> Option<Vec<Command>> {
        let song = self.history.song();
        let (effect, followed) = self
            .sound_panel
            .follow_points(&self.tree, id, action, song)?;
        if let Some(point) = followed.scrolls {
            let now = Some((effect, point));
            if self.scrolled_point != now {
                self.history.end_step();
            }
            self.scrolled_point = now;
        }
        if followed.listens {
            let is_on = self.sound.listening().is_some_and(|l| l.effect == effect);
            let chosen = self.sound_panel.chosen_point(effect).flatten();
            let next = chosen.filter(|_| !is_on).map(|place| Listen {
                effect,
                control: ControlId(equaliser::LISTEN.0),
                value: (place + 1) as f32,
            });
            self.sound.listen_to(next, self.history.song());
        }
        if followed.moves_focus {
            self.point_to_focus = Some(effect);
        }
        Some(followed.edits)
    }

    /// Gives the keyboard to the point that is chosen now, if one was just pressed, added or
    /// taken away.
    pub(super) fn focus_point(&mut self) {
        if let Some(effect) = self.point_to_focus.take() {
            self.tracks.to_focus = self.sound_panel.point_focus(effect);
        }
    }

    /// Makes Listen of an equaliser follow the chosen point, and end without one.
    pub(super) fn listen_to_point(&mut self) {
        let Some(listen) = self.sound.listening() else {
            return;
        };
        let Some(chosen) = self.sound_panel.chosen_point(listen.effect) else {
            // It is another kind of effect.
            return;
        };
        let value = chosen.map(|place| (place + 1) as f32);
        let next = value.map(|value| Listen { value, ..listen });
        if next != Some(listen) {
            self.sound.listen_to(next, self.history.song());
        }
    }

    /// Makes one change to the row, as one undo step, and then shows the controls of this
    /// effect, or of the instrument. Returns whether anything changed.
    fn change_row(&mut self, command: Command, shown: Option<DeviceId>) -> bool {
        self.history.end_step();
        self.sound_panel.choose(shown);
        let changed = self.change_sound(vec![command]);
        self.history.end_step();
        changed
    }

    /// Shows the controls of this effect, or of the instrument.
    pub(super) fn show_device(&mut self, effect: Option<DeviceId>) {
        self.sound_panel.go_to(effect);
        self.show_sound();
    }
}
