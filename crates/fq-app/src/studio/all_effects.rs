//! What the list of every effect does to the song.

use fq_model::DeviceId;

use super::*;
use crate::effects_list::Asked;

impl<O: Output> Studio<O> {
    /// Shows the list in the Mixer, or its strips again.
    pub(super) fn show_all_effects(&mut self, open: bool) {
        self.mixer.set_page(&mut self.tree, open);
        self.show_effects_list();
        self.show_mixer_parts();
    }

    pub(super) fn show_effects_list(&mut self) {
        self.mixer.show_effects(&mut self.tree, self.history.song());
    }

    pub(super) fn follow_effects_list(
        &mut self,
        asked: Asked,
        event: &Event,
        text: &mut TextSystem,
    ) {
        match asked {
            // The same edits as the card of an effect makes.
            Asked::Switch(id) => {
                if let Some(on) = self.song().effect(id).map(fq_model::Effect::is_on) {
                    self.one_step(vec![Command::SwitchEffect(id, !on)]);
                }
            }
            Asked::Move(id, to) => {
                self.one_step(vec![Command::MoveEffect(id, to)]);
            }
            Asked::Remove(ids) => {
                let commands = ids.into_iter().map(Command::RemoveEffect).collect();
                self.one_step(commands);
            }
            Asked::Open(id) => self.open_effect(id, event, text),
            Asked::Close => {
                self.show_all_effects(false);
                self.tracks.to_focus = Some(self.mixer.panel().focus);
            }
        }
    }

    /// Shows the Sound tab at the card of this effect.
    fn open_effect(&mut self, id: DeviceId, event: &Event, text: &mut TextSystem) {
        let mut tracks = self.song().tracks().enumerate();
        let found: Option<(usize, Option<fq_model::PadId>)> =
            tracks.find_map(|(place, (_, track))| {
                if track.effects().any(|(other, _)| other == id) {
                    return Some((place, None));
                }
                let mut pads = track.pads();
                let pad = pads.find(|(_, pad)| pad.effects().any(|(other, _)| other == id));
                pad.map(|(pad, _)| (place, Some(pad)))
            });
        drop(tracks);
        let Some((place, pad)) = found else {
            return;
        };
        self.choose_place(place, text);
        self.sound_panel.choose_pad(pad);
        self.sound_panel.go_to(Some(id));
        self.show_sound();
        self.show_panel(SOUND, false);
        self.bring_main();
        if matches!(event, Event::KeyDown { .. }) {
            let place = self.effect_ids().iter().position(|other| *other == id);
            self.tracks.to_focus = place.map(|place| self.sound_panel.name(Some(place)));
        } else {
            self.free_space(event, text);
        }
    }
}
