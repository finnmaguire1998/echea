//! How tall each track's row is, and remembering that for each song in a small file of
//! its own. It is part of the view, not of the song, so changing it is not an edit.

use std::{collections::BTreeMap, fs, path::Path};

use fq_format::SongId;
use fq_model::TrackId;

/// Holds a line for each song that has a row which is not [`Height::Normal`]: the song's
/// ID, then a word for each such track, such as "3:folded". The latest is last.
const FILE: &str = "heights.txt";
/// The most songs that are remembered.
const MOST_SONGS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Height {
    Folded,
    #[default]
    Normal,
    Tall,
}

impl Height {
    pub const fn points(self) -> f32 {
        match self {
            Self::Folded => 24.0,
            Self::Normal => 46.0,
            Self::Tall => 92.0,
        }
    }

    /// What the arrow in a row goes to next.
    pub const fn next(self) -> Self {
        match self {
            Self::Folded => Self::Normal,
            Self::Normal => Self::Tall,
            Self::Tall => Self::Folded,
        }
    }
}

/// The tracks that are not [`Height::Normal`].
pub type Heights = BTreeMap<TrackId, Height>;

fn lines(folder: &Path) -> Vec<String> {
    let text = fs::read_to_string(folder.join(FILE)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// Whether the line is about this song.
fn is_of(line: &str, song: &str) -> bool {
    line.split_whitespace().next() == Some(song)
}

/// All normal if there is no file, or if it cannot be read or understood.
pub fn load(folder: Option<&Path>, song: SongId) -> Heights {
    let song = song.to_string();
    let lines = folder.map(lines).unwrap_or_default();
    let line = lines.iter().rev().find(|line| is_of(line, &song));
    let words = line.into_iter().flat_map(|line| line.split_whitespace());
    let track = |word: &str| {
        let (number, height) = word.split_once(':')?;
        let height = match height {
            "folded" => Height::Folded,
            "tall" => Height::Tall,
            _ => return None,
        };
        Some((TrackId::new(number.parse().ok()?), height))
    };
    words.skip(1).filter_map(track).collect()
}

/// If this fails, the rows still change, but that is not remembered.
pub fn save(folder: Option<&Path>, song: SongId, heights: &Heights) {
    let Some(folder) = folder else { return };
    let song = song.to_string();
    let mut kept = lines(folder);
    kept.retain(|line| !is_of(line, &song));
    let words: String = heights
        .iter()
        .filter_map(|(track, height)| {
            let word = match height {
                Height::Folded => "folded",
                Height::Tall => "tall",
                Height::Normal => return None,
            };
            Some(format!(" {}:{word}", track.number()))
        })
        .collect();
    if !words.is_empty() {
        kept.push(format!("{song}{words}"));
    }
    let oldest = kept.len().saturating_sub(MOST_SONGS);
    let text: String = kept[oldest..]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    let file = folder.join(FILE);
    // A crash leaves the old list or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, text))
        .and_then(|()| fs::rename(&new, &file));
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::SystemTime};

    use fq_format::Identity;

    use super::*;

    /// A new folder that does not exist yet.
    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-heights-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    fn song() -> SongId {
        Identity::new(SystemTime::now()).id
    }

    fn heights(all: &[(u64, Height)]) -> Heights {
        all.iter()
            .map(|(track, height)| (TrackId::new(*track), *height))
            .collect()
    }

    #[test]
    fn each_song_has_its_own_and_only_the_latest_songs_are_kept() {
        let folder = folder("saved");
        let (one, two) = (song(), song());
        assert_eq!(load(Some(&folder), one), Heights::new(), "no file");
        let first = heights(&[(0, Height::Folded), (7, Height::Tall)]);
        save(Some(&folder), one, &first);
        save(Some(&folder), two, &heights(&[(1, Height::Tall)]));
        assert_eq!(load(Some(&folder), one), first);
        // Normal rows are not written, and a song with none has no line.
        save(Some(&folder), one, &heights(&[(0, Height::Normal)]));
        assert_eq!(load(Some(&folder), one), Heights::new());
        assert_eq!(lines(&folder).len(), 1);
        for _ in 0..MOST_SONGS {
            save(Some(&folder), song(), &heights(&[(0, Height::Tall)]));
        }
        assert_eq!(lines(&folder).len(), MOST_SONGS);
        assert_eq!(load(Some(&folder), two), Heights::new(), "the oldest");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_damaged_word_is_ignored_and_the_others_stay() {
        save(None, song(), &heights(&[(0, Height::Tall)]));
        assert_eq!(load(None, song()), Heights::new());
        let folder = folder("damaged");
        fs::create_dir_all(&folder).unwrap();
        let id = song();
        fs::write(
            folder.join(FILE),
            format!("{id} x:tall 1:huge 2 3:folded\n"),
        )
        .unwrap();
        assert_eq!(load(Some(&folder), id), heights(&[(3, Height::Folded)]));
        fs::write(folder.join(FILE), b"\xFF\xFE").unwrap();
        assert_eq!(load(Some(&folder), id), Heights::new());
        fs::remove_dir_all(&folder).unwrap();
    }
}
