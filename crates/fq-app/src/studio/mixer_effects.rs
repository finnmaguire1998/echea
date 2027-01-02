//! What the lists of effects in the Mixer do to the song.

use fq_model::{Chain, DeviceId, Effect, TrackId};

use super::context::Subject;
use super::*;
use crate::{
    drop::Sign,
    effect_row::{ON_NOTES, Request as EffectRequest, on_notes},
    mixer::Asked,
    track_list::short_name,
};

/// What the menu of an effect in a strip offers.
#[derive(Clone, Copy)]
pub(super) enum EffectAction {
    Open,
    Switch,
    Up,
    Down,
    /// Ask which track to move or copy it to.
    Choose {
        copy: bool,
    },
}

/// An effect whose name is being dragged.
pub struct Held {
    effect: DeviceId,
    name: String,
    from: TrackId,
    /// The strip and line that it would go to.
    to: Option<(usize, usize)>,
    sign: Option<Sign>,
}

impl<O: Output> Studio<O> {
    /// Does what was asked of the effects of the track at this place.
    pub(super) fn follow_mixer_effect(
        &mut self,
        place: usize,
        asked: Asked,
        event: &Event,
        text: &mut TextSystem,
    ) {
        let Some(track) = self.track_at(place) else {
            return;
        };
        let at = |studio: &Self, row| studio.mixer.effect(place, row).map(|fx| fx.id);
        match asked {
            Asked::Open(row) => {
                if let Some(effect) = at(self, row) {
                    self.open_card(place, effect, text);
                }
            }
            Asked::Menu(row, beside) => {
                if let Some(effect) = at(self, row) {
                    let subject = Subject::MixerEffect {
                        track,
                        effect,
                        beside,
                    };
                    self.show_beside(subject, beside);
                }
            }
            Asked::Switch(row) => {
                if let Some(effect) = at(self, row) {
                    let on = self.song().effect(effect).is_some_and(Effect::is_on);
                    self.edit_from_mixer(Command::SwitchEffect(effect, !on), text);
                    self.free_space(event, text);
                }
            }
            Asked::Add(kind) => self.add_from_mixer(track, kind, text),
            Asked::Paste => {
                // The same as on the Sound tab, which is where what was pasted shows.
                self.choose_place(place, text);
                self.change_effects(EffectRequest::Paste, Some(event), text);
            }
            Asked::Lift(row) => {
                let point = match *event {
                    Event::PointerMove { point } => point,
                    _ => return,
                };
                let effect = self.mixer.effect(place, row);
                let Some((effect, name)) = effect.map(|fx| (fx.id, fx.name.clone())) else {
                    return;
                };
                let to = self.mixer.drop_at(&self.tree, point);
                self.mixer_drag = Some(Held {
                    effect,
                    name,
                    from: track,
                    to,
                    sign: None,
                });
                self.say_where(text);
            }
            Asked::Drop(_, done) => self.let_go_of_effect(done, text),
            Asked::Step(row, [sideways, upright]) => {
                let copy = matches!(event, Event::KeyDown { modifiers, .. } if modifiers.word);
                let Some(effect) = at(self, row) else { return };
                if sideways == 0 {
                    let to = row.saturating_add_signed(upright.into());
                    if self.move_in_strip(effect, track, to, text) {
                        self.keep_keys_on(place, effect);
                    }
                } else {
                    let to = place.saturating_add_signed(sideways.into());
                    if let Some(other) = self.track_at(to).filter(|other| *other != track) {
                        self.send_from_mixer(effect, other, copy, text);
                        if !copy {
                            self.choose_place(to, text);
                            // It is last there, with an id of its own.
                            let row = self.song().track(other);
                            let last = row.and_then(|t| t.effects().last());
                            if let Some((new, _)) = last {
                                self.keep_keys_on(to, new);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Opens a menu below a control of a strip.
    pub(super) fn show_beside(&mut self, subject: Subject, beside: WidgetId) -> bool {
        let rect = self.tree.rect(beside);
        self.show_context(subject, [rect.x, rect.y + rect.h])
    }

    /// Does what the menu of an effect in a strip asks for.
    pub(super) fn do_for_mixer_effect(
        &mut self,
        (track, effect): (TrackId, DeviceId),
        action: EffectAction,
        beside: WidgetId,
        text: &mut TextSystem,
    ) {
        let Some((place, row)) = self.place_of_effect(track, effect) else {
            return;
        };
        match action {
            EffectAction::Open => self.open_card(place, effect, text),
            EffectAction::Switch => {
                let on = self.song().effect(effect).is_some_and(Effect::is_on);
                self.edit_from_mixer(Command::SwitchEffect(effect, !on), text);
            }
            EffectAction::Up => {
                self.move_in_strip(effect, track, row.saturating_sub(1), text);
            }
            EffectAction::Down => {
                self.move_in_strip(effect, track, row + 1, text);
            }
            EffectAction::Choose { copy } => {
                let subject = Subject::MixerSend {
                    effect,
                    copy,
                    beside,
                };
                self.show_beside(subject, beside);
            }
        }
    }

    /// The place of the track, and of the effect on it.
    pub(super) fn place_of_effect(
        &self,
        track: TrackId,
        effect: DeviceId,
    ) -> Option<(usize, usize)> {
        let mut tracks = self.song().tracks().enumerate();
        let (place, (_, found)) = tracks.find(|(_, (id, _))| *id == track)?;
        let row = found.effects().position(|(id, _)| id == effect)?;
        Some((place, row))
    }

    /// The other tracks that can take this effect, by moving or by copying it.
    pub(super) fn tracks_that_take(&self, effect: DeviceId, copy: bool) -> Vec<(TrackId, String)> {
        let Some(found) = self.song().effect(effect) else {
            return Vec::new();
        };
        let tracks = self.song().tracks();
        let others = tracks.filter(|(id, track)| {
            let has = track.effects().any(|(other, _)| other == effect);
            !has && self.send_refusal(found, *id, copy).is_none()
        });
        others
            .map(|(id, track)| (id, short_name(track.info())))
            .collect()
    }

    /// Whether an effect can go up, and down, in its strip.
    pub(super) fn can_step(&self, track: TrackId, effect: DeviceId) -> (bool, bool) {
        let Some(found) = self.song().track(track) else {
            return (false, false);
        };
        let row: Vec<_> = found.effects().collect();
        let notes = on_notes(&row);
        let at = row.iter().position(|(id, _)| *id == effect);
        let Some(at) = at.filter(|at| notes != Some(*at)) else {
            return (false, false);
        };
        let first = usize::from(notes.is_some());
        (at > first, at + 1 < row.len())
    }

    pub(super) fn send_from_menu(
        &mut self,
        effect: DeviceId,
        to: TrackId,
        copy: bool,
        text: &mut TextSystem,
    ) {
        self.send_from_mixer(effect, to, copy, text);
    }

    /// Gives the keyboard to the name of this effect, wherever it is now.
    fn keep_keys_on(&mut self, place: usize, effect: DeviceId) {
        let song = self.song();
        let track = song.tracks().nth(place);
        let row = track.and_then(|(_, track)| track.effects().position(|(id, _)| id == effect));
        let name = row.and_then(|row| {
            let more = || self.mixer.effect_more(place);
            let name = self.mixer.effect_name(place, row);
            name.or_else(|| (row >= crate::mixer_effects::SHOWN).then(more))
        });
        self.tracks.to_focus = name.or(Some(self.mixer.name(place)));
    }

    /// Makes one change, as one undo step. It leaves the Sound tab where it is.
    fn edit_from_mixer(&mut self, command: Command, text: &mut TextSystem) -> bool {
        self.cancel_drag(text);
        self.history.end_step();
        let changed = self.change_sound(vec![command]);
        self.history.end_step();
        changed
    }

    fn add_from_mixer(&mut self, track: TrackId, kind: &'static str, text: &mut TextSystem) {
        let effect = Effect::new(kind);
        if let Some(reason) = self.no_room_on(track, std::slice::from_ref(&effect)) {
            self.note_message = Some(reason.into());
            return;
        }
        let there = self.song().track(track).map_or(0, |t| t.effects().count());
        let id = self.song().new_device_id();
        let add = Command::AddEffect(Chain::Track(track), id, there, Box::new(effect));
        self.edit_from_mixer(add, text);
    }

    /// Chooses the track and shows the card of this effect on the Sound tab.
    fn open_card(&mut self, place: usize, effect: DeviceId, text: &mut TextSystem) {
        self.choose_place(place, text);
        if self.on_pad() {
            self.sound_panel.choose_pad(None);
        }
        self.reveal_panel(SOUND, false);
        self.show_device(Some(effect));
    }

    /// Moves an effect to another line of its own strip. The one on notes stays first.
    /// Returns whether anything changed.
    fn move_in_strip(
        &mut self,
        effect: DeviceId,
        track: TrackId,
        to: usize,
        text: &mut TextSystem,
    ) -> bool {
        let Some(row) = self.song().track(track) else {
            return false;
        };
        let row: Vec<_> = row.effects().collect();
        let notes = on_notes(&row);
        let from = row.iter().position(|(id, _)| *id == effect);
        let (Some(from), Some(last)) = (from, row.len().checked_sub(1)) else {
            return false;
        };
        let first = usize::from(notes.is_some());
        if notes == Some(from) {
            return false;
        }
        let to = to.clamp(first, last);
        to != from && self.edit_from_mixer(Command::MoveEffect(effect, to), text)
    }

    fn send_from_mixer(
        &mut self,
        effect: DeviceId,
        to: TrackId,
        copy: bool,
        text: &mut TextSystem,
    ) {
        self.cancel_drag(text);
        self.send_effect(effect, to, copy);
    }

    /// Says what letting go would do, and marks the strip that it would change.
    pub(super) fn say_where(&mut self, text: &mut TextSystem) {
        let Some(mut held) = self.mixer_drag.take() else {
            return;
        };
        held.sign = held.to.and_then(|(place, _)| {
            let to = self.track_at(place)?;
            let label = if to == held.from {
                format!("Move {}", held.name)
            } else {
                self.drop_label_for(held.effect, &held.name, to, self.option_held)
            };
            let strip = self.mixer.strip_area(&self.tree, place);
            let mut sign = Sign::over(label, strip, self.tree.rect(self.tree.root()).w, text);
            sign.shape(text);
            Some(sign)
        });
        self.mixer_drag = Some(held);
    }

    fn drop_label_for(&self, effect: DeviceId, name: &str, to: TrackId, copy: bool) -> String {
        let effect = self.song().effect(effect);
        if let Some(reason) = effect.and_then(|effect| self.send_refusal(effect, to, copy)) {
            return reason.into();
        }
        let track = self.song().track(to);
        let track = track.map(|track| short_name(track.info()));
        let verb = if copy { "Copy" } else { "Move" };
        format!("{verb} {name} to {}", track.unwrap_or_default())
    }

    fn let_go_of_effect(&mut self, done: bool, text: &mut TextSystem) {
        let Some(held) = self.mixer_drag.take() else {
            return;
        };
        let Some((place, row)) = held.to.filter(|_| done) else {
            return;
        };
        let Some(to) = self.track_at(place) else {
            return;
        };
        if to == held.from {
            self.move_in_strip(held.effect, to, row, text);
        } else {
            self.send_from_mixer(held.effect, to, self.option_held, text);
        }
    }

    pub(super) fn paint_mixer_drag(&self, scene: &mut Scene) {
        // One that was cut short, such as by Undo, has nothing to say.
        let held = self.mixer_drag.as_ref().filter(|_| self.tree.is_dragging());
        if let Some(sign) = held.and_then(|held| held.sign.as_ref()) {
            sign.paint(self.tree.theme(), scene);
        }
    }

    #[cfg(test)]
    pub(super) fn mixer_label(&self) -> Option<&str> {
        let held = self.mixer_drag.as_ref().filter(|_| self.tree.is_dragging());
        held.and_then(|held| held.sign.as_ref())
            .map(|sign| sign.label.as_str())
    }

    #[cfg(test)]
    pub(super) fn mixer_label_area(&self) -> Option<Rect> {
        let sign = self.mixer_drag.as_ref()?.sign.as_ref()?;
        Some(sign.area())
    }

    /// Whether an effect of this kind changes notes, and so is only for a synth.
    pub(super) fn is_on_notes(effect: &Effect) -> bool {
        effect.kind() == ON_NOTES.1
    }
}
