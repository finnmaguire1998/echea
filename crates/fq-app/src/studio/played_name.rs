//! Naming on the status line what is played live, and the small file that remembers whether
//! that is wanted. It belongs to the app, and not to any song.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use super::*;

/// The name changes no more often than this, so that a rolled chord does not flicker.
const BETWEEN: Duration = Duration::from_millis(50);
/// Fingers do not leave a chord at the same moment, so what is left is named only if it stays.
const SETTLE: Duration = Duration::from_millis(200);
/// How long a name stays once the keys are up.
const STAYS: Duration = Duration::from_secs(2);

/// Whether chords are named, which they are unless the file says otherwise.
const FILE: &str = "chord-names.txt";

#[derive(Default)]
pub struct PlayedName {
    off: bool,
    /// The pitches that were held at the last look, one bit each.
    held: u128,
    shown: Option<String>,
    changed: Option<Instant>,
    /// When what is held gets its name.
    due: Option<Instant>,
    /// When the name goes.
    gone: Option<Instant>,
}

impl PlayedName {
    pub fn load(folder: Option<&Path>) -> Self {
        let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
        Self {
            off: text.is_some_and(|text| text.trim() == "off"),
            ..Self::default()
        }
    }

    pub fn is_on(&self) -> bool {
        !self.off
    }

    /// Switches it. If saving fails, it still switches, but that is not remembered.
    pub fn switch(&mut self, folder: Option<&Path>) {
        *self = Self {
            off: !self.off,
            ..Self::default()
        };
        let Some(folder) = folder else { return };
        let file = folder.join(FILE);
        // A crash leaves the old word or the new one, and never half of it.
        let new = file.with_extension("txt.new");
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, if self.off { "off" } else { "on" }))
            .and_then(|()| fs::rename(&new, &file));
    }

    pub fn text(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    /// How long until it changes with no key touched.
    pub fn wake(&self, now: Instant) -> Option<Duration> {
        let next = [self.due, self.gone].into_iter().flatten().min()?;
        Some(next.saturating_duration_since(now))
    }

    fn follow(&mut self, now: Instant, held: u128, name: impl FnOnce(u128) -> Option<String>) {
        if self.off {
            return;
        }
        if held != self.held {
            let only_let_go = held & !self.held == 0;
            self.held = held;
            if held.count_ones() >= 2 {
                let settled = only_let_go.then(|| now + SETTLE);
                let soonest = self.changed.map(|changed| changed + BETWEEN);
                self.due = Some(settled.into_iter().chain(soonest).max().unwrap_or(now));
                self.gone = None;
            } else {
                self.due = None;
                if self.shown.is_some() {
                    self.gone.get_or_insert(now + STAYS);
                }
            }
        }
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            let new = name(self.held);
            if new != self.shown {
                self.shown = new;
                self.changed = Some(now);
            }
        }
        if self.gone.is_some_and(|gone| gone <= now) {
            (self.gone, self.shown) = (None, None);
        }
    }
}

impl<O: Output> Studio<O> {
    /// Names what is held now, or lets an old name go.
    pub(super) fn follow_played_name(&mut self, now: Instant) {
        // Drums have no pitches to name.
        let pitched = !self.roll().is_drums() && !self.sound_panel.is_rack();
        let held = if pitched { self.live.lit() } else { 0 };
        let song = self.history.song();
        let part = self.tracks.clip.filter(|clip| song.clip(*clip).is_some());
        let key = part.map_or_else(|| song.key(), |clip| song.key_of(clip));
        let name = |held: u128| {
            let pitches = (0..128).filter(|pitch| held & (1 << pitch) != 0);
            fq_model::played_name(pitches, key)
        };
        self.played_name.follow(now, held, name);
    }
}
