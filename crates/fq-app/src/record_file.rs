//! Remembers how long Record goes on, in a small file of its own. It belongs to the app, and not
//! to any song.

use std::{fs, path::Path};

const FILE: &str = "record.txt";

/// The lengths to choose from, in bars. 0 records until Record is pressed again.
pub const BARS: [u8; 5] = [0, 1, 2, 4, 8];

/// 0 if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>) -> u8 {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let bars = text.and_then(|text| text.trim().parse().ok());
    bars.filter(|bars| BARS.contains(bars)).unwrap_or(0)
}

/// If this fails, the choice still holds, but is not remembered.
pub fn save(folder: Option<&Path>, bars: u8) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    // A crash leaves the old words or the new ones, and never half of them.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, bars.to_string()))
        .and_then(|()| fs::rename(&new, &file));
}

const NEW_NOTES: &str = "new-notes.txt";

/// Whether new notes replace the old ones. They add to them if nothing else is known.
pub fn load_replaces(folder: Option<&Path>) -> bool {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(NEW_NOTES)).ok());
    text.is_some_and(|text| text.trim() == "replace")
}

/// As for [`save`].
pub fn save_replaces(folder: Option<&Path>, replaces: bool) {
    let Some(folder) = folder else { return };
    let file = folder.join(NEW_NOTES);
    let new = file.with_extension("txt.new");
    let word = if replaces { "replace" } else { "add" };
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, word))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_length_is_as_it_was_left_and_until_stopped_at_first() {
        let name = format!("fq-record-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        assert_eq!(load(Some(&folder)), 0);
        for bars in BARS {
            save(Some(&folder), bars);
            assert_eq!(load(Some(&folder)), bars);
        }
        for damaged in ["", "3", "x", "-1", "999"] {
            fs::write(folder.join(FILE), damaged).unwrap();
            assert_eq!(load(Some(&folder)), 0, "{damaged:?}");
        }
        assert_eq!(load(None), 0);
        fs::remove_dir_all(&folder).unwrap();
    }
}
