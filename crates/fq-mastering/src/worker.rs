//! Reads songs and works out how to finish them, on a thread of its own, so that the window
//! never waits.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use fq_master::{Aim, BANDS, Finished, Song, Source, average_tone, finish_from};

use crate::sound::{self, Column, RATE, Sound, Unreadable};

/// One song to read, and perhaps to work out.
pub struct Job {
    pub ticket: u64,
    pub song: Song,
    /// The aim to work it out for, or `None` to only read it.
    pub aim: Option<Aim>,
    /// The song, if it is in memory already, and the same at the speakers' rate. Nothing is
    /// said about a song that comes this way, because it has all been said.
    pub sound: Option<(Arc<Sound>, Arc<Sound>)>,
    /// The rate that the speakers run at.
    pub device_rate: u32,
    /// How the song came out last time, which is where to start from.
    pub last_time: Option<Finished>,
    /// Whether its tone is not known yet.
    pub tone: bool,
}

pub enum News {
    Read {
        sound: Arc<Sound>,
        /// The same at the speakers' rate.
        played: Arc<Sound>,
        rate: u32,
        picture: Vec<Column>,
        loudness: Option<f32>,
        /// If it was asked for. `None` inside if the song is silent.
        tone: Option<Option<Box<[f32; BANDS]>>>,
    },
    /// The new loudness, as soon as it is known.
    WorkedOut {
        aim: Aim,
        song: Box<Song>,
        finished: Finished,
    },
    /// What the finished song looks like, and what the effects did to it.
    Drawn {
        picture: Vec<Column>,
        held: Vec<f32>,
        /// The furthest that the compressor turned it down, in dB.
        evens: f32,
    },
    Unreadable(Unreadable),
    /// The job is over, whether it was done or stopped. Always the last.
    Over,
}

pub struct Event {
    pub ticket: u64,
    pub news: News,
}

pub struct Worker {
    jobs: Sender<Job>,
    events: Receiver<Event>,
    /// The ticket of the job that is wanted. Others stop.
    wanted: Arc<AtomicU64>,
}

impl Worker {
    /// Calls `wake` when there is news.
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, received) = channel::<Job>();
        let (send, events) = channel();
        let wanted = Arc::new(AtomicU64::new(0));
        let current = Arc::clone(&wanted);
        // If it cannot start, nothing is ever read, and the window says "Reading".
        let _ = thread::Builder::new()
            .name("fq-mastering-worker".into())
            .spawn(move || {
                for job in received {
                    let ticket = job.ticket;
                    let mut carry_on = |_| current.load(Ordering::Relaxed) == ticket;
                    let mut tell = |news| {
                        // This only fails when the app is closing.
                        let _ = send.send(Event { ticket, news });
                        wake();
                    };
                    run(job, &mut carry_on, &mut tell);
                    tell(News::Over);
                }
            });
        Self {
            jobs,
            events,
            wanted,
        }
    }

    pub fn start(&self, job: Job) {
        self.wanted.store(job.ticket, Ordering::Relaxed);
        let _ = self.jobs.send(job);
    }

    /// Stops the job that runs.
    pub fn stop(&self) {
        self.wanted.store(0, Ordering::Relaxed);
    }

    pub fn next(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

/// Does a job. It stops without a word as soon as `carry_on` returns false.
fn run(job: Job, carry_on: &mut dyn FnMut(f32) -> bool, tell: &mut dyn FnMut(News)) {
    let sound = match job.sound.clone() {
        Some((sound, _)) => sound,
        None => {
            let Some(sound) = read(&job, carry_on, tell) else {
                return;
            };
            sound
        }
    };
    let Some(aim) = job.aim else { return };
    let mix = [&sound.left[..], &sound.right];
    let last_time = job.last_time.as_ref();
    let Some(finished) = finish_from(&job.song, aim, mix, RATE, last_time, carry_on) else {
        return;
    };
    tell(News::WorkedOut {
        aim,
        song: Box::new(job.song.clone()),
        finished,
    });
    let Some((picture, held, evens)) =
        sound::finished_picture(&job.song, &finished, &sound, carry_on)
    else {
        return;
    };
    tell(News::Drawn {
        picture,
        held,
        evens,
    });
}

/// Reads the song, and says what it is like. `None` if it cannot be read, or was stopped.
fn read(
    job: &Job,
    carry_on: &mut dyn FnMut(f32) -> bool,
    tell: &mut dyn FnMut(News),
) -> Option<Arc<Sound>> {
    let read = match &job.song.from {
        Source::File(path) => sound::load(path, carry_on),
        Source::Echea { .. } => Some(Err(Unreadable::Because(
            "This version can't open songs from Echea yet.".into(),
        ))),
    };
    let sound = match read? {
        Err(why) => {
            tell(News::Unreadable(why));
            return None;
        }
        Ok(sound) => Arc::new(sound),
    };
    let played = if job.device_rate == RATE {
        Arc::clone(&sound)
    } else {
        Arc::new(sound::at_rate(&sound, job.device_rate, carry_on)?)
    };
    tell(News::Read {
        sound: Arc::clone(&sound),
        played,
        rate: job.device_rate,
        picture: sound::picture(&sound),
        loudness: sound::loudness(&sound),
        tone: job
            .tone
            .then(|| average_tone([&sound.left, &sound.right], RATE).map(Box::new)),
    });
    Some(sound)
}

/// The file that a song comes from, if it comes from one.
pub fn file(song: &Song) -> Option<&PathBuf> {
    match &song.from {
        Source::File(path) => Some(path),
        Source::Echea { .. } => None,
    }
}
