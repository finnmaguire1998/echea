//! A track or some parts of it as a sound file of their own: dragged out of the window, or
//! exported from their menu.

use std::path::PathBuf;

use fq_platform::drag_out::Promise;

use crate::{
    export,
    part_export::{self, Held},
};

use super::*;

/// A colour as the system's pictures have it.
fn ordinary([red, green, blue, _]: [f32; 4]) -> [u8; 3] {
    [red, green, blue].map(|light| {
        let bent = if light <= 0.003_130_8 {
            12.92 * light
        } else {
            1.055 * light.powf(1.0 / 2.4) - 0.055
        };
        (bent.clamp(0.0, 1.0) * 255.0).round() as u8
    })
}

/// An export that waits for its sounds.
pub(super) enum Waiting {
    /// The song, or a stretch of it, as the menu beside Export says.
    Song(export_options::Job),
    /// A track or some parts of it.
    Part {
        place: PathBuf,
        from: Option<i64>,
        promise: Option<Promise>,
    },
}

impl<O: Output> Studio<O> {
    /// Asks the window to drag a sound file of this out of it.
    pub(super) fn drag_out(&mut self, held: Held) {
        let Some(cut) = part_export::cut(self.song(), &held) else {
            return;
        };
        let mut tracks = cut.song.tracks();
        let color = tracks.next().map_or(0, |(_, track)| track.info().color);
        let colour = ordinary(self.tree.theme().track(color).0);
        let name = part_export::file_name(&cut.name);
        self.files.ask_to_drag(name, colour, held);
    }

    /// Asks where to put a sound file of this.
    pub(super) fn export_part(&mut self, held: Held) {
        if self.is_exporting() {
            let detail = "Wait for it to finish, or cancel it.";
            self.files.tell("Another export is running", detail);
        } else if let Some(cut) = part_export::cut(self.song(), &held) {
            let name = part_export::file_name(&cut.name);
            self.files.ask_where_to_export_part(name, held);
        }
    }

    /// Someone took what was dragged out, and wants it at `place`. Returns whether to draw
    /// again.
    pub fn write_dragged(&mut self, held: &Held, place: PathBuf, promise: Promise) -> bool {
        if self.is_exporting() {
            // Dropping the promise says that there is no file.
            drop(promise);
            let detail = "Wait for it to finish, or cancel it.";
            self.files.tell("Another export is running", detail);
        } else {
            let place = part_export::free_place(&place);
            self.make_part(held, place, Some(promise));
        }
        self.follow_export();
        self.refresh()
    }

    /// Starts to write `held`, once its sounds are ready.
    pub(super) fn make_part(&mut self, held: &Held, place: PathBuf, promise: Option<Promise>) {
        let Some(cut) = part_export::cut(self.song(), held) else {
            return;
        };
        self.exported = None;
        let name = place.file_stem().unwrap_or_default().to_string_lossy();
        self.making = Some(name.into_owned());
        let part = Waiting::Part {
            place,
            from: cut.from,
            promise,
        };
        self.export_wait = Some((self.loader.wait_for(cut.song), part));
        self.start_export();
    }

    /// What the status line says while an export runs.
    pub(super) fn export_progress(&self) -> Option<String> {
        let percent = self.export.as_ref().map(export::Export::percent);
        let running = self.export_options.running.as_ref();
        let again = running.and_then(|job| job.again.as_ref());
        let progress = percent.map(|percent| match (&self.making, again) {
            (Some(name), _) => format!("Making “{}”: {percent}%", crate::drop::short(name)),
            (None, Some(name)) => format!("Exporting “{name}”: {percent}%"),
            (None, None) => format!("Exporting: {percent}%"),
        });
        let waiting = self.export_wait.is_some();
        let waiting = waiting.then(|| "Exporting: waiting for the sounds…".to_owned());
        progress.or(waiting)
    }
}
