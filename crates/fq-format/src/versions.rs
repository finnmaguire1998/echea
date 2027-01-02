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

use crate::{project::sync_folder, safe_file, second_copy::write_whole};

const FOLDER: &str = "versions";
/// A copy in progress. A crash can leave this behind, and the next copy replaces it.
const NEW: &str = "new.json.tmp";
/// How many copies stay.
const MOST: usize = 10;

/// One earlier save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    number: u64,
    seconds: u64,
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

/// Where a copy is, if `versions/` is a real folder. A link could lead anywhere.
pub(crate) fn path(folder: &Path, version: Version) -> io::Result<PathBuf> {
    let folder = folder.join(FOLDER);
    check_folder(&folder)?;
    Ok(folder.join(version.name()))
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
    let copies = folder.join(FOLDER);
    match check_folder(&copies) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            fs::create_dir(&copies)?;
            sync_folder(folder);
        }
        checked => checked?,
    }
    // A save that failed may have copied this file already.
    let newest = ordinary(&copies).first().copied();
    if newest.is_some_and(|newest| holds(&copies.join(newest.name()), &old, most)) {
        return Ok(());
    }
    // Anything with such a name takes its number, whether or not it can be used.
    let mut highest = 0;
    for entry in fs::read_dir(&copies)? {
        let name = entry?.file_name();
        let version = name.to_str().and_then(Version::named);
        highest = highest.max(version.map_or(0, |version| version.number));
    }
    let number = highest.checked_add(1);
    let number =
        number.ok_or_else(|| io::Error::other("the earlier saves have no numbers left"))?;
    let saved = file
        .metadata()?
        .modified()
        .unwrap_or_else(|_| SystemTime::now());
    let seconds = saved
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let version = Version { number, seconds };
    let new = copies.join(NEW);
    let written = safe_file::replace(&new)
        .and_then(|mut file| {
            file.write_all(&old)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&new, copies.join(version.name())));
    if let Err(error) = written {
        let _ = fs::remove_file(&new);
        return Err(error);
    }
    sync_folder(&copies);
    Ok(())
}

/// Copies into `to` the earlier saves of `from` that it does not have. Returns how much was
/// written. `step` is called before each change.
pub(crate) fn copy(
    from: &Path,
    to: &Path,
    most: u64,
    step: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<u64> {
    let theirs = from.join(FOLDER);
    let copies = to.join(FOLDER);
    let mut written = 0;
    // Oldest first, so that stopping half way leaves no gap in the newest.
    for version in versions(from).into_iter().rev() {
        let path = copies.join(version.name());
        if fs::symlink_metadata(&path).is_ok() {
            continue;
        }
        let source = theirs.join(version.name());
        let read = safe_file::open(OpenOptions::new().read(true), &source)
            .and_then(|mut file| safe_file::read(&mut file, most, &source));
        let bytes = match read {
            Ok(bytes) => bytes,
            // The song has been saved again since, and this one was trimmed.
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        match check_folder(&copies) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                step()?;
                fs::create_dir(&copies)?;
                sync_folder(to);
            }
            checked => checked?,
        }
        step()?;
        write_whole(&copies.join(NEW), &path, &bytes, step)?;
        written += bytes.len() as u64;
    }
    Ok(written)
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
        let reason = "“versions” is not an ordinary folder";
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
