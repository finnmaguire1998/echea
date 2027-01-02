//! Recordings that are dragged as a promise, as from Voice Memos: macOS makes the file only
//! once it is let go, which can take a while if it is still in iCloud. Each is fetched into a
//! folder of its own, which is emptied once the song has its copy.

use std::{fs, path::PathBuf};

use super::*;
use crate::drop::{self, Over};

/// What the names are given while they are held, as there is no file yet.
const NOT_YET: &str = "/promised";

/// The recordings of one drop.
struct Fetch {
    id: u64,
    folder: PathBuf,
    names: Vec<String>,
    over: Option<Over>,
    arrived: Vec<PathBuf>,
    failed: usize,
    /// Nobody waits for it any more, and what arrives is thrown away.
    stopped: bool,
}

impl Fetch {
    fn is_complete(&self) -> bool {
        self.arrived.len() + self.failed >= self.names.len()
    }

    /// A name that has not arrived.
    fn missing(&self) -> String {
        let stem = |path: &PathBuf| drop::track_name(path);
        let arrived: Vec<_> = self.arrived.iter().map(stem).collect();
        let mut names = self.names.iter().map(|name| stem(&PathBuf::from(name)));
        let first = names.find(|name| !arrived.contains(name));
        first.unwrap_or_else(|| stem(&PathBuf::from(&self.names[0])))
    }
}

#[derive(Default)]
pub struct Promised {
    fetches: Vec<Fetch>,
    /// Files that were heard of before their drop.
    early: Vec<(u64, Option<PathBuf>)>,
    /// Folders to empty once the sounds in them are read, and what to say then.
    used: Vec<(PathBuf, Option<String>)>,
}

impl Promised {
    fn waiting(&self) -> impl Iterator<Item = &Fetch> {
        self.fetches.iter().filter(|fetch| !fetch.stopped)
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting().next().is_some()
    }

    /// For the status line.
    pub fn message(&self) -> Option<String> {
        let name = self.waiting().next()?.missing();
        Some(format!("Fetching “{}”…", drop::short(&name)))
    }

    /// Nobody waits for any of them any more.
    pub fn stop(&mut self) {
        self.fetches
            .iter_mut()
            .for_each(|fetch| fetch.stopped = true);
    }

    /// Empties every folder, as when the app closes.
    pub fn empty_all(&mut self) {
        let fetches = self.fetches.drain(..).map(|fetch| fetch.folder);
        let used = self.used.drain(..).map(|(folder, _)| folder);
        fetches.chain(used).for_each(empty);
    }
}

/// A folder that cannot be removed is in the system's temporary folder, which it clears.
fn empty(folder: PathBuf) {
    let _ = fs::remove_dir_all(folder);
}

impl<O: Output> Studio<O> {
    /// Promised files are held over the window. Only their names are known.
    pub fn hover_promise(&mut self, names: Vec<PathBuf>) {
        for name in names {
            self.hover_file(PathBuf::from(NOT_YET).join(name));
        }
        if let Some(hovering) = &mut self.hovering {
            hovering.promised = true;
        }
    }

    /// They were let go at this point, and are being fetched into `folder`.
    pub fn drop_promise(
        &mut self,
        id: u64,
        names: Vec<String>,
        folder: PathBuf,
        point: Option<[f32; 2]>,
    ) {
        self.hovering = None;
        let stopped = self.waits_for_answer() || names.is_empty();
        let over = self.over(point);
        self.note_message = None;
        self.promised.fetches.push(Fetch {
            id,
            folder,
            names,
            over,
            arrived: Vec::new(),
            failed: 0,
            stopped,
        });
        let early = std::mem::take(&mut self.promised.early);
        let (mine, others): (Vec<_>, _) = early.into_iter().partition(|(of, _)| *of == id);
        self.promised.early = others;
        for (id, file) in mine {
            self.promise_fetched(id, file);
        }
        self.refresh();
    }

    /// One of the files is there, or could not be fetched.
    pub fn promise_fetched(&mut self, id: u64, file: Option<PathBuf>) {
        let fetches = &mut self.promised.fetches;
        let Some(place) = fetches.iter().position(|fetch| fetch.id == id) else {
            self.promised.early.push((id, file));
            return;
        };
        match file {
            Some(file) => fetches[place].arrived.push(file),
            None => fetches[place].failed += 1,
        }
        if !fetches[place].is_complete() {
            return;
        }
        let fetch = fetches.remove(place);
        if fetch.stopped {
            empty(fetch.folder);
        } else {
            let failed = (fetch.failed > 0).then(|| {
                let name = drop::short(&fetch.missing());
                format!("“{name}” could not be fetched. Open it in Voice Memos first.")
            });
            if fetch.arrived.is_empty() {
                self.note_message = failed.clone();
            } else {
                self.put_files(fetch.arrived, fetch.over);
            }
            self.promised.used.push((fetch.folder, failed));
        }
        self.settle_promised();
        self.refresh();
    }

    /// Escape stops the wait.
    pub(super) fn stop_fetching(&mut self) {
        self.promised.stop();
    }

    /// Empties the folders whose sounds the song has by now.
    pub(super) fn settle_promised(&mut self) {
        if self.loader.is_busy() {
            return;
        }
        for (folder, failed) in std::mem::take(&mut self.promised.used) {
            if self.note_message.is_none() {
                self.note_message = failed;
            }
            empty(folder);
        }
    }
}
