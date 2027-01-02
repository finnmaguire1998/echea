//! "Finish this song": works out the song's mix and hands it to the mastering app, and opens
//! a song that the mastering app asks for.

use std::path::{Path, PathBuf};

use fq_format::handover::{self, App, Request};
use fq_gfx::TextSystem;
use fq_model::Song;

use super::Studio;
use crate::{
    export::{Ended, Export},
    files::SavedNow,
    sound::Output,
};

const SENDING: &str = "Saved. The new mix is on its way.";
const MISSING: &str = "The song can’t be found.";
/// The rate that a mix is made at.
const RATE: f64 = handover::RATE as f64;

/// A song whose mix is to be worked out.
struct Wanted {
    song: Song,
    id: String,
    place: PathBuf,
    name: String,
    /// The mastering app is to be opened once the mix is there.
    open: bool,
}

#[derive(Default)]
pub(super) struct Finishing {
    /// The folder that the two apps share. `None` if the apps have no folder of their own.
    shared: Option<PathBuf>,
    /// "Finish this song" waits for the song to be saved.
    after_save: bool,
    /// Waits for the song's sounds.
    pending: Option<Wanted>,
    /// Mixes that are being worked out, one for a song. Dropping one stops it.
    jobs: Vec<(Export, Wanted)>,
    /// The mastering app is to be opened.
    wants_mastering: bool,
    /// Where to put the cursor, once this song is open.
    cursor: Option<(PathBuf, f64)>,
}

impl Finishing {
    pub fn is_working(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Another song is open, so there are no sounds to work this one out from. A mix that is
    /// already being worked out has its own.
    pub fn forget_pending(&mut self) {
        self.pending = None;
        self.after_save = false;
    }
}

impl Finishing {
    /// Lets the mixes that a test holds go on.
    #[cfg(test)]
    pub fn release(&self) {
        for (export, _) in &self.jobs {
            export.release();
        }
    }

    /// Whether a mix of this song is waiting or being written.
    fn is_sending(&self, id: &str) -> bool {
        let running = self.jobs.iter().map(|(_, wanted)| wanted);
        self.pending
            .iter()
            .chain(running)
            .any(|wanted| wanted.id == id)
    }
}

impl<O: Output> Studio<O> {
    /// Gives the folder that the two apps share.
    pub fn set_handover(&mut self, folder: Option<PathBuf>) {
        self.finishing.shared = folder;
    }

    /// Saves the song, and then sends its mix and opens the mastering app.
    pub(super) fn finish_song(&mut self) {
        if self.finishing.shared.is_none() {
            return;
        }
        self.finish_renaming(true);
        self.finish_typing_length(true);
        // As Save does.
        self.record();
        match self.files.place() {
            Some(place) if self.files.is_saved(self.history.song()) => {
                let saved = SavedNow {
                    song: self.song().clone(),
                    id: self.files.song_id(),
                    place: place.to_owned(),
                    name: self.files.name(),
                };
                self.send_mix(saved, true);
            }
            _ => {
                self.finishing.after_save = true;
                self.files.save(self.history.song());
            }
        }
    }

    fn send_mix(&mut self, saved: SavedNow, open: bool) {
        let id = saved.id.to_string();
        // A newer save of a song that is still to be opened is to be opened too.
        let waiting = self.finishing.pending.iter();
        let running = self.finishing.jobs.iter().map(|(_, wanted)| wanted);
        let open = open || waiting.chain(running).any(|old| old.open && old.id == id);
        let wanted = Wanted {
            song: saved.song,
            id,
            place: saved.place,
            name: saved.name,
            open,
        };
        // A newer save makes the older mix of this song useless.
        self.finishing.jobs.retain(|(_, old)| old.id != wanted.id);
        self.finishing.pending = Some(wanted);
        if !open {
            self.note_message = Some(SENDING.into());
        }
        self.start_mix();
    }

    /// Takes in a save, and starts its mix if one is wanted.
    pub(super) fn follow_saves(&mut self) {
        let Some(saved) = self.files.take_saved_now() else {
            return;
        };
        let shared = self.finishing.shared.as_deref();
        let id = saved.id.to_string();
        if std::mem::take(&mut self.finishing.after_save) {
            self.send_mix(saved, true);
        } else if self.finishing.is_sending(&id)
            || shared.is_some_and(|folder| handover::sent(folder, &id))
        {
            // Only a song that is in a release, or on its way there, has anything here.
            self.send_mix(saved, false);
        }
    }

    /// The app is closing. A mix of what was saved is finished first, or the mastering app
    /// would go on with an old one and not say so.
    pub(super) fn finish_the_mix(&mut self) {
        self.follow_saves();
        self.start_mix();
        self.finishing.pending = None;
        for (export, _) in self.finishing.jobs.drain(..) {
            export.wait();
        }
    }

    /// Starts the pending mix, once every sound of the song has been read.
    fn start_mix(&mut self) {
        let Some(folder) = self.finishing.shared.clone() else {
            return;
        };
        let Some(wanted) = &self.finishing.pending else {
            return;
        };
        let wait = self.loader.wait_for(wanted.song.clone());
        if !wait.is_over() {
            return;
        }
        let Some(wanted) = self.finishing.pending.take() else {
            return;
        };
        let export = Export::mix(
            wait.song,
            wait.sounds,
            folder,
            wanted.id.clone(),
            wanted.place.clone(),
            wanted.name.clone(),
        );
        match export {
            Ok(export) => self.finishing.jobs.push((export, wanted)),
            Err(error) => self.note_message = Some(format!("The mix could not be made: {error}.")),
        }
    }

    /// Takes in saves and finished mixes.
    pub(super) fn follow_finishing(&mut self) {
        self.follow_saves();
        if self.finishing.after_save && !self.files.is_asking() {
            // The save was given up, or failed and the user was told.
            self.finishing.after_save = false;
        }
        self.start_mix();
        self.move_to_asked();
        let mut ended = Vec::new();
        let mut at = 0;
        while at < self.finishing.jobs.len() {
            let (export, wanted) = &mut self.finishing.jobs[at];
            if let Some(result) = export.take_result() {
                ended.push((result, self.finishing.jobs.remove(at).1));
                continue;
            }
            if wanted.open {
                let percent = export.percent();
                self.note_message = Some(format!("Working out the mix… {percent}%"));
            }
            at += 1;
        }
        for (result, wanted) in ended {
            match result {
                Ended::Done { .. } if wanted.open => self.ask_mastering(&wanted),
                Ended::Failed(why) => {
                    self.note_message = Some(format!("The mix could not be sent. {why}"));
                }
                _ => {}
            }
        }
    }

    fn ask_mastering(&mut self, wanted: &Wanted) {
        let Some(folder) = &self.finishing.shared else {
            return;
        };
        let request = Request {
            id: wanted.id.clone(),
            song: wanted.place.clone(),
            seconds: 0.0,
        };
        match handover::ask(folder, App::Mastering, &request) {
            Ok(()) => {
                self.finishing.wants_mastering = true;
                self.note_message = Some("Sent to the mastering app.".into());
            }
            Err(error) => {
                self.note_message = Some(format!("The song could not be sent: {error}."));
            }
        }
    }

    /// Whether the mastering app is to be brought up, since the last call.
    pub fn take_wants_mastering(&mut self) -> bool {
        std::mem::take(&mut self.finishing.wants_mastering)
    }

    /// Says why the mastering app could not be opened.
    pub fn mastering_failed(&mut self, error: &std::io::Error) {
        self.note_message = Some(if error.kind() == std::io::ErrorKind::NotFound {
            "The mastering app isn’t on this Mac yet.".into()
        } else {
            format!("The mastering app could not be opened: {error}.")
        });
    }

    /// Opens a song that the mastering app asked for, if it has. Returns whether to draw
    /// again.
    pub fn open_request(&mut self, text: &mut TextSystem) -> bool {
        let folder = self.finishing.shared.as_deref();
        let Some(request) = folder.and_then(|folder| handover::take(folder, App::Echea)) else {
            return false;
        };
        if !request.song.is_dir() {
            self.note_message = Some(MISSING.into());
            self.refresh();
            return true;
        }
        self.finishing.cursor = Some((request.song.clone(), request.seconds));
        if !self
            .files
            .place()
            .is_some_and(|place| is_same(place, &request.song))
        {
            self.settle_playing(text);
            // Asks about unsaved changes first, as always.
            let song = self.files.open_recent(request.song, self.history.song());
            self.replace_song(song, text);
        }
        self.move_to_asked();
        self.refresh();
        true
    }

    /// Puts the cursor where the mastering app was listening, once that song is open.
    fn move_to_asked(&mut self) {
        let Some((asked, seconds)) = &self.finishing.cursor else {
            return;
        };
        if !self
            .files
            .place()
            .is_some_and(|place| is_same(place, asked))
        {
            // Given up, if nothing is being asked about it any more.
            if !self.files.is_asking() {
                self.finishing.cursor = None;
            }
            return;
        }
        let seconds = seconds.max(0.0);
        self.finishing.cursor = None;
        let song = self.song();
        // The mix starts where the first clip does.
        let first = first_tick(song);
        let ticks = seconds * RATE / song.tempo().samples_per_tick(RATE);
        self.move_cursor(first + ticks as i64);
    }
}

fn is_same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn first_tick(song: &Song) -> i64 {
    let starts = song.tracks().flat_map(|(_, track)| {
        let sounds = track.sound_clips().map(|(_, clip)| clip.times.start);
        let clips = track.clips().map(|(_, clip)| clip.times().start);
        clips.chain(sounds)
    });
    starts.min().unwrap_or(0)
}
