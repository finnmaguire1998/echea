//! Recorded instruments from packs: the window that gets them, and putting one on a track.

use std::path::Path;

use fq_format::midi_file::Midi;
use fq_model::{ControlId, Instrument, Sound as Controls, Track, TrackId};

use super::{
    midi_files::{self, Import, NewTrack},
    *,
};
use crate::{
    drop,
    instruments::Item,
    pack_window::Asked,
    track_list::{self, short_name},
};

/// The number that the recorded instrument gives its release.
const RELEASE: ControlId = ControlId(3);

/// An instrument whose files are being copied into the song.
pub struct Coming {
    token: u64,
    item: Item,
    /// The track that gets it. `None` makes a new one.
    on: Option<TrackId>,
    /// It is for "Add track", which shows the new track's notes, and adds one with the
    /// usual sound if this cannot be read.
    added: bool,
    /// It is being tried, so it can be given back.
    tried: bool,
    /// The step of the try before it, which was kept while this one was being read.
    over: Option<StepId>,
}

/// A MIDI file that comes in once its tracks' sound has been copied into the song.
pub struct ComingMidi {
    token: u64,
    item: Item,
    import: Import,
    midi: Midi,
}

impl<O: Output> Studio<O> {
    /// Where packs are kept.
    pub fn set_sounds_folder(&mut self, folder: &Path) {
        self.packs.open(folder);
        self.show_new_instruments();
    }

    /// Calls `wake` when there is news about packs.
    pub fn set_packs_waker(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.packs.set_waker(wake);
    }

    pub(super) fn open_packs(&mut self, text: &mut TextSystem) {
        self.packs.ask_for_list();
        self.shell().set_packs_open(true);
        self.show_pack_window();
        self.tracks.to_focus = Some(self.pack_window.first());
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    pub(super) fn close_packs(&mut self) {
        self.shell().set_packs_open(false);
    }

    pub(super) fn follow_pack_window(&mut self, asked: Asked) {
        match asked {
            Asked::Pack(id, act) => self.packs.press(&id, act),
            Asked::Open => self.files.ask_for_pack(),
            Asked::Close => self.close_packs(),
        }
        self.show_pack_window();
    }

    /// Returns whether the window changed.
    fn show_pack_window(&mut self) -> bool {
        let (rows, note) = (self.packs.rows(), self.packs.note());
        self.pack_window.show(&mut self.tree, rows, note)
    }

    /// Another app may have added, changed or removed instruments.
    pub(super) fn look_for_new_instruments(&mut self) {
        // While one is being copied, this waits for the next time the window comes forward.
        if self.coming.is_none() && self.coming_midi.is_empty() && self.packs.look_again() {
            self.show_new_instruments();
            if self.shell().is_packs_open() {
                self.show_pack_window();
            }
        }
    }

    fn show_new_instruments(&mut self) {
        let items = self.packs.items();
        self.instruments.set_recorded(&mut self.tree, items);
        self.show_instruments();
    }

    /// Takes in what has happened to packs and to instruments that are being copied.
    pub(super) fn follow_packs(&mut self, text_changed: &mut bool) {
        if let Some(path) = self.files.take_pack() {
            self.packs.add(path);
        }
        if self.packs.poll() {
            self.show_new_instruments();
            *text_changed = true;
        }
        if self.shell().is_packs_open() {
            *text_changed |= self.show_pack_window();
        } else if !self.packs.message.is_empty() {
            // Such as for a file that was dropped on the window.
            self.note_message = Some(std::mem::take(&mut self.packs.message));
            *text_changed = true;
        }
        // Not under a drag, which would lose its place.
        while !self.pressed
            && let Some((token, result)) = self.loader.take_brought()
        {
            if self.finish_midi(token, &result) {
                *text_changed = true;
                continue;
            }
            let Some(coming) = self.coming.take_if(|coming| coming.token == token) else {
                continue;
            };
            match result {
                Ok(files) => self.put_on_track(&coming, files),
                Err(why) => {
                    if coming.added {
                        self.add_usual();
                    }
                    self.note_message = Some(why);
                }
            }
            *text_changed = true;
        }
        // So that people can browse by ear, once it can be heard.
        if !self.loader.is_busy()
            && let Some(id) = self.try_once_read.take()
            && !self.is_playing()
            && self
                .song()
                .track(self.tracks.chosen)
                .and_then(panel::lit_sound)
                == Some(id)
        {
            let (pitch, velocity) = TRY_SOUND;
            self.sound.preview(pitch, velocity, self.history.song());
        }
    }

    /// Copies a recorded instrument into the song, and then gives it to the chosen track, or
    /// to a new one.
    ///
    /// Returns whether the copying began.
    pub(super) fn bring_recorded(&mut self, item: Item, new: bool) -> bool {
        if !new && !self.may_become(item.kind) {
            self.note_message = Some(self.kept_instrument(item.kind));
            return false;
        }
        let Some(media) = self.files.media() else {
            self.note_message = Some(drop::NOWHERE.into());
            return false;
        };
        let Some(playable) = self.packs.find(item.id) else {
            return false;
        };
        let files = playable.files();
        self.packs_token += 1;
        self.coming = Some(Coming {
            token: self.packs_token,
            item,
            on: (!new).then_some(self.tracks.chosen),
            added: false,
            tried: false,
            over: None,
        });
        self.loader.bring(self.packs_token, files, &media);
        // A large one takes a moment to copy.
        self.note_message = Some(format!("Reading “{}”…", item.name));
        true
    }

    /// The sound that is being read is for "Add track".
    pub(super) fn mark_coming_as_added(&mut self) {
        if let Some(coming) = &mut self.coming {
            coming.added = true;
        }
    }

    pub(super) fn mark_coming_as_tried(&mut self) {
        if let Some(coming) = &mut self.coming {
            coming.tried = true;
        }
    }

    /// Gives up reading a sound that was only being tried.
    pub(super) fn forget_tried_coming(&mut self) {
        if self.coming.take_if(|coming| coming.tried).is_some() {
            self.note_message = None;
        }
    }

    /// Gives up reading a sound for the chosen track, which is being given another.
    pub(super) fn forget_coming_here(&mut self) {
        let here = Some(self.tracks.chosen);
        if self.coming.take_if(|coming| coming.on == here).is_some() {
            self.note_message = None;
        }
    }

    /// The try has ended with this step, which the sound being read still replaces.
    pub(super) fn keep_coming(&mut self, step: Option<StepId>) {
        if let Some(coming) = self.coming.as_mut().filter(|coming| coming.tried) {
            (coming.tried, coming.over) = (false, step);
        }
    }

    /// Copies the recordings of the sound that the tracks of a MIDI file are to have. The
    /// file comes in once that is done.
    pub(super) fn bring_for_midi(&mut self, item: Item, import: Import, midi: Midi) {
        let Some(media) = self.files.media() else {
            self.finish_import(&import, &midi, None, Some(drop::NOWHERE.into()));
            return;
        };
        let Some(playable) = self.packs.find(item.id) else {
            let gone = midi_files::usual_instead(item.name);
            self.finish_import(&import, &midi, None, Some(gone));
            return;
        };
        let files = playable.files();
        self.packs_token += 1;
        self.coming_midi.push(ComingMidi {
            token: self.packs_token,
            item,
            import,
            midi,
        });
        self.loader.bring(self.packs_token, files, &media);
        self.note_message = Some(format!("Reading “{}”…", item.name));
    }

    /// Whether these were the recordings that a MIDI file was waiting for, which it now has.
    fn finish_midi(&mut self, token: u64, result: &Result<Vec<String>, String>) -> bool {
        let Some(place) = self.coming_midi.iter().position(|one| one.token == token) else {
            return false;
        };
        let ComingMidi {
            item, import, midi, ..
        } = self.coming_midi.remove(place);
        let sound = match result {
            Ok(files) => self.recorded_sound(item, files.clone()),
            Err(why) => Err(why.clone()),
        };
        match sound {
            Ok(sound) => self.finish_import(&import, &midi, Some(&sound), None),
            Err(why) => self.finish_import(&import, &midi, None, Some(why)),
        }
        true
    }

    /// The instrument of a recorded sound, once the song has its files under these names.
    fn recorded_sound(&self, item: Item, files: Vec<String>) -> Result<NewTrack, String> {
        let Some(playable) = self.packs.find(item.id) else {
            return Err(midi_files::usual_instead(item.name));
        };
        let recorded = std::sync::Arc::new(playable.recorded(files));
        let mut controls = Controls::default();
        let release = playable.release_ms;
        if (release - 350.0).abs() > 0.5 {
            let set = controls.set_control(RELEASE, Some(release));
            debug_assert!(set.is_ok(), "one control always fits");
        }
        Ok(NewTrack {
            kind: Track::RECORDED,
            sound: controls,
            recorded: Some(recorded),
        })
    }

    fn put_on_track(&mut self, coming: &Coming, files: Vec<String>) {
        // Removed meanwhile.
        let Ok(NewTrack {
            sound: controls,
            recorded: Some(recorded),
            ..
        }) = self.recorded_sound(coming.item, files)
        else {
            return;
        };
        match coming.on {
            None => {
                if self.song().tracks().count() >= Song::MOST_TRACKS {
                    self.note_message = Some(track_list::FULL.into());
                    return;
                }
                let (add, id, clip) = self.track_for(self.history.song(), None, |_, track| {
                    track
                        .with_kind(Track::RECORDED)
                        .with_sound(controls)
                        .with_recorded(Some(recorded))
                });
                self.history.end_step();
                if let Err(error) = self.history.apply(add) {
                    self.note_message = Some(format!("It could not be added: {error}."));
                    return;
                }
                self.history.end_step();
                self.set_chosen(id);
                self.tracks.clip = Some(clip);
            }
            Some(id) => {
                let over = coming.over.or_else(|| {
                    let tried = coming.tried;
                    self.try_step().filter(|_| tried)
                });
                if let Some(step) = over.filter(|step| self.history.is_latest(*step)) {
                    let undone = self.history.replace_step(Some(step), &[]);
                    debug_assert!(undone.is_ok(), "{undone:?}");
                }
                let Some(track) = self.song().track(id) else {
                    return;
                };
                let name = short_name(track.info());
                // A rack lets go of its pads first.
                let mut commands: Vec<_> = track
                    .pads()
                    .map(|(pad, _)| Command::RemovePad(pad))
                    .collect();
                let instrument = Instrument {
                    kind: Track::RECORDED.into(),
                    sound: controls,
                    zone: None,
                    recorded: Some(recorded),
                };
                let device = self.song().new_device_id();
                commands.push(Command::SetInstrument(id, device, Box::new(instrument)));
                self.end_held_now();
                self.stop_recording();
                self.follow_playing();
                self.new_run();
                self.history.end_step();
                if let Err(error) = self.history.apply_to(None, &commands) {
                    self.note_message = Some(format!("{name} could not take it: {error}."));
                    return;
                }
                self.history.end_step();
                if coming.tried {
                    self.tried_has_come();
                }
            }
        }
        self.note_message = None;
        // "Add track" is quiet, as it is with the usual sound.
        self.try_once_read = (!coming.added).then_some(coming.item.id);
        self.show_song();
        if coming.added {
            self.reveal_panel(NOTES, true);
        }
    }
}
