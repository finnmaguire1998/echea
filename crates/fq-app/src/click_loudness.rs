//! Whether a click on an on-screen key or pad is louder the lower it is, and the small file
//! that remembers that. It belongs to the app, and not to any song.

use std::{fs, path::Path};

const FILE: &str = "click-loudness.txt";

/// It is on until it is switched off.
pub fn load(folder: Option<&Path>) -> bool {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    text.is_none_or(|text| text.trim() != "off")
}

/// If this fails, clicks still change, but that is not remembered.
pub fn save(folder: Option<&Path>, on: bool) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old word or the new one, and never half of it.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, if on { "on" } else { "off" }))
        .and_then(|()| fs::rename(&new, &file));
}
