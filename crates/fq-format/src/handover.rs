//! How Echea and the mastering app hand songs to each other, through files in a folder that
//! both can read. It needs no server and no open connection.
//!
//! Each song that has been sent has a folder of its own, named by its id, with the mix and a
//! small file that names it. The mix is written under a new name first, and then the small
//! file is swapped in, so a mix that the small file names is always whole.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    safe_file, wav,
    whole::{Part, flushed, write_whole},
};

/// The sample rate of every mix.
pub const RATE: u32 = 48_000;
const MIX_FILE: &str = "mix.json";
/// Larger than this, a small file is not one of ours.
const LARGEST_SMALL_FILE: u64 = 64 * 1024;

/// The folder that the apps share. `data` is where the system keeps the apps' own data. This
/// is the only place that decides it.
pub fn folder(data: &Path) -> PathBuf {
    data.join("Echea Handover")
}

/// One of the two apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Echea,
    Mastering,
}

impl App {
    fn name(self) -> &'static str {
        match self {
            Self::Echea => "echea",
            Self::Mastering => "mastering",
        }
    }
}

/// What the small file beside a mix says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mix {
    /// The song's id, as [`crate::SongId`] writes it.
    pub id: String,
    /// The folder of the song in Echea.
    pub song: PathBuf,
    pub name: String,
    /// How long the mix is.
    pub frames: u64,
    /// When the song was saved, in thousandths of a second since 1970.
    pub saved: u64,
    /// The name of the sound file, in the same folder.
    pub file: String,
}

impl Mix {
    pub fn saved_at(&self) -> SystemTime {
        UNIX_EPOCH + std::time::Duration::from_millis(self.saved)
    }
}

/// Why there is no mix to use.
#[derive(Debug, PartialEq, Eq)]
pub enum Unusable {
    Missing,
    /// In words for the user.
    Refused(String),
}

/// A song that one app asks the other to open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub song: PathBuf,
    /// Where in the song the other app was.
    pub seconds: f64,
}

/// An id is 32 digits, which also means that it cannot lead out of the folder.
fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

fn is_mix_name(name: &str) -> bool {
    let number = name
        .strip_prefix("mix-")
        .and_then(|n| n.strip_suffix(".wav"));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Whether this song has been sent, and its mix not removed since.
pub fn sent(folder: &Path, id: &str) -> bool {
    is_id(id) && folder.join(id).join(MIX_FILE).symlink_metadata().is_ok()
}

/// Puts a new mix where the mastering app looks for it. `carry_on` is asked before the new
/// mix takes the old one's place, and `Ok(false)` means that it said no.
pub fn send(
    folder: &Path,
    id: &str,
    song: &Path,
    name: &str,
    [left, right]: [&[f32]; 2],
    carry_on: &mut dyn FnMut() -> bool,
) -> io::Result<bool> {
    if !is_id(id) {
        return Err(io::Error::other("the song has no id"));
    }
    let inside = folder.join(id);
    fs::create_dir_all(&inside)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let saved = now.map_or(0, |since| since.as_millis() as u64);
    // Never the name of a mix that is there, which may be being read.
    let mut number = saved;
    while crate::whole::exists(&inside.join(format!("mix-{number}.wav"))) {
        number += 1;
    }
    let file = format!("mix-{number}.wav");
    let place = inside.join(&file);
    let (part, sound) = Part::new(&place)?;
    let mut sound = BufWriter::new(sound);
    wav::write_decimals(&mut sound, RATE, left, Some(right))?;
    flushed(sound.into_inner()?.sync_all())?;
    if !carry_on() {
        return Ok(false);
    }
    part.rename(&place)?;
    let mix = Mix {
        id: id.into(),
        song: song.into(),
        name: name.into(),
        frames: left.len() as u64,
        saved,
        file,
    };
    let words = serde_json::to_vec(&mix).map_err(io::Error::other)?;
    if let Err(error) = write_whole(&inside.join(MIX_FILE), &words) {
        let _ = fs::remove_file(&place);
        return Err(error);
    }
    remove_files(&inside, Some(&mix.file));
    Ok(true)
}

/// A second name for a mix, so that it stays while it is read, whatever is saved meanwhile.
/// Dropping this removes the name.
pub struct Held(PathBuf);

impl Held {
    pub fn new(mix: &Path) -> io::Result<Self> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!(".hold-{}-{number}.wav", std::process::id());
        let place = mix.with_file_name(name);
        // Some drives have no second names, so there it is copied.
        if fs::hard_link(mix, &place).is_err() {
            fs::copy(mix, &place)?;
        }
        Ok(Self(place))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Removes the sound files of this folder, and unfinished files, except the one to keep.
fn remove_files(inside: &Path, keep: Option<&str>) {
    for entry in fs::read_dir(inside).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let old = is_mix_name(name) && Some(name) != keep;
        // What an app left behind when it stopped part way.
        let unfinished = name.starts_with(".mix") && name.ends_with(".part");
        // What was held by an app that stopped. One that runs lets go itself.
        let held = keep.is_none() && name.starts_with(".hold-");
        if old || unfinished || held {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Removes a song's mix, and nothing else.
pub fn remove(folder: &Path, id: &str) {
    if !is_id(id) {
        return;
    }
    let inside = folder.join(id);
    // A link would lead to someone else's files.
    if !inside.symlink_metadata().is_ok_and(|found| found.is_dir()) {
        return;
    }
    let _ = fs::remove_file(inside.join(MIX_FILE));
    remove_files(&inside, None);
    // Only if that emptied it.
    let _ = fs::remove_dir(inside);
}

fn small_file<T: for<'a> Deserialize<'a>>(place: &Path) -> Result<T, Unusable> {
    let refused = |why: &str| Unusable::Refused(why.into());
    let file =
        safe_file::open(OpenOptions::new().read(true), place).map_err(|error| {
            match error.kind() {
                io::ErrorKind::NotFound => Unusable::Missing,
                _ => Unusable::Refused(error.to_string()),
            }
        })?;
    let mut words = Vec::new();
    file.take(LARGEST_SMALL_FILE + 1)
        .read_to_end(&mut words)
        .map_err(|error| Unusable::Refused(error.to_string()))?;
    if words.len() as u64 > LARGEST_SMALL_FILE {
        return Err(refused("its description is too large"));
    }
    serde_json::from_slice(&words).map_err(|_| refused("its description is damaged"))
}

/// What is known about a song's mix, and where its sound file is.
pub fn read(folder: &Path, id: &str) -> Result<(Mix, PathBuf), Unusable> {
    if !is_id(id) {
        return Err(Unusable::Missing);
    }
    let inside = folder.join(id);
    let mix: Mix = small_file(&inside.join(MIX_FILE))?;
    if mix.id != id || !is_mix_name(&mix.file) {
        return Err(Unusable::Refused("its description is damaged".into()));
    }
    let place = inside.join(&mix.file);
    match place.symlink_metadata() {
        Ok(found) if found.is_file() => Ok((mix, place)),
        Ok(_) => Err(Unusable::Refused(
            "its sound is not an ordinary file".into(),
        )),
        Err(_) => Err(Unusable::Missing),
    }
}

fn request_file(folder: &Path, of: App) -> PathBuf {
    folder.join(format!("to-{}.json", of.name()))
}

/// Asks the app `of` to open a song. It reads the request when it next looks.
pub fn ask(folder: &Path, of: App, request: &Request) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let words = serde_json::to_vec(request).map_err(io::Error::other)?;
    write_whole(&request_file(folder, of), &words)
}

/// What the app `of` has been asked to open, once.
pub fn take(folder: &Path, of: App) -> Option<Request> {
    let place = request_file(folder, of);
    let request = small_file::<Request>(&place);
    if request != Err(Unusable::Missing) {
        let _ = fs::remove_file(&place);
    }
    request.ok().filter(|request| is_id(&request.id))
}

/// Held for as long as an app runs, so that the other can tell that it does.
pub struct Running(#[allow(dead_code)] File);

fn running_file(folder: &Path, app: App) -> PathBuf {
    folder.join(format!("{}.running", app.name()))
}

/// Says that this app is running, if no other copy of it has said so already.
pub fn running_now(folder: &Path, app: App) -> Option<Running> {
    fs::create_dir_all(folder).ok()?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    let mut file = safe_file::open(&mut options, &running_file(folder, app)).ok()?;
    file.try_lock().ok()?;
    file.set_len(0).ok()?;
    write!(file, "{}", std::process::id()).ok()?;
    file.flush().ok()?;
    Some(Running(file))
}

/// The process id of the running copy of this app.
pub fn who_runs(folder: &Path, app: App) -> Option<u32> {
    let mut options = OpenOptions::new();
    options.read(true);
    let mut file = safe_file::open(&mut options, &running_file(folder, app)).ok()?;
    match file.try_lock() {
        // Nobody holds it.
        Ok(()) => None,
        Err(TryLockError::WouldBlock) => {
            let mut words = String::new();
            (&mut file).take(20).read_to_string(&mut words).ok()?;
            words.parse().ok()
        }
        Err(TryLockError::Error(_)) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef";

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("fq-handover-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn send_one(folder: &Path, level: f32) -> io::Result<bool> {
        let side = [level, -level, 1.5];
        let song = Path::new("/songs/Low tide");
        send(folder, ID, song, "Low tide", [&side, &side], &mut || true)
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_mix_is_read_as_it_was_sent_and_a_newer_one_takes_its_place() {
        let folder = Folder::new("send");
        assert!(!sent(&folder.0, ID));

        send_one(&folder.0, 0.25).unwrap();
        let (first, place) = read(&folder.0, ID).unwrap();
        assert_eq!((first.name.as_str(), first.frames), ("Low tide", 3));
        let bytes = fs::read(&place).unwrap();
        // Above full level, and still whole.
        assert!(bytes.ends_with(&1.5_f32.to_le_bytes()));

        send_one(&folder.0, 0.5).unwrap();
        let (second, _) = read(&folder.0, ID).unwrap();

        assert_ne!(first.file, second.file);
        assert_eq!(names(&folder.0.join(ID)), [second.file.as_str(), MIX_FILE]);
        assert!(sent(&folder.0, ID));
    }

    #[test]
    fn a_mix_that_is_stopped_part_way_leaves_the_last_one() {
        let folder = Folder::new("stop");
        send_one(&folder.0, 0.25).unwrap();
        let before = read(&folder.0, ID).unwrap();

        let side = [0.5; 3];
        let done = send(
            &folder.0,
            ID,
            Path::new("/songs/Low tide"),
            "Low tide",
            [&side, &side],
            &mut || false,
        );

        assert!(!done.unwrap());
        assert_eq!(read(&folder.0, ID).unwrap(), before);
        assert_eq!(names(&folder.0.join(ID)).len(), 2);
    }

    #[test]
    fn damaged_large_and_linked_files_are_refused() {
        let folder = Folder::new("refused");
        send_one(&folder.0, 0.25).unwrap();
        let inside = folder.0.join(ID);
        let small = inside.join(MIX_FILE);
        let refused = || matches!(read(&folder.0, ID), Err(Unusable::Refused(_)));

        fs::write(&small, b"{ not").unwrap();
        assert!(refused());
        fs::write(&small, vec![b' '; LARGEST_SMALL_FILE as usize + 1]).unwrap();
        assert!(refused());
        let outside = r#"{"id":"0123456789abcdef0123456789abcdef","song":"/s","name":"s",
            "frames":1,"saved":1,"file":"../mix-1.wav"}"#;
        fs::write(&small, outside).unwrap();
        assert!(refused());

        #[cfg(unix)]
        {
            send_one(&folder.0, 0.25).unwrap();
            let (_, sound) = read(&folder.0, ID).unwrap();
            let elsewhere = folder.0.join("elsewhere.wav");
            fs::rename(&sound, &elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &sound).unwrap();
            assert!(refused());
        }
        assert_eq!(read(&folder.0, "../.."), Err(Unusable::Missing));
    }

    #[test]
    fn a_held_mix_stays_while_newer_ones_are_sent() {
        let folder = Folder::new("held");
        send_one(&folder.0, 0.25).unwrap();
        let (_, first) = read(&folder.0, ID).unwrap();
        let bytes = fs::read(&first).unwrap();

        let held = Held::new(&first).unwrap();
        send_one(&folder.0, 0.5).unwrap();

        assert_eq!(fs::read(held.path()).unwrap(), bytes);
        drop(held);
        assert_eq!(names(&folder.0.join(ID)).len(), 2);
    }

    #[test]
    fn removing_takes_the_mix_and_nothing_else() {
        let folder = Folder::new("remove");
        send_one(&folder.0, 0.25).unwrap();
        let mine = folder.0.join(ID).join("notes.txt");
        fs::write(&mine, b"mine").unwrap();

        remove(&folder.0, ID);

        assert_eq!(names(&folder.0.join(ID)), ["notes.txt"]);
        assert!(!sent(&folder.0, ID));
    }

    #[test]
    fn a_request_is_taken_once_and_only_by_the_app_it_is_for() {
        let folder = Folder::new("ask");
        let request = Request {
            id: ID.into(),
            song: "/songs/Low tide".into(),
            seconds: 12.5,
        };

        ask(&folder.0, App::Mastering, &request).unwrap();

        assert_eq!(take(&folder.0, App::Echea), None);
        assert_eq!(take(&folder.0, App::Mastering), Some(request));
        assert_eq!(take(&folder.0, App::Mastering), None);
    }

    #[test]
    fn a_running_app_can_be_found() {
        let folder = Folder::new("running");
        assert_eq!(who_runs(&folder.0, App::Echea), None);

        let running = running_now(&folder.0, App::Echea);

        assert!(running.is_some());
        assert_eq!(who_runs(&folder.0, App::Echea), Some(std::process::id()));
        assert_eq!(who_runs(&folder.0, App::Mastering), None);
        drop(running);
        assert_eq!(who_runs(&folder.0, App::Echea), None);
    }
}
