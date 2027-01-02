//! The user's own sounds in the studio: listing them, putting them on tracks, and saving,
//! renaming and deleting them.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use fq_devices::{
    drum_kit,
    presets::{Category, PresetId},
    sampler,
};
use fq_model::{Command, DeviceId, Effect, Sound, Track};
use fq_ui::{
    text_field::TextField,
    tree::{Action, Event, Key, Modifiers, Services, Widget, WidgetId},
};

use super::*;
use crate::{
    instruments::Item,
    own_sounds::{self, Held, Saved},
    sound_panel::OwnSound,
    track_list,
};

#[derive(Default)]
pub(super) struct Own {
    folder: Option<PathBuf>,
    saved: Vec<Saved>,
    /// The folder of the sound whose name is being typed, and whether the field has had the
    /// keyboard.
    naming: Option<(PathBuf, bool)>,
    /// The damaged ones that have been told of.
    told: Vec<String>,
    told_of_starts: bool,
    /// How the next new one of a kind of instrument or effect starts.
    starts: BTreeMap<String, Held>,
}

/// What a sound is listed as.
fn item(name: &str, held: &Held) -> Item {
    let item = Item {
        kind: crate::packs::keep(held.track.kind()),
        id: held.id,
        name: crate::packs::keep(name),
        category: Category::Yours,
        about: "Your own",
        also: "your own sound preset",
    };
    own_sounds::remember(item);
    item
}

/// Whether the sound plays files, which the song has to have a copy of first.
pub(super) fn needs_files(track: &Track) -> bool {
    track.zone().is_some()
        || track.recorded().is_some()
        || track.pads().any(|(_, pad)| pad.zone().is_some())
}

impl<O: Output> Studio<O> {
    /// Where the user's own sounds are kept.
    pub fn set_own_sounds_folder(&mut self, folder: &Path) {
        self.own.folder = Some(folder.to_owned());
        self.look_for_own_sounds();
    }

    /// Reads the folder again, because something may have changed it.
    pub(super) fn look_for_own_sounds(&mut self) {
        let Some(folder) = &self.own.folder else {
            return;
        };
        self.own.saved = own_sounds::list(folder);
        let damaged: Vec<_> = self
            .own
            .saved
            .iter()
            .filter_map(|saved| Some((saved.name.clone(), saved.held.as_ref().err().copied()?)))
            .collect();
        let new: Vec<_> = damaged
            .iter()
            .filter(|(name, _)| !self.own.told.contains(name))
            .collect();
        self.note_message = match new[..] {
            [] => self.note_message.take(),
            [(name, why)] => Some(format!(
                "“{name}” in your sounds was skipped, because it is {why}."
            )),
            _ => {
                let each = new.iter().map(|(name, why)| format!("“{name}” ({why})"));
                let each: Vec<_> = each.collect();
                Some(format!("Skipped in your sounds: {}.", each.join(", ")))
            }
        };
        self.own.told = damaged.into_iter().map(|(name, _)| name).collect();
        let listed = |saved: &Saved| {
            let held = saved.held.as_ref().ok()?;
            Some(OwnSound {
                id: held.id,
                kind: held.track.kind().into(),
                name: saved.name.clone(),
            })
        };
        self.sound_panel.own = self.own.saved.iter().filter_map(listed).collect();
        self.show_new_instruments();
        self.show_sound();
    }

    pub(super) fn own_items(&self) -> Vec<Item> {
        let usable = self.own.saved.iter().filter_map(|saved| {
            let held = saved.held.as_ref().ok()?;
            Some(item(&saved.name, held))
        });
        usable.collect()
    }

    /// The user's sounds and those from packs, which the list has besides the app's own.
    pub(super) fn all_sounds(&self) -> Vec<Item> {
        let mut items = self.own_items();
        items.extend(self.packs.items());
        items
    }

    fn own_saved(&self, id: PresetId) -> Option<&Saved> {
        let has = |saved: &&Saved| saved.held.as_ref().is_ok_and(|held| held.id == id);
        self.own.saved.iter().find(has)
    }

    pub(super) fn own_held(&self, id: PresetId) -> Option<&Held> {
        self.own_saved(id)?.held.as_ref().ok()
    }

    /// Gives the chosen track one of the user's sounds, as one undo step.
    pub(super) fn apply_own(&mut self, id: PresetId) -> bool {
        let Some(held) = self.own_held(id).cloned() else {
            return false;
        };
        let commands = own_sounds::use_on(self.song(), self.tracks.chosen, &held);
        self.history.end_step();
        let applied = !commands.is_empty() && self.history.apply_to(None, &commands).is_ok();
        self.history.end_step();
        if applied {
            self.files.take_sounds(self.history.song(), &held.media);
            self.show_song();
        }
        applied
    }

    /// Adds a track with one of the user's sounds.
    pub(super) fn add_own_track(&mut self, id: PresetId, text: &mut TextSystem) -> bool {
        let Some(held) = self.own_held(id).cloned() else {
            return false;
        };
        let kind = crate::packs::keep(held.track.kind());
        let added = self.add_built(kind, text, |song, base| {
            own_sounds::on_new(song, &held, &base)
        });
        if added {
            self.files.take_sounds(self.history.song(), &held.media);
            self.show_song();
        }
        added
    }

    /// Saves the chosen track's sound. With `new`, under a new name, which is then asked for;
    /// else over the one of the user's that the track has.
    pub(super) fn save_own(&mut self, new: bool, whole: bool, text: &mut TextSystem) {
        let Some(sounds) = self.own.folder.clone() else {
            self.note_message = Some(NO_FOLDER.into());
            return;
        };
        // What is tried is what is heard, so it is what is saved.
        self.keep_tried();
        let Some(track) = self.song().track(self.tracks.chosen) else {
            return;
        };
        if track.is_sound() {
            self.note_message = Some("A track of sound has no instrument to save.".into());
            return;
        }
        let track = track.clone();
        let lit = super::panel::lit_sound(&track);
        let over = lit.and_then(|id| self.own_saved(id)).filter(|_| !new);
        let (name, id, whole) = match over {
            Some(saved) => {
                let held = saved.held.as_ref().expect("it was found by its number");
                (saved.name.clone(), held.id, held.whole)
            }
            None => {
                // A built-in sound's name alone would be mistaken for it.
                let usual = match lit.and_then(|id| self.own_saved(id)) {
                    Some(saved) => saved.name.clone(),
                    None => format!("My {}", crate::sound_panel::sound_name(&track)),
                };
                let usual = own_sounds::clean(&usual).unwrap_or_else(|| "My sound".into());
                let name = own_sounds::free_name(&sounds, &usual);
                let id = own_sounds::new_id(&name, std::time::SystemTime::now());
                (name, id, whole)
            }
        };
        let media = self.files.media();
        let saved = own_sounds::save(&sounds, &name, Some(id), &track, whole, media.as_ref());
        let folder = match saved {
            Ok(folder) => folder,
            Err(error) => {
                self.note_message = Some(error);
                return;
            }
        };
        // The track now has this sound, so that it shows its name.
        let (device, sound) = track.instrument();
        if sound.preset().map(|preset| preset.0) != Some(id.0) {
            let preset = Some(fq_model::PresetId(id.0));
            self.history.end_step();
            let _ = self
                .history
                .apply_to(None, &[Command::SetPreset(device, preset)]);
            self.history.end_step();
        }
        self.look_for_own_sounds();
        self.show_song();
        self.note_message = Some(format!("Saved “{name}” in your sounds."));
        if new {
            self.name_own_sound(folder, text);
        }
    }

    /// Puts the field for a sound's name in the panel, with its name selected.
    pub(super) fn name_own_sound(&mut self, folder: PathBuf, text: &mut TextSystem) {
        if !self.shell().instruments_open() {
            self.toggle_instruments();
        }
        let name = folder.file_stem().unwrap_or_default().to_string_lossy();
        let name = name.into_owned();
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let field = self.instruments.own_name();
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(&name, ctx);
                let all = Event::KeyDown {
                    key: Key::Character('a'),
                    modifiers: Modifiers {
                        command: true,
                        ..Modifiers::default()
                    },
                    repeat: false,
                };
                let _ = field.event(ctx, &all);
            });
        self.instruments.show_naming(&mut self.tree, true);
        self.tracks.to_focus = Some(field);
        self.own.naming = Some((folder, false));
    }

    pub(super) fn rename_own(&mut self, id: PresetId, text: &mut TextSystem) {
        if let Some(folder) = self.own_saved(id).map(|saved| saved.folder.clone()) {
            self.name_own_sound(folder, text);
        }
    }

    pub(super) fn delete_own(&mut self, id: PresetId) {
        let Some(saved) = self.own_saved(id) else {
            return;
        };
        let (name, folder) = (saved.name.clone(), saved.folder.clone());
        self.note_message = Some(match own_sounds::delete(&folder) {
            Ok(()) => format!("Deleted “{name}”. Songs that used it keep their sound."),
            Err(error) => format!("“{name}” could not be deleted. {error}"),
        });
        let note = self.note_message.clone();
        self.look_for_own_sounds();
        self.note_message = note;
    }

    /// Takes the field away, and keeps the name in it if `keep`.
    fn end_own_naming(&mut self, keep: bool) {
        let Some((folder, _)) = self.own.naming.take() else {
            return;
        };
        self.instruments.show_naming(&mut self.tree, false);
        let field = self.tree.get::<TextField>(self.instruments.own_name());
        let typed = field.expect("this widget is a field").text();
        let Some(name) = own_sounds::clean(typed).filter(|_| keep) else {
            return;
        };
        match own_sounds::rename(&folder, &name) {
            Ok(_) => self.look_for_own_sounds(),
            Err(error) => self.note_message = Some(error),
        }
        self.show_song();
    }

    /// What was done in the field for a sound's name.
    pub(super) fn use_own_name(&mut self, id: WidgetId, action: &Action) {
        if id == self.instruments.own_name() {
            if !matches!(action, Action::Submitted) {
                return;
            }
            self.end_own_naming(true);
        } else {
            // What holds the field says that Tab or Escape was pressed in it.
            self.end_own_naming(matches!(action, Action::Submitted));
        }
        self.tracks.to_focus = Some(self.instruments.sound_list());
    }

    /// Keeps a typed name if this event was meant for something else.
    pub(super) fn follow_naming_own(&mut self, event: &Event) {
        let field = Some(self.instruments.own_name());
        let on_field = self.tree.focused() == field;
        let Some((_, focused)) = &mut self.own.naming else {
            return;
        };
        let left = *focused && !on_field;
        *focused |= on_field;
        let elsewhere = match event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                self.tree.hit_test(*point) != field
            }
            _ => false,
        };
        if left || elsewhere {
            self.end_own_naming(true);
        }
    }

    fn starts_folder(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|folder| folder.join("Starts"))
    }

    /// Reads how new instruments and effects start.
    pub(super) fn load_starts(&mut self) {
        let Some(folder) = self.starts_folder() else {
            return;
        };
        let (good, damaged): (Vec<_>, Vec<_>) = own_sounds::list_starts(&folder)
            .into_iter()
            .partition(|start| start.held.is_ok());
        let starts = good.into_iter();
        let starts = starts.filter_map(|start| Some((start.name, start.held.ok()?)));
        self.own.starts = starts.collect();
        if !damaged.is_empty() && !self.own.told_of_starts {
            self.own.told_of_starts = true;
            let said = "A saved start for new instruments or effects was skipped, because it \
                        could not be read.";
            self.note_message = Some(match self.note_message.take() {
                Some(before) => format!("{before} {said}"),
                None => said.into(),
            });
        }
        self.sound_panel.starts = self.own.starts.keys().cloned().collect();
    }

    /// How new ones of this kind start, if the user has said.
    pub(super) fn start_of(&self, kind: &str) -> Option<&Held> {
        self.own.starts.get(kind)
    }

    /// Whether new ones of this kind start in the user's own way.
    pub(super) fn has_start(&self, kind: &str) -> bool {
        self.own.starts.contains_key(kind)
    }

    /// Returns whether it was kept.
    fn keep_start(&mut self, kind: &str, track: &Track, whole: bool) -> bool {
        let Some(folder) = self.starts_folder() else {
            self.note_message = Some(NO_FOLDER.into());
            return false;
        };
        let media = self.files.media();
        // The preset stays the one that it had.
        let saved = own_sounds::save(&folder, kind, None, track, whole, media.as_ref());
        let kept = saved.is_ok();
        self.note_message = Some(match saved {
            Ok(_) => "New ones will start like this.".into(),
            Err(error) => error,
        });
        self.load_starts();
        kept
    }

    /// New instruments like the chosen track's start with its settings.
    pub(super) fn start_instrument_like_this(&mut self) {
        self.keep_tried();
        let track = self.song().track(self.tracks.chosen);
        let Some(track) = track.filter(|track| !track.is_sound()).cloned() else {
            return;
        };
        // The latest choice wins over an earlier one of a sound for new synth tracks.
        if self.keep_start(track.kind(), &track, false) && track.kind() == Track::SYNTH {
            self.choose_new_sound(None);
        }
    }

    /// New effects of this one's kind start with its settings.
    pub(super) fn start_effect_like_this(&mut self, id: DeviceId) {
        let Some(effect) = self.song().effect(id).cloned() else {
            return;
        };
        let song = self.song();
        let track = Track::new(song.new_track_info(), song.new_device_id())
            .with_effect(song.new_device_id(), effect.clone());
        self.keep_start(effect.kind(), &track, true);
    }

    /// The user's own sound that the chosen track has.
    pub(super) fn own_sound_of_chosen(&self) -> Option<PresetId> {
        let track = self.song().track(self.tracks.chosen)?;
        let lit = super::panel::lit_sound(track)?;
        self.own_saved(lit).map(|_| lit)
    }

    pub(super) fn chosen_kind_has_start(&self) -> bool {
        let track = self.song().track(self.tracks.chosen);
        track.is_some_and(|track| self.has_start(track.kind()))
    }

    pub(super) fn usual_instrument_start(&mut self) {
        let track = self.song().track(self.tracks.chosen);
        if let Some(kind) = track.map(|track| track.kind().to_owned()) {
            self.usual_start(&kind);
        }
    }

    fn chosen_effect_kind(&self) -> Option<String> {
        let effect = self.song().effect(self.sound_panel.chosen()?)?;
        Some(effect.kind().into())
    }

    pub(super) fn chosen_effect_has_start(&self) -> bool {
        let kind = self.chosen_effect_kind();
        kind.is_some_and(|kind| self.has_start(&kind))
    }

    pub(super) fn usual_effect_start(&mut self) {
        if let Some(kind) = self.chosen_effect_kind() {
            self.usual_start(&kind);
        }
    }

    pub(super) fn usual_start(&mut self, kind: &str) {
        let Some(folder) = self.starts_folder() else {
            return;
        };
        let folder = own_sounds::folder_of(&folder, kind);
        self.note_message = Some(match own_sounds::delete(&folder) {
            Ok(()) => "New ones will start the usual way again.".into(),
            Err(error) => format!("The usual start could not be put back. {error}"),
        });
        self.load_starts();
    }

    /// A new effect, as this kind starts.
    pub(super) fn new_effect(&self, kind: &str) -> Effect {
        let held = self.own.starts.get(kind);
        let saved = held.and_then(|held| held.track.effects().next());
        match saved {
            Some((_, effect)) if effect.kind() == kind => effect.clone().with_on(true),
            _ => Effect::new(kind),
        }
    }

    /// Adds a track as the user has said that new ones of its kind start. Returns `false` if
    /// they have not, so that the caller adds the usual one.
    pub(super) fn add_started_track(&mut self, kind: &str, text: &mut TextSystem) -> bool {
        // A new drum track is a rack of pads.
        let built = if kind == drum_kit::ID {
            Track::RACK
        } else {
            kind
        };
        let Some(held) = self.own.starts.get(built).cloned() else {
            return false;
        };
        let added = self.add_built(kind, text, |song, base| {
            own_sounds::started(song, &held, &base)
        });
        if added {
            self.files.take_sounds(self.history.song(), &held.media);
            self.show_song();
        }
        added
    }

    /// Gives a new sampler the settings that samplers start with. How the file is tuned
    /// stays the file's own.
    pub(super) fn start_sampler(&self, sound: &mut Sound) {
        let Some(held) = self.own.starts.get(sampler::ID) else {
            return;
        };
        let (_, start) = held.track.instrument();
        for (id, value) in start.controls() {
            if id != crate::sound_panel::OWN_PITCH {
                let _ = sound.set_control(id, Some(value));
            }
        }
    }

    /// Whether another track can be added. Says why not.
    pub(super) fn room_for_a_track(&mut self) -> bool {
        let room = self.song().tracks().count() < Song::MOST_TRACKS;
        if !room {
            self.note_message = Some(track_list::FULL.into());
        }
        room
    }
}

pub const NO_FOLDER: &str = "There is nowhere to keep your sounds.";
