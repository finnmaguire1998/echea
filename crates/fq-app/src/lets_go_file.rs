//! Remembers "Resume when I let go", in a small file of its own. It belongs to the app, and not
//! to any song.

use std::{fs, path::Path};

const FILE: &str = "resume.txt";
const LET_GO: &str = "when let go";

/// Off if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> bool {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    text.is_some_and(|text| text.trim() == LET_GO)
}

/// If this fails, it still works until the app closes.
pub fn save(folder: Option<&Path>, lets_go: bool) {
    let Some(folder) = folder else { return };
    let words = if lets_go { LET_GO } else { "when asked" };
    let _ = fs::create_dir_all(folder).and_then(|()| fs::write(folder.join(FILE), words));
}
