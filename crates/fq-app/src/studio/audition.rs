//! Trying what a list offers where it sits. Each item that is highlighted in a list of presets,
//! ready-made settings or effects is put on at once, Escape or a click outside puts back
//! what was there, and choosing one keeps it as a single step to undo.

use fq_devices::one_drum::DRUMS;
use fq_model::{DeviceId, Effect, Pad, PadId};
use fq_ui::{
    menu::{MenuButton, MenuItem},
    tree::Action,
};

use super::*;
use crate::{
    effect_row::{self, EFFECTS},
    rack,
};

/// What the picker swaps.
#[derive(Clone, Copy)]
pub(super) enum Swapped {
    Effect(DeviceId),
    Pad(PadId),
}

/// What is being tried, from one list.
pub(super) struct Audition {
    /// The list.
    menu: WidgetId,
    /// The item that is highlighted.
    item: usize,
    /// The step that has what is highlighted, if it changed the song.
    step: Option<StepId>,
}

impl<O: Output> Studio<O> {
    /// Takes in what was done to a list that tries what it highlights. Returns whether the
    /// action has been dealt with.
    pub(super) fn follow_audition(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        let is_ours = self.audition.as_ref().is_some_and(|a| a.menu == id);
        match *action {
            Action::Highlighted(item) => {
                self.audition(id, item, text);
                true
            }
            Action::Closed if is_ours || id == self.ids.picker => {
                self.end_audition();
                true
            }
            // What was highlighted is on already, and stays. Anything else takes its place.
            Action::Chosen(item) if is_ours || id == self.ids.picker => {
                let tried = self.audition.as_ref().is_some_and(|a| a.item == item);
                if tried {
                    self.audition = None;
                } else {
                    self.end_audition();
                }
                let swapped = id == self.ids.picker;
                if swapped && !tried {
                    self.swap(item);
                }
                // A setting is then chosen as usual, which changes nothing twice.
                swapped
            }
            _ => false,
        }
    }

    /// Puts back what was there before the audition.
    pub(super) fn end_audition(&mut self) {
        if let Some(audition) = self.audition.take() {
            self.take_back_audition(audition.step);
        }
    }

    fn take_back_audition(&mut self, step: Option<StepId>) {
        let Some(step) = step.filter(|step| self.history.is_latest(*step)) else {
            return;
        };
        let undone = self.history.replace_step(Some(step), &[]);
        debug_assert!(undone.is_ok(), "{undone:?}");
        self.show_song();
    }

    fn audition(&mut self, menu: WidgetId, item: usize, text: &mut TextSystem) {
        // The sidebar's own try carries on being what it was.
        self.keep_tried();
        if let Some(audition) = self.audition.take() {
            self.take_back_audition(audition.step);
        }
        let before = self.history.latest_step();
        let heard = self.try_item(menu, item, text);
        let step = self.history.latest_step();
        let step = step.filter(|step| Some(*step) != before);
        self.audition = Some(Audition { menu, item, step });
        if heard && step.is_some() && !self.is_playing() {
            self.hear_audition();
        }
    }

    /// Puts on what this item of a list stands for. Returns whether it stands for a sound.
    fn try_item(&mut self, menu: WidgetId, item: usize, text: &mut TextSystem) -> bool {
        if menu == self.ids.picker {
            self.swap(item);
            return true;
        }
        let chosen = Action::Chosen(item);
        if let Some(preset) = self.sound_panel.preset_of(menu, &chosen) {
            self.run(ActionId::Preset(preset), false, text);
            return true;
        }
        if self.sound_panel.is_setting(menu, item) {
            let place = (self.history.song(), self.tracks.chosen);
            let edits = self.sound_panel.respond(menu, &chosen, place);
            self.history.end_step();
            self.change_sound(edits);
            self.history.end_step();
            return true;
        }
        false
    }

    /// A note on the chosen track, or on the chosen drum.
    fn hear_audition(&mut self) {
        let (mut pitch, velocity) = TRY_SOUND;
        if let Some(pad) = self.sound_panel.pad() {
            let track = self.song().track(self.tracks.chosen);
            let mut pads = track.into_iter().flat_map(Track::pads);
            let note = pads.find(|(id, _)| *id == pad);
            pitch = note.map_or(pitch, |(_, pad)| pad.info().note);
        }
        self.sound.preview(pitch, velocity, self.history.song());
    }

    /// Opens the list of effects that the one at this place can be swapped for.
    pub(super) fn open_swap(&mut self, place: usize) {
        let Some((id, kind)) = self.effect_at(place).and_then(|id| {
            let kind = self.song().effect(id)?.kind().to_owned();
            Some((id, kind))
        }) else {
            return;
        };
        // However it was asked for.
        if !effect_row::can_swap(&kind) {
            return;
        }
        let current = EFFECTS.iter().position(|(_, other)| *other == kind);
        let items = EFFECTS.map(|(name, other)| {
            let item = MenuItem::new(name).ticked(other == kind);
            // A song has room for only so many of these.
            let takes =
                other == kind || Effect::kind_is_echo_or_reverb(&kind) || self.room_for(other);
            if takes { item } else { item.disabled() }
        });
        let below = self.sound_panel.menu(place);
        self.open_picker(Swapped::Effect(id), below, items.into(), current);
    }

    /// Opens the list of drum sounds that this pad's can be swapped for.
    pub(super) fn open_pad_swap(&mut self, id: PadId) {
        let Some((note, current)) = self.song().pad(id).map(|pad| {
            let current = rack::drum_of(pad.kind());
            (pad.info().note, current)
        }) else {
            return;
        };
        let Some(below) = self.sound_panel.pad_widget(note) else {
            return;
        };
        let items = DRUMS.iter().enumerate();
        let items = items
            .map(|(i, drum)| MenuItem::new(drum.name).ticked(current == Some(i)))
            .collect();
        self.open_picker(Swapped::Pad(id), below, items, current);
    }

    /// Opens the picker under this widget, with the current one highlighted.
    fn open_picker(
        &mut self,
        swapping: Swapped,
        below: WidgetId,
        items: Vec<MenuItem>,
        current: Option<usize>,
    ) {
        let at = self.tree.rect(below);
        if let Some(shell) = self.tree.get_mut::<Shell>(self.tree.root()) {
            shell.picker_at = [at.x, at.y + at.h];
        }
        let picker = self.tree.get_mut::<MenuButton>(self.ids.picker);
        let picker = picker.expect("this widget is the picker");
        picker.open_at(items);
        picker.start_at(Some(current.unwrap_or(0)));
        self.swapping = Some(swapping);
        self.context.focus_picker = true;
    }

    /// Puts what is at this item of the picker where the old one is.
    fn swap(&mut self, item: usize) {
        match self.swapping {
            Some(Swapped::Effect(old)) => self.swap_effect(old, item),
            Some(Swapped::Pad(pad)) => self.swap_pad(pad, item),
            None => {}
        }
    }

    /// Gives the pad the drum sound at this place, keeping its place, level and effects.
    fn swap_pad(&mut self, id: PadId, item: usize) {
        let song = self.song();
        let track = self.tracks.chosen;
        let Some((old, drum)) = song.pad(id).zip(DRUMS.get(item)) else {
            return;
        };
        let kind = rack::drum_id(drum.kind);
        if old.kind() == kind {
            return;
        }
        let mut info = old.info().clone();
        // A name that was typed in stays. One that came with the sound follows it.
        let was = rack::drum_of(old.kind()).map(|place| DRUMS[place].name);
        if was == Some(info.name.as_str()) {
            info.name = drum.name.into();
        }
        let cuts = song.track(track).into_iter().flat_map(Track::pads);
        let cuts = cuts.filter(|(_, pad)| pad.info().cut_by.contains(&id));
        let new = Pad::new(info, song.new_device_id()).with_kind(kind);
        let new = old
            .effects()
            .fold(new, |new, (id, effect)| new.with_effect(id, effect.clone()))
            .with_cuts(cuts.map(|(id, _)| id));
        let edits = [
            Command::RemovePad(id),
            Command::AddPad(track, id, Box::new(new)),
        ];
        self.history.end_step();
        if self.history.apply_to(None, &edits).is_err() {
            return;
        }
        self.history.end_step();
        self.sound_panel.choose_pad(Some(id));
        self.show_song();
    }

    /// Puts the effect at this item of the list where the chosen one is.
    fn swap_effect(&mut self, old: DeviceId, item: usize) {
        let Some((_, kind)) = EFFECTS.get(item) else {
            return;
        };
        let row = self.effect_ids();
        let Some(place) = row.iter().position(|id| *id == old) else {
            return;
        };
        if self
            .song()
            .effect(old)
            .is_none_or(|effect| effect.kind() == *kind)
        {
            return;
        }
        let new = self.song().new_device_id();
        let chain = self.sound_panel.row_chain();
        // Removed first, so that a song full of Echoes has room for this one.
        let edits = [
            Command::RemoveEffect(old),
            Command::AddEffect(chain, new, place, Box::new(Effect::new(*kind))),
        ];
        self.history.end_step();
        if self.history.apply_to(None, &edits).is_err() {
            return;
        }
        self.history.end_step();
        self.sound_panel.choose(Some(new));
        self.show_song();
    }
}
