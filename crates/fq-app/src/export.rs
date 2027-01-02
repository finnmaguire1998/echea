//! Writes the song as a sound file while the app carries on.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use fq_compiler::{Sounds, bounce, render_to_end};
use fq_dsp::loudness::{Loudness, PeakFinder};
use fq_format::{Media, wav};
use fq_model::{Song, SoundFile};

use crate::sound::instrument;

/// Whatever the sound device uses, so that a file never depends on it.
const SAMPLE_RATE: u32 = 48_000;

/// How loud a written file is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// In LUFS, of the whole sound.
    pub loudness: f32,
    /// The highest point, between the samples too, in dB, where 0 is full level.
    pub peak: f32,
}

#[cfg(test)]
thread_local! {
    /// While a test sets this, an export that it starts waits until it is released or
    /// cancelled, so that it cannot end before the test has looked at it.
    pub static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How an export ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    Done {
        /// How long the sound lasts.
        length: Duration,
        /// `None` if the sound is too short or too quiet to measure.
        level: Option<Level>,
    },
    Cancelled,
    /// The song makes no sound, so there is no file.
    Silent,
    /// A file with this name appeared after the user chose it.
    NameTaken,
    /// Why, in words for the user.
    Failed(String),
    /// A render for bouncing or freezing is in the song's sounds, and starts at this tick.
    Made {
        sound: SoundFile,
        start: i64,
    },
}

/// An export on its own thread. Dropping it cancels it and waits for the thread.
pub struct Export {
    place: PathBuf,
    shared: Arc<Shared>,
    /// `None` once the result has been taken.
    thread: Option<JoinHandle<Ended>>,
}

#[derive(Default)]
struct Shared {
    percent: AtomicU8,
    cancelled: AtomicBool,
    #[cfg(test)]
    held: AtomicBool,
}

impl Shared {
    /// Notes how much is done, from 0 to 1. Returns whether to carry on.
    fn carry_on(&self, share: f32) -> bool {
        // Relaxed: nothing else depends on these.
        self.percent
            .fetch_max((share * 100.0) as u8, Ordering::Relaxed);
        !self.cancelled.load(Ordering::Relaxed)
    }
}

impl Export {
    /// `song` is a copy, so later edits do not change the file. A file that is at `place`
    /// now is replaced, because the system's window has asked about it. A track whose sound
    /// is not in `sounds` is silent.
    pub fn start(song: Song, sounds: Sounds, place: PathBuf) -> io::Result<Self> {
        let replace = exists(&place);
        let chosen = place.clone();
        let mut export = Self::run(move |shared| {
            let mut carry_on = |share| shared.carry_on(share);
            export(&song, &sounds, &place, replace, &mut carry_on)
        })?;
        export.place = chosen;
        Ok(export)
    }

    /// Renders part of the song into its sounds, as the file of `name`. `song` is a copy.
    pub fn render(
        song: Song,
        sounds: Sounds,
        part: fq_compiler::Part,
        media: Media,
        name: String,
    ) -> io::Result<Self> {
        Self::run(move |shared| {
            let mut carry_on = |share| shared.carry_on(share);
            render(&song, &sounds, &part, &media, name, &mut carry_on)
        })
    }

    /// Where the file goes.
    pub fn place(&self) -> &Path {
        &self.place
    }

    fn run(work: impl FnOnce(&Shared) -> Ended + Send + 'static) -> io::Result<Self> {
        let shared = Arc::<Shared>::default();
        #[cfg(test)]
        shared.held.store(HELD.get(), Ordering::Relaxed);
        let theirs = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("fq-export".into())
            .spawn(move || {
                #[cfg(test)]
                while theirs.held.load(Ordering::Relaxed)
                    && !theirs.cancelled.load(Ordering::Relaxed)
                {
                    thread::sleep(Duration::from_millis(1));
                }
                work(&theirs)
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
            place: PathBuf::new(),
        })
    }

    /// From 0 to 100.
    pub fn percent(&self) -> u8 {
        self.shared.percent.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub fn release(&self) {
        self.shared.held.store(false, Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }

    /// `None` until it ends. Then how it ended, once.
    pub fn take_result(&mut self) -> Option<Ended> {
        let thread = self.thread.take_if(|thread| thread.is_finished())?;
        let fault = |_| Ended::Failed("Echea has a fault. Please try again.".into());
        Some(thread.join().unwrap_or_else(fault))
    }
}

impl Drop for Export {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            // A fault no longer matters.
            let _ = thread.join();
        }
    }
}

/// Whether anything has this name, even a link that leads nowhere.
pub fn exists(place: &Path) -> bool {
    place.symlink_metadata().is_ok()
}

fn export(
    song: &Song,
    sounds: &Sounds,
    place: &Path,
    replace: bool,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Ended {
    let (left, right) = match render_to_end(song, sounds, instrument, SAMPLE_RATE, carry_on) {
        Ok(Some(sound)) => sound,
        Ok(None) => return Ended::Cancelled,
        Err(error) => return Ended::Failed(format!("It could not be played: {error}.")),
    };
    if left.iter().chain(&right).all(|sample| *sample == 0.0) {
        return Ended::Silent;
    }
    let result = write(&left, &right, place, replace, carry_on);
    result.unwrap_or_else(|error| Ended::Failed(format!("The file could not be written: {error}.")))
}

fn render(
    song: &Song,
    sounds: &Sounds,
    part: &fq_compiler::Part,
    media: &Media,
    name: String,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Ended {
    let bounced = match bounce(song, sounds, instrument, SAMPLE_RATE, part, carry_on) {
        Ok(Some(bounced)) => bounced,
        // No clips, or told to stop.
        Ok(None) if carry_on(1.0) => return Ended::Silent,
        Ok(None) => return Ended::Cancelled,
        Err(error) => return Ended::Failed(format!("It could not be played: {error}.")),
    };
    let samples = || bounced.left.iter().chain(&bounced.right);
    if samples().all(|sample| *sample == 0.0) {
        return Ended::Silent;
    }
    let frames = bounced.left.len() as u64;
    if frames > Song::LONGEST_SOUND {
        return Ended::Failed("It is longer than ten minutes, which is too long.".into());
    }
    // What is beyond full level is kept as it is, in a file with decimals.
    let mut bytes = Vec::new();
    let written = if samples().any(|sample| sample.abs() > 1.0) {
        wav::write_decimals(&mut bytes, SAMPLE_RATE, &bounced.left, Some(&bounced.right))
    } else {
        wav::write_stereo(&mut bytes, SAMPLE_RATE, &bounced.left, &bounced.right)
    };
    let file = written.and_then(|()| media.add(&bytes, "wav"));
    match file {
        Ok(file) => Ended::Made {
            sound: SoundFile {
                file,
                name,
                sample_rate: SAMPLE_RATE,
                frames,
            },
            start: bounced.start,
        },
        Err(error) => Ended::Failed(format!("The sound could not be kept: {error}.")),
    }
}

/// Writes a small file, such that one with the chosen name is always whole. A file that is
/// there is replaced, because the system's window has asked about it.
pub fn write_whole(place: &Path, bytes: &[u8]) -> io::Result<()> {
    let (part, mut file) = Part::new(place)?;
    file.write_all(bytes)?;
    flushed(file.sync_all())?;
    // Closed before it is renamed, which Windows requires.
    drop(file);
    part.rename(place)
}

/// Writes beside the chosen place first, so that a file with the chosen name is always whole.
fn write(
    left: &[f32],
    right: &[f32],
    place: &Path,
    replace: bool,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> io::Result<Ended> {
    let (part, file) = Part::new(place)?;
    let mut file = BufWriter::new(file);
    wav::write_stereo(&mut file, SAMPLE_RATE, left, right)?;
    // Closed before it is renamed, which Windows requires.
    flushed(file.into_inner()?.sync_all())?;
    let level = measure(left, right);
    if !carry_on(1.0) {
        return Ok(Ended::Cancelled);
    }
    if !replace && exists(place) {
        return Ok(Ended::NameTaken);
    }
    part.rename(place)?;
    let seconds = left.len() as f64 / f64::from(SAMPLE_RATE);
    let length = Duration::from_secs_f64(seconds);
    Ok(Ended::Done { length, level })
}

/// How loud the sound is as the file holds it, with what is beyond full level limited to it.
fn measure(left: &[f32], right: &[f32]) -> Option<Level> {
    /// How many samples are looked at in one go.
    const BLOCK: usize = 4_096;
    let mut loudness = Loudness::new(SAMPLE_RATE as f32);
    let mut peaks = PeakFinder::new();
    let mut highest = 0.0f32;
    let mut held = [[0.0f32; BLOCK]; 2];
    for (left, right) in left.chunks(BLOCK).zip(right.chunks(BLOCK)) {
        let [held_left, held_right] = &mut held;
        for (held, sound) in [(&mut *held_left, left), (&mut *held_right, right)] {
            for (held, sample) in held.iter_mut().zip(sound) {
                *held = sample.clamp(-1.0, 1.0);
            }
        }
        let (left, right) = (&held_left[..left.len()], &held_right[..right.len()]);
        loudness.add(left, right);
        for (&left, &right) in left.iter().zip(right) {
            highest = highest.max(peaks.next(left, right));
        }
    }
    // A peak is reported late, so silence brings out the last ones.
    for _ in 0..2 * PeakFinder::DELAY {
        highest = highest.max(peaks.next(0.0, 0.0));
    }
    loudness.whole().map(|loudness| Level {
        loudness,
        peak: 20.0 * highest.log10(),
    })
}

/// Some drives, such as shared folders, cannot promise that a file has reached the disk. The
/// file is whole all the same, so only other errors count.
fn flushed(result: io::Result<()>) -> io::Result<()> {
    // What macOS says for some of them: this kind of drive does not know the request.
    const NOT_KNOWN: i32 = 25;
    result.or_else(|error| {
        let not_known = cfg!(target_os = "macos") && error.raw_os_error() == Some(NOT_KNOWN);
        if not_known || error.kind() == io::ErrorKind::Unsupported {
            Ok(())
        } else {
            Err(error)
        }
    })
}

/// An unfinished file. Dropping this removes it.
struct Part(PathBuf);

impl Part {
    fn new(place: &Path) -> io::Result<(Self, File)> {
        let mut name = OsString::from(".");
        name.push(place.file_name().unwrap_or_default());
        name.push(format!(".{}.part", std::process::id()));
        let path = place.with_file_name(name);
        // Never someone else's file.
        let file = File::create_new(&path)?;
        Ok((Self(path), file))
    }

    fn rename(self, place: &Path) -> io::Result<()> {
        // Afterwards there is nothing left for `drop` to remove.
        fs::rename(&self.0, place)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use fq_devices::synth::Synth;
    use std::time::Instant;

    use fq_model::{ClipId, Command, Note, Track};
    use fq_time::{TICKS_PER_SIXTEENTH, Tempo};

    use super::*;

    /// A new folder that is deleted at the end of the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("fq-export-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        /// Everything in it, with its contents.
        fn files(&self) -> Vec<(OsString, Vec<u8>)> {
            let entries = fs::read_dir(&self.0).unwrap().map(Result::unwrap);
            let mut files: Vec<_> = entries
                .map(|entry| (entry.file_name(), fs::read(entry.path()).unwrap()))
                .collect();
            files.sort();
            files
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// As fast as possible, so that the tests are too.
    fn song() -> Song {
        let mut song = Song::default();
        let tempo = Tempo::new(300.0).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
        let note = Note {
            pitch: 60,
            start: 0,
            length: 4 * TICKS_PER_SIXTEENTH,
            velocity: 100,
        };
        let add = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
        song.apply(add).unwrap();
        song
    }

    fn wait(export: &mut Export) -> Ended {
        let started = Instant::now();
        loop {
            if let Some(ended) = export.take_result() {
                return ended;
            }
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_file_holds_the_song_once() {
        let folder = Folder::new("whole");
        let place = folder.0.join("Tune.wav");
        let mut export = Export::start(song(), Sounds::default(), place.clone()).unwrap();
        let Ended::Done { length, level } = wait(&mut export) else {
            panic!("it did not work");
        };
        assert_eq!((export.percent(), export.take_result()), (100, None));
        // Two bars at 300 beats per minute, and the end.
        assert!((1.6..3.2).contains(&length.as_secs_f64()), "{length:?}");

        let synth = |_, _: &Track| Box::new(Synth::new()) as _;
        let frames = SAMPLE_RATE as usize * 16 / 10;
        let heard = fq_compiler::render_offline(
            &song(),
            &Sounds::default(),
            0,
            synth,
            SAMPLE_RATE,
            256,
            frames,
        );
        let (left, right) = heard.unwrap();
        let mut expected = Vec::new();
        wav::write_stereo(&mut expected, SAMPLE_RATE, &left, &right).unwrap();
        let file = fs::read(&place).unwrap();
        assert!(file[44..expected.len()] == expected[44..]);
        let bytes = (length.as_secs_f64() * f64::from(SAMPLE_RATE)).round() as usize * 6;
        assert_eq!(file.len(), 44 + bytes);
        assert_eq!(folder.files().len(), 1);

        // The window asked about this one, so it is replaced.
        fs::write(&place, "old").unwrap();
        let mut export = Export::start(song(), Sounds::default(), place.clone()).unwrap();
        assert_eq!(wait(&mut export), Ended::Done { length, level });
        assert!(fs::read(&place).unwrap() == file, "two exports differ");
    }

    /// The samples of a 24-bit stereo file, as someone else would read them.
    fn sides(file: &[u8]) -> [Vec<f32>; 2] {
        let sample = |bytes: &[u8]| {
            let number = i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8;
            number as f32 / 8_388_607.0
        };
        [0, 3].map(|at| {
            let (frames, _) = file[44..].as_chunks::<6>();
            frames.iter().map(|frame| sample(&frame[at..])).collect()
        })
    }

    #[test]
    fn the_level_is_that_of_the_written_file() {
        let folder = Folder::new("level");
        let place = folder.0.join("Tune.wav");
        // The right side is beyond what a file can hold, which is what counts.
        let frames = 2 * SAMPLE_RATE as usize;
        let tone = |height: f32| -> Vec<f32> {
            let turn = std::f32::consts::TAU / 48.0;
            (0..frames)
                .map(|i| height * (turn * i as f32).sin())
                .collect()
        };
        let (left, right) = (tone(0.25), tone(3.0));
        let ended = write(&left, &right, &place, false, &mut |_| true).unwrap();
        let Ended::Done {
            level: Some(level), ..
        } = ended
        else {
            panic!("{ended:?}");
        };
        let [left, right] = sides(&fs::read(&place).unwrap());
        let mut loudness = Loudness::new(SAMPLE_RATE as f32);
        loudness.add(&left, &right);
        let expected = loudness.whole().unwrap();
        assert!(
            (level.loudness - expected).abs() <= 0.1,
            "{level:?}, {expected}"
        );
        // The limited side has its highest point at full level, or just above it.
        assert!((0.0..2.5).contains(&level.peak), "{level:?}");
    }

    #[test]
    fn a_peak_at_the_very_end_is_found() {
        let mut left = vec![0.0; SAMPLE_RATE as usize];
        let tone = |i: usize| 0.1 * (i as f32 * 0.13).sin();
        left.iter_mut().enumerate().for_each(|(i, s)| *s = tone(i));
        *left.last_mut().unwrap() = 0.5;
        let level = measure(&left, &left).unwrap();
        assert!((-6.1..-5.5).contains(&level.peak), "{level:?}");
    }

    #[test]
    fn a_short_or_faint_sound_has_no_level() {
        let short = vec![0.5; SAMPLE_RATE as usize / 5];
        assert_eq!(measure(&short, &short), None);
        let faint = vec![1e-6; SAMPLE_RATE as usize];
        assert_eq!(measure(&faint, &faint), None);
    }

    #[test]
    fn cancelling_changes_nothing() {
        let folder = Folder::new("cancel");
        let place = folder.0.join("Tune.wav");
        let mut checks = 0;
        let count = &mut |_| {
            checks += 1;
            true
        };
        assert!(matches!(
            export(&song(), &Sounds::default(), &place, false, count),
            Ended::Done { .. }
        ));
        for old in [None, Some("old")] {
            fs::remove_file(&place).unwrap();
            if let Some(old) = old {
                fs::write(&place, old).unwrap();
            }
            let before = folder.files();
            // The last check is just before the file gets its name.
            for stop_at in [1, checks / 2, checks] {
                let mut now = 0;
                let mut parts = 0;
                let carry_on = &mut |_| {
                    now += 1;
                    parts = folder.files().len() - before.len();
                    now != stop_at
                };
                let ended = export(&song(), &Sounds::default(), &place, old.is_some(), carry_on);
                assert_eq!(ended, Ended::Cancelled);
                assert_eq!(parts, usize::from(stop_at == checks));
                assert_eq!(folder.files(), before);
            }
            fs::write(&place, "").unwrap();
        }
    }

    #[test]
    fn dropping_it_cancels_it() {
        let folder = Folder::new("drop");
        let export = Export::start(song(), Sounds::default(), folder.0.join("Tune.wav")).unwrap();
        drop(export);
        assert_eq!(folder.files(), []);
        let mut export =
            Export::start(song(), Sounds::default(), folder.0.join("Tune.wav")).unwrap();
        export.cancel();
        assert_eq!(wait(&mut export), Ended::Cancelled);
        assert_eq!(folder.files(), []);
    }

    #[test]
    fn a_file_that_appears_meanwhile_is_kept() {
        let folder = Folder::new("appears");
        let place = folder.0.join("Tune.wav");
        let appear = &mut |_| {
            fs::write(&place, "theirs").unwrap();
            true
        };
        let ended = export(&song(), &Sounds::default(), &place, false, appear);
        assert_eq!(ended, Ended::NameTaken);
        assert_eq!(folder.files(), [("Tune.wav".into(), b"theirs".into())]);
    }

    #[test]
    fn failures_are_explained_and_leave_nothing_behind() {
        let folder = Folder::new("fail");
        // There is no such folder.
        let place = folder.0.join("Gone/Tune.wav");
        let mut failed = Export::start(song(), Sounds::default(), place).unwrap();
        let Ended::Failed(why) = wait(&mut failed) else {
            panic!("it worked");
        };
        assert!(why.starts_with("The file could not be written: "), "{why}");
        // The sound is ready, but a folder is in its place.
        let place = folder.0.join("Tune.wav");
        fs::create_dir(&place).unwrap();
        fs::write(place.join("inside"), "").unwrap();
        let ended = export(&song(), &Sounds::default(), &place, true, &mut |_| true);
        assert!(matches!(ended, Ended::Failed(_)), "{ended:?}");
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 1);
        assert!(place.join("inside").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_written_to_is_explained() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("locked");
        let allow = |mode| {
            fs::set_permissions(&folder.0, fs::Permissions::from_mode(mode)).unwrap();
        };
        allow(0o500);
        // The system's administrator may write anywhere.
        let refused = File::create(folder.0.join("test")).is_err();
        let ended = export(
            &song(),
            &Sounds::default(),
            &folder.0.join("Tune.wav"),
            false,
            &mut |_| true,
        );
        allow(0o700);
        if refused {
            assert!(matches!(ended, Ended::Failed(_)), "{ended:?}");
            assert_eq!(folder.files(), []);
        }
    }

    #[test]
    fn a_drive_that_cannot_flush_is_no_failure() {
        assert!(flushed(Ok(())).is_ok());
        assert!(flushed(Err(io::ErrorKind::Unsupported.into())).is_ok());
        assert!(flushed(Err(io::ErrorKind::StorageFull.into())).is_err());
        #[cfg(target_os = "macos")]
        for (number, fine) in [(45, true), (25, true), (5, false), (28, false)] {
            let result = flushed(Err(io::Error::from_raw_os_error(number)));
            assert_eq!(result.is_ok(), fine, "{number}");
        }
    }

    #[test]
    fn a_silent_song_makes_no_file() {
        let folder = Folder::new("silent");
        let mut silent = Song::default();
        let tempo = Command::SetTempo(Tempo::new(300.0).unwrap());
        silent.apply(tempo).unwrap();
        let mut export =
            Export::start(silent, Sounds::default(), folder.0.join("Tune.wav")).unwrap();
        assert_eq!(wait(&mut export), Ended::Silent);
        assert_eq!(folder.files(), []);
    }

    /// Run it with `cargo test --release -p fq-app -- --ignored --nocapture export_takes`.
    #[test]
    #[ignore = "a measurement, which needs a release build"]
    fn how_long_an_export_takes() {
        let folder = Folder::new("speed");
        for notes in [1, 16] {
            let mut song = Song::default();
            for i in 0..notes {
                let note = Note {
                    pitch: 40 + 2 * i,
                    start: 0,
                    length: song.loop_length(),
                    velocity: 100,
                };
                let add = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
                song.apply(add).unwrap();
            }
            let mut times: Vec<_> = (0..10)
                .map(|i| {
                    let place = folder.0.join(format!("{notes}-{i}.wav"));
                    let started = Instant::now();
                    let ended = export(&song, &Sounds::default(), &place, false, &mut |_| true);
                    assert!(matches!(ended, Ended::Done { .. }), "{ended:?}");
                    started.elapsed()
                })
                .collect();
            times.sort();
            let (best, middle, worst) = (times[0], (times[4] + times[5]) / 2, times[9]);
            println!("{notes} notes: best {best:?}, middle {middle:?}, worst {worst:?}");
        }
    }

    /// What measuring adds to an export of a 5-minute song. Run it with
    /// `cargo test --release -p fq-app -- --ignored --nocapture measuring_takes`.
    #[test]
    #[ignore = "a measurement, which needs a release build"]
    fn how_long_measuring_takes() {
        let frames = 5 * 60 * SAMPLE_RATE as usize;
        let sound: Vec<f32> = (0..frames).map(|i| 0.5 * (i as f32 * 0.13).sin()).collect();
        for _ in 0..5 {
            let started = Instant::now();
            let level = std::hint::black_box(measure(&sound, &sound));
            println!("{:?}", started.elapsed());
            assert!(level.is_some());
        }
    }

    #[test]
    fn a_fault_counts_as_a_failure() {
        let mut export = Export::run(|_| panic!("on purpose")).unwrap();
        assert!(matches!(wait(&mut export), Ended::Failed(_)));
        assert_eq!(export.take_result(), None);
    }
}
