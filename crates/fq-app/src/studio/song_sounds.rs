//! Opening the window of the sounds in the song, and doing what it asks.

use fq_model::SoundNote;

use super::*;
use crate::{rack, song_sounds, sounds_window::Asked};

impl<O: Output> Studio<O> {
    pub(super) fn open_song_sounds(&mut self, text: &mut TextSystem) {
        if self.tree.is_dragging() || self.shell().is_sounds_open() {
            return;
        }
        self.sounds_back = if self.finish_renaming(true) {
            let [name, ..] = self.tracks.list.controls(self.chosen_place());
            Some(name)
        } else {
            self.tree.focused()
        };
        let media = self.files.media();
        let has = |file: &str| media.as_ref().is_none_or(|media| media.has(file));
        let song = self.history.song();
        let listed = song_sounds::list(song, |recorded| self.packs.origin(recorded), has);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let note = |file: &str| song.sound_note(file);
        self.sounds_window
            .show(&mut self.tree, &listed, note, &mut services);
        self.sounds_listed = listed;
        self.sound_typing = None;
        self.shell().set_sounds_open(true);
        self.tree.set_tab_within(Some(self.ids.sounds));
        self.tracks.to_focus = Some(self.sounds_window.first());
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
        self.move_keyboard(text);
    }

    fn close_song_sounds(&mut self) {
        self.shell().set_sounds_open(false);
        self.tree.set_tab_within(None);
        self.sound_typing = None;
        self.history.end_step();
    }

    pub(super) fn follow_sounds_window(&mut self, asked: Asked, text: &mut TextSystem) {
        match asked {
            Asked::Typed(file, note) => self.type_about_sound(file, note),
            Asked::Copy => {
                let all = song_sounds::as_text(self.history.song(), &self.sounds_listed);
                match self.clipboard.write(&all) {
                    Ok(()) => self.sounds_window.copied(&mut self.tree),
                    Err(error) => self.clipboard_error = Some(error),
                }
            }
            Asked::Close => {
                self.close_song_sounds();
                self.tracks.to_focus = self.sounds_back.take();
                self.move_keyboard(text);
            }
            Asked::Show(place) => {
                let Some(used) = self.sounds_listed.get(place) else {
                    return;
                };
                let (track, pad) = used.first;
                self.close_song_sounds();
                self.sounds_back = None;
                self.cancel_drag(text);
                self.set_chosen(track);
                // Before the pad is chosen, because a track that is new to the panel forgets
                // which pad was chosen.
                self.show_song();
                if pad.is_some() {
                    self.sound_panel.choose_pad(pad);
                    // A rack shows sixteen pads at a time.
                    if let Some(pad) = pad.and_then(|id| self.song().pad(id)) {
                        let bank = rack::bank_of(pad.info().note);
                        self.sound_panel.show_bank(bank);
                    }
                    self.run(ActionId::ShowSound, false, text);
                    self.show_song();
                }
                let [name, ..] = self.tracks.list.controls(self.chosen_place());
                self.tracks.to_focus = Some(name);
                self.move_keyboard(text);
            }
        }
    }

    /// Everything typed about one file, while the window stays open, is one step to undo.
    fn type_about_sound(&mut self, file: String, note: SoundNote) {
        let step = self.sound_typing.take();
        let step = step.and_then(|(of, step)| (of == file).then_some(step));
        let command = Command::SetSoundNote(file.clone(), note);
        if let Ok(step) = self.history.apply_to(step, &[command]) {
            self.sound_typing = Some((file, step));
        }
    }
}
