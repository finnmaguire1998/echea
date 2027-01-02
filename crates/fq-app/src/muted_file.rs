//! The songs whose muted tracks are not to be mentioned before an export, remembered in a
//! small file of their own. It is about one person's view, not the song, so it is not saved
//! in the song.

use std::{fs, path::Path};

const FILE: &str = "muted-not-mentioned.txt";
/// The most songs that are remembered.
const MOST: usize = 200;

/// The ID of each song, with the latest last.
pub fn load(folder: Option<&Path>) -> Vec<String> {
    let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
    let text = text.unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// Puts a song in the list, or takes it out.
pub fn set(songs: &mut Vec<String>, song: &str, quiet: bool) {
    songs.retain(|other| other != song);
    if quiet {
        songs.push(song.to_owned());
    }
    let spare = songs.len().saturating_sub(MOST);
    songs.drain(..spare);
}

/// If this fails, the choice still holds until the app closes.
pub fn save(folder: Option<&Path>, songs: &[String]) {
    let Some(folder) = folder else { return };
    let file = folder.join(FILE);
    let new = file.with_extension("txt.new");
    let text: String = songs.iter().map(|song| format!("{song}\n")).collect();
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_is_kept_once_and_only_the_latest_are_kept() {
        let mut songs = Vec::new();
        set(&mut songs, "a", true);
        set(&mut songs, "b", true);
        set(&mut songs, "a", true);
        assert_eq!(songs, ["b", "a"]);
        set(&mut songs, "b", false);
        assert_eq!(songs, ["a"]);
        for number in 0..MOST {
            set(&mut songs, &number.to_string(), true);
        }
        assert_eq!(songs.len(), MOST);
        assert!(!songs.contains(&"a".to_owned()));
    }
}
