//! Remembers whether scrolling turns dials, in a small file of its own.

use std::{fs, path::Path};

/// Holds "on" or "off".
const FILE: &str = "scrolling.txt";

/// On if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> bool {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    text.as_deref().map(str::trim) != Some("off")
}

/// If this fails, it still changes, but is not remembered.
pub fn save(folder: Option<&Path>, on: bool) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old word or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, if on { "on" } else { "off" }))
        .and_then(|()| fs::rename(&new, &file));
}
