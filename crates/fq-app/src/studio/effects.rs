//! Choosing, adding and changing the effects on the chosen track.

use fq_devices::equaliser;
use fq_model::{Chain, DeviceId, Effect, TrackId};

use super::context::holds;
use super::*;
use crate::effect_row::{
    self, Choice, FULL, Now, ON_NOTES, Request as Asked, SONG_FULL, names, on_notes, place_of,
    standing,
};
use crate::track_list::short_name;

pub(super) const ONLY_ON_A_SYNTH: &str = "Only a synth can have an Arpeggiator.";
pub(super) const HAS_NOTES: &str = "This track has an Arpeggiator already.";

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

    /// Whether the cards that show are a drum pad's.
    pub(super) fn on_pad(&self) -> bool {
        matches!(self.sound_panel.row_chain(), Chain::Pad(_))
    }

    /// The effect whose card has the keyboard, and what Command and C or V mean then.
    pub(super) fn effect_with_keys(&mut self, action: ActionId) -> Option<(usize, NoteAction)> {
        let ActionId::Note(note @ (NoteAction::Copy | NoteAction::Paste)) = action else {
            return None;
        };
        // The effects of a drum pad are not copied.
        if self.is_in_text() || (note == NoteAction::Copy && self.on_pad()) {
            return None;
        }
        // On a dial of the card, they mean its value.
        if self.acts_on_dial(action) {
            return None;
        }
        // While the box that finds actions is open, what counts is where the keyboard was.
        let focused = if self.shell().is_finder_open() {
            self.finding.back
        } else {
            self.tree.focused()
        }?;
        let count = self.effect_ids().len();
        let place =
            (0..count).find(|place| holds(&self.tree, self.sound_panel.card(*place), focused))?;
        Some((place, note))
    }

    /// Why what was copied cannot go on the chosen track, if it cannot.
    pub(super) fn paste_refusal(&self) -> Option<&'static str> {
        if self.copied_effects.is_empty() {
            return Some("Copy an effect first.");
        }
        self.no_room_on(self.tracks.chosen, &self.copied_effects)
    }

    /// Why these effects cannot all be added to a track, if they cannot.
    pub(super) fn no_room_on(&self, track: TrackId, effects: &[Effect]) -> Option<&'static str> {
        let there = self.song().track(track).map_or(0, |t| t.effects().count());
        if there + effects.len() > Track::MOST_EFFECTS {
            return Some(FULL);
        }
        if effects.iter().any(|effect| effect.kind() == ON_NOTES.1) {
            let track = self.song().track(track)?;
            if track.kind() != Track::SYNTH {
                return Some(ONLY_ON_A_SYNTH);
            }
            if track
                .effects()
                .any(|(_, effect)| effect.kind() == ON_NOTES.1)
            {
                return Some(HAS_NOTES);
            }
        }
        let more = effects.iter().filter(|e| e.is_echo_or_reverb()).count();
        let total = self.song().echoes_and_reverbs() + more;
        (more > 0 && total > Song::MOST_ECHOES_AND_REVERBS).then_some(SONG_FULL)
    }

    /// Adds what was copied after the other effects of the chosen track, as one undo step.
    fn paste_effects(&mut self) {
        if let Some(reason) = self.paste_refusal() {
            self.note_message = Some(reason.into());
            return;
        }
        let track = self.tracks.chosen;
        let there = self.song().track(track).map_or(0, |t| t.effects().count());
        // Each gets its id after the ones before it.
        let mut song = self.song().clone();
        let mut edits = Vec::new();
        let mut last = None;
        for (place, effect) in self.copied_effects.iter().enumerate() {
            let id = song.new_device_id();
            let effect = Box::new(effect.clone());
            // The one on notes goes before the instrument, and the others at the end.
            let is_notes = effect.kind() == ON_NOTES.1;
            let place = if is_notes { 0 } else { there + place };
            let add = Command::AddEffect(Chain::Track(track), id, place, effect);
            if song.apply(add.clone()).is_ok() {
                edits.push(add);
                last = Some(id);
            }
        }
        // The cards of a drum pad give way to those of the whole track, which got them.
        if self.on_pad() {
            self.sound_panel.choose_pad(None);
        }
        self.history.end_step();
        self.sound_panel.go_to(last);
        self.change_sound(edits);
        self.history.end_step();
    }

    /// Why an effect cannot go on to another track, if it cannot.
    pub(super) fn send_refusal(
        &self,
        effect: &Effect,
        to: TrackId,
        copy: bool,
    ) -> Option<&'static str> {
        if copy {
            return self.no_room_on(to, std::slice::from_ref(effect));
        }
        // A move leaves the song with as many as before.
        if Self::is_on_notes(effect) {
            return self.no_room_on(to, std::slice::from_ref(effect));
        }
        let there = self.song().track(to).map_or(0, |t| t.effects().count());
        (there >= Track::MOST_EFFECTS).then_some(FULL)
    }

    /// The label for an effect that is dragged on to a track: what would happen, or why not.
    pub(super) fn drop_label(&self, id: DeviceId, to: TrackId, copy: bool) -> String {
        let effect = self.song().effect(id);
        let refusal = effect.and_then(|effect| self.send_refusal(effect, to, copy));
        if let Some(reason) = refusal {
            return reason.into();
        }
        let track = self.song().track(to);
        let track = track.map(|track| short_name(track.info()));
        let verb = if copy { "Copy" } else { "Move" };
        let (name, track) = (self.effect_name(id), track.unwrap_or_default());
        format!("{verb} {name} to {track}")
    }

    /// Moves or copies an effect to the end of another track's row, as one undo step. It
    /// keeps every setting, and whether it is on.
    pub(super) fn send_effect(&mut self, id: DeviceId, to: TrackId, copy: bool) {
        let Some(effect) = self.song().effect(id).cloned() else {
            return;
        };
        if let Some(reason) = self.send_refusal(&effect, to, copy) {
            self.note_message = Some(reason.into());
            return;
        }
        // A new id, so that nothing that was ringing on the old track goes with it.
        let new = self.song().new_device_id();
        let there = self.song().track(to).map_or(0, |t| t.effects().count());
        let mut edits = Vec::new();
        if !copy {
            // Before the add, so that a song full of Echoes has room for it.
            edits.push(Command::RemoveEffect(id));
            if self.sound_panel.chosen() == Some(id) {
                self.sound_panel.choose(None);
            }
        }
        edits.push(Command::AddEffect(
            Chain::Track(to),
            new,
            there,
            Box::new(effect),
        ));
        self.history.end_step();
        self.change_sound(edits);
        self.history.end_step();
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

    /// How this effect is now, for its menus.
    pub(super) fn effect_now(&self, id: DeviceId) -> Now {
        Now {
            on: self.song().effect(id).is_some_and(Effect::is_on),
            plays: effect_row::plays(self.song(), id),
            hears_change: self.sound.change_of(self.song()) == Some(id),
            room: self.room_for_another(id),
            on_pad: self.on_pad(),
        }
    }

    /// Says so while only what an effect changes is heard.
    pub(super) fn change_text(&self) -> Option<String> {
        let id = self.sound.change_of(self.song())?;
        let track = self.song().track(self.tracks.chosen)?;
        let after_synth = track.kind() == Track::SYNTH;
        let pads = track
            .pads()
            .map(|(_, pad)| (pad.effects().collect(), false, Some(&pad.info().name)));
        let own = (track.effects().collect(), after_synth, None);
        let mut rows = std::iter::once(own).chain(pads);
        rows.find_map(|(row, after_synth, pad): (Vec<_>, bool, Option<&String>)| {
            let place = place_of(&row, id)?;
            let name = names(&row, after_synth).into_iter().nth(place)?;
            // Each pad has effects of its own, so say which one this is.
            Some(match pad {
                Some(pad) => format!("You hear only what {name} changes on {pad}."),
                None => format!("You hear only what {name} changes."),
            })
        })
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
        // Effects are those of one pad at a time.
        if self.sound_panel.is_several() {
            self.sound_panel.choose_pad(self.sound_panel.pad());
            self.show_sound();
        }
        let mut next = None;
        match asked {
            Asked::Paste => self.paste_effects(),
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
            Asked::ShowWave(wave) => {
                self.sound_panel.go_to_wave(wave);
                self.show_sound();
            }
            Asked::AddWave | Asked::SwitchWave(_) | Asked::RemoveWave(_) => {
                let place = (self.song(), self.tracks.chosen);
                let edits = self.sound_panel.panel_edits(asked, place);
                let added = self.sound_panel.next_wave();
                self.history.end_step();
                match asked {
                    Asked::AddWave => added.into_iter().for_each(|wave| {
                        self.sound_panel.go_to_wave(wave);
                    }),
                    Asked::RemoveWave(_) => next = self.sound_panel.add_wave(),
                    _ => {}
                }
                self.change_sound(edits);
                self.history.end_step();
            }
            Asked::Move(from, to) => {
                if let Some(id) = self.effect_at(from) {
                    self.change_row(Command::MoveEffect(id, to), Some(id));
                }
            }
            Asked::Do(place, choice) => {
                if choice == Choice::CopyAll {
                    let row = self.row();
                    let all = row.iter().map(|(_, effect)| (*effect).clone());
                    self.copied_effects = all.collect();
                    self.show_copied();
                    return;
                }
                let Some(id) = self.effect_at(place) else {
                    return;
                };
                let chosen = self.sound_panel.chosen();
                match choice {
                    Choice::CopyAll => {}
                    Choice::Copy => {
                        self.copied_effects = self.song().effect(id).cloned().into_iter().collect();
                        self.show_copied();
                    }
                    Choice::Switch => {
                        let effect = self.song().effect(id);
                        let on = effect.is_some_and(Effect::is_on);
                        self.change_row(Command::SwitchEffect(id, !on), chosen);
                    }
                    Choice::HearChange => {
                        // It is no edit, so there is nothing to undo.
                        let song = self.history.song();
                        let other = self.sound.change_of(song) != Some(id);
                        self.sound.hear_change(other.then_some(id), song);
                        self.show_sound();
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

    /// Lets "Paste effect" be chosen, now that there is something to paste.
    fn show_copied(&mut self) {
        self.sound_panel.can_paste = !self.copied_effects.is_empty();
        self.show_sound();
        let song = self.song().clone();
        self.show_strips(&song);
    }

    /// Shows the controls of this effect, or of the instrument.
    pub(super) fn show_device(&mut self, effect: Option<DeviceId>) {
        self.sound_panel.go_to(effect);
        self.show_sound();
    }
}
