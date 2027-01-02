//! Reads dropped files on a thread of its own, so that the window never waits for them.

use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{self, Read},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    thread,
};

use fq_devices::recorded;
use fq_maker::Named;
use fq_media::{EXTENSIONS, MOST_BYTES, Refused};

use crate::instrument::Item;

#[cfg(test)]
mod tests;

/// How many parts the picture of a recording has.
const PICTURE_PARTS: usize = 1024;
/// How many folders inside each other are looked into.
const DEEPEST: usize = 8;
/// The most files of one drop. A folder can hold far more than an instrument.
const MOST_FILES: usize = 2000;

pub const NO_ROOM: &str = "There is no room for it. An instrument holds up to 256 recordings, \
                           and no more sound than Echea can.";

/// What the thread has to say about one drop, in this order: how many files there are, then
/// each of them, then that it is done.
pub enum News {
    Found(usize),
    Read(Arc<Item>),
    Refused { name: String, why: String },
    Done,
}

struct Job {
    paths: Vec<PathBuf>,
    /// How many more recordings and samples the instrument has room for.
    room: (usize, u64),
}

#[derive(Default)]
pub struct Loader {
    /// `None` until there is something to read.
    jobs: Option<Sender<Job>>,
    news: Option<Receiver<News>>,
    /// Drops that are not done.
    waiting: usize,
    /// News of drops that no thread could take.
    failed: VecDeque<News>,
}

impl Loader {
    /// Reads these files, and those in these folders.
    pub fn read(&mut self, paths: Vec<PathBuf>, room: (usize, u64)) {
        if self.jobs.is_none() {
            let (jobs, theirs) = mpsc::channel::<Job>();
            let (sender, news) = mpsc::channel();
            let work = move || {
                let mut id = 0;
                for job in theirs {
                    work(job, &mut id, |news| drop(sender.send(news)));
                }
            };
            let name = "fq-maker-loader".into();
            if thread::Builder::new().name(name).spawn(work).is_ok() {
                (self.jobs, self.news) = (Some(jobs), Some(news));
            }
        }
        self.waiting += 1;
        let job = Job { paths, room };
        if !self
            .jobs
            .as_ref()
            .is_some_and(|jobs| jobs.send(job).is_ok())
        {
            self.failed.push_back(News::Refused {
                name: "the files".into(),
                why: Refused::Damaged.to_string(),
            });
            self.failed.push_back(News::Done);
        }
    }

    /// Whether more news is coming.
    pub fn is_busy(&self) -> bool {
        self.waiting > 0
    }

    pub fn next(&mut self) -> Option<News> {
        let failed = self.failed.pop_front();
        let news = failed.or_else(|| self.news.as_ref()?.try_recv().ok())?;
        if matches!(news, News::Done) {
            self.waiting = self.waiting.saturating_sub(1);
        }
        Some(news)
    }
}

fn work(job: Job, id: &mut u64, mut tell: impl FnMut(News)) {
    let (mut count, mut frames) = job.room;
    let files = files_in(job.paths);
    tell(News::Found(files.len()));
    for path in files {
        let name = name_of(&path);
        if count == 0 || frames == 0 {
            let why = NO_ROOM.into();
            tell(News::Refused { name, why });
            continue;
        }
        *id += 1;
        // A fault in what reads the files counts as a damaged one, and must not close the app.
        let read = catch_unwind(AssertUnwindSafe(|| read(&path, *id)));
        let read = read.unwrap_or_else(|_| Err(Refused::Damaged.to_string()));
        tell(match read {
            Ok(item) if item.frames <= frames => {
                count -= 1;
                frames -= item.frames;
                News::Read(Arc::new(item))
            }
            Ok(_) => {
                let why = NO_ROOM.into();
                News::Refused { name, why }
            }
            Err(why) => News::Refused { name, why },
        });
    }
    tell(News::Done);
}

pub fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// The dropped files, and the sound files in the dropped folders, by name. A file that was
/// dropped by itself is kept whatever it is called, so that it can be said why it is refused.
fn files_in(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            look_into(&path, 0, &mut files);
        } else {
            files.push(path);
        }
    }
    files.truncate(MOST_FILES);
    files
}

fn look_into(folder: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth >= DEEPEST || files.len() >= MOST_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        // Hidden files are the system's own.
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let path = entry.path();
        // A linked folder is not followed, because it could lead back here.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            look_into(&path, depth + 1, files);
        } else if is_sound(&path) && files.len() < MOST_FILES {
            files.push(path);
        }
    }
}

fn is_sound(path: &Path) -> bool {
    let ending = path.extension().and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| EXTENSIONS.contains(&&*ending.to_ascii_lowercase()))
}

/// All of an ordinary file that is not too large.
fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| format!("It could not be opened: {error}.");
    // Opening a pipe would wait for ever, so look first.
    let about = fs::metadata(path).map_err(failed)?;
    if !about.is_file() {
        return Err("This is not an ordinary file.".into());
    }
    let too_large = || format!("It is too large. It can have {} MB.", MOST_BYTES >> 20);
    if about.len() > MOST_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(about.len() as usize);
    // It may have grown since.
    let mut file = File::open(path).map_err(failed)?.take(MOST_BYTES + 1);
    file.read_to_end(&mut bytes).map_err(failed)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Reads one recording, listens to it, and gets it ready to play as Echea does.
fn read(path: &Path, id: u64) -> Result<Item, String> {
    let audio = fq_media::read(&read_file(path)?).map_err(|why| why.to_string())?;
    let heard = fq_maker::hear(&audio).map_err(|why| why.to_string())?;
    let name = name_of(path);
    let frames = audio.left.len();
    let picture = picture(&audio.left, audio.right.as_deref());
    let sample_rate = audio.sample_rate;
    let left = audio.left;
    // As Echea does, a sound that is the same on both sides is kept once.
    let right = audio.right.filter(|right| *right != left);
    let sound = recorded::prepare(sample_rate, left, right, None);
    let sound = sound.ok_or_else(|| Refused::Empty.to_string())?;
    Ok(Item {
        id,
        named: Named::read(&name),
        name,
        heard,
        sound,
        sample_rate,
        frames: frames as u64,
        picture,
    })
}

/// The highest level of each part of a sound, from 0 to 1, where 1 is its highest.
fn picture(left: &[f32], right: Option<&[f32]>) -> Vec<f32> {
    let frames = left.len();
    let parts = PICTURE_PARTS.min(frames);
    let mut picture: Vec<f32> = (0..parts)
        .map(|part| {
            let range = part * frames / parts..(part + 1) * frames / parts;
            let peak = |side: &[f32]| {
                let samples = side.get(range.clone()).unwrap_or_default();
                let finite = samples.iter().copied().filter(|sample| sample.is_finite());
                finite.fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
            };
            peak(left).max(right.map_or(0.0, peak))
        })
        .collect();
    let highest = picture.iter().copied().fold(0.0, f32::max);
    if highest > 0.0 {
        picture.iter_mut().for_each(|level| *level /= highest);
    }
    picture
}
