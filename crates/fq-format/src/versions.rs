//! Earlier saves: copies of the song file from before each save, in `versions/`.
//!
//! A copy is the old `project.json`, byte for byte. Its name has a number that only goes up,
//! which orders the copies even if the clock is changed, and then when that file was saved,
//! in seconds since 1970.

use std::{
    fs::{self, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{Identity, Media, project::sync_folder, safe_file, song_file};
use fq_model::Song;

const FOLDER: &str = "versions";
/// A copy in progress. A crash can leave this behind, and the next copy replaces it.
const NEW: &str = "new.json.tmp";
/// How many copies stay.
const MOST: usize = 10;
/// Copies that someone gave a name are in here, each with its name in a file beside it. They
/// stay until the project goes.
const NAMED: &str = "named";
/// The most characters in a name, and the most named copies.
pub const MOST_NAME: usize = 100;
const MOST_NAMED: usize = 500;

/// One earlier save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    number: u64,
    seconds: u64,
    named: bool,
}

impl Version {
    /// When it was saved.
    pub fn saved(self) -> SystemTime {
        let after = Duration::from_secs(self.seconds);
        UNIX_EPOCH.checked_add(after).unwrap_or(UNIX_EPOCH)
    }

    fn name(self) -> String {
        format!("{:06}-{}.json", self.number, self.seconds)
    }

    /// `None` unless this is exactly the name of a copy.
    fn named(name: &str) -> Option<Self> {
        let (number, seconds) = name.strip_suffix(".json")?.split_once('-')?;
        let version = Self {
            number: number.parse().ok()?,
            seconds: seconds.parse().ok()?,
            named: false,
        };
        // There is only one way to write each.
        (version.name() == name).then_some(version)
    }
}

/// The earlier saves of the project in a folder, newest first.
pub fn versions(folder: &Path) -> Vec<Version> {
    let folder = folder.join(FOLDER);
    let mut found = ordinary(&folder);
    found.truncate(MOST);
    found
}

/// The copies with names of the project in a folder, newest first, and their names.
pub fn named_versions(folder: &Path) -> Vec<(Version, String)> {
    let copies = folder.join(FOLDER);
    if check_folder(&copies).is_err() {
        return Vec::new();
    }
    let copies = copies.join(NAMED);
    let named = ordinary(&copies).into_iter().filter_map(|version| {
        let name = read_name(&copies, version)?;
        let version = Version {
            named: true,
            ..version
        };
        Some((version, name))
    });
    named.take(MOST_NAMED).collect()
}

fn name_file(version: Version) -> String {
    format!("{:06}-{}.txt", version.number, version.seconds)
}

fn read_name(copies: &Path, version: Version) -> Option<String> {
    let path = copies.join(name_file(version));
    let mut file = safe_file::open(OpenOptions::new().read(true), &path).ok()?;
    let bytes = safe_file::read(&mut file, 4 * MOST_NAME as u64, &path).ok()?;
    good_name(std::str::from_utf8(&bytes).ok()?).map(str::to_owned)
}

/// A name without the spaces around it, if a copy may have it.
pub fn good_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let good = !name.is_empty()
        && name.chars().count() <= MOST_NAME
        && !name.chars().any(char::is_control);
    good.then_some(name)
}

/// Keeps a copy of a song that need not be the saved one, and of its sounds. With a name, it
/// stays for good. Without one, it joins the earlier saves. The saved song is not changed.
pub fn keep_version(
    folder: &Path,
    song: &Song,
    identity: &Identity,
    sounds: Option<&Media>,
    name: Option<&str>,
) -> io::Result<()> {
    let name = match name {
        Some(name) => Some(good_name(name).ok_or_else(|| {
            io::Error::new(ErrorKind::InvalidInput, "a version cannot have this name")
        })?),
        None => None,
    };
    // A sound that was added since the last save may only be somewhere else.
    let mut media = Media::new(folder);
    if let Some(sounds) = sounds {
        media.look_in(sounds);
    }
    media.follow(song, false, &mut Vec::new())?;
    let text = song_file::write(song, identity);
    let copies = make_folder(folder, FOLDER)?;
    let now = SystemTime::now();
    match name {
        Some(name) => {
            let copies = make_folder(&copies, NAMED)?;
            if ordinary(&copies).len() >= MOST_NAMED {
                return Err(io::Error::other("this song has too many named versions"));
            }
            add(&copies, text.as_bytes(), now, Some(name))
        }
        None => {
            let newest = ordinary(&copies).first().copied();
            let most = text.len() as u64;
            if !newest.is_some_and(|new| holds(&copies.join(new.name()), text.as_bytes(), most)) {
                add(&copies, text.as_bytes(), now, None)?;
                trim(folder);
            }
            Ok(())
        }
    }
}

/// Where a copy is, if `versions/` is a real folder. A link could lead anywhere.
pub(crate) fn path(folder: &Path, version: Version) -> io::Result<PathBuf> {
    let mut folder = folder.join(FOLDER);
    check_folder(&folder)?;
    if version.named {
        folder.push(NAMED);
        check_folder(&folder)?;
    }
    Ok(folder.join(version.name()))
}

/// Makes a folder in this one, unless it is there.
fn make_folder(parent: &Path, name: &str) -> io::Result<PathBuf> {
    let folder = parent.join(name);
    match check_folder(&folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            fs::create_dir(&folder)?;
            sync_folder(parent);
        }
        checked => checked?,
    }
    Ok(folder)
}

/// Copies the song file, which is about to be replaced by `new`. Does nothing if there is
/// none yet, or if nothing has changed.
pub(crate) fn keep(folder: &Path, song: &Path, new: &[u8], most: u64) -> io::Result<()> {
    let mut file = match safe_file::open(OpenOptions::new().read(true), song) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        file => file?,
    };
    let old = safe_file::read(&mut file, most, song)?;
    if old == new {
        return Ok(());
    }
    let copies = make_folder(folder, FOLDER)?;
    // A save that failed may have copied this file already.
    let newest = ordinary(&copies).first().copied();
    if newest.is_some_and(|newest| holds(&copies.join(newest.name()), &old, most)) {
        return Ok(());
    }
    let saved = file
        .metadata()?
        .modified()
        .unwrap_or_else(|_| SystemTime::now());
    add(&copies, &old, saved, None)
}

/// Adds a copy to a folder, with the next number, and perhaps a name.
fn add(copies: &Path, bytes: &[u8], saved: SystemTime, name: Option<&str>) -> io::Result<()> {
    // Anything with such a name takes its number, whether or not it can be used.
    let mut highest = 0;
    for entry in fs::read_dir(copies)? {
        let name = entry?.file_name();
        let version = name.to_str().and_then(Version::named);
        highest = highest.max(version.map_or(0, |version| version.number));
    }
    let number = highest.checked_add(1);
    let number =
        number.ok_or_else(|| io::Error::other("the earlier saves have no numbers left"))?;
    let seconds = saved
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let version = Version {
        number,
        seconds,
        named: false,
    };
    // The name goes first, because a copy without one is not listed.
    if let Some(name) = name {
        write(copies, &name_file(version), name.as_bytes())?;
    }
    write(copies, &version.name(), bytes)?;
    sync_folder(copies);
    Ok(())
}

/// Writes a whole file, and then gives it its name.
fn write(copies: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let new = copies.join(NEW);
    let written = safe_file::replace(&new)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&new, copies.join(name)));
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}

/// Removes all but the newest copies.
pub(crate) fn trim(folder: &Path) {
    let folder = folder.join(FOLDER);
    for version in ordinary(&folder).into_iter().skip(MOST) {
        // At worst, there is one too many until the next save.
        let _ = fs::remove_file(folder.join(version.name()));
    }
}

/// Fails unless this is a real folder.
fn check_folder(folder: &Path) -> io::Result<()> {
    if fs::symlink_metadata(folder)?.is_dir() {
        Ok(())
    } else {
        let reason = "the folder of versions is not an ordinary folder";
        Err(io::Error::new(ErrorKind::InvalidInput, reason))
    }
}

/// Every copy that is an ordinary file, newest first. Links and everything else are left out.
fn ordinary(folder: &Path) -> Vec<Version> {
    if check_folder(folder).is_err() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().to_str().and_then(Version::named))
        .collect();
    found.sort_unstable_by_key(|version| std::cmp::Reverse((version.number, version.seconds)));
    found
}

/// Whether a file holds exactly this.
fn holds(path: &Path, bytes: &[u8], most: u64) -> bool {
    let file = safe_file::open(OpenOptions::new().read(true), path);
    let read = file.and_then(|mut file| safe_file::read(&mut file, most, path));
    read.is_ok_and(|read| read == bytes)
}
