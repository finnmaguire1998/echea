//! Gets sound files ready to play, on a thread of its own.
//!
//! It reads files that someone drops, and keeps a copy of each with the song. It also reads the
//! sounds of a song that was opened, and any that undo brings back. The studio looks for
//! results now and then with [`Loader::poll`], and is the only one that changes the song.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File},
    io::{self, Read},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::SystemTime,
};

use fq_compiler::Sounds;
use fq_devices::{recorded, sampler, sound_track};
use fq_engine::sample::{LongSound, Side, SmallSound, SoundData, free_unused};
use fq_format::{Lost, Media};
use fq_media::{Audio, LongAudio, Overview, Refused, Samples};
use fq_model::{Song, SoundFile};

use crate::{
    drop::{FOLDER, Plan, file_name, short, track_name},
    files::FoundFile,
    sound_panel::Heard,
};

/// Why a sound of the song cannot be played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    Missing,
    Damaged,
}

impl Trouble {
    pub fn word(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Damaged => "damaged",
        }
    }
}

/// A file that was read and kept, and is not in the song yet.
pub struct Added {
    pub sound: SoundFile,
    pub data: Ready,
    /// For its track or pad.
    pub name: String,
    /// The whole file, in case it has to be kept somewhere else after all.
    bytes: Arc<Vec<u8>>,
}

/// Files that were dropped or chosen together, which become one undo step.
pub struct Batch {
    /// What to do with them.
    pub plan: Plan,
    pub added: Vec<Added>,
    /// All of the files, whether or not they have been read.
    pub paths: Vec<PathBuf>,
    /// A sentence for each file that was refused.
    pub refused: Vec<String>,
    /// How many files there were.
    pub total: usize,
    /// Those that were refused.
    pub failed: Vec<PathBuf>,
    /// Those that have not been read yet, in order.
    left: VecDeque<PathBuf>,
    /// How many are being kept again.
    keeping: usize,
}

/// What a file is read for. The same file can be needed for more than one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Form {
    Sampler,
    /// One of the many recordings of an instrument, with its loop.
    Recording(Option<(u64, u64)>),
    /// For the timeline.
    Timeline,
}

/// A file by its name in `media/`, and what it is read for.
type Key = (String, Form);

/// How a file's bytes become a sound that is ready, with its sample rate.
type Decode = fn(&[u8]) -> Result<(u32, Ready), Refused>;

/// A file that is ready to play, in the form that was asked for. Copies share it.
#[derive(Clone)]
pub enum Ready {
    Sampler(SoundData),
    Recording(Option<(u64, u64)>, SmallSound),
    Timeline(LongSound, Arc<Overview>),
}

impl Ready {
    fn add_to(self, sounds: &mut Sounds, file: String) {
        match self {
            Self::Sampler(data) => sounds.insert(file, data),
            Self::Recording(repeat, sound) => sounds.insert_recording(file, repeat, sound),
            Self::Timeline(sound, _) => sounds.insert_long(file, sound),
        }
    }

    /// Its length, as [`Form::most`] counts it.
    fn frames(&self) -> u64 {
        match self {
            Self::Sampler(data) => data.frames() as u64,
            Self::Recording(_, sound) => (sound.frames() as u64).div_ceil(2),
            Self::Timeline(sound, _) => sound.frames() as u64,
        }
    }
}

/// A song that is exported once each of its sounds is ready, missing or damaged.
pub struct Wait {
    pub song: Song,
    pub sounds: Sounds,
    troubles: BTreeMap<Key, Trouble>,
    left: BTreeSet<Key>,
    generation: u64,
}

impl Wait {
    /// Why this sound cannot be played, if it was tried.
    pub fn trouble(&self, file: &str) -> Option<Trouble> {
        trouble(&self.troubles, file)
    }

    pub fn is_over(&self) -> bool {
        self.left.is_empty()
    }
}

enum Job {
    /// Copy these recordings of an instrument into the song.
    Bring(u64, Vec<PathBuf>, Media),
    /// Read a file that someone chose, and keep a copy.
    Add(PathBuf, Media),
    /// The same for the timeline.
    AddLong(PathBuf, Media),
    /// Find out how long a file is, for the outline of where it would go.
    Measure(PathBuf),
    /// Keep a copy here too.
    Keep(Arc<Vec<u8>>, String, Media),
    /// Read a sound of the song, which says that it has this many frames.
    Load(Key, u64, Media),
    /// Look in a folder for lost sounds, and take back those that are there.
    Search(PathBuf, Vec<Wanted>, Media),
}

/// A lost sound, and what a file must be like to stand in for it.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub lost: Lost,
    /// Its sample rate and length, for a file that only has its name. `None` if only the very
    /// same contents will do.
    pub shape: Option<(u32, u64)>,
}

/// What a search did.
#[derive(Debug, Default)]
pub struct Searched {
    /// Those that are back in the song's folder.
    pub back: Vec<String>,
    /// Files that only have the right name, and could stand in.
    pub likely: Vec<FoundFile>,
    /// How many were looked for.
    pub wanted: usize,
}

enum Done {
    Brought(u64, Result<Vec<String>, String>),
    Added(Result<Added, String>),
    Measured(PathBuf, Result<Length, String>),
    Kept(Result<(), String>),
    Loaded(Key, Result<Ready, Trouble>),
    Searched(Searched),
}

/// Which jobs still matter. Each song that is opened has the next number.
struct Matters {
    /// The song that is open.
    now: AtomicU64,
    /// Sounds are read from this one on, because an export may still need them.
    oldest: AtomicU64,
}

pub struct Loader {
    matters: Arc<Matters>,
    generation: u64,
    /// `None` until there is something to do.
    jobs: Option<Sender<(u64, Job)>>,
    results: Option<Receiver<(u64, Done)>>,
    /// Results of jobs that no thread could take.
    failed: VecDeque<(u64, Done)>,
    batches: VecDeque<Batch>,
    /// The files of instruments that are being copied into the song, and those that were.
    bringing: usize,
    brought: VecDeque<(u64, Result<Vec<String>, String>)>,
    searching: usize,
    searched: Option<Searched>,
    /// The sounds of the song that are being read, and what to call them.
    loading: BTreeMap<Key, String>,
    sounds: Sounds,
    /// What the sounds of the timeline look like.
    overviews: BTreeMap<String, Arc<Overview>>,
    /// How many seconds each file that was measured lasts, or `None` while it is read or if
    /// it cannot be.
    lengths: BTreeMap<PathBuf, Option<Result<Length, String>>>,
    measuring: usize,
    /// How each file that was refused looked then.
    refused: BTreeMap<PathBuf, Stamp>,
    /// Every sound in `sounds` and its length, from the oldest.
    known: Vec<(Key, u64)>,
    troubles: BTreeMap<Key, Trouble>,
    /// A test holds this to keep the thread waiting.
    #[cfg(test)]
    pub gate: Arc<std::sync::Mutex<()>>,
}

impl Loader {
    pub fn new() -> Self {
        Self {
            matters: Arc::new(Matters {
                now: AtomicU64::new(0),
                oldest: AtomicU64::new(0),
            }),
            generation: 0,
            jobs: None,
            results: None,
            failed: VecDeque::new(),
            batches: VecDeque::new(),
            bringing: 0,
            brought: VecDeque::new(),
            searching: 0,
            searched: None,
            loading: BTreeMap::new(),
            sounds: Sounds::default(),
            overviews: BTreeMap::new(),
            lengths: BTreeMap::new(),
            measuring: 0,
            refused: BTreeMap::new(),
            known: Vec::new(),
            troubles: BTreeMap::new(),
            #[cfg(test)]
            gate: Arc::default(),
        }
    }

    /// Every sound that is ready, by its name in `media/`.
    pub fn sounds(&self) -> &Sounds {
        &self.sounds
    }

    /// Where this sound of the timeline is loud and where it is quiet, once it is ready.
    pub fn overview(&self, file: &str) -> Option<&Arc<Overview>> {
        self.overviews.get(file)
    }

    /// Why this sound cannot be played, if it was tried.
    pub fn trouble(&self, file: &str) -> Option<Trouble> {
        trouble(&self.troubles, file)
    }

    /// How many seconds this file lasts. The first call asks the thread to find out.
    pub fn length(&mut self, path: &Path) -> Option<f64> {
        // A file that was refused may have been mended since.
        let stale = matches!(self.lengths.get(path), Some(Some(Err(_))))
            && self.refused.get(path) != Some(&stamp(path));
        if let Some(found) = self.lengths.get(path)
            && !stale
        {
            return found
                .as_ref()
                .and_then(|found| found.as_ref().ok())
                .map(|found| found.seconds);
        }
        self.lengths.insert(path.to_owned(), None);
        self.measuring += 1;
        self.send(Job::Measure(path.to_owned()));
        None
    }

    /// What the file that has been measured holds, as a sound kept with a song is named.
    pub fn print(&self, path: &Path) -> Option<&str> {
        let found = self.lengths.get(path)?.as_ref()?;
        found.as_ref().ok().map(|found| found.print.as_str())
    }

    /// How many samples the file that has been measured has.
    pub fn frames(&self, path: &Path) -> Option<u64> {
        let found = self.lengths.get(path)?.as_ref()?;
        found.as_ref().ok().map(|found| found.frames)
    }

    /// Why this file would be refused on the timeline, once [`length`](Self::length) has
    /// asked and the answer has come.
    pub fn why_not(&self, path: &Path) -> Option<&str> {
        let found = self.lengths.get(path)?.as_ref()?;
        found.as_ref().err().map(String::as_str)
    }

    /// What the Sound tab says about this sound.
    pub fn heard(&self, file: &str) -> Heard {
        let stereo = self.sounds.get(file).map(|data| {
            let whole = data.levels().first();
            whole.is_some_and(|level| level.right.is_some())
        });
        let stereo = stereo.or_else(|| self.sounds.is_recording_stereo(file));
        Heard {
            stereo,
            trouble: self.trouble(file),
        }
    }

    /// Whether [`poll`](Self::poll) will have news.
    pub fn is_busy(&self) -> bool {
        let busy = !self.batches.is_empty() || !self.loading.is_empty() || self.bringing > 0;
        busy || self.measuring > 0 || self.searching > 0
    }

    /// The name of the file that is being read, if any.
    pub fn reading(&self) -> Option<String> {
        let mut left = self.batches.iter().flat_map(|batch| &batch.left);
        let next = left.next().map(|path| file_name(path));
        next.or_else(|| self.loading.values().next().cloned())
    }

    /// What is being read or waits to go in the song, in order.
    pub fn waiting(&self) -> impl Iterator<Item = &Batch> {
        self.batches.iter()
    }

    /// Reads these files and keeps copies here. `folders` more were refused already.
    pub fn add(&mut self, paths: Vec<PathBuf>, folders: usize, plan: Plan, media: &Media) {
        self.batches.push_back(Batch {
            plan,
            added: Vec::new(),
            refused: vec![FOLDER.into(); folders],
            total: paths.len() + folders,
            left: paths.iter().cloned().collect(),
            paths: paths.clone(),
            failed: Vec::new(),
            keeping: 0,
        });
        let long = matches!(
            self.batches.back().map(|batch| &batch.plan),
            Some(Plan::Clip(..) | Plan::SoundTracks(..) | Plan::Find(_))
        );
        for path in paths {
            self.send(match long {
                true => Job::AddLong(path, media.clone()),
                false => Job::Add(path, media.clone()),
            });
        }
    }

    /// Copies the recordings of an instrument into the song. `token` tells the result apart.
    pub fn bring(&mut self, token: u64, files: Vec<PathBuf>, media: &Media) {
        self.bringing += 1;
        self.send(Job::Bring(token, files, media.clone()));
    }

    /// Looks through a folder for sounds that the song has lost.
    pub fn search(&mut self, folder: PathBuf, wanted: Vec<Wanted>, media: &Media) {
        self.searching += 1;
        self.send(Job::Search(folder, wanted, media.clone()));
    }

    /// What the latest search did, once.
    pub fn take_searched(&mut self) -> Option<Searched> {
        self.searched.take()
    }

    /// Reads a sound that was lost again, the next time that the song is followed.
    pub fn look_again(&mut self, file: &str) {
        self.troubles.retain(|(other, _), _| other != file);
    }

    /// The names that the song has for the files of an instrument, once they are copied.
    pub fn take_brought(&mut self) -> Option<(u64, Result<Vec<String>, String>)> {
        self.brought.pop_front()
    }

    /// The oldest batch, once all of its files have been read and kept.
    pub fn ready(&self) -> Option<&Batch> {
        let batch = self.batches.front();
        batch.filter(|batch| batch.left.is_empty() && batch.keeping == 0)
    }

    pub fn take_ready(&mut self) -> Option<Batch> {
        self.ready()?;
        self.batches.pop_front()
    }

    /// Keeps the files of the oldest batch here as well, because the song has moved.
    pub fn keep_again(&mut self, media: &Media) {
        let Some(batch) = self.batches.front_mut() else {
            return;
        };
        batch.keeping = batch.added.len();
        let jobs = batch.added.iter().map(|added| {
            let ending = added.sound.file.rsplit('.').next().unwrap_or_default();
            Job::Keep(added.bytes.clone(), ending.into(), media.clone())
        });
        for job in jobs.collect::<Vec<_>>() {
            self.send(job);
        }
    }

    /// A sound is in the song now, or was found again.
    pub fn insert(&mut self, file: String, data: Ready) {
        // If it was missing, other forms of it can be read now too.
        self.troubles.retain(|(other, _), _| *other != file);
        let form = match data {
            Ready::Timeline(..) => Form::Timeline,
            _ => Form::Sampler,
        };
        self.add_ready((file, form), data);
    }

    fn add_ready(&mut self, key: Key, ready: Ready) {
        self.troubles.remove(&key);
        self.known.retain(|(other, _)| *other != key);
        self.known.push((key.clone(), ready.frames()));
        if let Ready::Timeline(_, overview) = &ready {
            self.overviews.insert(key.0.clone(), overview.clone());
        }
        ready.add_to(&mut self.sounds, key.0);
    }

    fn is_ready(&self, (file, form): &Key) -> bool {
        match form {
            Form::Sampler => self.sounds.get(file).is_some(),
            Form::Recording(repeat) => self.sounds.recording(file, *repeat).is_some(),
            Form::Timeline => self.sounds.long(file).is_some(),
        }
    }

    fn give_up(&mut self, key: Key, trouble: Trouble) {
        give_up(&mut self.sounds, &key);
        self.troubles.insert(key, trouble);
    }

    /// Reads every sound of the song that is not ready yet. Call this after each edit.
    pub fn follow(&mut self, song: &Song, media: impl FnOnce() -> Option<Media>) {
        let needed: Vec<_> = sounds_of(song)
            .filter(|(key, _)| {
                !self.troubles.contains_key(key)
                    && !self.is_ready(key)
                    && !self.loading.contains_key(key)
            })
            .collect();
        if !needed.is_empty() {
            // A damaged song can say two lengths for one file. Its limit counts the longer one.
            let mut lengths = BTreeMap::new();
            for (key, asked) in needed {
                let longest = lengths.entry(key).or_insert((0, asked.name));
                longest.0 = asked.frames.max(longest.0);
            }
            let media = media();
            for (key, (frames, name)) in lengths {
                let Some(media) = &media else {
                    self.give_up(key, Trouble::Missing);
                    continue;
                };
                self.loading.insert(key.clone(), name.to_owned());
                self.send(Job::Load(key, frames, media.clone()));
            }
        }
        self.forget_old(song);
    }

    /// Undo may need the sounds that the song does not use any more. But if they are longer
    /// than a whole song can have, this forgets the oldest.
    fn forget_old(&mut self, song: &Song) {
        let used: BTreeSet<_> = sounds_of(song).map(|(key, _)| key).collect();
        // How much there is beyond what instruments may keep, and the timeline.
        let over = |is_timeline| {
            let unused = self.known.iter().filter(|((file, form), _)| {
                (*form == Form::Timeline) == is_timeline && !used.contains(&(file.clone(), *form))
            });
            let total: u64 = unused.map(|(_, frames)| frames).sum();
            total.saturating_sub(most_of(is_timeline))
        };
        let mut over = [over(false), over(true)];
        if over == [0, 0] {
            return;
        }
        self.known.retain(|(key, frames)| {
            let (file, form) = key;
            let over = &mut over[usize::from(*form == Form::Timeline)];
            let forget = *over > 0 && !used.contains(key);
            if forget {
                *over = over.saturating_sub(*frames);
                match form {
                    Form::Sampler => self.sounds.remove(file),
                    Form::Recording(repeat) => self.sounds.remove_recording(file, *repeat),
                    Form::Timeline => {
                        self.sounds.remove_long(file);
                        self.overviews.remove(file);
                    }
                }
            }
            !forget
        });
        free_unused();
    }

    #[cfg(test)]
    pub fn forget_all(&mut self) {
        self.known.clear();
        self.sounds = Sounds::default();
        self.overviews.clear();
    }

    /// Another song was opened. Forgets everything about the last one, but still reads what
    /// this export needs.
    pub fn restart(&mut self, export: Option<&Wait>) {
        self.generation += 1;
        // Relaxed: a job that starts just before this only does work that nobody needs.
        self.matters.now.store(self.generation, Ordering::Relaxed);
        self.end_wait(export);
        self.batches.clear();
        self.bringing = 0;
        self.brought.clear();
        self.searching = 0;
        self.searched = None;
        self.loading.clear();
        self.lengths.clear();
        self.refused.clear();
        self.measuring = 0;
        self.troubles.clear();
        self.known.clear();
        self.sounds = Sounds::default();
        self.overviews.clear();
        free_unused();
    }

    /// Only this export still needs sounds of a song that is not open any more.
    pub fn end_wait(&mut self, export: Option<&Wait>) {
        let oldest = export.map_or(self.generation, |wait| wait.generation);
        self.matters.oldest.store(oldest, Ordering::Relaxed);
    }

    /// Everything that is needed to export this song, some of which may come later through
    /// [`poll`](Self::poll). The song is the one that is open.
    pub fn wait_for(&self, song: Song) -> Wait {
        let keys = sounds_of(&song).map(|(key, _)| key);
        let left = keys.filter(|key| self.loading.contains_key(key));
        Wait {
            left: left.collect(),
            sounds: self.sounds.clone(),
            troubles: self.troubles.clone(),
            generation: self.generation,
            song,
        }
    }

    /// Takes in what the thread has done. Returns whether anything did.
    pub fn poll(&mut self, mut export: Option<&mut Wait>) -> bool {
        let mut changed = false;
        while let Some((generation, done)) = self.next_result() {
            if let (Some(wait), Done::Loaded(key, result)) = (export.as_deref_mut(), &done)
                && wait.generation == generation
                && wait.left.remove(key)
            {
                match result {
                    Ok(ready) => ready.clone().add_to(&mut wait.sounds, key.0.clone()),
                    Err(trouble) => {
                        give_up(&mut wait.sounds, key);
                        wait.troubles.insert(key.clone(), *trouble);
                    }
                }
            }
            if generation == self.generation {
                self.take_in(done);
                changed = true;
            }
        }
        changed
    }

    fn next_result(&mut self) -> Option<(u64, Done)> {
        let failed = self.failed.pop_front();
        failed.or_else(|| self.results.as_ref()?.try_recv().ok())
    }

    fn take_in(&mut self, done: Done) {
        match done {
            Done::Searched(searched) => {
                self.searching = self.searching.saturating_sub(1);
                self.searched = Some(searched);
            }
            Done::Brought(token, result) => {
                self.bringing = self.bringing.saturating_sub(1);
                self.brought.push_back((token, result));
            }
            Done::Measured(path, length) => {
                self.measuring = self.measuring.saturating_sub(1);
                if length.is_err() {
                    self.refused.insert(path.clone(), stamp(&path));
                }
                self.lengths.insert(path, Some(length));
            }
            Done::Added(result) => {
                let mut batches = self.batches.iter_mut();
                let batch = batches.find(|batch| !batch.left.is_empty());
                let Some(batch) = batch else { return };
                let path = batch.left.pop_front().unwrap_or_default();
                match result {
                    Ok(added) => batch.added.push(added),
                    Err(why) => {
                        batch.refused.push(refusal(&file_name(&path), &why));
                        batch.failed.push(path);
                    }
                }
            }
            Done::Kept(result) => {
                // Only the first batch is ever kept again.
                let Some(batch) = self.batches.front_mut() else {
                    return;
                };
                batch.keeping = batch.keeping.saturating_sub(1);
                if let Err(why) = result {
                    // Those after it would be mixed up with it, so none go in.
                    batch.refused = vec![why];
                    batch.added.clear();
                }
            }
            Done::Loaded(key, result) => {
                self.loading.remove(&key);
                match result {
                    Ok(ready) => self.add_ready(key, ready),
                    // Someone may have brought it back meanwhile.
                    Err(_) if self.is_ready(&key) => {}
                    Err(trouble) => self.give_up(key, trouble),
                }
            }
        }
    }

    fn send(&mut self, job: Job) {
        if self.jobs.is_none() {
            let (jobs, theirs) = mpsc::channel();
            let (sender, results) = mpsc::channel();
            let matters = Arc::clone(&self.matters);
            #[cfg(test)]
            let gate = Arc::clone(&self.gate);
            let work = move || {
                // This ends when the app does, or sooner if it closes the window.
                for (generation, job) in theirs {
                    #[cfg(test)]
                    drop(gate.lock());
                    if let Some(done) = work(generation, job, &matters)
                        && sender.send((generation, done)).is_err()
                    {
                        break;
                    }
                }
            };
            let name = "fq-loader".into();
            if thread::Builder::new().name(name).spawn(work).is_ok() {
                (self.jobs, self.results) = (Some(jobs), Some(results));
            }
        }
        let Some(jobs) = &self.jobs else {
            return self.failed.push_back((self.generation, fault(job)));
        };
        // The thread only ends after this.
        let _ = jobs.send((self.generation, job));
    }
}

impl Drop for Loader {
    /// The thread is not waited for, because a slow disk must not keep the app open.
    fn drop(&mut self) {
        self.matters.now.store(u64::MAX, Ordering::Relaxed);
        self.matters.oldest.store(u64::MAX, Ordering::Relaxed);
    }
}

/// How much sound the instruments of a song can have, or its timeline.
fn most_of(is_timeline: bool) -> u64 {
    if is_timeline {
        Song::MOST_TIMELINE_SOUND
    } else {
        Song::MOST_SOUND
    }
}

/// Instruments made of many recordings play without this one.
fn give_up(sounds: &mut Sounds, (file, form): &Key) {
    if let Form::Recording(repeat) = form {
        sounds.give_up(file.clone(), *repeat);
    }
}

/// Why a file cannot be played in one of the forms that were tried.
fn trouble(troubles: &BTreeMap<Key, Trouble>, file: &str) -> Option<Trouble> {
    // The first form comes before all others of the same file.
    let mut from = troubles.range((file.to_owned(), Form::Sampler)..);
    let ((found, _), trouble) = from.next()?;
    (found == file).then_some(*trouble)
}

/// How long a sound is, and what to call it while it is read.
struct Asked<'a> {
    frames: u64,
    name: &'a str,
}

/// Everything that the song plays. Two can be the same.
fn sounds_of(song: &Song) -> impl Iterator<Item = (Key, Asked<'_>)> {
    let samplers = song.zone_files().map(|sound| {
        let (frames, name) = (sound.frames, sound.name.as_str());
        ((sound.file.clone(), Form::Sampler), Asked { frames, name })
    });
    let tracks = song.tracks().filter_map(|(_, track)| track.recorded());
    let recordings = tracks.flat_map(|recorded| {
        recorded.recordings.iter().map(|recording| {
            let form = Form::Recording(recording.repeat);
            let (frames, name) = (recording.sound.frames, recorded.name.as_str());
            ((recording.sound.file.clone(), form), Asked { frames, name })
        })
    });
    let timeline = song.all_timeline_files().map(|sound| {
        let (frames, name) = (sound.frames, sound.name.as_str());
        ((sound.file.clone(), Form::Timeline), Asked { frames, name })
    });
    samplers.chain(recordings).chain(timeline)
}

/// Such as "1 recording".
pub fn recordings(count: usize) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} recording{plural}")
}

/// What to say about a file that did not go in.
fn refusal(name: &str, why: &str) -> String {
    format!("“{}”: {why}", short(name))
}

/// The result of a job that was never done.
fn fault(job: Job) -> Done {
    match job {
        Job::Add(..) | Job::AddLong(..) => Done::Added(Err(Refused::Damaged.to_string())),
        Job::Measure(path) => Done::Measured(path, Err(Refused::Damaged.to_string())),
        Job::Bring(token, ..) => Done::Brought(token, Err(Refused::Damaged.to_string())),
        Job::Keep(..) => Done::Kept(Err(not_kept(&io::ErrorKind::Other.into()))),
        Job::Load(key, ..) => Done::Loaded(key, Err(Trouble::Damaged)),
        Job::Search(..) => Done::Searched(Searched::default()),
    }
}

/// `None` if nobody needs this any more.
fn work(generation: u64, job: Job, matters: &Matters) -> Option<Done> {
    let is_open = || matters.now.load(Ordering::Relaxed) == generation;
    let matters = match &job {
        Job::Add(..) | Job::AddLong(..) | Job::Keep(..) | Job::Bring(..) => is_open(),
        Job::Measure(_) => true,
        Job::Load(..) => generation >= matters.oldest.load(Ordering::Relaxed),
        Job::Search(..) => is_open(),
    };
    if !matters {
        return None;
    }
    // A fault in what reads the files counts as a damaged one, and must not close the app.
    // Nothing that it leaves behind is used again.
    let result = match &job {
        Job::Add(path, media) => catch_unwind(AssertUnwindSafe(|| {
            add(path, media, is_open, decode).map(Done::Added)
        })),
        Job::AddLong(path, media) => catch_unwind(AssertUnwindSafe(|| {
            add(path, media, is_open, decode_long).map(Done::Added)
        })),
        Job::Measure(path) => catch_unwind(AssertUnwindSafe(|| {
            Some(Done::Measured(path.clone(), measure(path)))
        })),
        Job::Bring(token, files, media) => catch_unwind(AssertUnwindSafe(|| {
            bring(files, media, is_open).map(|names| Done::Brought(*token, names))
        })),
        Job::Keep(bytes, ending, media) => catch_unwind(AssertUnwindSafe(|| {
            let kept = media.add(bytes, ending);
            Some(Done::Kept(kept.map(drop).map_err(|why| not_kept(&why))))
        })),
        Job::Load(key, frames, media) => catch_unwind(AssertUnwindSafe(|| {
            Some(Done::Loaded(key.clone(), load(key, *frames, media)))
        })),
        Job::Search(folder, wanted, media) => catch_unwind(AssertUnwindSafe(|| {
            search(folder, wanted, media, is_open).map(Done::Searched)
        })),
    };
    result.unwrap_or_else(|_| Some(fault(job)))
}

/// `None` if another song was opened meanwhile.
fn search(
    folder: &Path,
    wanted: &[Wanted],
    media: &Media,
    is_open: impl Fn() -> bool,
) -> Option<Searched> {
    let lost: Vec<Lost> = wanted.iter().map(|wanted| wanted.lost.clone()).collect();
    let found = fq_format::search_for_sounds(folder, &lost);
    let mut searched = Searched {
        wanted: wanted.len(),
        ..Searched::default()
    };
    for (file, path) in found.exact {
        if !is_open() {
            return None;
        }
        // Read again, in case it has changed since.
        let ending = file.rsplit('.').next().unwrap_or_default();
        let kept = read_file(&path).ok();
        if kept.and_then(|bytes| media.add(&bytes, ending).ok()) == Some(file.clone()) {
            searched.back.push(file);
        }
    }
    for (file, path) in found.named {
        let Some(wanted) = wanted.iter().find(|wanted| wanted.lost.file == file) else {
            continue;
        };
        // A sampler takes less than the timeline, so both ways of reading are tried.
        let fits = wanted.shape.is_some()
            && read_file(&path).is_ok_and(|bytes| {
                let reads: [Decode; 2] = [decode, decode_long];
                reads.iter().any(|read| {
                    let read = read(&bytes).ok();
                    read.map(|(rate, data)| (rate, data.frames())) == wanted.shape
                })
            });
        if fits {
            searched.likely.push(FoundFile {
                file,
                name: wanted.lost.name.clone(),
                path,
            });
        }
    }
    Some(searched)
}

/// `None` if another song was opened meanwhile.
fn bring(
    files: &[PathBuf],
    media: &Media,
    is_open: impl Fn() -> bool,
) -> Option<Result<Vec<String>, String>> {
    let mut names = Vec::with_capacity(files.len());
    for path in files {
        if !is_open() {
            return None;
        }
        let copied = read_recording(path).and_then(|bytes| {
            let ending = ending(path, &bytes);
            media
                .add_recording(&bytes, &ending)
                .map_err(|e| not_kept(&e))
        });
        match copied {
            Ok(name) => names.push(name),
            Err(why) => return Some(Err(why)),
        }
    }
    Some(Ok(names))
}

/// Reads a recording of an added pack. Never follows a link, because nobody chose this file:
/// the pack named it.
fn read_recording(path: &Path) -> Result<Vec<u8>, String> {
    fq_format::pack::read_recording(path, fq_media::MOST_BYTES).map_err(|error| {
        match error.kind() {
            io::ErrorKind::NotFound => "This file is not there any more.".to_owned(),
            _ => format!("This file could not be opened: {error}."),
        }
    })
}

/// `None` if another song was opened meanwhile, so that nothing is left in its folder.
fn add(
    path: &Path,
    media: &Media,
    is_open: impl Fn() -> bool,
    decode: Decode,
) -> Option<Result<Added, String>> {
    let read = read_file(path).and_then(|bytes| {
        let (rate, data) = decode(&bytes).map_err(|why| why.to_string())?;
        Ok((bytes, rate, data))
    });
    let (bytes, sample_rate, data) = match read {
        Ok(read) => read,
        Err(why) => return Some(Err(why)),
    };
    if !is_open() {
        return None;
    }
    let added = media.add(&bytes, &ending(path, &bytes));
    Some(match added {
        Err(error) => Err(not_kept(&error)),
        Ok(file) => Ok(Added {
            sound: SoundFile {
                file,
                name: file_name(path),
                sample_rate,
                frames: data.frames(),
            },
            data,
            name: track_name(path),
            bytes: Arc::new(bytes),
        }),
    })
}

/// `frames` is how long the song says that the sound is.
fn load((file, form): &Key, frames: u64, media: &Media) -> Result<Ready, Trouble> {
    let bytes = media.read(file).map_err(|error| match error.kind() {
        io::ErrorKind::InvalidData => Trouble::Damaged,
        _ => Trouble::Missing,
    })?;
    if *form == Form::Timeline {
        return read_long(&bytes, frames).ok_or(Trouble::Damaged);
    }
    let audio = read_at_most(&bytes, frames).ok_or(Trouble::Damaged)?;
    let ready = match *form {
        Form::Timeline => None,
        Form::Sampler => prepare(audio).map(Ready::Sampler),
        Form::Recording(repeat) => {
            let right = other_side(&audio.left, audio.right);
            // The instrument limits these to the sound that there is.
            let place = |place| usize::try_from(place).unwrap_or(usize::MAX);
            let places = repeat.map(|(start, end)| (place(start), place(end)));
            let sound = recorded::prepare(audio.sample_rate, audio.left, right, places);
            sound.map(|sound| Ready::Recording(repeat, sound))
        }
    };
    ready.ok_or(Trouble::Damaged)
}

/// `None` if the file cannot be read, or is much longer than the song says.
///
/// The limit on all the sound in a song counts what the song says. A song made to do harm could
/// say little and fill the memory. This has to be found out before there is a [`SoundData`],
/// because that stays in memory until [`free_unused`], even if nobody ever had it.
fn read_at_most(bytes: &[u8], frames: u64) -> Option<Audio> {
    let audio = fq_media::read(bytes).ok()?;
    is_as_long(audio.left.len(), frames).then_some(audio)
}

/// As [`read_at_most`], for the timeline.
fn read_long(bytes: &[u8], frames: u64) -> Option<Ready> {
    let audio = fq_media::read_long(bytes).ok()?;
    if !is_as_long(audio.left.len(), frames) {
        return None;
    }
    ready_long(audio)
}

fn ready_long(audio: LongAudio) -> Option<Ready> {
    let overview = Arc::new(Overview::new(&audio));
    let side = |samples| match samples {
        Samples::Whole(samples) => Side::Whole(samples.into()),
        Samples::Decimal(samples) => Side::Decimal(samples.into()),
    };
    let (left, right) = (side(audio.left), audio.right.map(side));
    let sound = sound_track::prepare(audio.sample_rate, left, right)?;
    Some(Ready::Timeline(sound, overview))
}

/// Whether a file with this many samples is about as long as the song says.
fn is_as_long(samples: usize, says: u64) -> bool {
    // Another version of a decoder may differ a bit.
    samples as u64 <= says.saturating_add(says / 10).saturating_add(8_192)
}

/// The right side of a sound, unless it is the same as the left. Many stereo files hold the
/// same sound twice, and it plays the same from one copy.
pub fn other_side(left: &[f32], right: Option<Vec<f32>>) -> Option<Vec<f32>> {
    right.filter(|right| right != left)
}

fn decode(bytes: &[u8]) -> Result<(u32, Ready), Refused> {
    let audio = fq_media::read(bytes)?;
    let sample_rate = audio.sample_rate;
    let data = prepare(audio).ok_or(Refused::Empty)?;
    Ok((sample_rate, Ready::Sampler(data)))
}

/// The longest a file on the timeline can be, at whatever rate it was recorded. One at a
/// higher rate than 48,000 reaches the limit on its samples first.
pub const LONGEST_SECONDS: u32 = 600;

/// A file's size and when it was last written, to see whether it has changed.
type Stamp = Option<(u64, SystemTime)>;

fn stamp(path: &Path) -> Stamp {
    let about = fs::metadata(path).ok()?;
    Some((about.len(), about.modified().ok()?))
}

/// What measuring a file found.
pub struct Length {
    seconds: f64,
    frames: u64,
    print: String,
}

fn read_timeline(bytes: &[u8]) -> Result<LongAudio, Refused> {
    // Below 48,000 a second, its count of samples is longer than ten minutes.
    let audio = fq_media::read_long(bytes).map_err(|why| match why {
        Refused::TooLong { seconds, most } => Refused::TooLong {
            seconds,
            most: most.min(LONGEST_SECONDS),
        },
        why => why,
    })?;
    let seconds = audio.left.len().div_ceil(audio.sample_rate.max(1) as usize);
    let over = audio.left.len() > LONGEST_SECONDS as usize * audio.sample_rate as usize;
    if over {
        return Err(Refused::TooLong {
            seconds: u32::try_from(seconds).unwrap_or(u32::MAX),
            most: LONGEST_SECONDS,
        });
    }
    Ok(audio)
}

/// As [`decode`], for the timeline.
fn decode_long(bytes: &[u8]) -> Result<(u32, Ready), Refused> {
    let audio = read_timeline(bytes)?;
    let sample_rate = audio.sample_rate;
    Ok((sample_rate, ready_long(audio).ok_or(Refused::Empty)?))
}

/// How many seconds a file lasts.
fn measure(path: &Path) -> Result<Length, String> {
    let bytes = read_file(path)?;
    let audio = read_timeline(&bytes).map_err(|why| why.to_string())?;
    Ok(Length {
        seconds: audio.left.len() as f64 / f64::from(audio.sample_rate.max(1)),
        frames: audio.left.len() as u64,
        print: fq_format::fingerprint(&bytes),
    })
}

fn prepare(audio: Audio) -> Option<SoundData> {
    let right = other_side(&audio.left, audio.right);
    sampler::prepare(audio.sample_rate, audio.left, right)
}

fn not_kept(error: &io::Error) -> String {
    format!("This sound could not be kept with the song: {error}.")
}

/// Reads all of an ordinary file that is not too large. Follows links, because the user chose
/// this file.
pub(crate) fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => "This file is not there any more.".to_owned(),
        _ => format!("This file could not be opened: {error}."),
    };
    // Opening a pipe would wait for ever, so look first.
    let about = fs::metadata(path).map_err(failed)?;
    if about.is_dir() {
        return Err(FOLDER.into());
    }
    if !about.is_file() {
        return Err("This is not an ordinary file.".into());
    }
    let too_large = || {
        let most = fq_media::MOST_BYTES >> 20;
        Err(format!("This file is too large. It can have {most} MB."))
    };
    if about.len() > fq_media::MOST_BYTES {
        return too_large();
    }
    let mut bytes = Vec::with_capacity(about.len() as usize);
    let file = File::open(path).map_err(failed)?;
    // It may have grown since.
    let mut file = file.take(fq_media::MOST_BYTES + 1);
    file.read_to_end(&mut bytes).map_err(failed)?;
    if bytes.len() as u64 > fq_media::MOST_BYTES {
        return too_large();
    }
    Ok(bytes)
}

/// The ending of the copy: the file's own if a song can have it, or else one that says what is
/// in the file.
fn ending(path: &Path, bytes: &[u8]) -> String {
    let own = path.extension().and_then(|ending| ending.to_str());
    let is_good = |ending: &&str| {
        (1..=5).contains(&ending.len()) && ending.bytes().all(|c| c.is_ascii_alphanumeric())
    };
    if let Some(ending) = own.filter(is_good) {
        return ending.to_ascii_lowercase();
    }
    let ending = match (bytes.get(..4), bytes.get(4..8), bytes.get(8..12)) {
        (Some(b"RIFF"), ..) => "wav",
        (Some(b"FORM"), _, Some(b"AIFC")) => "aifc",
        (Some(b"FORM"), ..) => "aiff",
        (Some(b"fLaC"), ..) => "flac",
        (Some(b"OggS"), ..) => "ogg",
        (_, Some(b"ftyp"), _) => "m4a",
        _ => "mp3",
    };
    ending.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::drop_tests::{kick, wav};
    use fq_format::{Identity, Project};
    use std::time::SystemTime;

    #[test]
    fn a_sound_that_is_the_same_on_both_sides_is_kept_once() {
        let left: Vec<_> = (0..1_000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        let mut other = left.clone();
        other[999] = -0.5;
        let place = std::env::temp_dir().join(format!("fq-one-side-{}", std::process::id()));
        let identity = Identity::new(SystemTime::now());
        let project = Project::create(&place, &Song::default(), &identity, None).unwrap();
        for (right, is_stereo) in [(&left, false), (&other, true)] {
            let mut file = Vec::new();
            fq_format::wav::write_stereo(&mut file, 48_000, &left, right).unwrap();
            let (_, Ready::Sampler(added)) = decode(&file).unwrap() else {
                panic!("it was asked for a sampler")
            };
            let kept = project.media().add(&file, "wav").unwrap();
            let key = (kept, Form::Sampler);
            let Ready::Sampler(opened) = load(&key, 1_000, &project.media()).unwrap() else {
                panic!("it was asked for a sampler")
            };
            for data in [added, opened] {
                for level in data.levels() {
                    assert_eq!(level.right.is_some(), is_stereo);
                }
                assert_eq!(data.frames(), 1_000);
            }
        }
        project.close().unwrap();
        fs::remove_dir_all(place).unwrap();
    }

    /// A pack's recordings are named by a file in a folder that anyone can change.
    #[cfg(unix)]
    #[test]
    fn a_recording_of_a_pack_is_never_copied_through_a_link() {
        let place = std::env::temp_dir().join(format!("fq-pack-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        let flute = place.join("Packs").join("orchestra").join("flute");
        fs::create_dir_all(&flute).unwrap();
        fs::write(place.join("private"), b"secret").unwrap();
        fs::write(flute.join("060.ogg"), b"sound").unwrap();
        std::os::unix::fs::symlink(place.join("private"), flute.join("061.ogg")).unwrap();
        let identity = Identity::new(SystemTime::now());
        let song = place.join("Song.echea");
        let project = Project::create(&song, &Song::default(), &identity, None).unwrap();
        let media = project.media();

        let real = bring(&[flute.join("060.ogg")], &media, || true).unwrap();
        assert_eq!(real.map(|names| names.len()), Ok(1));
        let linked = bring(&[flute.join("061.ogg")], &media, || true).unwrap();
        assert!(linked.is_err(), "{linked:?}");
        let kept = fs::read_dir(song.join("media")).unwrap().count();
        assert_eq!(kept, 1, "only the real recording is in the song");
        project.close().unwrap();
        fs::remove_dir_all(place).unwrap();
    }

    #[test]
    fn a_sound_much_longer_than_its_song_says_is_refused_before_it_is_kept() {
        let bytes = wav(48_000, &kick());
        let real = kick().len() as u64;
        for says in [real, real + 1_000, real - 1_000] {
            assert!(read_at_most(&bytes, says).is_some(), "{says}");
        }
        for says in [0, 1_000] {
            assert!(read_at_most(&bytes, says).is_none(), "{says}");
        }
    }
}
