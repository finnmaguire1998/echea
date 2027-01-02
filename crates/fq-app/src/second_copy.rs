//! Keeps the second copy of each song up to date, on a thread of its own, so that nobody
//! waits for another disk.
//!
//! The chosen folder and the songs that still wait to be copied are kept in a small file, so
//! that a disk that comes back later gets them. The copying itself is in `fq_format`.

use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use fq_format::second_copy::copy_song;

use crate::file_scan::Wake;

/// Holds the folder on the first line, then one waiting song on each.
const FILE: &str = "second-copy.txt";
/// Held while that file is changed, because two windows may do so.
const LOCK: &str = "second-copy.lock";
/// How long to wait before looking for the disk again, while songs wait for it.
const LOOK_AGAIN: Duration = Duration::from_secs(2);
/// How long to let a copy finish when the app closes.
const CLOSING: Duration = Duration::from_secs(2);

#[derive(Debug, Default, PartialEq, Eq)]
struct Kept {
    folder: Option<PathBuf>,
    waiting: Vec<PathBuf>,
}

/// Something that the user should hear about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// A song was saved while this disk or folder was not there.
    Away(String),
    /// A copy could not be made.
    Failed { song: String, why: String },
}

#[derive(Default)]
struct State {
    /// How many times a copy has been asked for, and how many of those have been seen to.
    asked: u64,
    done: u64,
    /// A song was just saved, so say if its copy has to wait.
    saved: bool,
    /// Songs whose copy failed. They are tried again when saved again, or when the disk
    /// comes back.
    failed: BTreeSet<PathBuf>,
    news: VecDeque<News>,
    wake: Option<Wake>,
    stop: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct SecondCopy {
    /// The app's own folder. Without one, nothing is remembered and nothing is copied.
    data: Option<PathBuf>,
    shared: Arc<Shared>,
    /// Whether the thread is there. Nobody who never chooses a folder gets one.
    started: bool,
}

impl SecondCopy {
    /// Also carries on with the songs that still waited when the app closed.
    pub fn new(data: Option<&Path>) -> Self {
        let mut second = Self {
            data: data.map(Path::to_owned),
            shared: Arc::default(),
            started: false,
        };
        if data.is_some_and(|data| !load(data).waiting.is_empty()) {
            second.ask(false);
        }
        second
    }

    /// Calls `wake` when there is news. [`news`](Self::news) takes it in.
    pub fn set_waker(&mut self, wake: Wake) {
        self.shared.lock().wake = Some(wake);
    }

    /// The folder that copies go to, if one was chosen.
    pub fn folder(&self) -> Option<PathBuf> {
        load(self.data.as_deref()?).folder
    }

    /// Chooses where copies go from the next save on, or nowhere.
    pub fn choose(&mut self, folder: Option<PathBuf>) -> io::Result<()> {
        let Some(data) = &self.data else {
            let reason = "Echea has nowhere to keep its own files";
            return Err(io::Error::other(reason));
        };
        if folder.as_deref().is_some_and(|folder| !can_keep(folder)) {
            let reason = "Echea cannot remember a folder with this name";
            return Err(io::Error::new(ErrorKind::InvalidInput, reason));
        }
        change(data, |kept| {
            // What waited for the old folder waits for the new one.
            if folder.is_none() {
                kept.waiting.clear();
            }
            kept.folder = folder;
        })?;
        self.shared.lock().failed.clear();
        self.ask(false);
        Ok(())
    }

    /// The song in this folder was saved.
    pub fn saved(&mut self, song: &Path) {
        let Some(data) = &self.data else { return };
        if load(data).folder.is_none() || !can_keep(song) {
            return;
        }
        let changed = change(data, |kept| {
            if !kept.waiting.iter().any(|waiting| waiting == song) {
                kept.waiting.push(song.to_owned());
            }
        });
        if let Err(error) = changed {
            let news = failed(song, &error);
            self.shared.lock().news.push_back(news);
        }
        self.shared.lock().failed.remove(song);
        self.ask(true);
    }

    /// The next thing to tell the user, once.
    pub fn news(&mut self) -> Option<News> {
        self.shared.lock().news.pop_front()
    }

    /// Looks at once for a disk that may have come back.
    #[cfg(test)]
    pub fn look(&mut self) {
        self.ask(false);
    }

    /// Waits until everything asked for so far has been tried, but no longer than this.
    pub fn settle(&self, most: Duration) {
        let end = Instant::now() + most;
        let mut state = self.shared.lock();
        let asked = state.asked;
        while self.started && state.done < asked {
            let Some(left) = end.checked_duration_since(Instant::now()) else {
                return;
            };
            let waited = self.shared.changed.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Gives a copy that is being made a moment to finish. One that cannot is made the next
    /// time.
    pub fn close(&self) {
        self.settle(CLOSING);
    }

    fn ask(&mut self, saved: bool) {
        let Some(data) = &self.data else { return };
        {
            let mut state = self.shared.lock();
            state.asked += 1;
            state.saved |= saved;
        }
        self.shared.changed.notify_all();
        if !self.started {
            let (shared, data) = (self.shared.clone(), data.clone());
            let worker = thread::Builder::new().name("fq-second-copy".into());
            // If this fails, the songs wait until the app starts again.
            self.started = worker.spawn(move || run(&shared, &data)).is_ok();
        }
    }
}

impl Drop for SecondCopy {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
    }
}

/// What the thread remembers between looks.
#[derive(Default)]
struct Away {
    /// The folder was not there at the latest look.
    gone: bool,
    /// The user has been told.
    told: bool,
}

fn run(shared: &Shared, data: &Path) {
    let mut away = Away::default();
    let mut waiting = false;
    loop {
        let (asked, saved) = {
            let mut state = shared.lock();
            while !state.stop && state.asked == state.done {
                if waiting {
                    let waited = shared.changed.wait_timeout(state, LOOK_AGAIN);
                    let (next, time) = waited.unwrap_or_else(PoisonError::into_inner);
                    state = next;
                    if time.timed_out() {
                        break;
                    }
                } else {
                    let waited = shared.changed.wait(state);
                    state = waited.unwrap_or_else(PoisonError::into_inner);
                }
            }
            if state.stop {
                return;
            }
            (state.asked, std::mem::take(&mut state.saved))
        };
        let news = look(shared, data, &mut away, saved);
        waiting = !load(data).waiting.is_empty();
        let mut state = shared.lock();
        let has_news = !news.is_empty() || !state.news.is_empty();
        state.news.extend(news);
        state.done = asked;
        if has_news && let Some(wake) = &state.wake {
            wake();
        }
        drop(state);
        shared.changed.notify_all();
    }
}

/// Copies what waits, if the folder is there.
fn look(shared: &Shared, data: &Path, away: &mut Away, saved: bool) -> Vec<News> {
    let kept = load(data);
    let Some(folder) = kept.folder else {
        *away = Away::default();
        return Vec::new();
    };
    let mut news = Vec::new();
    let gone = |away: &mut Away, news: &mut Vec<News>| {
        away.gone = true;
        if saved && !away.told {
            away.told = true;
            news.push(News::Away(disk_name(&folder)));
        }
    };
    if !folder.is_dir() {
        if !kept.waiting.is_empty() {
            gone(away, &mut news);
        }
        return news;
    }
    if std::mem::take(away).gone {
        shared.lock().failed.clear();
    }
    for song in kept.waiting {
        if shared.lock().failed.contains(&song) {
            continue;
        }
        match copy_song(&song, &folder) {
            Ok(copy) => {
                // It may have been saved again while it was copied. Then it still waits.
                let file = |folder: &Path| fs::read(folder.join("project.json")).ok();
                if file(&song) == file(&copy.folder) {
                    let _ = change(data, |kept| kept.waiting.retain(|other| *other != song));
                }
            }
            // Another window is at it.
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            // The disk was pulled while it was written to.
            Err(_) if !folder.is_dir() => {
                gone(away, &mut news);
                break;
            }
            // The song has been deleted or moved, so there is nothing left to copy.
            Err(error) if error.kind() == ErrorKind::NotFound && is_deleted(&song) => {
                let _ = change(data, |kept| kept.waiting.retain(|other| *other != song));
            }
            Err(error) => {
                shared.lock().failed.insert(song.clone());
                news.push(failed(&song, &error));
            }
        }
    }
    news
}

fn failed(song: &Path, error: &io::Error) -> News {
    let name = song.file_stem().unwrap_or_default().to_string_lossy();
    News::Failed {
        song: name.into_owned(),
        why: error.to_string(),
    }
}

/// Whether the song is gone, and not only its disk.
fn is_deleted(song: &Path) -> bool {
    let missing = matches!(song.join("project.json").try_exists(), Ok(false));
    missing && crate::files::unconnected_disk(song).is_none()
}

/// What to call the place that is not there: the disk, or else the folder.
fn disk_name(folder: &Path) -> String {
    let disk = crate::files::unconnected_disk(folder);
    disk.unwrap_or_else(|| {
        let name = folder.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    })
}

/// Whether the path can be a line of the file.
fn can_keep(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|path| !path.contains(['\n', '\r', '\0']))
}

fn load(data: &Path) -> Kept {
    let bytes = fs::read(data.join(FILE)).unwrap_or_default();
    let mut lines = bytes
        .split(|byte| *byte == b'\n')
        .map(|line| std::str::from_utf8(line).ok().map(PathBuf::from));
    let mut path = || lines.next().flatten().filter(|path| can_keep(path));
    let folder = path();
    let waiting = lines.flatten().filter(|path| can_keep(path)).collect();
    Kept { folder, waiting }
}

/// Changes the file, without losing what another window does to it at the same time.
fn change(data: &Path, edit: impl FnOnce(&mut Kept)) -> io::Result<()> {
    fs::create_dir_all(data)?;
    let lock = File::create(data.join(LOCK))?;
    // Some network drives have no locks. It is let go when the file is closed.
    let _ = lock.lock();
    let mut kept = load(data);
    edit(&mut kept);
    let line = |path: &Path| format!("{}\n", path.display());
    let first = kept.folder.as_deref().map_or_else(|| "\n".into(), line);
    let rest: String = kept.waiting.iter().map(|song| line(song)).collect();
    let file = data.join(FILE);
    // A crash leaves the old list or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    fs::write(&new, first + &rest)?;
    fs::rename(&new, &file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::file_tests::Folder;

    #[test]
    fn the_folder_and_the_waiting_songs_come_back() {
        let folder = Folder::new();
        let data = folder.join("Data");
        assert_eq!(load(&data), Kept::default());
        change(&data, |kept| kept.folder = Some(folder.join("Backup"))).unwrap();
        change(&data, |kept| kept.waiting.push(folder.join("One.echea"))).unwrap();
        let expected = Kept {
            folder: Some(folder.join("Backup")),
            waiting: vec![folder.join("One.echea")],
        };
        assert_eq!(load(&data), expected);
        change(&data, |kept| kept.folder = None).unwrap();
        assert_eq!(load(&data).folder, None);
        assert_eq!(load(&data).waiting, [folder.join("One.echea")]);
        fs::write(data.join(FILE), b"relative\n\xFF\n\n").unwrap();
        assert_eq!(load(&data), Kept::default());
    }
}
