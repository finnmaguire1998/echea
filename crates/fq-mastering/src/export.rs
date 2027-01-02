//! Writes the finished songs of a release as sound files, on a thread of its own, while the
//! window carries on. It works from a copy of the release, so later changes do not count.

use std::{
    fs,
    io::{self, BufWriter},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
};

use fq_format::{
    handover::Held,
    wav,
    whole::{Part, flushed},
};
use fq_master::{Aim, Finished, Song, finish, render};

use crate::sound::{self, RATE, Unreadable};

/// The longest that the name of a song's file or folder is, in bytes. The system allows 255,
/// and an unfinished file has a little more around its name.
const MOST_NAME: usize = 200;

/// One song to write.
pub struct Wanted {
    pub song: Song,
    /// Where its mix is, if it can be found.
    pub from: Option<PathBuf>,
    /// Keeps a mix from Echea in place until it has been read.
    pub _held: Option<Held>,
    /// How it came out in the window, if that is still how it is set.
    pub finished: Option<Finished>,
    /// Its place in the list, from 0, which its number comes from.
    pub place: usize,
}

/// A release, as it was when Export was pressed.
pub struct Request {
    /// The folder that the release's folder goes into.
    pub inside: PathBuf,
    pub name: String,
    pub aim: Aim,
    /// How many songs the release has, which decides how wide the numbers are.
    pub count: usize,
    pub songs: Vec<Wanted>,
}

/// How an export ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    /// The folder, if any file was written to it.
    pub folder: Option<PathBuf>,
    pub written: usize,
    /// The names of songs that are not within 0.2 LU of their aim.
    pub missed: Vec<String>,
    /// The names of songs whose file could not be found or read.
    pub unread: Vec<String>,
    pub cancelled: bool,
    /// Why it stopped, in words for the user.
    pub failed: Option<String>,
}

impl Ended {
    fn new() -> Self {
        Self {
            folder: None,
            written: 0,
            missed: Vec::new(),
            unread: Vec::new(),
            cancelled: false,
            failed: None,
        }
    }

    /// For the status line.
    pub fn words(&self) -> String {
        let songs = match self.written {
            1 => "1 song".to_owned(),
            n => format!("{n} songs"),
        };
        if let Some(why) = &self.failed {
            return format!("Couldn't export: {why}");
        }
        if self.cancelled {
            return if self.written == 0 {
                "Export cancelled.".into()
            } else {
                format!("Export cancelled after {songs}.")
            };
        }
        let mut words = format!("Exported {songs}.");
        if let Some(name) = self.unread.first() {
            words.push_str(&format!(" “{name}” couldn't be read, so it was left out."));
        }
        match self.missed.as_slice() {
            [] if self.written == 1 => words.push_str(" It is within 0.2 LU of its aim."),
            [] if self.written > 1 => words.push_str(" All are within 0.2 LU of their aim."),
            [] => {}
            [name, ..] => {
                words.push_str(&format!(" “{name}” is not within 0.2 LU of its aim."));
            }
        }
        words
    }
}

#[derive(Default)]
struct Shared {
    percent: AtomicU8,
    cancelled: AtomicBool,
}

impl Shared {
    fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// An export that runs. Dropping it cancels it and waits for its thread.
pub struct Export {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Ended>>,
}

impl Export {
    pub fn start(request: Request) -> io::Result<Self> {
        let shared = Arc::<Shared>::default();
        let theirs = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("fq-mastering-export".into())
            .spawn(move || run(&request, &theirs))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// From 0 to 100.
    pub fn percent(&self) -> u8 {
        self.shared.percent.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Relaxed);
    }

    /// `None` until it ends. Then how it ended, once.
    pub fn take_result(&mut self) -> Option<Ended> {
        let thread = self.thread.take_if(|thread| thread.is_finished())?;
        Some(thread.join().unwrap_or_else(|_| {
            let mut ended = Ended::new();
            ended.failed = Some("The app has a fault. Please try again.".into());
            ended
        }))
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

fn run(request: &Request, shared: &Shared) -> Ended {
    let mut ended = Ended::new();
    let mut folder = None;
    let width = if request.count >= 10 { 2 } else { 1 };
    for (done, wanted) in request.songs.iter().enumerate() {
        let total = request.songs.len();
        let carry_on = |share: f32| {
            let all = (done as f32 + share) / total as f32;
            shared
                .percent
                .fetch_max((all * 100.0) as u8, Ordering::Relaxed);
            !shared.cancelled()
        };
        if !carry_on(0.0) {
            ended.cancelled = true;
            break;
        }
        let sound = match &wanted.from {
            Some(path) => sound::load(path, &mut |share| carry_on(share * 0.2)),
            None => Some(Err(Unreadable::Missing)),
        };
        let sound = match sound {
            None => {
                ended.cancelled = true;
                break;
            }
            Some(Err(_)) => {
                ended.unread.push(wanted.song.name.clone());
                continue;
            }
            Some(Ok(sound)) => sound,
        };
        let mix = [&sound.left[..], &sound.right];
        let finished = wanted.finished.or_else(|| {
            let mut carry_on = |share: f32| carry_on(0.2 + share * 0.5);
            finish(&wanted.song, request.aim, mix, RATE, &mut carry_on)
        });
        let rendered = finished.and_then(|finished| {
            let mut carry_on = |share: f32| carry_on(0.7 + share * 0.2);
            let sound = render(&wanted.song, &finished, mix, RATE, &mut carry_on)?;
            Some((finished, sound))
        });
        let Some((finished, [left, right])) = rendered else {
            ended.cancelled = true;
            break;
        };
        // Made only once there is something to put in it.
        if folder.is_none() {
            match new_folder(&request.inside, &request.name) {
                Ok(new) => folder = Some(new),
                Err(error) => {
                    ended.failed = Some(format!("The folder could not be made: {error}."));
                    break;
                }
            }
        }
        let inside = folder.as_deref().unwrap_or(&request.inside);
        let name = file_name(wanted.place + 1, width, &wanted.song.name);
        let place = inside.join(name);
        match write(&left, &right, &place, &mut || !shared.cancelled()) {
            Ok(true) => {
                ended.written += 1;
                ended.folder.clone_from(&folder);
                if !finished.reached {
                    ended.missed.push(wanted.song.name.clone());
                }
            }
            Ok(false) => {
                ended.cancelled = true;
                break;
            }
            Err(error) => {
                ended.failed = Some(format!("A file could not be written: {error}."));
                break;
            }
        }
    }
    // Nothing was put in it.
    if let Some(folder) = folder.filter(|_| ended.written == 0) {
        let _ = fs::remove_dir(folder);
    }
    ended
}

/// Writes beside the final name first, so that a file with that name is always whole.
/// `Ok(false)` if it was cancelled before it got its name.
fn write(
    left: &[f32],
    right: &[f32],
    place: &Path,
    carry_on: &mut dyn FnMut() -> bool,
) -> io::Result<bool> {
    let (part, file) = Part::new(place)?;
    let mut file = BufWriter::new(file);
    wav::write_stereo(&mut file, RATE, left, right)?;
    flushed(file.into_inner()?.sync_all())?;
    if !carry_on() {
        return Ok(false);
    }
    part.rename(place)?;
    Ok(true)
}

/// A new folder of this name, or with a number after it if that is taken.
fn new_folder(inside: &Path, name: &str) -> io::Result<PathBuf> {
    let name = clean(name, "Release");
    for number in 1..1_000 {
        let folder = match number {
            1 => inside.join(&name),
            n => inside.join(format!("{name} {n}")),
        };
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("there are too many folders of this name"))
}

/// Such as "01 Low tide.wav".
fn file_name(number: usize, width: usize, song: &str) -> String {
    format!("{number:0width$} {}.wav", clean(song, "Song"))
}

/// A name that a file can have: characters that it cannot have become a dash, and it is not
/// too long. A name that is only dots or spaces is `usual`.
fn clean(name: &str, usual: &str) -> String {
    let mut clean: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    while clean.len() > MOST_NAME {
        clean.pop();
    }
    let clean = clean.trim();
    if clean.chars().all(|c| c == '.') {
        usual.into()
    } else if let Some(rest) = clean.strip_prefix('.') {
        // A name that starts with a dot would be hidden.
        format!("-{rest}")
    } else {
        clean.into()
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Duration};

    use fq_dsp::loudness::{Loudness, PeakFinder};
    use fq_master::{LIMITER, Source};

    use super::*;
    use crate::testing::Folder;

    fn wanted(folder: &Folder, place: usize, name: &str) -> Wanted {
        let file = folder.song(&format!("in/{place}.wav"), 200.0 + 50.0 * place as f32, 0.3);
        Wanted {
            song: Song::new(place as u64 + 1, name, Source::File(file.clone())),
            from: Some(file),
            _held: None,
            finished: None,
            place,
        }
    }

    fn request(folder: &Folder, songs: Vec<Wanted>) -> Request {
        Request {
            inside: folder.path(),
            name: "Small hours".into(),
            aim: Aim::Balanced,
            count: songs.len(),
            songs,
        }
    }

    fn finished(request: Request) -> Ended {
        let mut export = Export::start(request).unwrap();
        for _ in 0..6_000 {
            if let Some(ended) = export.take_result() {
                return ended;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never ended");
    }

    /// Both sides of a 24-bit WAV file, as whole numbers.
    fn samples(file: &Path) -> [Vec<i32>; 2] {
        let bytes = fs::read(file).unwrap();
        let at = bytes.windows(4).position(|four| four == b"data").unwrap() + 8;
        let mut sides = [Vec::new(), Vec::new()];
        for (i, three) in bytes[at..].as_chunks::<3>().0.iter().enumerate() {
            let value = i32::from_le_bytes([0, three[0], three[1], three[2]]) >> 8;
            sides[i % 2].push(value);
        }
        sides
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn each_file_is_what_render_gives_and_is_as_loud_as_it_should_be() {
        let folder = Folder::new("export-same");
        let songs = vec![
            wanted(&folder, 0, "Paper lanterns"),
            wanted(&folder, 1, "Low tide"),
        ];
        let song = songs[0].song.clone();
        let mix = sound::load(songs[0].from.as_ref().unwrap(), &mut |_| true);
        let mix = mix.unwrap().unwrap();
        let ended = finished(request(&folder, songs));
        assert_eq!(ended.written, 2);
        assert_eq!(
            ended.words(),
            "Exported 2 songs. All are within 0.2 LU of their aim."
        );
        let out = ended.folder.unwrap();
        assert_eq!(out, folder.path().join("Small hours"));
        assert_eq!(names(&out), ["1 Paper lanterns.wav", "2 Low tide.wav"]);
        let sides = [&mix.left[..], &mix.right];
        let how = finish(&song, Aim::Balanced, sides, RATE, &mut |_| true).unwrap();
        let rendered = render(&song, &how, sides, RATE, &mut |_| true).unwrap();
        let read = samples(&out.join("1 Paper lanterns.wav"));
        let mut floats = [Vec::new(), Vec::new()];
        for side in 0..2 {
            assert_eq!(read[side].len(), rendered[side].len());
            for (stored, sample) in read[side].iter().zip(&rendered[side]) {
                let expected = (sample * 8_388_608.0).round() as i32;
                assert_eq!(*stored, expected.clamp(-8_388_608, 8_388_607));
            }
            floats[side] = read[side].iter().map(|s| *s as f32 / 8_388_608.0).collect();
        }
        let mut loudness = Loudness::new(RATE as f32);
        loudness.add(&floats[0], &floats[1]);
        let loudness = loudness.whole().unwrap();
        assert!(
            (loudness - how.loudness.unwrap()).abs() <= 0.1,
            "{loudness}"
        );
        let mut peaks = PeakFinder::new();
        let silence = [0.0; PeakFinder::DELAY];
        let left = floats[0].iter().chain(&silence);
        let highest = left
            .zip(floats[1].iter().chain(&silence))
            .map(|(l, r)| peaks.next(*l, *r))
            .fold(0.0, f32::max);
        let ceiling = song.effects[LIMITER].values[&fq_devices::limiter::CEILING.0];
        assert!(20.0 * highest.log10() <= ceiling + 0.001, "{highest}");
    }

    #[test]
    fn a_folder_that_is_there_is_left_and_the_new_one_gets_a_number() {
        let folder = Folder::new("export-twice");
        folder.write("Small hours/keep.txt", b"mine");
        let ended = finished(request(&folder, vec![wanted(&folder, 0, "Song")]));
        assert_eq!(ended.folder.unwrap(), folder.path().join("Small hours 2"));
        assert_eq!(names(&folder.path().join("Small hours")), ["keep.txt"]);
    }

    #[test]
    fn ten_songs_have_two_figures_and_two_of_one_name_both_come_out() {
        let folder = Folder::new("export-ten");
        let songs = (0..10)
            .map(|i| wanted(&folder, i, if i < 2 { "Same" } else { "Other" }))
            .collect();
        let ended = finished(request(&folder, songs));
        let names = names(&ended.folder.unwrap());
        assert_eq!(&names[..3], ["01 Same.wav", "02 Same.wav", "03 Other.wav"]);
        assert_eq!(names.len(), 10);
    }

    #[test]
    fn names_that_a_file_cannot_have_are_mended() {
        assert_eq!(file_name(1, 1, "A/B: C\u{1}"), "1 A-B- C-.wav");
        assert_eq!(file_name(3, 2, "   "), "03 Song.wav");
        assert_eq!(clean("..", "Release"), "Release");
        assert_eq!(clean(".hidden", "Release"), "-hidden");
        let long = file_name(1, 1, &"é".repeat(300));
        assert!(long.len() <= 255, "{}", long.len());
        let folder = Folder::new("export-long");
        let ended = finished(request(&folder, vec![wanted(&folder, 0, &"x".repeat(300))]));
        assert_eq!(ended.written, 1);
    }

    #[test]
    fn a_song_whose_file_has_gone_is_left_out_and_said() {
        let folder = Folder::new("export-gone");
        let mut gone = wanted(&folder, 0, "Gone");
        fs::remove_file(gone.from.as_ref().unwrap()).unwrap();
        gone.finished = None;
        let ended = finished(request(&folder, vec![gone, wanted(&folder, 1, "Here")]));
        assert_eq!(ended.written, 1);
        assert!(ended.words().contains("“Gone” couldn't be read"));
        assert_eq!(names(&ended.folder.unwrap()), ["2 Here.wav"]);
        // With nothing to write, no folder is made.
        let mut gone = wanted(&folder, 0, "Gone");
        gone.from = None;
        let mut only = request(&folder, vec![gone]);
        only.name = "Empty".into();
        assert_eq!(finished(only).folder, None);
        assert!(!folder.path().join("Empty").exists());
    }

    #[test]
    fn cancelling_and_a_fault_leave_no_half_written_file() {
        let folder = Folder::new("export-cancel");
        let sound = vec![0.1; 4_800];
        let place = folder.path().join("1 Song.wav");
        assert!(!write(&sound, &sound, &place, &mut || false).unwrap());
        assert_eq!(names(&folder.path()), Vec::<String>::new());
        // Something else has the name, so it cannot get it.
        fs::create_dir(&place).unwrap();
        assert!(write(&sound, &sound, &place, &mut || true).is_err());
        assert_eq!(names(&folder.path()), ["1 Song.wav"]);
        assert!(names(&place).is_empty());
        // Cancelled before it starts, nothing is made.
        let songs = vec![wanted(&folder, 0, "Song")];
        let shared = Shared::default();
        shared.cancelled.store(true, Ordering::Relaxed);
        let ended = run(&request(&folder, songs), &shared);
        assert!(ended.cancelled && ended.folder.is_none());
        assert_eq!(ended.words(), "Export cancelled.");
        assert!(!folder.path().join("Small hours").exists());
    }

    #[test]
    fn a_fault_says_why() {
        let folder = Folder::new("export-fault");
        let file = folder.write("not a folder", b"");
        let mut to = request(&folder, vec![wanted(&folder, 0, "Song")]);
        to.inside = file;
        let ended = finished(to);
        assert!(ended.words().starts_with("Couldn't export: "), "{ended:?}");
    }
}
