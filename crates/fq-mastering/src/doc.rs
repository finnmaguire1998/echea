//! The release that is open, its undo history, and the files that keep the releases.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fq_master::{Aim, MOST_SONGS, Release, Song, Source};

/// How many releases the app offers to open again.
const RECENT: usize = 10;
/// How many changes can be taken back.
const MOST_UNDO: usize = 200;
const NAME: &str = "New release";
const LIST: &str = "recent.txt";

pub struct Document {
    release: Release,
    undo: Vec<Release>,
    redo: Vec<Release>,
    /// Above every id that a song has had while this release was open.
    next_id: u64,
    folder: Option<PathBuf>,
    /// The name of its file, once it has one.
    file: Option<String>,
    /// The file names of the releases that were open, the last one first.
    recent: Vec<String>,
    /// What [`recent`](Self::recent) gives. Kept, as the menus ask for it very often.
    others: Vec<(String, String)>,
    /// Something about a file that the user should know, until it is taken.
    problem: Option<String>,
}

impl Document {
    /// Opens the last release, if there is one. `folder` is where the app keeps its files.
    pub fn open(folder: Option<&Path>) -> Self {
        let mut doc = Self {
            release: Release::new(NAME),
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 1,
            folder: folder.map(|folder| folder.join("releases")),
            file: None,
            recent: Vec::new(),
            others: Vec::new(),
            problem: None,
        };
        let list = doc.folder.as_ref().map(|folder| folder.join(LIST));
        let list = list.and_then(|list| fs::read_to_string(list).ok());
        doc.recent = list
            .iter()
            .flat_map(|list| list.lines())
            .filter(|name| is_release_file(name))
            // One more than is offered, because the open one is not.
            .take(RECENT + 1)
            .map(str::to_owned)
            .collect();
        if let Some(last) = doc.recent.first().cloned() {
            doc.open_file(&last);
        }
        doc.read_others();
        doc
    }

    pub fn release(&self) -> &Release {
        &self.release
    }

    pub fn song(&self, id: u64) -> Option<&Song> {
        self.release.songs.iter().find(|song| song.id == id)
    }

    pub fn take_problem(&mut self) -> Option<String> {
        self.problem.take()
    }

    fn change(&mut self, change: impl FnOnce(&mut Release)) -> bool {
        let before = self.release.clone();
        change(&mut self.release);
        if self.release == before {
            return false;
        }
        self.undo.push(before);
        if self.undo.len() > MOST_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.save();
        true
    }

    /// Adds these files as songs. Returns the ids of those that fitted.
    pub fn add(&mut self, files: Vec<PathBuf>) -> Vec<u64> {
        let room = MOST_SONGS.saturating_sub(self.release.songs.len());
        let songs: Vec<_> = files
            .into_iter()
            .take(room)
            .map(|file| {
                let name = file.file_stem().unwrap_or(file.as_os_str());
                let name = name.to_string_lossy().into_owned();
                let id = self.next_id;
                self.next_id += 1;
                Song::new(id, name, Source::File(file))
            })
            .collect();
        let ids = songs.iter().map(|song| song.id).collect();
        self.change(|release| release.songs.extend(songs));
        ids
    }

    /// Adds a song whose mix Echea makes. Returns its id, unless the release is full.
    pub fn add_from_echea(&mut self, name: String, song: PathBuf, mix: String) -> Option<u64> {
        if self.release.songs.len() >= MOST_SONGS {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let from = Source::Echea { song, id: mix };
        self.change(|release| release.songs.push(Song::new(id, name, from)));
        Some(id)
    }

    /// Whether this release, or any that is kept, has a song with this mix. A release that
    /// cannot be read counts as one that does, so that nothing is lost.
    pub fn uses_mix(&self, mix: &str) -> bool {
        let uses = |release: &Release| {
            release
                .songs
                .iter()
                .any(|song| matches!(&song.from, Source::Echea { id, .. } if id == mix))
        };
        if uses(&self.release) {
            return true;
        }
        let Some(folder) = &self.folder else {
            return false;
        };
        let Ok(files) = fs::read_dir(folder) else {
            return true;
        };
        files.flatten().any(|entry| {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| is_release_file(name)) else {
                return false;
            };
            // The open one was looked at as it is now.
            if self.file.as_deref() == Some(name) {
                return false;
            }
            fs::read(entry.path())
                .ok()
                .and_then(|bytes| Release::read(&bytes).ok())
                .is_none_or(|release| uses(&release))
        })
    }

    pub fn remove(&mut self, id: u64) -> bool {
        self.change(|release| release.songs.retain(|song| song.id != id))
    }

    /// Puts a song at this place in the list, from 0.
    pub fn move_to(&mut self, id: u64, place: usize) -> bool {
        self.change(|release| {
            if let Some(from) = release.songs.iter().position(|song| song.id == id) {
                let song = release.songs.remove(from);
                release.songs.insert(place.min(release.songs.len()), song);
            }
        })
    }

    pub fn set_aim(&mut self, aim: Aim) -> bool {
        self.change(|release| release.aim = aim)
    }

    /// Gives a song new settings. One that `joins` the change before it is taken back with
    /// it, as the steps of one drag are.
    pub fn edit(&mut self, new: Song, joins: bool) -> bool {
        let depth = self.undo.len().min(MOST_UNDO - 1);
        let changed = self.change(|release| {
            if let Some(song) = release.songs.iter_mut().find(|song| song.id == new.id) {
                *song = new;
            }
        });
        if changed && joins && depth > 0 && self.undo.len() > depth {
            self.undo.pop();
        }
        changed
    }

    /// Copies the settings of the four cards from one song to another, or to all the others.
    /// Returns how many songs changed.
    pub fn copy_settings(&mut self, from: u64, to: Option<u64>) -> usize {
        let Some(source) = self.song(from) else {
            return 0;
        };
        let (effects, beside_db) = (source.effects.clone(), source.beside_db);
        let mut count = 0;
        self.change(|release| {
            let others = release
                .songs
                .iter_mut()
                .filter(|song| song.id != from && to.is_none_or(|to| to == song.id));
            for song in others {
                if (&song.effects, song.beside_db) != (&effects, beside_db) {
                    song.effects.clone_from(&effects);
                    song.beside_db = beside_db;
                    count += 1;
                }
            }
        });
        count
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.undo.pop() else {
            return false;
        };
        self.redo.push(std::mem::replace(&mut self.release, before));
        self.save();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.redo.pop() else {
            return false;
        };
        self.undo.push(std::mem::replace(&mut self.release, after));
        self.save();
        true
    }

    /// Starts a release without any songs. One that is empty already stays.
    pub fn new_release(&mut self) -> bool {
        if self.release.songs.is_empty() {
            return false;
        }
        let names: Vec<_> = self.recent().iter().map(|(_, name)| name).collect();
        let name = (1..)
            .map(|n| match n {
                1 => NAME.to_owned(),
                n => format!("{NAME} {n}"),
            })
            .find(|name| !names.contains(&name) && *name != self.release.name)
            .unwrap_or_default();
        self.start(Release::new(name), None);
        true
    }

    fn start(&mut self, release: Release, file: Option<String>) {
        self.next_id = release.songs.iter().map(|song| song.id).max().unwrap_or(0) + 1;
        self.release = release;
        self.file = file;
        self.undo.clear();
        self.redo.clear();
        self.read_others();
    }

    /// Opens one of [`recent`](Self::recent). Returns whether it did.
    pub fn open_file(&mut self, file: &str) -> bool {
        let Some(folder) = &self.folder else {
            return false;
        };
        let read = fs::read(folder.join(file)).map_err(|error| error.to_string());
        let read = read.and_then(|bytes| Release::read(&bytes).map_err(|why| why.to_string()));
        match read {
            Ok(release) => {
                self.start(release, Some(file.to_owned()));
                self.remember();
                true
            }
            Err(why) => {
                self.problem = Some(why);
                false
            }
        }
    }

    /// The releases that can be opened, the last one first, as their file and name. The one
    /// that is open is left out.
    pub fn recent(&self) -> &[(String, String)] {
        &self.others
    }

    fn read_others(&mut self) {
        let Some(folder) = &self.folder else {
            return;
        };
        let others = self
            .recent
            .iter()
            .filter(|file| self.file.as_ref() != Some(file));
        let others = others.take(RECENT);
        self.others = others
            .filter_map(|file| {
                let bytes = fs::read(folder.join(file)).ok()?;
                Some((file.clone(), Release::read(&bytes).ok()?.name))
            })
            .collect();
    }

    /// Keeps the release. A release that has never had a song has no file.
    fn save(&mut self) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        if self.file.is_none() && self.release.songs.is_empty() {
            return;
        }
        let file = self.file.clone().unwrap_or_else(|| {
            let free = |name: &String| !folder.join(name).exists();
            (1..)
                .map(|n| format!("release-{n}.json"))
                .find(free)
                .unwrap_or_default()
        });
        // A crash leaves the old file or the new one, and never half of one.
        let new = folder.join(format!("{file}.new"));
        let saved = fs::create_dir_all(&folder)
            .and_then(|()| fs::write(&new, self.release.write()))
            .and_then(|()| fs::rename(&new, folder.join(&file)));
        match saved {
            Ok(()) => {
                let first = self.file.is_none();
                self.file = Some(file);
                if first {
                    self.remember();
                }
            }
            Err(error) => self.problem = Some(format!("Couldn't save the release: {error}.")),
        }
    }

    /// Puts the open release first in the list of recent ones.
    fn remember(&mut self) {
        let (Some(folder), Some(file)) = (&self.folder, &self.file) else {
            return;
        };
        self.recent.retain(|other| other != file);
        self.recent.insert(0, file.clone());
        self.recent.truncate(RECENT + 1);
        let list = self.recent.join("\n");
        // Losing the list loses no release.
        let _ = fs::write(folder.join(LIST), list);
        self.read_others();
    }
}

/// So that the list cannot name a file anywhere else.
fn is_release_file(name: &str) -> bool {
    let number = name
        .strip_prefix("release-")
        .and_then(|name| name.strip_suffix(".json"));
    number.is_some_and(|number| number.parse::<u64>().is_ok())
}
