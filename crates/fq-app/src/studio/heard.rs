//! "Keep what you just heard": the strip over the song, and what is done with its part.

use std::{path::PathBuf, sync::Arc};

use fq_devices::sampler;

use super::{dropping::Hovering, *};
use crate::{
    drop::{self, Over},
    heard::Heard,
    heard_strip::{Asked, View},
};

/// Why there is nothing to show.
pub const NOTHING_HEARD: &str = "Nothing has been heard yet. Play something first.";

/// The strip while it is open.
pub struct Looking {
    pub(super) heard: Heard,
    /// The song was playing when the strip opened, and has not stopped since.
    was_playing: bool,
    /// The chosen part is held over the window.
    dragging: bool,
}

/// Where sound files are made from what was heard, until the song has its own copy.
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("echea-heard-{}", std::process::id()))
}

/// A name that no file has yet. The track is named after it.
fn new_path() -> std::io::Result<PathBuf> {
    let folder = folder();
    std::fs::create_dir_all(&folder)?;
    let mut number = 1;
    loop {
        let name = match number {
            1 => "Heard.wav".to_owned(),
            _ => format!("Heard {number}.wav"),
        };
        let path = folder.join(name);
        if !path.exists() {
            return Ok(path);
        }
        number += 1;
    }
}

impl<O: Output> Studio<O> {
    /// Opens the strip, or closes it if it is open.
    pub(super) fn toggle_heard(&mut self, text: &mut TextSystem) {
        if self.looking.is_some() {
            self.close_heard();
            return;
        }
        let latency = self.sound.latency_samples();
        let heard = self
            .sound
            .recent()
            .and_then(|recent| Heard::new(recent, latency));
        let Some(heard) = heard else {
            self.note_message = Some(NOTHING_HEARD.into());
            return;
        };
        self.cancel_drag(text);
        self.silence();
        self.looking = Some(Looking {
            heard,
            was_playing: self.sound.is_playing(),
            dragging: false,
        });
        self.shell().set_heard_open(true);
        self.show_strip();
        // It takes the keyboard once it has a size.
        self.tracks.to_focus = Some(self.heard_strip.id());
    }

    /// Puts the strip away, and goes back to keeping what sounds.
    pub(super) fn close_heard(&mut self) {
        let Some(looking) = self.looking.take() else {
            return;
        };
        if looking.dragging {
            self.leave_files();
        }
        self.sound.keep_listening();
        self.shell().set_heard_open(false);
        self.to_panel = true;
    }

    /// Closes the strip once the song starts, so that nothing of it is lost, and keeps the
    /// strip up to date. Returns whether it changed.
    pub(super) fn follow_heard(&mut self) -> bool {
        let playing = self.sound.is_playing();
        let Some(looking) = &mut self.looking else {
            return false;
        };
        let started = playing && !looking.was_playing;
        looking.was_playing &= playing;
        // The device may now run at another rate, which starts afresh.
        let gone = self
            .sound
            .recent()
            .is_none_or(|recent| !Arc::ptr_eq(&recent, looking.heard.recent()));
        if started || gone {
            self.close_heard();
            return true;
        }
        self.show_strip()
    }

    /// Returns whether what shows changed.
    fn show_strip(&mut self) -> bool {
        let Some(looking) = &self.looking else {
            return false;
        };
        let heard = &looking.heard;
        let part = heard.part();
        let playing = heard.recent().playing_at().map(|at| heard.along(at));
        let view = View {
            picture: heard.picture(),
            part: [heard.along(part.start), heard.along(part.end)],
            bars: heard.bars_along(),
            playing,
            words: heard.words(),
        };
        self.heard_strip.show(&mut self.tree, view)
    }

    /// Whether the part is being heard, so that the strip moves.
    pub(super) fn is_hearing_again(&self) -> bool {
        self.looking.is_some() && self.sound.is_hearing_again()
    }

    pub(super) fn follow_heard_asked(&mut self, asked: Asked) {
        let Some(looking) = &mut self.looking else {
            return;
        };
        let before = looking.heard.part();
        match asked {
            Asked::Choose(from, to) => looking.heard.choose(from, to),
            Asked::Edge { end, to } => looking.heard.move_edge(end, to),
            Asked::Step { end, on } => looking.heard.step_edge(end, on),
            Asked::Listen => self.listen_to_heard(),
            Asked::Add => {
                let over = self.heard_return_over();
                self.add_heard(Some(over));
            }
            Asked::Dragged(point) => self.drag_heard(point),
            Asked::Dropped(keep) => {
                let point = self.hovering.as_ref().and_then(Hovering::point);
                looking.dragging = false;
                self.leave_files();
                if let Some(point) = point.filter(|_| keep) {
                    let over = self.over(Some(point));
                    self.add_heard(over);
                }
            }
            Asked::Close => self.close_heard(),
        }
        // What is heard is no longer the chosen part.
        if let Some(looking) = &self.looking
            && looking.heard.part() != before
        {
            looking.heard.recent().stop();
        }
        self.show_strip();
    }

    fn listen_to_heard(&mut self) {
        let Some(looking) = &mut self.looking else {
            return;
        };
        if self.sound.is_hearing_again() {
            looking.heard.recent().stop();
            return;
        }
        let part = looking.heard.part();
        looking.was_playing = false;
        // Alone, so that it is as it was.
        if self.sound.is_playing() {
            self.toggle_playing();
        }
        self.sound.hear_again(part, self.history.song());
    }

    /// The same places as Return gives a file.
    fn heard_return_over(&mut self) -> Over {
        let chosen = self.tracks.chosen;
        let cursor = self.tracks.list.timeline().cursor();
        match self.song().track(chosen) {
            Some(track) if track.kind() == Track::RACK || track.kind() == sampler::ID => {
                Over::Track(chosen)
            }
            Some(track) if track.is_sound() => Over::Time(Some(chosen), cursor),
            _ => Over::Time(None, cursor),
        }
    }

    /// Shows what letting go here would do. Nothing reaches the disk yet.
    fn drag_heard(&mut self, [x, y]: [f32; 2]) {
        let Some(looking) = &mut self.looking else {
            return;
        };
        looking.dragging = true;
        let strip = self.tree.rect(self.heard_strip.id());
        let point = [strip.x + x, strip.y + y];
        // Over the strip itself there is nothing to drop on.
        let point = (!strip.contains(point)).then_some(point);
        if point.is_none() {
            self.leave_files();
            return;
        }
        let seconds = looking.heard.seconds();
        if !self.has_files_over() {
            self.hover_heard(folder().join("Heard.wav"), seconds);
        }
        self.move_files(point);
    }

    /// Makes a sound file of the chosen part, puts it here, and closes the strip. The strip
    /// stays, and says why, if it cannot go here.
    fn add_heard(&mut self, over: Option<Over>) {
        let Some(looking) = &self.looking else {
            return;
        };
        let seconds = looking.heard.seconds();
        let named = drop::Files::new(vec![folder().join("Heard.wav")]);
        let can_keep = self.files.media().is_some();
        let (plan, why) = drop::plan(self.song(), &named, over, can_keep);
        if plan == drop::Plan::Nothing {
            self.note_message = Some(why);
            return;
        }
        if let Some(why) = self.why_too_long(&plan, seconds) {
            self.note_message = Some(why);
            return;
        }
        let written = new_path().and_then(|path| {
            looking.heard.write(&path)?;
            Ok(path)
        });
        match written {
            Ok(path) => {
                self.use_files(&drop::Files::new(vec![path]), over);
                self.close_heard();
            }
            Err(error) => {
                self.note_message = Some(format!("This part could not be kept: {error}."));
            }
        }
    }
}
