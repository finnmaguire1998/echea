//! Keeps each instrument that is being made, so that it is there when the app opens again.
//!
//! An instrument has a folder of its own, with a copy of each file that was added and a list
//! of what was changed. The files that someone dropped are only ever read.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use fq_maker::Fixed;
use serde::{Deserialize, Serialize};

use crate::instrument::{Edit, Entry};

#[cfg(test)]
mod tests;

/// Where the instruments are, in the app's own folder.
const INSTRUMENTS: &str = "Instruments";
/// The file that names the instrument that was open last.
const CURRENT: &str = "current.txt";
const LIST: &str = "instrument.json";
const SOUNDS: &str = "sounds";
/// The largest list that is read.
const MOST_TEXT: u64 = 1 << 20;
/// Each instrument's folder, and the pack that it becomes, starts with this. Echea knows
/// them by it.
pub use fq_format::pack::OWN;

/// What is kept of one recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub id: u64,
    /// The app's copy of it, among the sounds.
    pub file: String,
    /// The name of the file that was added.
    pub name: String,
    #[serde(default)]
    pub key: Option<u8>,
    #[serde(default)]
    pub soft: Option<bool>,
    #[serde(default)]
    pub sure: bool,
    #[serde(default)]
    pub tuning: f32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub picked: u64,
    pub start: u64,
    pub end: u64,
}

impl Kept {
    /// `None` if the app has no copy of the recording.
    pub fn of(entry: &Entry) -> Option<Self> {
        let Entry { item, edit, cut } = entry;
        Some(Self {
            id: item.id,
            file: item.stored.clone()?,
            name: item.name.clone(),
            key: edit.fixed.key,
            soft: edit.fixed.soft,
            sure: edit.sure,
            tuning: edit.tuning,
            gain_db: edit.gain_db,
            picked: edit.picked,
            start: cut.start,
            end: cut.end,
        })
    }

    pub fn edit(&self) -> Edit {
        Edit {
            fixed: Fixed {
                key: self.key.map(|key| key.min(127)),
                soft: self.soft,
            },
            sure: self.sure,
            picked: self.picked,
            tuning: finite(self.tuning),
            gain_db: finite(self.gain_db),
        }
    }
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

/// An instrument, as it is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    pub group: String,
    /// The number that the next recording gets.
    pub next_id: u64,
    pub recordings: Vec<Kept>,
}

/// One instrument's folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    /// The app's own folder.
    app: PathBuf,
    pub id: String,
}

impl Project {
    /// A new one, which has no folder until something is saved.
    pub fn new(app: &Path) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let nanos = now.map_or(0, |now| now.as_nanos() as u64);
        let number = nanos ^ u64::from(std::process::id()).rotate_left(48);
        Self {
            app: app.to_owned(),
            id: format!("{OWN}{number:016x}"),
        }
    }

    /// The one that was open last, or a new one.
    pub fn last(app: &Path) -> Self {
        let id = fs::read_to_string(app.join(CURRENT)).ok();
        let id = id.map(|id| id.trim().to_owned());
        match id.filter(|id| is_id(id)) {
            Some(id) => Self {
                app: app.to_owned(),
                id,
            },
            None => Self::new(app),
        }
    }

    pub fn open(app: &Path, id: &str) -> Option<Self> {
        is_id(id).then(|| Self {
            app: app.to_owned(),
            id: id.to_owned(),
        })
    }

    fn folder(&self) -> PathBuf {
        self.app.join(INSTRUMENTS).join(&self.id)
    }

    /// Where the copies of the recordings go.
    pub fn sounds(&self) -> PathBuf {
        self.folder().join(SOUNDS)
    }

    /// `None` if nothing was saved. An error if there is a list that cannot be read, which
    /// must then not be saved over.
    pub fn load(&self) -> io::Result<Option<Saved>> {
        let file = match File::open(self.folder().join(LIST)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            file => file?,
        };
        let mut bytes = Vec::new();
        file.take(MOST_TEXT).read_to_end(&mut bytes)?;
        let mut saved: Saved = serde_json::from_slice(&bytes)?;
        // A name that leads elsewhere is not one that the app gave.
        saved
            .recordings
            .retain(|kept| fq_format::pack::is_good_name(&kept.file));
        Ok(Some(saved))
    }

    /// Saves the list, and remembers that this instrument is the open one. An empty one
    /// that was never saved leaves no folder.
    pub fn save(&self, saved: &Saved) -> io::Result<()> {
        let folder = self.folder();
        if !saved.recordings.is_empty() || folder.exists() {
            fs::create_dir_all(&folder)?;
            let bytes = serde_json::to_vec(saved)?;
            write(&folder.join(LIST), &bytes)?;
        }
        self.make_current()
    }

    pub fn make_current(&self) -> io::Result<()> {
        fs::create_dir_all(&self.app)?;
        write(&self.app.join(CURRENT), self.id.as_bytes())
    }

    /// Removes the copies that the list does not name.
    pub fn clear_unused(&self, saved: &Saved) {
        let used: BTreeSet<&str> = saved.recordings.iter().map(|k| k.file.as_str()).collect();
        let all = fs::read_dir(self.sounds()).into_iter().flatten().flatten();
        for one in all {
            if !one
                .file_name()
                .to_str()
                .is_some_and(|name| used.contains(name))
            {
                let _ = fs::remove_file(one.path());
            }
        }
    }

    /// The instruments that were saved with at least one recording, or that `also` asks for,
    /// with their names.
    pub fn all(app: &Path, also: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        let all = fs::read_dir(app.join(INSTRUMENTS));
        let all = all.into_iter().flatten().flatten();
        let mut all: Vec<_> = all
            .filter_map(|one| {
                let project = Self::open(app, one.file_name().to_str()?)?;
                let saved = project.load().ok()??;
                (!saved.recordings.is_empty() || also(&project.id))
                    .then_some((project.id, saved.name))
            })
            .collect();
        all.sort_by(|a, b| {
            a.1.to_lowercase()
                .cmp(&b.1.to_lowercase())
                .then(a.0.cmp(&b.0))
        });
        all
    }
}

fn is_id(id: &str) -> bool {
    id.starts_with(OWN) && fq_format::pack::is_good_name(id)
}

/// Puts the whole file there, or leaves what was there before.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    let mut file = File::create(&new)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    fs::rename(&new, path)
}
