//! What the Instruments panel does to the song.

use fq_devices::{drum_kit, phrases, presets::PresetId};
use fq_model::Track;
use fq_ui::tree::Services;

use super::{
    instrument::{first_sound, is_drums},
    *,
};
use crate::{
    instruments::{INSTRUMENTS_TAB, Item, Request as Asked},
    rack,
    sound::PhraseOn,
    track_list::{Landing, short_name},
};

/// A sound that is being dragged, and where it would land.
#[derive(Clone, Copy)]
pub struct Dragged {
    item: Item,
    drop: Option<Landing>,
}

impl<O: Output> Studio<O> {
    pub(super) fn use_instruments(&mut self, asked: Asked, text: &mut TextSystem) {
        match asked {
            Asked::Use(item) => self.use_sound(item, text),
            Asked::Add(item) => self.add_sound(item, text),
            Asked::Again(item) => self.hear_phrase(item),
            Asked::Dragged(item, point) => self.drag_sound(item, point),
            Asked::Dropped(keep) => {
                let dragged = self.dragged.take();
                self.tracks.list.show_drop(&mut self.tree, None);
                self.note_message = None;
                match dragged.filter(|_| keep) {
                    Some(Dragged {
                        item,
                        drop: Some(Landing::Track(place)),
                    }) => {
                        self.choose_place(place, text);
                        self.use_sound(item, text);
                    }
                    Some(Dragged {
                        item,
                        drop: Some(Landing::New),
                    }) => self.add_sound(item, text),
                    _ => {}
                }
            }
            Asked::Searched => {
                self.instruments.filter(&mut self.tree);
                self.search_files();
                self.show_rail();
            }
            Asked::Folded => self.save_instruments(),
            Asked::More => self.open_packs(text),
            Asked::OtherTab => {
                let other = 1 - self.instruments.tab(&self.tree);
                self.open_tab(other);
            }
            // `respond` sends these to the Files tab itself.
            Asked::Files => {}
            // Escape empties the box, and leaves it once it is empty.
            Asked::ClearSearch => {
                let mut services = Services {
                    text,
                    clipboard: &mut *self.clipboard,
                };
                if !self.instruments.clear_search(&mut self.tree, &mut services) {
                    self.tree.clear_focus(&mut services);
                    self.to_panel = true;
                }
                self.search_files();
                self.show_rail();
            }
        }
    }

    /// Gives the chosen track this sound, and lets it be heard.
    fn use_sound(&mut self, item: Item, text: &mut TextSystem) {
        self.stop_phrase();
        if item.kind == Track::RECORDED {
            let track = self.song().track(self.tracks.chosen);
            if track.and_then(lit_sound) != Some(item.id) {
                self.bring_recorded(item, false);
            } else if !self.is_playing() {
                let (pitch, velocity) = TRY_SOUND;
                self.sound.preview(pitch, velocity, self.history.song());
            }
            return;
        }
        let track = self.song().track(self.tracks.chosen);
        // A kit sets the drums on the pads of a rack, which stay where they are.
        if item.kind == drum_kit::ID && track.is_some_and(|track| track.kind() == Track::RACK) {
            self.use_kit(item.id);
            if !self.is_playing() {
                self.try_sound(item);
            }
            return;
        }
        // What it has may have been changed by hand, which choosing it again would lose.
        if track.and_then(lit_sound) != Some(item.id) {
            self.show_device(None);
            if !self.change_instrument(item.kind, Some(item.id), text) {
                self.note_message = Some(self.kept_instrument(item.kind));
                return;
            }
        }
        if !self.is_playing() {
            self.try_sound(item);
        }
    }

    /// Gives the drums of the chosen rack the sounds of a kit, as one undo step.
    pub(super) fn use_kit(&mut self, kit: PresetId) {
        let commands = rack::use_kit(self.song(), self.tracks.chosen, kit);
        self.history.end_step();
        if !commands.is_empty() && self.history.apply_to(None, &commands).is_ok() {
            self.history.end_step();
            self.show_song();
        }
    }

    /// Puts this sound on a new track, below the others.
    fn add_sound(&mut self, item: Item, text: &mut TextSystem) {
        if self.song().tracks().count() >= Song::MOST_TRACKS {
            self.note_message = Some(track_list::FULL.into());
            return;
        }
        self.stop_phrase();
        if item.kind == Track::RECORDED {
            return self.bring_recorded(item, true);
        }
        let sound = first_sound(item.kind, Some(item.id));
        if self.new_track(item.kind, sound, text) && !self.is_playing() {
            self.try_sound(item);
        }
    }

    /// One note: middle C, or the kick of a drum kit. The sound that the chosen track has
    /// plays on that track, as it is there. Any other plays on no track.
    fn try_sound(&mut self, item: Item) {
        let (mut pitch, velocity) = TRY_SOUND;
        if item.kind == drum_kit::ID {
            pitch = drum_kit::PLACES[0].pitch;
        }
        let song = self.history.song();
        let chosen = song.track(self.tracks.chosen);
        if chosen.and_then(lit_sound) == Some(item.id) {
            self.sound.preview(pitch, velocity, song);
        } else {
            self.sound
                .audition(tried(song, item), pitch, velocity, song);
        }
    }

    /// Plays two bars that show what a sound can do, pauses them, or carries on. As one note
    /// does, they play on the chosen track if it has that sound.
    fn hear_phrase(&mut self, item: Item) {
        let song = self.history.song();
        if self.sound.phrase() == Some((item.id, true)) {
            self.sound.pause_phrase(song);
            return;
        }
        let chosen = self.tracks.chosen;
        let has_it = song.track(chosen).and_then(lit_sound) == Some(item.id);
        // A recorded instrument is only read once a track has it.
        if item.kind == Track::RECORDED && !has_it {
            return;
        }
        let on = if has_it {
            PhraseOn::Track(chosen)
        } else {
            PhraseOn::Sound(Box::new(tried(song, item)))
        };
        let phrase = phrases::phrase(item.category);
        self.sound.play_phrase(item.id, phrase, on, song);
    }

    /// Stops the phrase of a sound, even if it is paused. Returns whether there was one.
    pub(super) fn stop_phrase(&mut self) -> bool {
        let heard = self.sound.phrase().is_some();
        self.sound.stop_phrase(self.history.song());
        heard
    }

    /// Makes the button of the sound whose phrase is heard or paused agree with that. Returns
    /// whether it changed.
    pub(super) fn show_phrase(&mut self) -> bool {
        let open = self.shell().instruments_open();
        let shows = open && self.instruments.tab(&self.tree) == INSTRUMENTS_TAB;
        let phrase = self.sound.phrase();
        // Its track may have another sound now, such as after Undo.
        let track = self.sound.phrase_track();
        let track = track.and_then(|track| self.song().track(track));
        let lit = track.and_then(lit_sound);
        let changed = lit.is_some() && lit != phrase.map(|(of, _)| of);
        if !shows || changed {
            self.stop_phrase();
        }
        let phrase = self.sound.phrase();
        self.instruments.show_phrase(&mut self.tree, phrase)
    }

    fn drag_sound(&mut self, item: Item, point: [f32; 2]) {
        let below = [self.ids.divider, self.ids.tabs];
        let drop = self.tracks.list.drop_at(&self.tree, point, &below);
        self.tracks.list.show_drop(&mut self.tree, drop);
        self.dragged = Some(Dragged { item, drop });
        let name = item.name;
        self.note_message = Some(match drop {
            Some(Landing::Track(place)) => {
                let track = self.song().tracks().nth(place);
                let track = track.map_or(String::new(), |(_, track)| short_name(track.info()));
                format!("Let go to use {name} on {track}.")
            }
            Some(Landing::New) if self.song().tracks().count() >= Song::MOST_TRACKS => {
                track_list::FULL.into()
            }
            Some(Landing::New) => format!("Let go for a new track with {name}."),
            None => format!("Drag {name} onto a track, or below them."),
        });
    }

    /// Why the chosen track could not take another instrument.
    pub(super) fn kept_instrument(&self, wanted: &str) -> String {
        let track = self.song().track(self.tracks.chosen);
        let name = track.map_or(String::new(), |track| short_name(track.info()));
        let stays = if is_drums(wanted) {
            "cannot become a drum track"
        } else {
            "stays a drum track"
        };
        format!("{name} has notes, so it {stays}. + makes a new track.")
    }

    pub(super) fn toggle_instruments(&mut self) {
        let open = !self.shell().instruments_open();
        self.shell().set_instruments_open(open);
        self.save_instruments();
        self.show_rail();
    }

    /// A click on the lit button of the rail puts the panel away. A click on any other
    /// opens the panel on what it names.
    pub(super) fn use_rail(&mut self, tab: usize) {
        let open = self.shell().instruments_open();
        if open && self.instruments.tab(&self.tree) == tab {
            self.toggle_instruments();
            return;
        }
        if !open {
            self.toggle_instruments();
        }
        self.open_tab(tab);
    }

    /// Makes the rail agree with the panel.
    pub(super) fn show_rail(&mut self) {
        let tab = self.instruments.tab(&self.tree);
        let open = self.shell().instruments_open().then_some(tab);
        let counts = self.instruments.counts(&self.tree);
        self.rail.show(&mut self.tree, open, counts);
    }

    /// Writes the keys that show the instruments into the rail's help.
    pub(super) fn show_rail_keys(&mut self) {
        let keys = shown_keys(ActionId::Instruments, &self.shortcuts);
        self.rail.set_shortcut(&mut self.tree, keys);
    }

    /// Remembers whether the panel is open and how wide it is.
    pub(super) fn save_instruments(&mut self) {
        let shell = self.shell();
        let (open, width) = (shell.instruments_open(), shell.instruments_width());
        let files = self.instruments.tab(&self.tree) == crate::instruments::FILES_TAB;
        let volume = self.sound.file_volume();
        let volume = (volume != crate::sound::FILE_VOLUME_DB).then_some(volume);
        let left = panel_file::Left {
            open,
            width,
            files,
            volume,
            in_time: self.browser.in_time,
            on_track: self.browser.on_track,
            folded: self.instruments.folded(&self.tree),
        };
        panel_file::save(self.folder.as_deref(), left);
    }

    /// Makes the panel agree with the chosen track.
    pub(super) fn show_instruments(&mut self) {
        let song = self.history.song();
        let track = song.track(self.tracks.chosen);
        let lit = track.and_then(lit_sound);
        let full = song.tracks().count() >= Song::MOST_TRACKS;
        let info = track.map(Track::info);
        self.instruments.show(&mut self.tree, lit, full, info);
        self.show_rail();
    }
}

/// A track with this sound, which is not in the song.
fn tried(song: &Song, item: Item) -> Track {
    Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(item.kind)
        .with_sound(first_sound(item.kind, Some(item.id)))
}

/// The sound of the list that a track plays. A track without a preset has the first one.
pub(super) fn lit_sound(track: &Track) -> Option<PresetId> {
    if let Some(recorded) = track.recorded() {
        return Some(crate::packs::id_of(&recorded.name));
    }
    if track.kind() == Track::RACK {
        return rack::kit_of(track);
    }
    let presets = fq_devices::presets::of(track.kind());
    match track.instrument().1.preset() {
        Some(chosen) => presets
            .iter()
            .find(|preset| preset.id.0 == chosen.0)
            .map(|preset| preset.id),
        None => presets.first().map(|preset| preset.id),
    }
}
