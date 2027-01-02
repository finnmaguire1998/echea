//! Playing in key, chords with one key, and finding the song's key from its notes.

use std::sync::{Arc, atomic::Ordering};

use fq_devices::drum_kit;
use fq_model::{Chords, Command, Key as SongKey, Play, Track, follows, likely_keys};

use super::actions::stays_put;
use super::context::Subject;
use super::*;
use crate::midi::Shared;

const TOO_FEW: &str = "There are too few different notes to tell the key yet.";

/// What one key plays, once playing is kept to the song's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayMode {
    Notes,
    Chords,
}

/// How people chose to play. It is not saved with the song.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyPlaying {
    pub mode: Option<PlayMode>,
    pub chords: Chords,
    /// Marks the keys of the chords that often come next.
    pub next: bool,
    /// The settings as the thread that listens to keyboards reads them.
    shared: u32,
    /// The place in the scale of the last chord that was played.
    pub last: Option<usize>,
}

impl<O: Output> Studio<O> {
    /// What a pressed key does now. Drums and racks have their own notes.
    pub(super) fn play(&self) -> Option<Play> {
        let track = self.song().track(self.tracks.chosen)?;
        if track.kind() == drum_kit::ID || track.kind() == Track::RACK {
            return None;
        }
        self.key_play()
    }

    /// The same, for a track that has no notes of its own. A keyboard can play one while
    /// another is chosen.
    fn key_play(&self) -> Option<Play> {
        let mode = self.playing.mode?;
        let key = self.shown_key().0?;
        let chords = (mode == PlayMode::Chords).then_some(self.playing.chords);
        Some(Play { key, chords })
    }

    /// Passes on how keys play now. Returns whether the on-screen keys changed.
    pub(super) fn show_key_play(&mut self) -> bool {
        let heard = self.plays.chord.swap(0, Ordering::Relaxed);
        if let Some(degree) = heard.checked_sub(1) {
            self.playing.last = Some(degree as usize);
        }
        let play = self.play();
        // The thread that listens to keyboards knows which tracks have notes of their own.
        let packed = Play::pack(self.key_play());
        if self.playing.shared != packed {
            self.playing.shared = packed;
            self.plays.plays.store(packed, Ordering::Relaxed);
        }
        let next = match (play, self.playing.last) {
            (Some(play), Some(last)) if self.playing.next && play.chords.is_some() => {
                follows(play.key, last)
            }
            _ => &[],
        };
        let words = play.filter(|play| play.chords.is_some()).map(|play| {
            let names = (0..=127).map(|pitch| {
                let (chord, degree) = play.chord(pitch).expect("there are chords");
                let white = !crate::piano_roll::is_black(pitch);
                let name = white.then(|| chord.name(Some(play.key), None));
                (name, white && next.contains(&degree))
            });
            names.collect()
        });
        self.keys().show_chords(words)
    }

    /// What the thread that listens to keyboards reads and writes.
    pub(super) fn plays(&self) -> Arc<Shared> {
        self.plays.clone()
    }

    /// Remembers which chord a key played, for what fits next.
    pub(super) fn played(&mut self, play: Option<Play>, pitch: u8) {
        if let Some((_, degree)) = play.and_then(|play| play.chord(pitch)) {
            self.playing.last = Some(degree);
        }
    }

    /// Turns a way of playing on, or off if it is on. Without a key, asks for one first.
    pub(super) fn choose_play(&mut self, mode: PlayMode) {
        if self.playing.mode == Some(mode) {
            self.playing.mode = None;
        } else if self.shown_key().0.is_none() {
            self.suggest_keys(Some(mode));
            return;
        } else {
            self.playing.mode = Some(mode);
        }
        self.playing.last = None;
        self.show_key();
        self.show_key_play();
    }

    pub(super) fn change_playing(&mut self, change: impl FnOnce(&mut KeyPlaying)) {
        change(&mut self.playing);
        self.show_key();
        self.show_key_play();
    }

    /// The likeliest keys of the notes, each with how many notes it leaves out.
    pub(super) fn likely_keys(&self) -> Vec<(SongKey, usize)> {
        let song = self.song();
        let ignored = |id| song.track(id).is_some_and(stays_put);
        let keys = likely_keys(song, ignored).into_iter();
        keys.map(|likely| (likely.key, likely.outside)).collect()
    }

    pub(super) fn find_the_key(&mut self) {
        if self.likely_keys().is_empty() {
            self.note_message = Some(TOO_FEW.into());
            return;
        }
        self.suggest_keys(None);
    }

    fn suggest_keys(&mut self, then: Option<PlayMode>) {
        let button = self.tree.rect(self.ids.key);
        let below = [button.x, button.y + button.h];
        self.show_context(Subject::Keys(then), below);
    }

    /// Sets the song's key, without moving any note, as one step.
    pub(super) fn use_key(&mut self, key: SongKey, then: Option<PlayMode>) {
        self.change_key(&Command::SetKey(Some(key)));
        if let Some(mode) = then {
            self.playing.mode = Some(mode);
        }
        self.show_key();
        self.show_key_play();
    }
}
