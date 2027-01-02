//! Whether the tour has still to be offered, kept in a small file of its own.

use std::{fs, io, path::Path};

use crate::files::LAST_SONG;

const FILE: &str = "tour.txt";
const OFFERED: &str = "offered";
const ANSWERED: &str = "answered";

/// Whether to offer the tour. Ask before anything else writes to the folder, because a
/// folder that an earlier version used has had no offer, and must get none.
pub fn is_due(folder: Option<&Path>) -> bool {
    let Some(folder) = folder else { return false };
    match fs::read_to_string(folder.join(FILE)) {
        Ok(text) => text != ANSWERED,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // What every run leaves behind, even one in which nothing was done.
            ![LAST_SONG, "Unsaved"]
                .iter()
                .any(|name| folder.join(name).exists())
        }
        Err(_) => false,
    }
}

/// Remembers that it was offered, so that it is offered again until it is answered.
pub fn offered(folder: Option<&Path>) {
    write(folder, OFFERED);
}

pub fn answered(folder: Option<&Path>) {
    write(folder, ANSWERED);
}

/// If this fails, at worst the tour is offered once more, or not again.
fn write(folder: Option<&Path>, text: &str) {
    if let Some(folder) = folder {
        let _ = fs::write(folder.join(FILE), text);
    }
}
