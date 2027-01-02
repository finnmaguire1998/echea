//! Project folders on the disk.

use std::{
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use fq_model::{Command, Song};

use crate::{
    fingerprint,
    identity::Identity,
    journal,
    media::Media,
    safe_file, song_file,
    versions::{self, Version},
};

const SONG: &str = "project.json";
/// A save in progress. A crash can leave this behind, and the next save
/// replaces it.
const NEW_SONG: &str = "project.json.new";
const JOURNAL: &str = "journal.log";
/// The largest files to read, in bytes. The largest song takes about twenty megabytes. That has
/// every control of eight effects on every track, and as many takes as there can be.
const MOST_SONG: u64 = 32 << 20;
/// Room for about 400,000 edits since the last save.
const MOST_JOURNAL: u64 = 32 << 20;
/// Room to say that those edits have been saved.
const MARKER: u64 = 1 << 10;

/// A project that is open. No other window can open it meanwhile.
///
/// Dropping it leaves the journal in place, as a crash would. Use
/// [`close`](Self::close) if the unsaved edits are not wanted.
#[derive(Debug)]
pub struct Project {
    folder: PathBuf,
    journal: File,
    /// How long the journal is.
    length: u64,
    /// The fingerprint of the saved song.
    saved: String,
    /// Which song it is. Every save writes this.
    identity: Identity,
    media: Media,
    /// What to do about an earlier journal, until that has been done.
    earlier: Option<Earlier>,
    /// Whether each save keeps the song that it replaces.
    keeps: bool,
    /// The latest save could not keep the song that it replaced.
    unkept: bool,
}

/// A journal from before the project was opened.
#[derive(Debug)]
struct Earlier {
    /// How much of it can be used.
    good: u64,
    /// Some of it cannot be used, so keep a copy.
    damaged: bool,
}

/// What was found in a project folder.
#[derive(Debug)]
pub struct Opened {
    /// The song as it was last saved.
    pub song: Song,
    /// Which song it is. If the file has no usable ID, this has a new one, which the next
    /// save writes.
    pub identity: Identity,
    /// The song with the edits that were never saved, if there are any. Then
    /// call [`Project::keep_unsaved`] or [`Project::discard_unsaved`].
    pub unsaved: Option<Song>,
    /// The sounds of both songs, also if there is no project.
    pub media: Media,
    /// What is missing from the songs and why, for the user to read.
    pub problems: Vec<String>,
    /// `None` if the song may not be saved here, because that would overwrite a
    /// damaged original, or because this place cannot be written to.
    pub project: Option<Project>,
}

/// Why a project could not be opened.
#[derive(Debug)]
pub enum OpenError {
    NotAProject,
    /// A newer version of Echea made it.
    Newer,
    /// It is already open.
    InUse,
    Io(io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAProject => f.write_str("This is not an Echea project."),
            Self::Newer => f.write_str(
                "This project was made by a newer version of Echea. \
                 Update Echea to open it. The project has not been changed.",
            ),
            Self::InUse => f.write_str("This project is already open."),
            Self::Io(error) => write!(f, "The project could not be read or written: {error}."),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Project {
    /// Saves a song in a folder, which is made if necessary. This replaces any
    /// project that is there already.
    ///
    /// First copies every sound that the song uses from `from`. If one cannot be copied, this
    /// fails, but one that was already missing there does not matter.
    pub fn create(
        folder: &Path,
        song: &Song,
        identity: &Identity,
        from: Option<&Media>,
    ) -> Result<Self, OpenError> {
        Self::make(folder, song, identity, from, true)
    }

    /// As [`create`](Self::create), for a project of the app's own, which never keeps
    /// earlier saves.
    pub fn create_private(
        folder: &Path,
        song: &Song,
        identity: &Identity,
    ) -> Result<Self, OpenError> {
        Self::make(folder, song, identity, None, false)
    }

    fn make(
        folder: &Path,
        song: &Song,
        identity: &Identity,
        from: Option<&Media>,
        keeps: bool,
    ) -> Result<Self, OpenError> {
        fs::create_dir_all(folder)?;
        let journal = open_journal(folder)?;
        let mut project = Self {
            folder: folder.to_owned(),
            length: journal.metadata()?.len(),
            journal,
            saved: String::new(),
            identity: *identity,
            media: Media::new(folder),
            earlier: None,
            keeps,
            unkept: false,
        };
        if let Some(from) = from {
            project.media.look_in(from);
        }
        let mut made = Vec::new();
        let result = project.media.follow(song, true, &mut made);
        if let Err(error) = result.and_then(|()| project.save(song)) {
            project.media.remove(&made);
            return Err(error.into());
        }
        Ok(project)
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// The sounds of this project. This also finds them if the project is moved or deleted while
    /// it is open.
    pub fn media(&self) -> Media {
        self.media.clone()
    }

    /// Makes sure that the project has every sound that the song uses, and can still read them
    /// if someone moves or deletes it. Call this whenever the song has changed, before
    /// [`record`](Self::record). Undo can bring back a sound from before the last Save As, and
    /// then this copies it.
    pub fn follow_sounds(&mut self, song: &Song) -> io::Result<()> {
        self.media.follow(song, false, &mut Vec::new())
    }

    /// Copies every sound that the song uses from another project. If one cannot be copied,
    /// [`follow_sounds`](Self::follow_sounds) tries again.
    pub fn take_sounds(&mut self, song: &Song, from: &Media) -> io::Result<()> {
        self.media.look_in(from);
        self.media.follow(song, true, &mut Vec::new())
    }

    /// Opens a project. This changes nothing in it.
    pub fn open(folder: &Path) -> Result<Opened, OpenError> {
        let missing = |error: &io::Error| {
            matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
        };
        // Look before making a journal, which only belongs in a project.
        match fs::symlink_metadata(folder.join(SONG)) {
            Err(error) if missing(&error) => return Err(OpenError::NotAProject),
            other => _ = other?,
        }
        safe_file::check(&folder.join(SONG))?;
        let journal_existed = fs::symlink_metadata(folder.join(JOURNAL)).is_ok();
        let journal = match open_journal(folder) {
            Ok(journal) => Ok(journal),
            Err(OpenError::Io(error))
                if matches!(
                    error.kind(),
                    ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem
                ) =>
            {
                Err("This place cannot be written to, so this is a copy of the project.")
            }
            Err(error) => return Err(error),
        };
        // Read the song only now that no other window can be saving it.
        let result = Self::read(folder, journal);
        if !journal_existed && !matches!(&result, Ok(opened) if opened.project.is_some()) {
            // It is empty, and nobody else had one here.
            let _ = fs::remove_file(folder.join(JOURNAL));
        }
        result
    }

    /// Opens a project that was made with this song and has never been saved
    /// since. Everything else is in the journal, so this works even if the song
    /// file is damaged or missing.
    pub fn open_made_with(folder: &Path, song: &Song) -> Result<Opened, OpenError> {
        let opened = Self::open(folder);
        let readable = match &opened {
            Ok(opened) if opened.project.is_none() => false,
            Err(OpenError::NotAProject) => false,
            // The file may have changed in a way that nobody could notice by reading it,
            // such as in its ID. Then the journal does not follow it any more.
            Ok(opened) if !opened.problems.is_empty() => true,
            _ => return opened,
        };
        // This also unlocks it.
        drop(opened);
        if fs::symlink_metadata(folder.join(JOURNAL)).map_or(0, |file| file.len()) == 0 {
            return Err(OpenError::NotAProject);
        }
        let mut journal = open_journal(folder)?;
        let edits = safe_file::read(&mut journal, MOST_JOURNAL + MARKER, &folder.join(JOURNAL))?;
        let (follows, identity) = match journal::song_of(&edits) {
            Some((follows, identity)) => (Some(follows), identity),
            None => (None, Identity::read(|_| None)),
        };
        let text = song_file::write(song, &identity);
        if !readable || follows == Some(fingerprint(text.as_bytes())) {
            replace_song(folder, &text)?;
        }
        journal.unlock()?;
        Self::open(folder)
    }

    fn read(folder: &Path, journal: Result<File, &str>) -> Result<Opened, OpenError> {
        let path = folder.join(SONG);
        let mut file = safe_file::open(OpenOptions::new().read(true), &path)?;
        let bytes = safe_file::read(&mut file, MOST_SONG, &path)?;
        let loaded = load(&bytes)?;
        let mut usable = loaded.problems.is_empty();
        let mut opened = Opened {
            song: loaded.song,
            identity: loaded.identity,
            unsaved: None,
            media: Media::new(folder),
            problems: loaded.problems,
            project: None,
        };
        let mut journal = match journal {
            Ok(journal) => journal,
            Err(problem) => {
                opened.problems.push(problem.into());
                usable = false;
                // It may still have unsaved edits to copy.
                match safe_file::open(OpenOptions::new().read(true), &folder.join(JOURNAL)) {
                    Ok(journal) => journal,
                    Err(error) if error.kind() == ErrorKind::NotFound => return Ok(opened),
                    Err(error) => {
                        let problem = format!("Unsaved edits could not be read: {error}.");
                        opened.problems.push(problem);
                        return Ok(opened);
                    }
                }
            }
        };
        let most = MOST_JOURNAL + MARKER;
        let edits = safe_file::read(&mut journal, most, &folder.join(JOURNAL))?;
        let saved = fingerprint(&bytes);
        let replay = journal::replay(&edits, &opened.song, &saved);
        opened.unsaved = replay.unsaved;
        let earlier = Earlier {
            good: replay.good as u64,
            damaged: replay.problem.is_some(),
        };
        opened.problems.extend(replay.problem);
        // The journal has the old ids, so this can only happen after reading it,
        // and in a copy.
        let songs = [Some(&opened.song), opened.unsaved.as_ref()];
        if songs.into_iter().flatten().any(song_file::has_high_ids) {
            opened.song = song_file::with_low_ids(&opened.song);
            opened.unsaved = opened.unsaved.as_ref().map(song_file::with_low_ids);
            opened.problems.push(
                "The notes in this project have run out of numbers, so this is a copy with new \
                 ones. No notes are missing because of this."
                    .into(),
            );
            usable = false;
        }
        // Keeps the sounds of both songs open. Nothing is copied, because this is the only folder.
        for song in [Some(&opened.song), opened.unsaved.as_ref()]
            .into_iter()
            .flatten()
        {
            opened.media.hold_all(song);
        }
        if usable {
            opened.project = Some(Self {
                folder: folder.to_owned(),
                journal,
                length: edits.len() as u64,
                saved,
                identity: opened.identity,
                media: opened.media.clone(),
                earlier: Some(earlier),
                keeps: true,
                unkept: false,
            });
        }
        Ok(opened)
    }

    /// Reads an earlier save of the project in a folder. This changes nothing. The result
    /// has no [`Opened::project`], so that saving it asks where.
    pub fn open_version(folder: &Path, version: Version) -> Result<Opened, OpenError> {
        Self::read_copy(folder, &versions::path(folder, version)?)
    }

    /// Reads a project's saved song. This changes nothing and locks nothing. The result has no
    /// [`Opened::project`], so that saving it asks where.
    pub fn read_saved(folder: &Path) -> Result<Opened, OpenError> {
        Self::read_copy(folder, &folder.join(SONG))
    }

    fn read_copy(folder: &Path, path: &Path) -> Result<Opened, OpenError> {
        let path = path.to_owned();
        let mut file = safe_file::open(OpenOptions::new().read(true), &path)?;
        let bytes = safe_file::read(&mut file, MOST_SONG, &path)?;
        let loaded = load(&bytes)?;
        let mut opened = Opened {
            song: loaded.song,
            identity: loaded.identity,
            unsaved: None,
            media: Media::new(folder),
            problems: loaded.problems,
            project: None,
        };
        if song_file::has_high_ids(&opened.song) {
            opened.song = song_file::with_low_ids(&opened.song);
        }
        opened.media.hold_all(&opened.song);
        Ok(opened)
    }

    /// Whether the latest save could not keep the song that it replaced. It only says so once.
    pub fn take_unkept(&mut self) -> bool {
        std::mem::take(&mut self.unkept)
    }

    /// Whether the project is still where it was opened. If someone has moved or
    /// deleted it, edits still go into its journal, but nobody would look there.
    pub fn is_in_place(&self) -> bool {
        let there = fs::symlink_metadata(self.folder.join(JOURNAL));
        matches!((there, self.journal.metadata()), (Ok(a), Ok(b)) if same_file(&a, &b))
    }

    /// Carries on from the unsaved edits that were found.
    pub fn keep_unsaved(&mut self) -> io::Result<()> {
        if let Some(Earlier { good, damaged }) = self.earlier {
            self.settle(good, damaged)?;
        }
        Ok(())
    }

    /// Forgets the unsaved edits that were found.
    pub fn discard_unsaved(&mut self) -> io::Result<()> {
        if let Some(Earlier { damaged, .. }) = self.earlier {
            self.settle(0, damaged)?;
        }
        Ok(())
    }

    /// Cuts an earlier journal down to the part that is wanted.
    fn settle(&mut self, length: u64, damaged: bool) -> io::Result<()> {
        if damaged {
            self.copy_journal()?;
        }
        self.cut_journal(length)?;
        self.earlier = None;
        Ok(())
    }

    /// Keeps a journal that cannot be used, in case someone can repair it.
    fn copy_journal(&mut self) -> io::Result<()> {
        let mut text = Vec::new();
        self.journal.seek(SeekFrom::Start(0))?;
        self.journal.read_to_end(&mut text)?;
        for number in 1.. {
            let name = match number {
                1 => "journal-unused.log".to_owned(),
                _ => format!("journal-unused-{number}.log"),
            };
            match File::create_new(self.folder.join(name)) {
                Ok(mut copy) => return copy.write_all(&text).and_then(|()| copy.sync_all()),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn cut_journal(&mut self, length: u64) -> io::Result<()> {
        self.journal.set_len(length)?;
        self.length = length;
        Ok(())
    }

    /// Adds everything that one event did to the journal, in the order it was done. From
    /// then on it survives if this program crashes, and comes back whole or not at all. To
    /// survive a power cut too, it must reach the disk, which is slower: see
    /// [`journal`](Self::journal).
    ///
    /// If this fails, those edits are not in the journal, so later ones make no
    /// sense there. Use [`record_again`](Self::record_again) or
    /// [`save`](Self::save) next.
    pub fn record(&mut self, edits: &[Command]) -> io::Result<()> {
        if edits.is_empty() {
            return Ok(());
        }
        self.keep_unsaved()?;
        let mut text = String::new();
        if self.length == 0 {
            text += &journal::start(&self.saved, &self.identity);
        }
        text += &journal::entry(edits);
        self.append_edits(&text)
    }

    /// Records every edit since the last save, in place of what was recorded
    /// before. If this fails, the journal is still as it was.
    pub fn record_again(&mut self, edits: &[Command]) -> io::Result<()> {
        self.keep_unsaved()?;
        let text = if self.length == 0 {
            journal::start(&self.saved, &self.identity) + &journal::entry(edits)
        } else {
            // In one line, so that a crash leaves either this or what was there before.
            journal::again(&self.saved, edits)
        };
        self.append_edits(&text)
    }

    /// Never writes more than can be read again.
    fn append_edits(&mut self, text: &str) -> io::Result<()> {
        if self.length + text.len() as u64 > MOST_JOURNAL {
            return Err(io::Error::other("there are too many unsaved edits"));
        }
        self.append(text)
    }

    fn append(&mut self, text: &str) -> io::Result<()> {
        self.journal.seek(SeekFrom::Start(self.length))?;
        let result = self.journal.write_all(text.as_bytes());
        match result {
            Ok(()) => self.length += text.len() as u64,
            // Later edits must not follow half a line.
            Err(_) => self.journal.set_len(self.length)?,
        }
        result
    }

    /// Another handle for the journal, so that another thread can make sure that
    /// it reaches the disk with [`File::sync_data`].
    pub fn journal(&self) -> io::Result<File> {
        self.journal.try_clone()
    }

    /// Saves the song. First writes back any of its sounds that has been deleted
    /// from the folder, and keeps the song file that is there as an earlier save (see
    /// [`take_unkept`](Self::take_unkept)). If this fails, the last save and the journal are still
    /// as they were.
    pub fn save(&mut self, song: &Song) -> io::Result<()> {
        self.keep_unsaved()?;
        // Before the song, so that a saved song never names a sound that could have
        // been put back.
        self.media.put_back(song)?;
        let text = song_file::write(song, &self.identity);
        let saved = fingerprint(text.as_bytes());
        // A copy that fails must not stop the save.
        let kept = !self.keeps || {
            let song = self.folder.join(SONG);
            versions::keep(&self.folder, &song, text.as_bytes(), MOST_SONG).is_ok()
        };
        if self.length > 0 {
            // See `journal::saved_line`.
            self.append(&journal::saved_line(&saved))?;
            self.journal.sync_data()?;
        }
        replace_song(&self.folder, &text)?;
        self.saved = saved;
        self.unkept = !kept;
        if self.keeps {
            versions::trim(&self.folder);
        }
        // The song is safe now. If this fails, the journal still says so.
        let _ = self.cut_journal(0);
        Ok(())
    }

    /// Closes the project without the edits since the last save.
    pub fn close(self) -> io::Result<()> {
        if !self.is_in_place() {
            // Another project may be there by now.
            return Ok(());
        }
        let journal = self.folder.join(JOURNAL);
        // Removed before `self` is dropped, which lets other windows in.
        match fs::remove_file(journal) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        // Another thread may still have the file from `journal`.
        let _ = self.journal.unlock();
    }
}

fn load(bytes: &[u8]) -> Result<song_file::Loaded, OpenError> {
    song_file::read(bytes).map_err(|error| match error {
        song_file::Unreadable::NotAProject => OpenError::NotAProject,
        song_file::Unreadable::Newer => OpenError::Newer,
    })
}

/// Opens or makes the journal, and keeps other windows out of the project.
fn open_journal(folder: &Path) -> Result<File, OpenError> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    let path = folder.join(JOURNAL);
    let journal = safe_file::open(&mut options, &path)?;
    safe_file::check_only_name(&journal, &path)?;
    match journal.try_lock() {
        Err(TryLockError::WouldBlock) => Err(OpenError::InUse),
        // Some network drives have no locks, but can still hold projects.
        Ok(()) | Err(TryLockError::Error(_)) => Ok(journal),
    }
}

/// Writes a new song file, then puts it in place of the old one in one step.
fn replace_song(folder: &Path, text: &str) -> io::Result<()> {
    let new = folder.join(NEW_SONG);
    let written = safe_file::replace(&new)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&new, folder.join(SONG)));
    if let Err(error) = written {
        let _ = fs::remove_file(&new);
        return Err(error);
    }
    sync_folder(folder);
    Ok(())
}

#[cfg(unix)]
fn same_file(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

/// Windows does not let anyone move a folder with an open file in it.
#[cfg(not(unix))]
fn same_file(_: &fs::Metadata, _: &fs::Metadata) -> bool {
    true
}

/// Makes sure that a rename survives a power cut, where the system allows it.
pub fn sync_folder(folder: &Path) {
    if cfg!(unix)
        && let Ok(folder) = File::open(folder)
    {
        let _ = folder.sync_all();
    }
}
