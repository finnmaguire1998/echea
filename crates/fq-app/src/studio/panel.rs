//! What the Instruments panel does to the song.

use fq_devices::{drum_kit, phrases, presets::PresetId};
use fq_model::{DeviceId, Track, TrackId};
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

/// Sounds that are being tried on a track. Until one is kept, the first can come back.
#[derive(Clone, Copy)]
pub struct Trying {
    track: TrackId,
    /// The undo step from the first sound to the one that is tried. `None` while the first
    /// one to be tried is still being read.
    step: Option<StepId>,
    /// The sound that the track had, if it was one of the list, and its instrument.
    first: Option<PresetId>,
    device: DeviceId,
    sound: PresetId,
}

impl<O: Output> Studio<O> {
    pub(super) fn use_instruments(&mut self, asked: Asked, text: &mut TextSystem) {
        match asked {
            Asked::Use(item) => self.use_sound(item, text),
            Asked::Add(item) => {
                self.keep_tried();
                self.add_sound(item, text);
            }
            Asked::Again(item) => self.hear_phrase(item),
            Asked::Dragged(item, point) => self.drag_sound(item, point),
            Asked::Dropped(keep) => {
                let dragged = self.dragged.take();
                self.tracks.list.show_drop(&mut self.tree, None);
                self.note_message = None;
                let dragged = dragged.filter(|_| keep);
                if dragged.is_some_and(|dragged| dragged.drop.is_some()) {
                    self.keep_tried();
                }
                match dragged {
                    Some(Dragged {
                        item,
                        drop: Some(Landing::Track(place)),
                    }) => {
                        self.choose_place(place, text);
                        self.use_sound(item, text);
                        // A drag says which sound is wanted.
                        self.keep_tried();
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
            Asked::More => {
                self.keep_tried();
                self.open_packs(text);
            }
            Asked::OtherTab => {
                let other = 1 - self.instruments.tab(&self.tree);
                self.open_tab(other);
            }
            // `respond` sends these on itself.
            Asked::Files | Asked::Kept => {}
            Asked::Keep => self.keep_search(),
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

    /// Tries this sound on the chosen track, and lets it be heard.
    pub(super) fn use_sound(&mut self, item: Item, text: &mut TextSystem) {
        self.stop_phrase();
        self.drop_stale_try();
        // A track of sound has no instrument, so this goes on a track of its own.
        if self.holds_sound() {
            self.keep_tried();
            self.add_sound(item, text);
            return;
        }
        let Some(track) = self.song().track(self.tracks.chosen) else {
            return;
        };
        let (has, rack) = (lit_sound(track), track.kind() == Track::RACK);
        let trying = self.trying;
        let (first, device) = match trying {
            Some(trying) => (trying.first, trying.device),
            None => (has, track.instrument().0),
        };
        let tried = |step| Trying {
            track: self.tracks.chosen,
            step,
            first,
            device,
            sound: item.id,
        };
        // What it has may have been changed by hand, which choosing it again would lose.
        // A kit that is chosen again puts the drums of a rack back.
        let again =
            has == Some(item.id) && (trying.is_some() || !(item.kind == drum_kit::ID && rack));
        if again {
            self.forget_coming_here();
            // With nothing tried on the track yet, there is nothing left to try.
            self.trying = trying
                .filter(|trying| trying.step.is_some())
                .map(|trying| Trying {
                    sound: item.id,
                    ..trying
                });
        } else if !self.may_become(item.kind) {
            self.note_message = Some(self.kept_instrument(item.kind));
            return;
        } else if trying.is_some() && first == Some(item.id) {
            self.forget_coming_here();
            self.give_back_sound();
        } else if crate::own_sounds::is_own(item.id) {
            let tried = tried(None);
            self.forget_coming_here();
            self.take_back_try();
            let before = self.song().clone();
            self.show_device(None);
            self.apply_own(item.id);
            self.trying = None;
            if *self.song() != before {
                let step = self.history.latest_step();
                self.trying = Some(Trying { step, ..tried });
            }
        } else if item.kind == Track::RECORDED {
            // The sound before it stays until this one has been read.
            let tried = tried(trying.and_then(|trying| trying.step));
            if self.bring_recorded(item, false) {
                self.trying = Some(tried);
                self.mark_coming_as_tried();
                self.show_instruments();
            }
            return;
        } else {
            let tried = tried(None);
            self.forget_coming_here();
            self.take_back_try();
            let before = self.song().clone();
            // A kit sets the drums on the pads of a rack, which stay where they are.
            if item.kind == drum_kit::ID && self.chosen_is_rack() {
                self.use_kit(item.id);
            } else {
                self.show_device(None);
                if !self.change_instrument(item.kind, Some(item.id), text) {
                    self.note_message = Some(self.kept_instrument(item.kind));
                }
            }
            self.trying = None;
            if *self.song() != before {
                let step = self.history.latest_step();
                self.trying = Some(Trying { step, ..tried });
            }
        }
        self.show_instruments();
        if !self.is_playing() {
            if item.kind != Track::RECORDED {
                self.try_sound(item);
            } else {
                let (pitch, velocity) = TRY_SOUND;
                self.sound.preview(pitch, velocity, self.history.song());
            }
        }
    }

    fn chosen_is_rack(&self) -> bool {
        let track = self.song().track(self.tracks.chosen);
        track.is_some_and(|track| track.kind() == Track::RACK)
    }

    /// Takes the tried sound off its track again, if nothing has been done since. The try
    /// itself carries on.
    pub(super) fn take_back_try(&mut self) {
        // What was just played counts too.
        self.follow_playing();
        let Some(Trying {
            track,
            step,
            device,
            ..
        }) = self.trying
        else {
            return;
        };
        let Some(step) = step.filter(|step| self.history.is_latest(*step)) else {
            return;
        };
        let now = self.song().track(track);
        if now.is_some_and(|now| now.instrument().0 != device) {
            // The keys may mean something else now.
            self.end_held_now();
            self.stop_recording();
            self.follow_playing();
            self.new_run();
        }
        let undone = self.history.replace_step(Some(step), &[]);
        debug_assert!(undone.is_ok(), "{undone:?}");
        self.show_device(None);
        self.show_song();
    }

    /// Puts the first sound back exactly, with no step left to undo.
    fn give_back_sound(&mut self) {
        self.forget_tried_coming();
        self.take_back_try();
        self.trying = None;
        self.note_message = None;
        self.show_instruments();
    }

    /// Keeps the sound that is being tried.
    pub(super) fn keep_tried(&mut self) {
        let Some(trying) = self.trying.take() else {
            return;
        };
        // One that is still being read takes the place of the one before it.
        self.keep_coming(trying.step);
        self.show_instruments();
    }

    /// Ends a try that something else has overtaken.
    pub(super) fn drop_stale_try(&mut self) {
        let Some(trying) = self.trying else {
            return;
        };
        let shown = self.shell().instruments_shown();
        let stale = !shown
            || self.instruments.tab(&self.tree) != INSTRUMENTS_TAB
            || trying.track != self.tracks.chosen
            || trying
                .step
                .is_some_and(|step| !self.history.is_latest(step));
        if stale {
            self.keep_tried();
        }
    }

    /// The step that a sound which has just been read takes the place of.
    pub(super) fn try_step(&self) -> Option<StepId> {
        self.trying.and_then(|trying| trying.step)
    }

    /// Takes in that the sound which was being read is now on its track.
    pub(super) fn tried_has_come(&mut self) {
        let step = self.history.latest_step();
        if let Some(trying) = &mut self.trying {
            trying.step = step;
        }
    }

    /// Keeps or gives back the sound that is being tried, as this event says. Returns
    /// whether the event is used up by that.
    pub(super) fn follow_try(&mut self, event: &Event) -> bool {
        // The panel may have gone since the last event, such as in a narrower window.
        self.drop_stale_try();
        if self.trying.is_none() {
            return false;
        }
        // Enter and Escape belong to a kept search and to its new name.
        let focused = self.tree.focused();
        let on_kept = focused == Some(self.instruments.kept_list());
        let naming = focused == Some(self.instruments.kept_name());
        if let Event::KeyDown { key, .. } = *event
            && matches!(key, Key::Enter | Key::Escape)
            && (naming || (on_kept && key == Key::Enter))
        {
            if on_kept {
                self.keep_tried();
            }
            return false;
        }
        match *event {
            // A click elsewhere is carrying on. Play is for listening.
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                let panel = self.tree.rect(self.instruments.id());
                if !panel.contains(point)
                    && self.tree.popup().is_none()
                    && self.tree.hit_test(point) != Some(self.ids.play)
                {
                    self.keep_tried();
                }
            }
            Event::KeyDown { key: Key::Tab, .. } => self.keep_tried(),
            Event::KeyDown {
                key: key @ (Key::Enter | Key::Escape),
                modifiers,
                repeat: false,
            } if modifiers == Modifiers::default() => {
                if self.pressed || self.tree.popup().is_some() || self.shell().is_finder_open() {
                    return false;
                }
                if key == Key::Escape {
                    self.give_back_sound();
                } else {
                    self.keep_tried();
                }
                return true;
            }
            _ => {}
        }
        false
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
    pub(super) fn add_sound(&mut self, item: Item, text: &mut TextSystem) {
        if self.song().tracks().count() >= Song::MOST_TRACKS {
            self.note_message = Some(track_list::FULL.into());
            return;
        }
        self.stop_phrase();
        if crate::own_sounds::is_own(item.id) {
            if self.add_own_track(item.id, text) && !self.is_playing() {
                self.try_sound(item);
            }
            return;
        }
        if item.kind == Track::RECORDED {
            self.bring_recorded(item, true);
            return;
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
            let track = self.tried_track(item);
            // One with sound files can only be heard once a track has it.
            if let Some(track) = track {
                let song = self.history.song();
                self.sound.audition(track, pitch, velocity, song);
            }
        }
    }

    /// A track with this sound, which is not in the song. `None` if the sound plays files,
    /// which only a track in the song has.
    fn tried_track(&self, item: Item) -> Option<Track> {
        let song = self.song();
        if !crate::own_sounds::is_own(item.id) {
            return Some(tried(song, item));
        }
        let held = self.own_held(item.id)?;
        if super::own::needs_files(&held.track) {
            return None;
        }
        let base = Track::new(song.new_track_info(), song.new_device_id());
        Some(crate::own_sounds::on_new(song, held, &base))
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
            let Some(track) = self.tried_track(item) else {
                self.note_message = Some(format!(
                    "“{}” plays a sound file, so it can be heard once a track has it.",
                    item.name
                ));
                self.show_song();
                return;
            };
            PhraseOn::Sound(Box::new(track))
        };
        let song = self.history.song();
        // The user's own drum kits are not in the drum group.
        let category = if is_drums(item.kind) {
            fq_devices::presets::Category::Drums
        } else {
            item.category
        };
        let phrase = phrases::phrase(category);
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
                let sound = self.song().tracks().nth(place);
                if sound.is_some_and(|(_, track)| track.is_sound()) {
                    format!("Let go for a new track with {name}.")
                } else {
                    format!("Let go to use {name} on {track}.")
                }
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
        let holds_sound = track.is_some_and(Track::is_sound);
        let note = if holds_sound { NEW_TRACK } else { "" };
        self.instruments.say_sounds(&mut self.tree, note);
        let trying = self.trying.filter(|trying| {
            trying.track == self.tracks.chosen
                && trying.step.is_none_or(|step| self.history.is_latest(step))
        });
        let trying = trying.map(|trying| trying.sound);
        self.instruments.show_trying(&mut self.tree, trying);
        self.show_rail();
    }
}

/// Said below the instruments while the chosen track holds sound.
pub const NEW_TRACK: &str = "Choosing one adds a new track.";

/// A track with this sound, which is not in the song.
fn tried(song: &Song, item: Item) -> Track {
    Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(item.kind)
        .with_sound(first_sound(item.kind, Some(item.id)))
}

/// The sound of the list that a track plays. A track without a preset has the first one.
pub(super) fn lit_sound(track: &Track) -> Option<PresetId> {
    let preset = track.instrument().1.preset();
    if let Some(own) = preset.map(|preset| PresetId(preset.0))
        && crate::own_sounds::is_own(own)
    {
        return Some(own);
    }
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
