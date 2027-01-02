//! Which sounds a project has with it, and looking for those that are lost.

use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

use crate::{Fingerprint, safe_file};

/// The largest file, in bytes, that a search reads. No larger one can be a sound of a song.
const MOST_BYTES: u64 = 512 << 20;
/// The most files that one search looks at, so that a whole disk does not take all day.
const MOST_FILES: usize = 100_000;
/// How deep in folders it looks.
const DEEPEST: usize = 16;
/// Endings of sound files. A file that was given another one of these is still found.
const ENDINGS: [&str; 8] = ["wav", "wave", "aif", "aiff", "aifc", "mp3", "flac", "m4a"];

/// Where a sound of a song is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundState {
    /// In the project's own folder.
    Here,
    /// Not in the project's folder, but it can still be read from somewhere.
    Outside,
    Missing,
    /// The file is there, but not what the song used.
    Damaged,
}

/// A sound that a search is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lost {
    /// Its name in `media/`, which says what was in it.
    pub file: String,
    /// What the file was called when it was added to the song.
    pub name: String,
}

/// What a search found, for each by its name in `media/`.
#[derive(Debug, Default)]
pub struct Found {
    /// Files with exactly the lost contents.
    pub exact: Vec<(String, PathBuf)>,
    /// For a sound with no exact match, a file that only has its name.
    pub named: Vec<(String, PathBuf)>,
}

/// Looks through a folder, and those in it, for lost sounds. Links and hidden files are left
/// alone.
pub fn search_for_sounds(folder: &Path, lost: &[Lost]) -> Found {
    let mut found = Found::default();
    let mut left: BTreeSet<&str> = lost.iter().map(|lost| lost.file.as_str()).collect();
    let mut named: Vec<(String, PathBuf)> = Vec::new();
    let endings: BTreeSet<String> = (lost.iter().filter_map(|lost| lost.file.split_once('.')))
        .map(|(_, ending)| ending.to_owned())
        .chain(ENDINGS.map(str::to_owned))
        .collect();
    let mut folders = VecDeque::from([(folder.to_owned(), 0)]);
    let mut seen = 0;
    while let Some((folder, depth)) = folders.pop_front() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            if left.is_empty() || seen >= MOST_FILES {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if kind.is_dir() && depth < DEEPEST {
                folders.push_back((entry.path(), depth + 1));
            }
            if !kind.is_file() {
                continue;
            }
            seen += 1;
            let path = entry.path();
            let ending = path.extension().map(|ending| ending.to_string_lossy());
            if !ending.is_some_and(|ending| endings.contains(&ending.to_ascii_lowercase())) {
                continue;
            }
            let Ok(contents) = fingerprint_of(&path) else {
                continue;
            };
            let same: Vec<&str> = (left.iter().copied())
                .filter(|file| file.split_once('.').is_some_and(|(of, _)| of == contents))
                .collect();
            for file in &same {
                left.remove(file);
                found.exact.push(((*file).to_owned(), path.clone()));
            }
            if !same.is_empty() {
                continue;
            }
            for lost in lost {
                let is_new = named.iter().all(|(file, _)| *file != lost.file);
                if is_new && has_name(&path, &lost.name) {
                    named.push((lost.file.clone(), path.clone()));
                }
            }
        }
    }
    named.retain(|(file, _)| left.contains(file.as_str()));
    found.named = named;
    found
}

/// Whether a file is called this, with or without its ending, in either case.
fn has_name(path: &Path, name: &str) -> bool {
    let is = |part: Option<&std::ffi::OsStr>| {
        part.is_some_and(|part| part.to_string_lossy().to_lowercase() == name.to_lowercase())
    };
    is(path.file_name()) || is(path.file_stem())
}

/// The fingerprint of a file, read piece by piece.
fn fingerprint_of(path: &Path) -> io::Result<String> {
    let mut file = safe_file::open(OpenOptions::new().read(true), path)?;
    let mut fingerprint = Fingerprint::default();
    let mut piece = vec![0; 1 << 20];
    let mut length = 0;
    loop {
        let count = match file.read(&mut piece) {
            Ok(0) => return Ok(fingerprint.to_string()),
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        length += count as u64;
        if length > MOST_BYTES {
            return Err(io::Error::other("the file is too large to be a sound"));
        }
        fingerprint.add(&piece[..count]);
    }
}
