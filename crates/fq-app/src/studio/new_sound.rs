//! The sound that new synth tracks start with.

use super::{
    instrument::{first_sound, usual_sound},
    *,
};
use crate::instruments::{Item, items};

impl<O: Output> Studio<O> {
    /// Chooses the sound for new synth tracks, or with `None` the usual one again. Tracks
    /// that are in the song stay as they are.
    pub(super) fn choose_new_sound(&mut self, item: Option<Item>) {
        self.new_sound = item.map(|item| NewSound {
            id: item.id,
            name: item.name.to_owned(),
        });
        new_sound_file::save(self.folder.as_deref(), self.new_sound.as_ref());
        self.show_new_sound();
    }

    /// Ticks the chosen sound in the list.
    pub(super) fn show_new_sound(&mut self) {
        let chosen = self.new_sound.as_ref().map(|sound| sound.id);
        self.instruments.show_new_sound(&mut self.tree, chosen);
    }

    /// Adds a synth track with the chosen sound. Returns `false` if none was chosen, so that
    /// the caller adds one with the usual sound.
    pub(super) fn add_chosen_sound(&mut self, text: &mut TextSystem) -> bool {
        let Some(chosen) = self.new_sound.clone() else {
            return false;
        };
        let found = items(&self.all_sounds())
            .into_iter()
            .find(|item| item.id == chosen.id && !super::instrument::is_drums(item.kind));
        let Some(item) = found else {
            self.add_usual();
            self.note_message = Some(format!(
                "“{}” is not here any more, so the new track has the usual sound.",
                chosen.name
            ));
            return true;
        };
        if crate::own_sounds::is_own(item.id) {
            if self.add_own_track(item.id, text) {
                self.reveal_panel(NOTES, true);
            }
        } else if item.kind == Track::RECORDED {
            // It is copied into the song first, and the track comes with it.
            if self.bring_recorded(item, true) {
                self.mark_coming_as_added();
            }
        } else if self.new_track(item.kind, first_sound(item.kind, Some(item.id)), text) {
            self.reveal_panel(NOTES, true);
        }
        true
    }

    /// Adds a synth track with the usual sound, and shows its notes.
    pub(super) fn add_usual(&mut self) {
        let start = self.start_of(Track::SYNTH).cloned();
        let (add, id, clip) =
            self.track_for(self.history.song(), None, |song, track| match &start {
                Some(held) => crate::own_sounds::started(song, held, &track),
                None => track.with_kind(Track::SYNTH).with_sound(usual_sound()),
            });
        self.history.end_step();
        if self.history.apply(add).is_err() {
            return;
        }
        self.history.end_step();
        self.set_chosen(id);
        self.tracks.clip = Some(clip);
        self.show_song();
        self.reveal_panel(NOTES, true);
    }
}
