//! A second copy of a song, in a folder on another disk.
//!
//! The copy is a song folder of its own, with a note of which song it copies. Only a folder
//! with such a note is ever written into, so no song of the user's own can be replaced. The
//! song file goes in last, and each file is written beside its place and then renamed over it.
//! So a crash or a pulled cable leaves the last good copy whole.

use std::path::{Path, PathBuf};

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, ErrorKind, Write},
};

use fq_model::SoundFile;

use crate::{
    EXTENSION,
    identity::SongId,
    media::{FOLDER as SOUNDS, Media},
    project::{self, MOST_SONG, SONG, sync_folder},
    safe_file, song_file, versions,
};

/// Says that a folder is a second copy. The first line is the song's ID, and the second is
/// where the song was.
const NOTE: &str = "second-copy.txt";
const NEW_NOTE: &str = "second-copy.txt.new";
/// Held while copying, so that two windows never write the same files.
const LOCK: &str = "second-copy.lock";
/// The most to read of a note. No path is nearly this long.
const MOST_NOTE: u64 = 64 << 10;

/// What a copy did.
#[derive(Debug)]
pub struct Copied {
    /// The copy's folder.
    pub folder: PathBuf,
    /// How much was written.
    pub bytes: u64,
}

/// Brings the copy of the song in `song` up to date, in the folder `into`, which must be
/// there. Only what is missing or has changed is written. Nothing of `song` is changed.
///
/// An error of the kind [`ErrorKind::WouldBlock`] means that another window is at it.
pub fn copy_song(song: &Path, into: &Path) -> io::Result<Copied> {
    copy_stepping(song, into, &mut || Ok(()))
}

/// As [`copy_song`], and calls `step` before each change to the disk. If that fails, the copy
/// stops there, as it would if a cable were pulled. For tests.
#[doc(hidden)]
pub fn copy_stepping(
    song: &Path,
    into: &Path,
    step: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<Copied> {
    // Never made here: a disk that is not plugged in must not become a folder on this one.
    if !fs::metadata(into)?.is_dir() {
        return Err(io::Error::from(ErrorKind::NotADirectory));
    }
    // Read first. Every sound that it names is there by now, because sounds are saved before
    // the song that uses them.
    let text = read(&song.join(SONG), MOST_SONG)?;
    let unreadable = || io::Error::new(ErrorKind::InvalidData, "the song file cannot be read");
    let id = song_file::read(&text)
        .map_err(|_| unreadable())?
        .identity
        .id;
    let text = String::from_utf8(text).map_err(|_| unreadable())?;

    let folder = place(song, into, id)?;
    match fs::create_dir(&folder) {
        Ok(()) => sync_folder(into),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let mut bytes = 0;
    // The note goes first, so that a folder with anything in it is known to be a copy.
    let note = format!("{id}\n{}\n", song.display());
    if read(&folder.join(NOTE), MOST_NOTE).ok().as_deref() != Some(note.as_bytes()) {
        step()?;
        write_whole(
            &folder.join(NEW_NOTE),
            &folder.join(NOTE),
            note.as_bytes(),
            step,
        )?;
        bytes += note.len() as u64;
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    let lock = safe_file::open(&mut options, &folder.join(LOCK))?;
    // Some network drives have no locks, but can still hold songs.
    if matches!(lock.try_lock(), Err(TryLockError::WouldBlock)) {
        return Err(io::Error::from(ErrorKind::WouldBlock));
    }

    let mut sounds = Media::new(&folder);
    sounds.look_in(&Media::new(song));
    for file in sound_files(&song.join(SOUNDS))? {
        if sounds.has(&file) {
            continue;
        }
        step()?;
        // A sound that is damaged is left out. It is no better in the song itself.
        if sounds.fetch(&file, true)? {
            bytes += fs::metadata(folder.join(SOUNDS).join(&file))?.len();
        }
    }
    bytes += versions::copy(song, &folder, MOST_SONG, step)?;
    // Last, so that the copy never names what is not there yet.
    if read(&folder.join(SONG), MOST_SONG).ok().as_deref() != Some(text.as_bytes()) {
        step()?;
        project::replace_song(&folder, &text)?;
        bytes += text.len() as u64;
    }
    versions::trim(&folder);
    let _ = lock.unlock();
    Ok(Copied { folder, bytes })
}

/// Where the first song was, if this folder is a second copy.
pub fn original_of(folder: &Path) -> Option<PathBuf> {
    note(folder).map(|(_, original)| original)
}

fn note(folder: &Path) -> Option<(String, PathBuf)> {
    let text = String::from_utf8(read(&folder.join(NOTE), MOST_NOTE).ok()?).ok()?;
    let (id, original) = text.strip_suffix('\n')?.split_once('\n')?;
    Some((id.to_owned(), original.into()))
}

fn read(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut file = safe_file::open(OpenOptions::new().read(true), path)?;
    safe_file::read(&mut file, most, path)
}

/// Writes a file beside its place, and then renames it over what is there.
pub(crate) fn write_whole(
    new: &Path,
    path: &Path,
    bytes: &[u8],
    step: &mut dyn FnMut() -> io::Result<()>,
) -> io::Result<()> {
    let written = safe_file::replace(new).and_then(|mut file: File| {
        file.write_all(bytes)?;
        file.sync_all()?;
        step()?;
        fs::rename(new, path)
    });
    if let Err(error) = written {
        let _ = fs::remove_file(new);
        return Err(error);
    }
    if let Some(folder) = path.parent() {
        sync_folder(folder);
    }
    Ok(())
}

/// The folder of this song's copy: the one that is there, even if the song has been renamed, or a new one
/// with the song's name, or with a number after it if that name is taken.
fn place(song: &Path, into: &Path, id: SongId) -> io::Result<PathBuf> {
    let id = id.to_string();
    let mut copies: Vec<_> = fs::read_dir(into)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        // If the song that it was made from is still there too, this is a duplicate of it,
        // which gets a copy of its own.
        .filter(|folder| {
            note(folder).is_some_and(|(copied, from)| {
                copied == id && (from == song || is_renamed_or_deleted(&from))
            })
        })
        .collect();
    copies.sort();
    if let Some(copy) = copies.into_iter().next() {
        return Ok(copy);
    }
    let name = song.file_stem().unwrap_or_default().to_string_lossy();
    for number in 1_u32.. {
        let folder = into.join(match number {
            1 => format!("{name}.{EXTENSION}"),
            _ => format!("{name} {number}.{EXTENSION}"),
        });
        if is_free(&folder) {
            return Ok(folder);
        }
    }
    Err(io::Error::other("every name for the copy is taken"))
}

/// Whether the song that was here has gone, and not only its disk.
fn is_renamed_or_deleted(song: &Path) -> bool {
    !song.join(SONG).exists() && song.parent().is_some_and(Path::is_dir)
}

/// Whether nothing is here, or only what a copy that stopped at once would leave.
fn is_free(folder: &Path) -> bool {
    match fs::symlink_metadata(folder) {
        Err(error) => error.kind() == ErrorKind::NotFound,
        Ok(found) => {
            found.is_dir()
                && fs::read_dir(folder).is_ok_and(|mut entries| {
                    entries.all(|entry| entry.is_ok_and(|entry| entry.file_name() == NEW_NOTE))
                })
        }
    }
}

/// The sounds that are in a song's folder.
fn sound_files(folder: &Path) -> io::Result<Vec<String>> {
    match fs::symlink_metadata(folder) {
        Ok(found) if found.is_dir() => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
        // A link could lead anywhere.
        Ok(_) => return Ok(Vec::new()),
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Some(name) = entry.file_name().to_str()
            && SoundFile::is_good_file(name)
        {
            files.push(name.to_owned());
        }
    }
    files.sort();
    Ok(files)
}
