//! Looks through a folder for sound files. Only names are read: no file is ever opened.

//! Looking through happens on one thread. Another keeps the [`Index`] and searches it, so that
//! the window never waits for either. [`Library`] is how the studio talks to them.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use crate::file_index::{File, Folder, Index, name_of};
use crate::marks::{self, Marked, Marks};

/// How often the list changes at most while folders are being looked through.
const REST: Duration = Duration::from_millis(100);
/// How deep it goes into folders inside folders.
const DEEPEST: usize = 32;
/// About how many are passed on at a time.
const GROUP: usize = 1000;

/// Why a whole folder cannot be looked through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    NotConnected,
    NoAccess,
}

fn lost(error: &io::Error) -> Lost {
    if error.kind() == io::ErrorKind::PermissionDenied {
        Lost::NoAccess
    } else {
        Lost::NotConnected
    }
}

/// Passes on where the sound files are, as paths inside `root`, in groups. Stops early once
/// `goes_on` says no.
///
/// Hidden names, songs, links and anything that is neither a file nor a folder are left out.
/// Without links, a folder cannot contain itself. A folder inside that cannot be read is
/// left out too.
pub fn scan(
    root: &Path,
    goes_on: impl Fn() -> bool,
    mut found: impl FnMut(Vec<PathBuf>),
) -> Result<(), Lost> {
    let mut group = Vec::new();
    // Each with how many folders down it is.
    let mut left = vec![(PathBuf::new(), 0)];
    let mut first = Some(fs::read_dir(root).map_err(|error| lost(&error))?);
    while let Some((inside, depth)) = left.pop() {
        if !goes_on() {
            return Ok(());
        }
        let entries = match first.take() {
            Some(entries) => entries,
            None => match fs::read_dir(root.join(&inside)) {
                Ok(entries) => entries,
                Err(_) => continue,
            },
        };
        for entry in entries.map_while(Result::ok) {
            let name = entry.file_name();
            let shown = name.to_string_lossy();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if shown.starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                // Songs from before the app was renamed, as Freequency, count too.
                let ending = Path::new(&name).extension().and_then(|e| e.to_str());
                let is_song = ending.is_some_and(|ending| {
                    ["echea", "freeq"]
                        .iter()
                        .any(|song| ending.eq_ignore_ascii_case(song))
                });
                if !is_song && depth < DEEPEST {
                    left.push((inside.join(&name), depth + 1));
                }
            } else if kind.is_file() && is_sound(Path::new(&name)) {
                group.push(inside.join(&name));
                if group.len() == GROUP {
                    found(std::mem::take(&mut group));
                    if !goes_on() {
                        return Ok(());
                    }
                }
            }
        }
    }
    if !group.is_empty() {
        found(group);
    }
    // It may have been unplugged halfway.
    fs::metadata(root).map(drop).map_err(|error| lost(&error))
}

/// Whether the app can read this kind of file.
fn is_sound(path: &Path) -> bool {
    let ending = path.extension().and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| {
        let mut known = fq_media::EXTENSIONS.iter();
        known.any(|known| known.eq_ignore_ascii_case(ending))
    })
}

/// One row of what the tab lists.
#[derive(Clone, Debug)]
pub enum Row {
    /// A folder, when nothing is typed.
    Folder {
        path: PathBuf,
        name: String,
        /// 0 for the user's own folders.
        depth: u8,
        open: bool,
    },
    /// A file in an open folder.
    File { file: Arc<File>, depth: u8 },
    /// A file that was searched for.
    Found(Arc<File>),
}

impl Row {
    /// What tells it apart from every other row.
    pub fn path(&self) -> PathBuf {
        match self {
            Self::Folder { path, .. } => path.clone(),
            Self::File { file, .. } | Self::Found(file) => file.full_path(),
        }
    }

    pub fn file(&self) -> Option<&Arc<File>> {
        match self {
            Self::Folder { .. } => None,
            Self::File { file, .. } | Self::Found(file) => Some(file),
        }
    }
}

/// In which order files are listed. Folders always come first, by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sort {
    #[default]
    Name,
    /// The newest first.
    Date,
    /// The shortest first.
    Length,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Name, Self::Date, Self::Length];
}

/// The most files whose dates or lengths are asked for at once.
const MOST_ASKED: usize = 2000;

/// What the list should show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The user's star, lists and tags, which are searched too.
    pub marks: Arc<marks::Library>,
    /// What is in the search box.
    pub typed: String,
    /// The folders that are open.
    pub open: BTreeSet<PathBuf>,
    /// The user's folders, in their order.
    pub folders: Vec<PathBuf>,
    pub sort: Sort,
}

/// The answer to a [`View`], and how the looking is going.
#[derive(Debug, Default)]
pub struct Snapshot {
    /// The number of the last thing that was asked before this was made.
    pub seq: u64,
    /// The words that the rows are for.
    pub typed: String,
    pub rows: Vec<Row>,
    /// How many files were found so far in the folders that are being looked through, if
    /// any are.
    pub looking: Option<usize>,
    /// The folders that could not be looked through.
    pub lost: BTreeMap<PathBuf, Lost>,
    /// Some files were left out.
    pub full: bool,
}

enum Message {
    Show(u64, View),
    /// Look through a folder, again if it was done before.
    Look(u64, PathBuf),
    Remove(u64, PathBuf),
    /// A file has gone.
    Forget(u64, PathBuf),
    /// From the thread that looks.
    Found(PathBuf, Arc<AtomicBool>, Vec<PathBuf>),
    Looked(PathBuf, Arc<AtomicBool>, Result<(), Lost>),
    /// From the thread that measures: what a file is sorted by, or `None` if it cannot say.
    Measured(Sort, PathBuf, Option<f64>),
    Stop,
}

/// A folder to look through, unless it is stopped.
type Job = (PathBuf, Arc<AtomicBool>);

/// Wakes the window when there is news.
pub type Wake = Box<dyn Fn() + Send>;

/// The user's sounds, as the two threads know them.
pub struct Library {
    /// `None` until there is something to do.
    to_index: Option<Sender<Message>>,
    answers: Option<Receiver<Snapshot>>,
    wake: Arc<std::sync::Mutex<Option<Wake>>>,
    /// The number of the last thing that was asked.
    asked: u64,
    /// The number that the last answer had, and whether it was still looking.
    answered: (u64, bool),
}

impl Library {
    pub fn new() -> Self {
        Self {
            to_index: None,
            answers: None,
            wake: Arc::default(),
            asked: 0,
            answered: (0, false),
        }
    }

    /// Where the waker is kept, for others that have news from threads of their own.
    pub fn wake_slot(&self) -> Arc<Mutex<Option<Wake>>> {
        Arc::clone(&self.wake)
    }

    pub fn set_wake(&mut self, wake: Wake) {
        if let Ok(mut slot) = self.wake.lock() {
            *slot = Some(wake);
        }
    }

    /// Whether [`poll`](Self::poll) will have news.
    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.answered.0 < self.asked || self.answered.1
    }

    pub fn has_started(&self) -> bool {
        self.to_index.is_some()
    }

    pub fn show(&mut self, view: View) {
        self.send(|seq| Message::Show(seq, view));
    }

    pub fn look(&mut self, folder: PathBuf) {
        self.send(|seq| Message::Look(seq, folder));
    }

    pub fn remove(&mut self, folder: PathBuf) {
        self.send(|seq| Message::Remove(seq, folder));
    }

    pub fn forget(&mut self, file: PathBuf) {
        self.send(|seq| Message::Forget(seq, file));
    }

    /// The newest answer, if there is one.
    pub fn poll(&mut self) -> Option<Snapshot> {
        let newest = self.answers.as_ref()?.try_iter().last()?;
        self.answered = (newest.seq, newest.looking.is_some());
        Some(newest)
    }

    fn send(&mut self, message: impl FnOnce(u64) -> Message) {
        if self.to_index.is_none() {
            self.start();
        }
        if let Some(to_index) = &self.to_index
            && to_index.send(message(self.asked + 1)).is_ok()
        {
            self.asked += 1;
        }
    }

    /// If a thread cannot be started, the list stays empty.
    fn start(&mut self) {
        let (to_index, messages) = mpsc::channel();
        let (to_studio, answers) = mpsc::channel();
        let (to_looker, jobs) = mpsc::channel::<Job>();
        let (to_measurer, wanted) = mpsc::channel::<(Sort, PathBuf)>();
        let measured = to_index.clone();
        let measure = move || measure_all(&wanted, &measured);
        let found = to_index.clone();
        let wake = Arc::clone(&self.wake);
        let look = move || look_through(&jobs, &found);
        let keep = move || keep_index(&messages, &to_looker, &to_measurer, &to_studio, &wake);
        let spawn = |name: &str| thread::Builder::new().name(name.into());
        // Without it, files stay in the order of their names.
        let _ = spawn("fq-file-measure").spawn(measure);
        if spawn("fq-file-scan").spawn(look).is_ok() && spawn("fq-file-search").spawn(keep).is_ok()
        {
            (self.to_index, self.answers) = (Some(to_index), Some(answers));
        }
    }
}

impl Drop for Library {
    /// The threads are not waited for, because a slow disk must not keep the app open.
    fn drop(&mut self) {
        if let Some(to_index) = &self.to_index {
            let _ = to_index.send(Message::Stop);
        }
    }
}

/// The thread that looks through folders, one after another.
fn look_through(jobs: &Receiver<Job>, found: &Sender<Message>) {
    for (folder, stop) in jobs {
        let goes_on = || !stop.load(Ordering::Relaxed);
        let ended = scan(&folder, goes_on, |group| {
            let _ = found.send(Message::Found(folder.clone(), stop.clone(), group));
        });
        if found.send(Message::Looked(folder, stop, ended)).is_err() {
            break;
        }
    }
}

/// A number whose order as a whole number is its own.
fn ordered(value: f64) -> u64 {
    let bits = value.to_bits();
    if bits >> 63 == 0 {
        bits | 1 << 63
    } else {
        !bits
    }
}

/// The thread that finds out what files are sorted by, one after another.
fn measure_all(wanted: &Receiver<(Sort, PathBuf)>, found: &Sender<Message>) {
    for (sort, path) in wanted {
        let value = match sort {
            Sort::Name => None,
            Sort::Date => std::fs::metadata(&path)
                .and_then(|about| about.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_secs_f64()),
            Sort::Length => crate::loader::seconds_of(&path),
        };
        if found.send(Message::Measured(sort, path, value)).is_err() {
            break;
        }
    }
}

/// What the thread that searches knows.
#[derive(Default)]
struct Keeper {
    index: Index,
    view: View,
    seq: u64,
    /// The folders that are being looked through, and how to stop that.
    looking: BTreeMap<PathBuf, Arc<AtomicBool>>,
    lost: BTreeMap<PathBuf, Lost>,
    /// What has been found in folders that are being looked through again. Their old files
    /// stay until that is done, so that the list does not jump.
    again: BTreeMap<PathBuf, Vec<PathBuf>>,
    /// What files are sorted by, as far as it is known.
    facts: BTreeMap<(Sort, PathBuf), Option<f64>>,
    /// Those that have been asked for and not answered.
    asked: BTreeSet<(Sort, PathBuf)>,
}

impl Keeper {
    /// Returns whether the studio should hear soon.
    fn take_in(&mut self, message: Message, looker: &Sender<Job>) -> bool {
        match message {
            Message::Show(seq, view) => (self.seq, self.view) = (seq, view),
            Message::Look(seq, folder) => {
                self.seq = seq;
                // Their files may have changed.
                self.facts.retain(|(_, path), _| !path.starts_with(&folder));
                self.stop(&folder);
                if self.index.has(&folder) {
                    self.again.insert(folder.clone(), Vec::new());
                }
                self.lost.remove(&folder);
                let stop = Arc::new(AtomicBool::new(false));
                self.looking.insert(folder.clone(), Arc::clone(&stop));
                let _ = looker.send((folder, stop));
            }
            Message::Remove(seq, folder) => {
                self.seq = seq;
                self.stop(&folder);
                self.index.remove(&folder);
                self.lost.remove(&folder);
            }
            Message::Forget(seq, file) => {
                self.seq = seq;
                self.index.forget(&file);
            }
            Message::Found(folder, stop, group) => {
                if stop.load(Ordering::Relaxed) {
                    return false;
                }
                if let Some(found) = self.again.get_mut(&folder) {
                    found.extend(group);
                    return false;
                }
                self.index.add(&folder, group);
                if self.index.is_full() {
                    stop.store(true, Ordering::Relaxed);
                }
                return false;
            }
            Message::Looked(folder, stop, ended) => {
                let is_current = |current: &Arc<AtomicBool>| Arc::ptr_eq(current, &stop);
                if !self.looking.get(&folder).is_some_and(is_current) {
                    return false;
                }
                self.looking.remove(&folder);
                if let Some(found) = self.again.remove(&folder) {
                    self.index.remove(&folder);
                    self.index.add(&folder, found);
                }
                if let Err(lost) = ended {
                    self.index.remove(&folder);
                    self.lost.insert(folder, lost);
                }
            }
            Message::Measured(sort, path, value) => {
                let key = (sort, path);
                self.asked.remove(&key);
                self.facts.insert(key, value);
                // The list moves a few times a second while they come in.
                return self.asked.is_empty();
            }
            Message::Stop => {}
        }
        true
    }

    /// Puts the files that are next to each other in the chosen order. Those that are not
    /// measured yet, or cannot be, stay at the end in the order of their names.
    fn sorted(&self, mut rows: Vec<Row>) -> Vec<Row> {
        let sort = self.view.sort;
        if sort == Sort::Name {
            return rows;
        }
        let rank = |row: &Row| {
            let value = self.facts.get(&(sort, row.path())).copied().flatten();
            match (sort, value) {
                (Sort::Date, Some(time)) => -time,
                (_, Some(value)) => value,
                (_, None) => f64::MAX,
            }
        };
        let mut from = 0;
        while from < rows.len() {
            let depth = match &rows[from] {
                Row::File { depth, .. } => Some(*depth),
                Row::Found(_) => None,
                Row::Folder { .. } => {
                    from += 1;
                    continue;
                }
            };
            let same = |row: &Row| match row {
                Row::File { depth: other, .. } => Some(*other) == depth,
                Row::Found(_) => depth.is_none(),
                Row::Folder { .. } => false,
            };
            let to = from + rows[from..].iter().take_while(|row| same(row)).count();
            rows[from..to].sort_by_cached_key(|row| ordered(rank(row)));
            from = to;
        }
        rows
    }

    /// Asks for what the files in the list are sorted by, where it is not known.
    fn measure(&mut self, measurer: &Sender<(Sort, PathBuf)>) {
        let sort = self.view.sort;
        if sort == Sort::Name || !self.asked.is_empty() {
            return;
        }
        let shown = rows(&self.index, &self.view);
        let paths = shown.iter().filter_map(Row::file);
        let keys = paths.map(|file| (sort, file.full_path()));
        let unknown = keys.filter(|key| !self.facts.contains_key(key));
        for key in unknown.take(MOST_ASKED).collect::<Vec<_>>() {
            if measurer.send(key.clone()).is_ok() {
                self.asked.insert(key);
            }
        }
    }

    fn stop(&mut self, folder: &Path) {
        self.again.remove(folder);
        if let Some(stop) = self.looking.remove(folder) {
            stop.store(true, Ordering::Relaxed);
        }
    }

    fn snapshot(&self) -> Snapshot {
        let looking = self.looking.keys();
        let looking = (!self.looking.is_empty()).then(|| {
            looking
                .map(|folder| match self.again.get(folder) {
                    Some(found) => found.len(),
                    None => self.index.count(folder),
                })
                .sum()
        });
        Snapshot {
            seq: self.seq,
            typed: self.view.typed.clone(),
            rows: self.sorted(rows(&self.index, &self.view)),
            looking,
            lost: self.lost.clone(),
            full: self.index.is_full(),
        }
    }
}

/// The thread that keeps the index. It answers only the newest question.
fn keep_index(
    messages: &Receiver<Message>,
    looker: &Sender<Job>,
    measurer: &Sender<(Sort, PathBuf)>,
    studio: &Sender<Snapshot>,
    wake: &std::sync::Mutex<Option<Wake>>,
) {
    let mut keeper = Keeper::default();
    let (mut dirty, mut urgent) = (false, false);
    let mut sent = Instant::now();
    loop {
        let first = if dirty {
            messages.recv_timeout(REST.saturating_sub(sent.elapsed()))
        } else {
            messages.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        let first = match first {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // Whatever else waits, but not so much that nothing is ever sent.
        for message in first.into_iter().chain(messages.try_iter()).take(64) {
            if matches!(message, Message::Stop) {
                keeper
                    .looking
                    .values()
                    .for_each(|stop| stop.store(true, Ordering::Relaxed));
                return;
            }
            urgent |= keeper.take_in(message, looker);
            dirty = true;
        }
        keeper.measure(measurer);
        if !dirty || !(urgent || sent.elapsed() >= REST) {
            continue;
        }
        if studio.send(keeper.snapshot()).is_err() {
            break;
        }
        (dirty, urgent, sent) = (false, false, Instant::now());
        if let Ok(wake) = wake.lock()
            && let Some(wake) = &*wake
        {
            wake();
        }
    }
}

/// The rows of the list: what was found, or the folders with what is open in them.
fn rows(index: &Index, view: &View) -> Vec<Row> {
    let mut rows = Vec::new();
    if view.typed.trim().is_empty() {
        for folder in &view.folders {
            let open = view.open.contains(folder);
            rows.push(Row::Folder {
                path: folder.clone(),
                name: name_of(folder),
                depth: 0,
                open,
            });
            if let Some(inside) = index.folder(folder).filter(|_| open) {
                list(&mut rows, inside, folder, 1, &view.open);
            }
        }
    } else {
        let found = index.find_with(&view.typed, |file| {
            let own = view.marks.get(&Marked::File(file.full_path()));
            own.map(Marks::words).unwrap_or_default()
        });
        let found = found.into_iter();
        rows.extend(
            found
                .filter_map(|place| index.shared(place))
                .map(Row::Found),
        );
    }
    rows
}

/// Folders come before files.
fn list(rows: &mut Vec<Row>, inside: &Folder, path: &Path, depth: u8, open: &BTreeSet<PathBuf>) {
    for (name, folder) in inside.folders() {
        let path = path.join(name);
        let is_open = open.contains(&path);
        rows.push(Row::Folder {
            path: path.clone(),
            name: name.to_owned(),
            depth,
            open: is_open,
        });
        if is_open {
            list(rows, folder, &path, depth.saturating_add(1), open);
        }
    }
    let files = inside.files().cloned();
    rows.extend(files.map(|file| Row::File { file, depth }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_can_be_listed_by_date_or_length_with_folders_first() {
        let (looker, _jobs) = mpsc::channel();
        let (measurer, wanted) = mpsc::channel();
        let mut keeper = Keeper::default();
        let root = PathBuf::from("/Sounds");
        let files = ["a.wav", "b.wav", "c.wav", "In/d.wav"].map(PathBuf::from);
        keeper.take_in(Message::Look(1, root.clone()), &looker);
        let stop = Arc::clone(&keeper.looking[&root]);
        keeper.take_in(
            Message::Found(root.clone(), stop.clone(), files.to_vec()),
            &looker,
        );
        keeper.take_in(Message::Looked(root.clone(), stop, Ok(())), &looker);
        let view = View {
            folders: vec![root.clone()],
            open: BTreeSet::from([root.clone(), root.join("In")]),
            sort: Sort::Length,
            ..View::default()
        };
        keeper.take_in(Message::Show(2, view), &looker);
        keeper.measure(&measurer);
        let asked: Vec<_> = wanted.try_iter().collect();
        assert_eq!(asked.len(), 4);
        // The longest is first by name, one cannot be read, and the shortest is last.
        for (path, value) in [
            (&files[0], Some(9.0)),
            (&files[1], None),
            (&files[2], Some(1.0)),
            (&files[3], Some(5.0)),
        ] {
            let message = Message::Measured(Sort::Length, root.join(path), value);
            keeper.take_in(message, &looker);
        }
        let names = |keeper: &Keeper| {
            let rows = keeper.snapshot().rows;
            let files = rows.iter().filter_map(Row::file);
            files.map(|file| file.name().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(names(&keeper), ["d.wav", "c.wav", "a.wav", "b.wav"]);
        // Nothing more is asked for what is known.
        keeper.measure(&measurer);
        assert_eq!(wanted.try_iter().count(), 0);
        // By date, the newest is first.
        let view = View {
            sort: Sort::Date,
            ..keeper.view.clone()
        };
        keeper.take_in(Message::Show(3, view), &looker);
        keeper.measure(&measurer);
        assert_eq!(wanted.try_iter().count(), 4);
        for (place, value) in [(0, 2.0), (1, 4.0), (2, 1.0), (3, 3.0)] {
            let path = root.join(&files[place]);
            let message = Message::Measured(Sort::Date, path, Some(value));
            keeper.take_in(message, &looker);
        }
        assert_eq!(names(&keeper), ["d.wav", "b.wav", "a.wav", "c.wav"]);
    }

    #[test]
    fn looking_again_keeps_the_old_files_listed_until_all_are_found() {
        let (looker, _jobs) = mpsc::channel();
        let mut keeper = Keeper::default();
        let root = PathBuf::from("/Sounds");
        let files = |names: &[&str]| names.iter().map(|name| root.join(name)).collect();
        keeper.take_in(Message::Look(1, root.clone()), &looker);
        let stop = Arc::clone(&keeper.looking[&root]);
        let group = files(&["b.wav", "c.wav"]);
        keeper.take_in(Message::Found(root.clone(), stop.clone(), group), &looker);
        keeper.take_in(Message::Looked(root.clone(), stop, Ok(())), &looker);
        keeper.take_in(Message::Look(2, root.clone()), &looker);
        let stop = Arc::clone(&keeper.looking[&root]);
        assert_eq!(keeper.index.count(&root), 2);
        let group = files(&["a.wav"]);
        keeper.take_in(Message::Found(root.clone(), stop.clone(), group), &looker);
        assert_eq!(keeper.index.count(&root), 2);
        assert_eq!(keeper.snapshot().looking, Some(1));
        keeper.take_in(Message::Looked(root.clone(), stop, Ok(())), &looker);
        assert_eq!(keeper.index.count(&root), 1);
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("fq-scan-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }

        fn file(&self, path: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "not really a sound").unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn found(root: &Path) -> Result<Vec<String>, Lost> {
        let mut all = Vec::new();
        scan(root, || true, |group| all.extend(group))?;
        let mut all: Vec<_> = all.iter().map(|p| p.to_str().unwrap().to_owned()).collect();
        all.sort();
        Ok(all)
    }

    #[test]
    fn only_sound_files_are_found_and_what_is_hidden_is_not() {
        let folder = Folder::new("kinds");
        for path in [
            "a.wav",
            "Sub/B.WAV",
            "Sub/c.aiff",
            "notes.txt",
            "no ending",
            ".hidden.wav",
            ".hidden/d.wav",
            "Song.freeq/media/e.wav",
            "Tune.Echea/media/e.wav",
            "Old.FREEQ/f.wav",
        ] {
            folder.file(path);
        }
        assert_eq!(
            found(&folder.0).unwrap(),
            ["Sub/B.WAV", "Sub/c.aiff", "a.wav"]
        );
    }

    #[test]
    #[cfg(unix)]
    fn links_and_other_things_are_not_followed_or_read() {
        use std::os::unix::fs::symlink;
        let folder = Folder::new("odd");
        folder.file("Sub/a.wav");
        symlink(&folder.0, folder.0.join("Sub/back")).unwrap();
        symlink(folder.0.join("Sub/a.wav"), folder.0.join("link.wav")).unwrap();
        let pipe = folder.0.join("pipe.wav");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        assert_eq!(found(&folder.0).unwrap(), ["Sub/a.wav"]);
    }

    #[test]
    #[cfg(unix)]
    fn a_folder_that_may_not_be_opened_is_left_out() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("locked");
        folder.file("a.wav");
        folder.file("locked/b.wav");
        let locked = folder.0.join("locked");
        let mode = |mode| fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
        mode(0);
        // The administrator may open anything.
        if fs::read_dir(&locked).is_err() {
            assert_eq!(found(&folder.0).unwrap(), ["a.wav"]);
            assert_eq!(found(&locked), Err(Lost::NoAccess));
        }
        mode(0o755);
    }

    #[test]
    fn it_goes_32_folders_down_and_no_further() {
        let folder = Folder::new("deep");
        let deep = |levels: usize| format!("{}{levels}.wav", "d/".repeat(levels));
        folder.file(&deep(32));
        folder.file(&deep(33));
        folder.file(&deep(40));
        assert_eq!(found(&folder.0).unwrap(), [deep(32)]);
    }

    #[test]
    fn a_folder_that_is_not_there_or_goes_halfway_says_so() {
        let folder = Folder::new("gone");
        assert_eq!(found(&folder.0.join("no")), Err(Lost::NotConnected));
        for i in 0..GROUP + 5 {
            folder.file(&format!("Sub/{i}.wav"));
        }
        let mut count = 0;
        let ended = scan(
            &folder.0,
            || true,
            |group| {
                count += group.len();
                let _ = fs::remove_dir_all(&folder.0);
            },
        );
        assert_eq!(ended, Err(Lost::NotConnected));
        assert!(count >= GROUP);
    }

    #[test]
    fn it_stops_when_it_is_no_longer_wanted() {
        let folder = Folder::new("stop");
        folder.file("a.wav");
        let mut count = 0;
        assert_eq!(
            scan(&folder.0, || false, |group| count += group.len()),
            Ok(())
        );
        assert_eq!(count, 0);
    }

    /// Waits until both threads have done what was asked.
    fn settle(library: &mut Library) -> Snapshot {
        let started = Instant::now();
        let mut last = None;
        while library.is_busy() || last.is_none() {
            assert!(started.elapsed().as_secs() < 30, "it never ends");
            last = library.poll().or(last);
            thread::sleep(Duration::from_millis(1));
        }
        last.unwrap()
    }

    fn shown(snapshot: &Snapshot) -> Vec<String> {
        let line = |row: &Row| match row {
            Row::Folder {
                name, depth, open, ..
            } => {
                format!("{depth} {} {name}", if *open { "v" } else { ">" })
            }
            Row::File { file, depth } => format!("{depth} {}", file.name()),
            Row::Found(file) => format!("{} in {}", file.name(), file.folders()),
        };
        snapshot.rows.iter().map(line).collect()
    }

    #[test]
    fn folders_open_and_searching_lists_files_alone() {
        let folder = Folder::new("library");
        folder.file("S/b.wav");
        folder.file("S/Kicks/Kick 2.wav");
        folder.file("S/Kicks/Kick 10.wav");
        let root = folder.0.join("S");
        let gone = folder.0.join("gone");
        let mut library = Library::new();
        library.look(root.clone());
        library.look(gone.clone());
        let mut view = View {
            folders: vec![root.clone(), gone.clone()],
            ..View::default()
        };
        library.show(view.clone());
        let snapshot = settle(&mut library);
        assert_eq!(shown(&snapshot), ["0 > S", "0 > gone"]);
        assert_eq!(snapshot.lost.get(&gone), Some(&Lost::NotConnected));
        assert_eq!(snapshot.looking, None);
        view.open = [root.clone(), root.join("Kicks")].into();
        library.show(view.clone());
        let want = [
            "0 v S",
            "1 v Kicks",
            "2 Kick 2.wav",
            "2 Kick 10.wav",
            "1 b.wav",
            "0 > gone",
        ];
        assert_eq!(shown(&settle(&mut library)), want);
        view.typed = "kick".into();
        library.show(view.clone());
        let snapshot = settle(&mut library);
        assert_eq!(snapshot.typed, "kick");
        let want = ["Kick 2.wav in S / Kicks", "Kick 10.wav in S / Kicks"];
        assert_eq!(shown(&snapshot), want);
        library.forget(root.join("Kicks/Kick 2.wav"));
        assert_eq!(shown(&settle(&mut library)), want[1..]);
        // Looking again finds it once more.
        library.look(root.clone());
        assert_eq!(shown(&settle(&mut library)), want);
        library.remove(root);
        assert!(shown(&settle(&mut library)).is_empty());
    }

    #[test]
    fn looking_again_keeps_the_rows_until_the_new_ones_are_all_there() {
        let folder = PathBuf::from("/Samples");
        let view = View {
            folders: vec![folder.clone()],
            open: [folder.clone()].into(),
            ..View::default()
        };
        let (looker, jobs) = std::sync::mpsc::channel();
        let mut keeper = Keeper::default();
        keeper.take_in(Message::Show(1, view), &looker);
        let look = |keeper: &mut Keeper, found: &[&str]| {
            keeper.take_in(Message::Look(2, folder.clone()), &looker);
            let (_, stop) = jobs.recv().unwrap();
            let at_first = keeper.snapshot().looking;
            let before = keeper.snapshot().rows.len();
            let so_far = found.len();
            let found = found.iter().map(PathBuf::from).collect();
            keeper.take_in(Message::Found(folder.clone(), stop.clone(), found), &looker);
            let during = keeper.snapshot().rows.len();
            assert_eq!(
                (at_first, keeper.snapshot().looking),
                (Some(0), Some(so_far))
            );
            keeper.take_in(Message::Looked(folder.clone(), stop, Ok(())), &looker);
            (before, during, keeper.snapshot().rows.len())
        };
        // The first time, what is found shows at once.
        assert_eq!(look(&mut keeper, &["a.wav", "b.wav"]), (1, 3, 3));
        assert_eq!(look(&mut keeper, &["a.wav", "c.wav", "d.wav"]), (3, 3, 4));
    }

    /// Run with `cargo test --release -p fq-app searching_100_000 -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement"]
    fn searching_100_000_files() {
        let kinds = ["Kick", "Snare", "Hat", "Clap", "Tom", "Ride", "Loop", "Vox"];
        let mut index = Index::default();
        let root = Path::new("/Users/someone/Samples");
        let found: Vec<PathBuf> = (0..100_000)
            .map(|i| {
                let kind = kinds[i % kinds.len()];
                format!("Pack {}/{kind}s/Dusty {kind} {i}.wav", i % 97).into()
            })
            .collect();
        let started = Instant::now();
        for group in found.chunks(GROUP) {
            index.add(root, group.to_vec());
        }
        println!("indexed in {:?}", started.elapsed());
        for typed in ["k", "dusty snare", "nothing matches this"] {
            let view = View {
                typed: typed.into(),
                ..View::default()
            };
            let mut times: Vec<_> = (0..100)
                .map(|_| {
                    let started = Instant::now();
                    let rows = rows(&index, &view);
                    let taken = started.elapsed();
                    std::hint::black_box(rows);
                    taken
                })
                .collect();
            times.sort();
            println!("{typed:?}: median {:?}, 99th {:?}", times[50], times[98]);
        }
    }
}
