//! Writes down what the engine records, on a thread that may wait for the disk.
//!
//! The thread keeps the last two minutes of an armed track in memory. Files are only ever
//! written from there, and only when someone asks: by recording, or by keeping what they just
//! played. That is also why a recording that begins in the middle of a song still has the
//! sound from the start of playback, and why a slow disk has two minutes to catch up.
//!
//! One file holds everything from the start of playback to its end, however often it went round
//! a loop. What should be seen of it is a list of [`Take`]s, each a part of the file, so that
//! everything around it can be shown later.
//!
//! # Landing in time
//!
//! Someone who plays along hears each sample of the song late, and is heard late. The engine
//! has accounted for its own part of that in the place of each sample. What the devices add is
//! [`Settings::latency`]. A take starts that much later in the file than the song did.

mod history;

use std::collections::VecDeque;
use std::io::{self, ErrorKind};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fq_engine::record::{Mark, Marked, Piece, RecordFeed};
use fq_format::{SavedRecording, recording_file::RecordingFile};
use fq_model::PlayedPass;

use history::History;

/// How much of an armed track is remembered.
pub const REMEMBERED_SECONDS: u32 = 120;
/// A recording stops while this many bytes are still free, because a full disk would harm more
/// than the recording.
pub const KEEP_FREE: u64 = 256 << 20;
/// Less room than this is worth a warning.
pub const LOW_SECONDS: u64 = 30 * 60;
/// How often the thread looks for more sound.
const PAUSE: Duration = Duration::from_millis(20);
/// A recording whose input has gone does not wait longer than this for its last moment.
const PATIENCE: Duration = Duration::from_secs(1);
/// Only this many places that are too loud, or gaps, are remembered.
const MOST_PLACES: usize = 1_000;
/// From here on, a sample may have been cut off at full level. 24 bits can hold just less
/// than 1.
const FULL_LEVEL: f32 = 0.999_999;

/// Says how many bytes are free where this file is. `None` if nobody knows.
pub type FreeSpace = Box<dyn FnMut(&Path) -> Option<u64> + Send>;

pub struct Settings {
    /// The engine's.
    pub sample_rate: u32,
    /// How late the input and output are together, in samples, beside what the times of their
    /// blocks say. If the song is delayed so that all its tracks stay together, this is part
    /// of it too.
    pub latency: u32,
    pub free_space: FreeSpace,
}

/// A file with what was played.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: u16,
    /// How long the file is.
    pub frames: u64,
    /// In the order they were played. Empty if nothing that was wanted reached the file.
    pub takes: Vec<Take>,
    pub gaps: Vec<Gap>,
    /// Frames of the file where the input reached full level. Only the first one of each tenth
    /// of a second, and not more than 1,000.
    pub too_loud: Vec<u64>,
    /// The highest level, where 1 is full level.
    pub peak: f32,
    pub ended: Ended,
    /// The thread was held up so long that it may have missed where takes begin and end.
    pub is_uncertain: bool,
}

/// What one pass through the song recorded.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    /// The frames of the file that belong to this pass. All others are there to be shown too.
    pub shown: Range<u64>,
    /// Where the pass began in the song. `None` if the song was not playing.
    pub tick: Option<i64>,
    /// Where it ended, if it has.
    pub end_tick: Option<i64>,
    /// How many times the song had gone back to the start of its loop since Play.
    pub pass: i64,
    /// How many frames after `tick` the first shown one belongs. Above 0 if silence before the
    /// first sound is hidden, or if the start is no longer remembered.
    pub skipped: u64,
    /// The frame of the file that arrived while `tick` was being played. Below 0 if that was
    /// before the file begins. Together with the correction, this allows a wrong one to be put
    /// right later.
    pub captured: i64,
    /// How many frames after that the take begins, because the devices are late.
    pub correction: i64,
}

/// Input that was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    /// The frame of the file where it is.
    pub at: u64,
    /// How many frames are silent in its place.
    pub silent: u64,
    /// How many were left out here, because the output lost as many.
    pub cut: u64,
}

/// Why a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The song stopped or the track was disarmed.
    Stopped,
    /// There is no more room on the disk.
    DiskFull,
    /// The disk failed in another way.
    Failed(ErrorKind),
}

impl Recording {
    /// Leaves out the last take if it is a pass of a loop that stopped after fewer ticks than
    /// this. The file still holds it.
    pub fn drop_short_last_pass(&mut self, ticks: i64) {
        let is_short = |take: &Take| {
            let length = take.end_tick.zip(take.tick).map(|(end, start)| end - start);
            length.is_some_and(|length| length < ticks)
        };
        // A pass that is as long as the one before it was not cut short.
        if let [.., before, last] = &self.takes[..]
            && last.pass > before.pass
            && is_short(last)
            && last.end_tick < before.end_tick
        {
            self.takes.pop();
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The song records, and there is no file for it. Nothing is lost if
    /// [`record_to`](Recorder::record_to) gives one within two minutes.
    NeedsFile,
    /// This file is being written.
    Started(PathBuf),
    /// A take of that file has begun, or has come to its end. Note it down, so that a crash
    /// does not lose where it belongs. While it goes on, its `shown` ends where it starts. What
    /// is left open when the recording finishes is not told again.
    Take {
        /// Its place among the takes of the file.
        number: usize,
        take: Take,
        is_over: bool,
    },
    /// At this rate, the disk is full in so many seconds. Told once for each recording.
    SpaceIsLow {
        seconds_left: u64,
    },
    Finished(Recording),
    /// What [`keep`](Recorder::keep) wrote.
    Kept(Recording),
    /// There was no sound to keep.
    NothingToKeep,
    /// No file was made.
    Failed(ErrorKind),
}

enum Request {
    RecordTo(PathBuf),
    Keep(PathBuf),
    Latency(u32),
}

/// Writes the recordings of one input. Dropping it ends a recording under way, without waiting
/// for the disk. [`close`](Self::close) waits.
pub struct Recorder {
    requests: Sender<Request>,
    events: Receiver<Event>,
    remembered: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    /// Starts a thread, which ends with the engine or with this. It calls `wake` each time that
    /// there is news.
    pub fn start(
        feed: RecordFeed,
        settings: Settings,
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (mut recorder, mut worker) = Self::by_hand(feed, settings);
        worker.wake = Box::new(wake);
        let thread = thread::Builder::new()
            .name("fq-recorder".into())
            .spawn(move || worker.run())?;
        recorder.thread = Some(thread);
        Ok(recorder)
    }

    /// Makes no thread, for tests. Call [`Worker::turn`] again and again.
    pub fn by_hand(feed: RecordFeed, settings: Settings) -> (Self, Worker) {
        let (requests, received) = channel();
        let (sender, events) = channel();
        let remembered = Arc::<AtomicU64>::default();
        let channels = feed.channels();
        let most = settings.sample_rate as usize * REMEMBERED_SECONDS as usize;
        let worker = Worker {
            feed,
            latency: settings.latency.into(),
            settings,
            requests: received,
            asked: Vec::new(),
            events: sender,
            wake: Box::new(|| {}),
            history: History::new(most, channels),
            remembered: Arc::clone(&remembered),
            plays: VecDeque::new(),
            files: VecDeque::new(),
            gaps: VecDeque::new(),
            delay: 0,
            idle: Duration::ZERO,
            samples: Vec::new(),
        };
        let recorder = Self {
            requests,
            events,
            remembered,
            thread: None,
        };
        (recorder, worker)
    }

    /// Where the next recording goes. The file must not exist yet. Call this **before** telling
    /// the engine to record, and after noting down that this file is being recorded, so that it
    /// can be found after a crash. Several calls name the files of several recordings.
    pub fn record_to(&self, file: PathBuf) {
        self.request(Request::RecordTo(file));
    }

    /// Writes what was played last to a file: the passes of the last time that the song played,
    /// or what was played after it stopped if that is longer. The memory keeps it too.
    pub fn keep(&self, file: PathBuf) {
        self.request(Request::Keep(file));
    }

    /// See [`Settings::latency`]. It counts from the next time that the song starts.
    pub fn set_latency(&self, samples: u32) {
        self.request(Request::Latency(samples));
    }

    /// How many frames [`keep`](Self::keep) could write now.
    pub fn remembered(&self) -> u64 {
        // Relaxed: this value stands alone.
        self.remembered.load(Ordering::Relaxed)
    }

    /// The next thing that happened, if there is one. Never waits.
    pub fn next_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// Ends a recording under way, and waits until it is on the disk. Returns the events that
    /// nobody has read.
    pub fn close(self) -> Vec<Event> {
        drop(self.requests);
        if let Some(thread) = self.thread {
            // It only fails if it panicked, and then there is nothing to wait for.
            let _ = thread.join();
        }
        self.events.try_iter().collect()
    }

    fn request(&self, request: Request) {
        // This fails only after the engine has gone, and then nothing can be recorded.
        let _ = self.requests.send(request);
    }
}

/// From one Play to the next Stop.
struct Play {
    at: i64,
    /// How many samples the song waited before it began.
    count: i64,
    tick: i64,
    delay: i64,
    /// Each `In`, `Out` and `Jump`.
    marks: Vec<Marked>,
    /// When and where it stopped.
    stop: Option<(i64, i64)>,
    latency: i64,
    state: State,
}

enum State {
    /// Nobody wants to record it, so far.
    Unwanted,
    /// It needs a file.
    Waiting {
        has_asked: bool,
    },
    Writing(Box<Writing>),
    Over,
}

/// A file under way.
struct Writing {
    path: PathBuf,
    file: RecordingFile,
    /// The places of its first frame and of the next one.
    start: i64,
    next: i64,
    /// Frames since the length was last saved.
    unsaved: u64,
    has_warned: bool,
    too_loud: Vec<u64>,
    last_loud: Option<u64>,
    peak: f32,
    /// For each take that was told, whether its end was too.
    told: Vec<bool>,
}

/// What the thread does.
pub struct Worker {
    feed: RecordFeed,
    settings: Settings,
    latency: i64,
    requests: Receiver<Request>,
    /// Requests that woke the thread.
    asked: Vec<Request>,
    events: Sender<Event>,
    wake: Box<dyn Fn() + Send>,
    history: History,
    remembered: Arc<AtomicU64>,
    /// The oldest first. Only those that can still be written or kept.
    plays: VecDeque<Play>,
    /// For recordings that have not begun.
    files: VecDeque<PathBuf>,
    /// The `at` of these is a place.
    gaps: VecDeque<(i64, Gap)>,
    /// How late the input was when it was last told.
    delay: i64,
    /// For how long no sound has come.
    idle: Duration,
    samples: Vec<f32>,
}

impl Worker {
    fn run(mut self) {
        let mut before = Instant::now();
        loop {
            match self.requests.recv_timeout(PAUSE) {
                Ok(request) => self.asked.push(request),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.listen();
                    self.finish_all();
                    return;
                }
            }
            let now = Instant::now();
            if !self.turn(now - before) {
                return;
            }
            before = now;
        }
    }

    /// Takes the sound that has come and writes what is wanted. `waited` is the time since the
    /// last call. Returns `false` once the engine has gone and everything is written.
    pub fn turn(&mut self, waited: Duration) -> bool {
        // Before looking for sound, so that none can come after the last look.
        let is_over = self.feed.is_over();
        // What was asked for before the sound came counts for that sound. What is to be kept
        // includes it.
        let mut asked = std::mem::take(&mut self.asked);
        asked.extend(self.requests.try_iter());
        let mut keeps = Vec::new();
        for request in asked {
            match request {
                Request::RecordTo(file) => self.files.push_back(file),
                Request::Latency(samples) => self.latency = samples.into(),
                Request::Keep(file) => keeps.push(file),
            }
        }
        let has_sound = self.listen();
        self.idle = if has_sound {
            Duration::ZERO
        } else {
            self.idle.saturating_add(waited)
        };
        self.write();
        for file in keeps {
            self.keep(file);
        }
        if is_over {
            self.finish_all();
        }
        self.show_remembered();
        !is_over
    }

    fn tell(&self, event: Event) {
        // This fails only if nobody listens any more.
        let _ = self.events.send(event);
        (self.wake)();
    }

    fn show_remembered(&self) {
        let held = self.history.held();
        // Relaxed: this value stands alone.
        self.remembered
            .store((held.end - held.start) as u64, Ordering::Relaxed);
    }

    /// Returns whether there was any sound.
    fn listen(&mut self) -> bool {
        let mut has_sound = false;
        while let Some(piece) = self.feed.next() {
            match piece {
                Piece::Sound(frames) => {
                    has_sound = true;
                    // Never more than fits beside what is still to be written.
                    let frames = frames.min(self.settings.sample_rate as usize);
                    self.samples.resize(frames * self.feed.channels(), 0.0);
                    self.feed.take(&mut self.samples);
                    self.history.add(&self.samples);
                }
                Piece::Mark(marked) => self.follow(marked),
            }
        }
        has_sound
    }

    fn follow(&mut self, marked: Marked) {
        let Marked { at, mark } = marked;
        match mark {
            Mark::Begin { delay } => {
                self.finish_all();
                self.history.forget(at);
                self.delay = delay;
            }
            Mark::End => {
                self.finish_all();
                self.history.forget(at);
                // Nothing that was only remembered may stay anywhere.
                self.samples.fill(0.0);
            }
            Mark::Play { tick, count, delay } => {
                self.delay = delay;
                self.plays.push_back(Play {
                    at,
                    count: count as i64,
                    tick,
                    delay,
                    marks: Vec::new(),
                    stop: None,
                    latency: self.latency,
                    state: State::Unwanted,
                });
            }
            Mark::In { .. } | Mark::Out { .. } | Mark::Jump { .. } => {
                let Some(play) = self.plays.back_mut() else {
                    return;
                };
                play.marks.push(marked);
                if let (Mark::In { .. }, State::Unwanted) = (mark, &play.state) {
                    play.state = State::Waiting { has_asked: false };
                }
            }
            Mark::Stop { tick } => {
                if let Some(play) = self.plays.back_mut() {
                    play.stop = Some((at, tick));
                }
            }
            Mark::Missing { frames } => {
                self.add_gap(at, frames, 0);
                let mut left = frames;
                while left > 0 {
                    // Leave time to write what this pushes out of the memory.
                    let some = left.min(self.history.most() as u64 / 4);
                    self.history.add_silence(some as usize);
                    left -= some;
                    self.write();
                }
            }
            Mark::Lost { silent, cut } => self.add_gap(at, silent, cut),
        }
    }

    fn add_gap(&mut self, place: i64, silent: u64, cut: u64) {
        // The engine may tell one gap in two parts.
        if let Some((before, gap)) = self.gaps.back_mut()
            && *before + gap.silent as i64 == place
            && cut == 0
        {
            gap.silent += silent;
            return;
        }
        if self.gaps.len() >= MOST_PLACES {
            self.gaps.pop_front();
        }
        self.gaps.push_back((place, Gap { at: 0, silent, cut }));
    }

    /// Brings every file up to date.
    fn write(&mut self) {
        let mut plays = std::mem::take(&mut self.plays);
        for play in &mut plays {
            self.write_play(play);
        }
        let latest = plays.len().saturating_sub(1);
        let held = self.history.held();
        let mut index = 0;
        plays.retain(|play| {
            // The latest can be kept, and may not have stopped.
            let is_held = play
                .stop
                .is_none_or(|(at, _)| at + play.latency > held.start);
            let is_over = matches!(play.state, State::Over | State::Unwanted);
            index += 1;
            index > latest || !is_over || is_held
        });
        self.plays = plays;
    }

    fn write_play(&mut self, play: &mut Play) {
        if let State::Waiting { has_asked } = &mut play.state {
            if let Some(path) = self.files.pop_front() {
                match self.open(path.clone(), play.at) {
                    Ok(writing) => {
                        play.state = State::Writing(Box::new(writing));
                        self.tell(Event::Started(path));
                    }
                    Err(error) => {
                        play.state = State::Over;
                        self.tell(Event::Failed(error.kind()));
                    }
                }
            } else if !*has_asked {
                *has_asked = true;
                self.tell(Event::NeedsFile);
            } else if let Some((at, _)) = play.stop
                && at + play.latency < self.history.held().start
            {
                // Nobody gave it one, and now it is forgotten.
                play.state = State::Over;
                self.tell(Event::Failed(ErrorKind::TimedOut));
            }
        }
        self.tell_takes(play);
        let State::Writing(writing) = &mut play.state else {
            return;
        };
        let held = self.history.held();
        let end = play.stop.map(|(at, _)| at + play.latency);
        let until = end.map_or(held.end, |end| end.min(held.end));
        let result = self.write_up_to(writing, until);
        let is_whole = end.is_some_and(|end| writing.next >= end || self.idle >= PATIENCE);
        let ended = match result {
            Ok(()) if !is_whole => return,
            Ok(()) => Ended::Stopped,
            Err(error) => why(&error),
        };
        self.finish(play, ended);
    }

    /// Tells which takes have begun or ended since the last time.
    fn tell_takes(&self, play: &mut Play) {
        let parts: Vec<_> = play.wanted_parts().collect();
        let State::Writing(writing) = &mut play.state else {
            return;
        };
        for (number, part) in parts.iter().enumerate() {
            let is_over = part.end_tick.is_some() && play.stop.is_none();
            let told = writing.told.get(number).copied();
            if told == Some(true) || (told == Some(false) && !is_over) {
                continue;
            }
            if play.stop.is_some() {
                // The recording itself says everything in a moment.
                continue;
            }
            let Some(mut take) = part.take(writing.start..i64::MAX, play.latency) else {
                continue;
            };
            if !is_over {
                take.shown.end = take.shown.start;
            }
            if told.is_none() {
                writing.told.push(is_over);
            } else if let Some(told) = writing.told.get_mut(number) {
                *told = is_over;
            }
            self.tell(Event::Take {
                number,
                take,
                is_over,
            });
        }
    }

    /// Makes a file for the sound from this place on, as far as it is remembered.
    fn open(&mut self, path: PathBuf, from: i64) -> io::Result<Writing> {
        if (self.settings.free_space)(&path).is_some_and(|free| free < KEEP_FREE) {
            return Err(ErrorKind::StorageFull.into());
        }
        let channels = self.feed.channels() as u16;
        let file = RecordingFile::create(&path, self.settings.sample_rate, channels)?;
        let held = self.history.held();
        let start = from.clamp(held.start, held.end);
        Ok(Writing {
            path,
            file,
            start,
            next: start,
            unsaved: 0,
            has_warned: false,
            too_loud: Vec::new(),
            last_loud: None,
            peak: 0.0,
            told: Vec::new(),
        })
    }

    fn write_up_to(&mut self, writing: &mut Writing, until: i64) -> io::Result<()> {
        let second = i64::from(self.settings.sample_rate);
        let held = self.history.held();
        if writing.next < held.start && writing.next < until {
            // The disk was too slow for too long. Silence takes the place of what was lost.
            let lost = held.start.min(until) - writing.next;
            self.add_gap(writing.next, lost as u64, 0);
        }
        while writing.next < until {
            let end = until.min(writing.next + second);
            self.samples.clear();
            self.history.read(writing.next..end, &mut self.samples);
            writing.add(&self.samples, self.feed.channels(), second as u64 / 10)?;
            writing.unsaved += (end - writing.next) as u64;
            writing.next = end;
            if writing.unsaved >= second as u64 {
                writing.unsaved = 0;
                writing.file.save_length()?;
                self.check_space(writing)?;
            }
        }
        Ok(())
    }

    fn check_space(&mut self, writing: &mut Writing) -> io::Result<()> {
        let Some(free) = (self.settings.free_space)(&writing.path) else {
            return Ok(());
        };
        let Some(room) = free.checked_sub(KEEP_FREE) else {
            return Err(ErrorKind::StorageFull.into());
        };
        let second = u64::from(self.settings.sample_rate) * self.feed.channels() as u64 * 3;
        let seconds_left = room / second.max(1);
        if seconds_left < LOW_SECONDS && !writing.has_warned {
            writing.has_warned = true;
            self.tell(Event::SpaceIsLow { seconds_left });
        }
        Ok(())
    }

    /// Ends the file of a play that is being written.
    fn finish(&mut self, play: &mut Play, ended: Ended) {
        let state = std::mem::replace(&mut play.state, State::Over);
        if let State::Writing(writing) = state {
            let recording = self.close_file(*writing, ended, |frames| {
                play.wanted_parts()
                    .filter_map(|part| part.take(frames.clone(), play.latency))
                    .collect()
            });
            self.tell(Event::Finished(recording));
        }
    }

    /// `takes` is given the places of the file's frames.
    fn close_file(
        &self,
        writing: Writing,
        mut ended: Ended,
        takes: impl FnOnce(Range<i64>) -> Vec<Take>,
    ) -> Recording {
        let frames = writing.file.frames();
        if let Err(error) = writing.file.finish()
            && ended == Ended::Stopped
        {
            ended = why(&error);
        }
        let places = writing.start..writing.start + frames as i64;
        let gaps = self.gaps.iter();
        let gaps = gaps.filter(|(place, _)| places.contains(place));
        Recording {
            path: writing.path,
            sample_rate: self.settings.sample_rate,
            channels: self.feed.channels() as u16,
            frames,
            gaps: gaps
                .map(|(place, gap)| Gap {
                    at: (place - places.start) as u64,
                    ..*gap
                })
                .collect(),
            takes: takes(places),
            too_loud: writing.too_loud,
            peak: writing.peak,
            ended,
            is_uncertain: self.feed.lost_marks(),
        }
    }

    /// Nothing more will come, so every file ends here.
    fn finish_all(&mut self) {
        self.write();
        for mut play in std::mem::take(&mut self.plays) {
            match play.state {
                State::Writing(_) => self.finish(&mut play, Ended::Stopped),
                State::Waiting { .. } => self.tell(Event::Failed(ErrorKind::TimedOut)),
                State::Unwanted | State::Over => {}
            }
        }
    }

    fn keep(&mut self, path: PathBuf) {
        let held = self.history.held();
        let peak = self.history.peak(held.clone());
        // Quieter than this is the noise of a room.
        let quiet = (peak * 0.03).max(0.001);
        let loud = self.history.first_louder(held.clone(), quiet);
        let (Some(loud), false) = (loud, held.is_empty()) else {
            self.tell(Event::NothingToKeep);
            return;
        };
        let second = i64::from(self.settings.sample_rate);
        let begin = |from: i64| {
            let first = self.history.first_louder(from..held.end, quiet);
            // The very start of a sound is quiet too.
            first.map(|first| (first - second / 20).max(from))
        };

        // Where the song last played, as far as it is remembered.
        let played = self.plays.back().and_then(|play| {
            let end = play.stop.map_or(held.end, |(at, _)| at + play.latency);
            let from = (play.at + play.count + play.latency).max(held.start);
            let parts: Vec<_> = play.passes(held.end - play.latency).collect();
            let begin = begin(from).filter(|begin| *begin < end)?;
            Some((play.latency, parts, begin, end))
        });
        let free_from = match self.plays.back().map(|play| (play.stop, play.latency)) {
            Some((Some((at, _)), latency)) => begin((at + latency).max(held.start)),
            Some((None, _)) => None,
            None => begin(loud.min(held.end)).map(|first| first.min(loud)),
        };
        let free_from = free_from.map(|from| (from - second / 20).max(held.start));
        let played_length = played.as_ref().map_or(0, |(.., begin, end)| end - begin);
        let free = free_from.filter(|from| held.end - from > played_length);

        let written = self.open(path, held.start).and_then(|mut writing| {
            self.write_up_to(&mut writing, held.end)?;
            Ok(writing)
        });
        let writing = match written {
            Ok(writing) => writing,
            Err(error) => {
                self.tell(Event::Failed(error.kind()));
                return;
            }
        };
        let (delay, latency) = (self.delay, self.latency);
        let recording = self.close_file(writing, Ended::Stopped, |places| match (free, played) {
            (Some(from), _) => vec![Take {
                shown: (from - places.start) as u64..(places.end - places.start) as u64,
                tick: None,
                end_tick: None,
                pass: 0,
                skipped: (from - places.start) as u64,
                captured: from - places.start - delay - latency,
                correction: delay + latency,
            }],
            (None, Some((latency, parts, begin, _))) => parts
                .iter()
                .filter_map(|part| part.take(begin..places.end, latency))
                // The silence before the first sound is in the file, but is not shown.
                .map(|take| take.moved(begin - places.start))
                .collect(),
            (None, None) => Vec::new(),
        });
        self.tell(Event::Kept(recording));
    }

    #[cfg(test)]
    fn holds_only_silence(&self) -> bool {
        self.history.is_silent() && self.samples.iter().all(|sample| *sample == 0.0)
    }
}

/// A full disk is the reason that people can do something about.
fn why(error: &io::Error) -> Ended {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Ended::DiskFull,
        kind => Ended::Failed(kind),
    }
}

/// A part of the song that was played without a break, by when it was heard.
struct Part {
    heard: Range<i64>,
    tick: i64,
    end_tick: Option<i64>,
    pass: i64,
    delay: i64,
}

impl Part {
    /// What was played along with this, in a file whose frames have these places.
    fn take(&self, places: Range<i64>, latency: i64) -> Option<Take> {
        let start = self.heard.start.saturating_add(latency);
        let end = self.heard.end.saturating_add(latency).min(places.end);
        let first = start.max(places.start);
        (first < end).then(|| Take {
            shown: (first - places.start) as u64..(end - places.start) as u64,
            tick: Some(self.tick),
            end_tick: self.end_tick,
            pass: self.pass,
            skipped: (first - start) as u64,
            captured: start - places.start - self.delay - latency,
            correction: self.delay + latency,
        })
    }
}

impl Recording {
    /// The same, for [`Project::keep_recording`](fq_format::Project::keep_recording). `name` is
    /// what its takes are called.
    pub fn saved(&self, name: String) -> SavedRecording {
        let gap = |gap: &Gap| fq_model::Gap {
            at: gap.at,
            silent: gap.silent,
            cut: gap.cut,
        };
        SavedRecording {
            path: self.path.clone(),
            name,
            sample_rate: self.sample_rate,
            channels: self.channels,
            frames: self.frames,
            passes: self.takes.iter().map(Take::pass).collect(),
            gaps: self.gaps.iter().map(gap).collect(),
            too_loud: self.too_loud.clone(),
        }
    }
}

impl Take {
    /// The same, as the song and the journal of a recording have it.
    pub fn pass(&self) -> PlayedPass {
        PlayedPass {
            shown: self.shown.clone(),
            tick: self.tick,
            skipped: self.skipped,
            captured: self.captured,
            correction: self.correction,
        }
    }

    /// The same take in a file that has this many more frames before it.
    fn moved(self, frames: i64) -> Self {
        let by = frames.max(0) as u64;
        Self {
            shown: self.shown.start + by..self.shown.end + by,
            captured: self.captured + frames,
            ..self
        }
    }
}

impl Play {
    /// What was to be recorded.
    fn wanted_parts(&self) -> impl Iterator<Item = Part> {
        let ins = self.marks.iter().enumerate();
        ins.filter_map(|(index, marked)| {
            let Mark::In { tick, pass, delay } = marked.mark else {
                return None;
            };
            let mut later = self.marks[index..].iter();
            let out = later.find_map(|marked| match marked.mark {
                Mark::Out { tick } => Some((marked.at, tick)),
                _ => None,
            });
            let end = out.or(self.stop);
            Some(Part {
                heard: marked.at..end.map_or(i64::MAX, |(at, _)| at),
                tick,
                end_tick: end.map(|(_, tick)| tick),
                pass,
                delay,
            })
        })
    }

    /// Each pass through the song until now.
    fn passes(&self, now: i64) -> impl Iterator<Item = Part> {
        let jumps = self.marks.iter().filter_map(|marked| match marked.mark {
            Mark::Jump { from, to } => Some((marked.at, from, to)),
            _ => None,
        });
        let starts = [(self.at + self.count, self.tick)].into_iter();
        let starts = starts.chain(jumps.clone().map(|(at, _, to)| (at, to)));
        let last = self.stop.map_or((now, None), |(at, tick)| (at, Some(tick)));
        let ends = jumps.map(|(at, from, _)| (at, Some(from))).chain([last]);
        let passes = starts.zip(ends).zip(0..);
        passes.map(|(((start, tick), (end, end_tick)), pass)| Part {
            heard: start..end,
            tick,
            end_tick,
            pass,
            delay: self.delay,
        })
    }
}

impl Writing {
    /// Two places that are too loud are one if they are closer than `apart` frames.
    fn add(&mut self, samples: &[f32], channels: usize, apart: u64) -> io::Result<()> {
        let first = self.file.frames();
        self.file.append(samples)?;
        for (frame, samples) in (first..).zip(samples.chunks_exact(channels)) {
            let level = samples.iter().fold(0.0, |level: f32, s| level.max(s.abs()));
            self.peak = self.peak.max(level);
            if level < FULL_LEVEL {
                continue;
            }
            let is_new = self.last_loud.is_none_or(|last| frame - last >= apart);
            if is_new {
                self.last_loud = Some(frame);
                if self.too_loud.len() < MOST_PLACES {
                    self.too_loud.push(frame);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
