//! Songs that come from Echea: where their mixes are, noticing a new one, and going back.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

use fq_format::handover::{self, App, Request, Unusable};
use fq_master::{Song, Source};
use fq_platform::date;

use super::{Screen, mix_of};
use crate::sound::Unreadable;

/// How often to look for a new mix or a request. A new mix shows within 2 seconds.
const LOOK: Duration = Duration::from_secs(1);
const NO_SONG: &str = "The song can't be found.";

#[derive(Default)]
pub(super) struct Echea {
    /// The folder that the two apps share.
    shared: Option<PathBuf>,
    next_look: Option<Instant>,
    /// When the mix of each song, by its id in the release, was saved, as it was last read.
    saved: HashMap<u64, u64>,
    /// When a newer mix arrived, by the song's id in the release.
    arrived: HashMap<u64, SystemTime>,
    /// Songs whose sound in memory, and whose loudness, are those of an older mix.
    old_sound: HashSet<u64>,
    old_result: HashSet<u64>,
    /// The mixes of songs that have been removed, to delete once nothing uses them.
    removed: Vec<String>,
    /// Echea is to be opened.
    wants_echea: bool,
}

impl Echea {
    pub fn sound_is_old(&self, id: u64) -> bool {
        self.old_sound.contains(&id)
    }

    pub fn result_is_old(&self, id: u64) -> bool {
        self.old_result.contains(&id)
    }

    pub fn sound_read(&mut self, id: u64) {
        self.old_sound.remove(&id);
    }

    pub fn result_made(&mut self, id: u64) {
        self.old_result.remove(&id);
    }

    /// What the list says below the name.
    pub fn line(&self, id: u64) -> String {
        match self.arrived.get(&id) {
            Some(when) => format!("From Echea · new mix, {}", date::clock(*when)),
            None => "From Echea".into(),
        }
    }

    /// Where the song's sound is, and for a mix from Echea, which one that is.
    pub fn source(&self, song: &Song) -> Result<(PathBuf, Option<u64>), Unreadable> {
        let id = match &song.from {
            Source::File(path) => return Ok((path.clone(), None)),
            Source::Echea { id, .. } => id,
        };
        let Some(shared) = &self.shared else {
            return Err(Unreadable::Missing);
        };
        match handover::read(shared, id) {
            Ok((mix, place)) => Ok((place, Some(mix.saved))),
            Err(Unusable::Missing) => Err(Unreadable::Missing),
            Err(Unusable::Refused(why)) => Err(Unreadable::Because(why)),
        }
    }

    /// Whether this is the mix that was last read for the song.
    pub fn is_as_read(&self, id: u64, saved: Option<u64>) -> bool {
        self.saved.get(&id).copied() == saved
    }

    /// The mix of this song that has been read.
    pub fn reading(&mut self, id: u64, saved: Option<u64>) {
        if let Some(saved) = saved {
            self.saved.insert(id, saved);
        }
    }

    pub fn removed(&mut self, mix: Option<String>) {
        self.removed.extend(mix);
    }

    pub fn forget_release(&mut self) {
        self.saved.clear();
        self.arrived.clear();
        self.old_sound.clear();
        self.old_result.clear();
    }

    pub fn due(&self, now: Instant) -> Option<Duration> {
        self.shared.as_ref()?;
        Some(
            self.next_look
                .map_or(Duration::ZERO, |at| at.saturating_duration_since(now)),
        )
    }
}

impl Screen {
    /// Gives the folder that the two apps share.
    pub fn set_handover(&mut self, folder: Option<PathBuf>) {
        self.echea.shared = folder;
    }

    /// Looks again at once, as after coming to the front.
    pub fn look_now(&mut self) {
        self.echea.next_look = None;
    }

    /// Looks for a request and for new mixes, if it is time. Returns whether anything came.
    pub(super) fn follow_echea(&mut self, now: Instant) -> bool {
        if self.echea.shared.is_none() || self.echea.next_look.is_some_and(|at| at > now) {
            return false;
        }
        self.echea.next_look = Some(now + LOOK);
        // While the panel asks what to export, the release stays as it is.
        let asked = !self.asking && self.take_request();
        let arrived = self.take_new_mixes();
        if asked || arrived {
            self.follow_release();
        }
        asked || arrived
    }

    fn take_request(&mut self) -> bool {
        let shared = self.echea.shared.as_deref();
        let Some(request) = shared.and_then(|shared| handover::take(shared, App::Mastering)) else {
            return false;
        };
        let songs = &self.doc.release().songs;
        let there = songs
            .iter()
            .find(|song| mix_of(song).as_ref() == Some(&request.id));
        if let Some(id) = there.map(|song| song.id) {
            self.pick(id);
            return true;
        }
        let shared = self.echea.shared.as_deref();
        let mix = match shared.map(|shared| handover::read(shared, &request.id)) {
            Some(Ok((mix, _))) => mix,
            Some(Err(Unusable::Refused(why))) => {
                self.news = Some(format!("Couldn't open the song from Echea: {why}."));
                return true;
            }
            _ => {
                self.news = Some(NO_SONG.into());
                return true;
            }
        };
        match self.doc.add_from_echea(mix.name, request.song, request.id) {
            Some(id) => self.pick(id),
            None => {
                self.news = Some("This release is full. Start a new one first.".into());
            }
        }
        true
    }

    /// Marks every song whose mix is newer than the one that was read.
    fn take_new_mixes(&mut self) -> bool {
        let Some(shared) = self.echea.shared.clone() else {
            return false;
        };
        let mut arrived = Vec::new();
        for song in &self.doc.release().songs {
            let Some(mix) = mix_of(song) else { continue };
            let Ok((mix, _)) = handover::read(&shared, &mix) else {
                continue;
            };
            let old = self.echea.saved.get(&song.id);
            let missing = self
                .known
                .get(&song.id)
                .is_some_and(|known| known.problem.is_some());
            if old.is_some_and(|old| *old != mix.saved) || (old.is_none() && missing) {
                arrived.push((song.id, mix.saved, mix.saved_at()));
            }
        }
        for &(id, saved, when) in &arrived {
            self.echea.saved.insert(id, saved);
            self.echea.arrived.insert(id, when);
            self.echea.old_sound.insert(id);
            self.echea.old_result.insert(id);
            if let Some(known) = self.known.get_mut(&id) {
                (known.problem, known.tone) = (None, None);
            }
            // Work on the older one is useless.
            if self
                .running
                .as_ref()
                .is_some_and(|running| running.id == id)
            {
                self.running = None;
                self.worker.stop();
            }
        }
        !arrived.is_empty()
    }

    /// Asks Echea to open the chosen song where it is being listened to.
    pub(super) fn open_in_echea(&mut self) {
        let chosen = self.chosen.and_then(|id| self.doc.song(id));
        let Some(Source::Echea { song, id }) = chosen.map(|song| &song.from) else {
            return;
        };
        if !song.is_dir() {
            self.news = Some(NO_SONG.into());
            return;
        }
        let Some(shared) = &self.echea.shared else {
            return;
        };
        let request = Request {
            id: id.clone(),
            song: song.clone(),
            seconds: self.player.position(),
        };
        match handover::ask(shared, App::Echea, &request) {
            Ok(()) => {
                self.player.pause();
                self.echea.wants_echea = true;
            }
            Err(error) => self.news = Some(format!("Echea could not be asked: {error}.")),
        }
    }

    /// Whether Echea is to be brought up, since the last call.
    pub fn take_wants_echea(&mut self) -> bool {
        std::mem::take(&mut self.echea.wants_echea)
    }

    /// Says why Echea could not be opened.
    pub fn echea_failed(&mut self, error: &std::io::Error) {
        self.news = Some(if error.kind() == std::io::ErrorKind::NotFound {
            "Echea isn't on this Mac yet.".into()
        } else {
            format!("Echea could not be opened: {error}.")
        });
        self.refresh_words();
    }

    /// Deletes the mixes of removed songs that no release uses. Only once Undo can no longer
    /// bring them back.
    pub(super) fn drop_unused_mixes(&mut self) {
        let removed = std::mem::take(&mut self.echea.removed);
        let Some(shared) = &self.echea.shared else {
            return;
        };
        for mix in removed {
            if !self.doc.uses_mix(&mix) {
                handover::remove(shared, &mix);
            }
        }
    }
}
