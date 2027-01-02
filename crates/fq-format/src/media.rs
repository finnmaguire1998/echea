//! The sound files in a project folder.
//!
//! A file's name says what is in it, so it never changes, and nobody can swap it unnoticed.
//! Nothing here ever deletes a sound that a song used, because undo may need it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use fq_model::{Song, SoundFile};

use crate::{Fingerprint, project::sync_folder, safe_file};

const FOLDER: &str = "media";
/// The largest file, in bytes. The app cannot read sound from a larger one.
pub(crate) const MOST_BYTES: u64 = 512 << 20;
/// How much of a file is copied at a time.
const PIECE: usize = 1 << 20;
/// How many bytes of recordings are held in memory, for a song that is moved or deleted. Its
/// files are compressed, so this is about twenty large instruments.
const MOST_HELD: u64 = 128 << 20;

/// The `media/` folder of a project. For any thread that may wait for the disk.
#[derive(Clone, Debug)]
pub struct Media {
    /// `media/` itself. It is made when the first sound arrives.
    folder: PathBuf,
    shared: Arc<Shared>,
    /// Where the song's sounds were before, from the newest to the oldest. Undo can bring back
    /// one that was not copied, because the song did not use it then.
    earlier: Vec<Media>,
}

/// What every copy of a [`Media`] has in common.
#[derive(Debug, Default)]
struct Shared {
    /// Each sound that the song uses. So they can still be read if the folder is moved or
    /// deleted.
    held: Mutex<BTreeMap<String, Held>>,
    /// Held while writing, so that two threads never write the same new file.
    writing: Mutex<()>,
}

#[derive(Debug)]
enum Held {
    /// For samplers, whose files can be large.
    Open(File),
    /// For recordings of instruments that have many. They are small, there are hundreds of them,
    /// and macOS lets an app have 256 files open.
    Bytes(Vec<u8>),
    /// A recording that there was no room for. It is only remembered as found.
    Found,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Media {
    pub(crate) fn new(project: &Path) -> Self {
        Self {
            folder: project.join(FOLDER),
            shared: Arc::default(),
            earlier: Vec::new(),
        }
    }

    /// Keeps a copy, and returns its name. If the same file is there already, uses that.
    /// It is safely on the disk before this returns, so make the edit that uses it after that.
    /// The extension is 1 to 5 letters or digits, without a dot.
    pub fn add(&self, file: &[u8], extension: &str) -> io::Result<String> {
        let name = self.keep(file, extension)?;
        self.hold(&name);
        Ok(name)
    }

    /// The same, for a recording of an instrument that has many.
    pub fn add_recording(&self, file: &[u8], extension: &str) -> io::Result<String> {
        let name = self.keep(file, extension)?;
        self.hold_recording(&name);
        Ok(name)
    }

    fn keep(&self, file: &[u8], extension: &str) -> io::Result<String> {
        let mut fingerprint = Fingerprint::default();
        fingerprint.add(file);
        let name = format!("{fingerprint}.{}", extension.to_ascii_lowercase());
        self.path(&name)?;
        if file.len() as u64 > MOST_BYTES {
            return Err(too_big(&name));
        }
        let _writing = lock(&self.shared.writing);
        if !self.is_whole(&name) {
            self.write(&name, |new| new.write_all(file))?;
        }
        Ok(name)
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// What a file on the disk would be called here.
    pub(crate) fn name_for(&self, path: &Path, extension: &str) -> io::Result<String> {
        let mut file = safe_file::open(OpenOptions::new().read(true), path)?;
        let mut fingerprint = Fingerprint::default();
        let mut piece = vec![0; PIECE];
        loop {
            match file.read(&mut piece)? {
                0 => return Ok(format!("{fingerprint}.{extension}")),
                count => fingerprint.add(&piece[..count]),
            }
        }
    }

    /// Moves a file of the same disk here, under the name that [`name_for`](Self::name_for)
    /// gave it. It must be safely on the disk already.
    pub(crate) fn adopt(&self, path: &Path, name: &str) -> io::Result<()> {
        let to = self.path(name)?;
        {
            let _writing = lock(&self.shared.writing);
            self.make_folder()?;
            fs::rename(path, to)?;
            sync_folder(&self.folder);
        }
        self.hold(name);
        Ok(())
    }

    /// Fails if it is missing, damaged or not an ordinary file.
    pub fn read(&self, file: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.copy_to(file, &mut bytes)?;
        Ok(bytes)
    }

    /// Whether there is an ordinary file with this name. Only [`read`](Self::read) finds out
    /// whether it is damaged.
    pub fn has(&self, file: &str) -> bool {
        self.open_file(file).is_ok()
    }

    /// Also looks for sounds in another folder from now on, and in those where that one looks.
    pub(crate) fn look_in(&mut self, other: &Media) {
        let mut earlier = vec![other.clone()];
        earlier.extend(other.earlier.iter().cloned());
        self.earlier = earlier;
    }

    /// Gets every sound that this song uses, and holds on to them. Lets go of the others.
    /// A sound that is missing or damaged everywhere is left out. With `check`, this also
    /// replaces a damaged file in this folder. That takes longer, because it reads them all.
    ///
    /// Adds the name of each file that it made to `made`, also if it fails.
    pub(crate) fn follow(
        &mut self,
        song: &Song,
        check: bool,
        made: &mut Vec<String>,
    ) -> io::Result<()> {
        let used: BTreeSet<_> = song.sound_files().map(|sound| &sound.file).collect();
        let large: BTreeSet<_> = large_files(song).collect();
        lock(&self.shared.held).retain(|file, _| used.contains(file));
        for file in used {
            if !check && lock(&self.shared.held).contains_key(file) {
                continue;
            }
            let had = self.has(file);
            let is_good = had && (!check || self.is_whole(file));
            if !is_good && self.fetch(file, check)? && !had {
                made.push(file.clone());
            }
            if large.contains(file) {
                self.hold(file);
            } else {
                self.hold_recording(file);
            }
        }
        // From here on, only the places of the others matter. Too many open files would be a
        // problem.
        let mut seen = BTreeSet::from([self.folder.clone()]);
        self.earlier
            .retain(|media| seen.insert(media.folder.clone()));
        for media in &mut self.earlier {
            media.shared = Arc::default();
            media.earlier.clear();
        }
        Ok(())
    }

    /// Writes back each sound of this song that has been deleted from this folder, if it is still
    /// held and whole. Anything else in its place is left alone.
    pub(crate) fn put_back(&self, song: &Song) -> io::Result<()> {
        let used: BTreeSet<_> = song.sound_files().map(|sound| &sound.file).collect();
        for file in used {
            if !lock(&self.shared.held).contains_key(file) || !self.is_deleted(file) {
                continue;
            }
            let _writing = lock(&self.shared.writing);
            let mut is_damaged = false;
            let written = self.write(file, |new| {
                let result = self.copy_to(file, new);
                is_damaged = result.as_ref().is_err_and(is_lost);
                result
            });
            if !is_damaged {
                written?;
                // Not the deleted one any more.
                let is_open = matches!(lock(&self.shared.held).get(file), Some(Held::Open(_)));
                if is_open {
                    self.hold(file);
                }
            }
        }
        Ok(())
    }

    /// Whether there is nothing at all where this file, or `media/` itself, should be.
    fn is_deleted(&self, file: &str) -> bool {
        let missing = |result: io::Result<fs::Metadata>| {
            result.is_err_and(|error| error.kind() == ErrorKind::NotFound)
        };
        match self.check_folder() {
            Ok(()) => self
                .path(file)
                .is_ok_and(|path| missing(fs::symlink_metadata(path))),
            Err(_) => missing(fs::symlink_metadata(&self.folder)),
        }
    }

    /// Takes back what [`follow`](Self::follow) made.
    pub(crate) fn remove(&self, made: &[String]) {
        for file in made {
            let _ = fs::remove_file(self.folder.join(file));
        }
        // This only works if nothing else is in it.
        let _ = fs::remove_dir(&self.folder);
    }

    /// Copies a sound from the newest of the earlier folders that has it whole. Returns whether
    /// there was one. With `strict`, this fails if one of them is there but cannot be opened.
    fn fetch(&self, file: &str, strict: bool) -> io::Result<bool> {
        for from in &self.earlier {
            if !lock(&from.shared.held).contains_key(file) {
                match from.open_file(file) {
                    Err(error) if !strict || is_lost(&error) => continue,
                    result => drop(result?),
                }
            }
            let _writing = lock(&self.shared.writing);
            let mut is_damaged = false;
            let written = self.write(file, |new| {
                let result = from.copy_to(file, new);
                is_damaged = result.as_ref().is_err_and(is_lost);
                result
            });
            if !is_damaged {
                return written.map(|()| true);
            }
        }
        Ok(false)
    }

    /// Whether the folder has this file, with nothing wrong with it.
    fn is_whole(&self, file: &str) -> bool {
        let found = self.open_file(file);
        found.is_ok_and(|mut found| copy_checked(&mut found, file, &mut io::sink()).is_ok())
    }

    /// Copies a file piece by piece, because it can be large. Fails if it does not match its
    /// name. Then some of it may have been written.
    fn copy_to(&self, file: &str, to: &mut impl Restart) -> io::Result<()> {
        let error = match self.open_file(file) {
            Ok(mut found) => match copy_checked(&mut found, file, to) {
                Err(error) if is_lost(&error) => error,
                result => return result,
            },
            Err(error) => error,
        };
        // The folder may have been moved or deleted since.
        match lock(&self.shared.held).get_mut(file) {
            Some(Held::Open(held)) => {
                to.restart()?;
                held.seek(SeekFrom::Start(0))?;
                copy_checked(held, file, to)
            }
            Some(Held::Bytes(bytes)) => {
                to.restart()?;
                copy_checked(&mut bytes.as_slice(), file, to)
            }
            Some(Held::Found) | None => Err(error),
        }
    }

    /// Holds on to every sound of this song too, if it is there.
    pub(crate) fn hold_all(&self, song: &Song) {
        for file in large_files(song) {
            self.hold(file);
        }
        for recording in song.recordings() {
            self.hold_recording(&recording.sound.file);
        }
    }

    /// Keeps a file open, if it is there.
    fn hold(&self, file: &str) {
        if let Ok(found) = self.open_file(file) {
            lock(&self.shared.held).insert(file.to_owned(), Held::Open(found));
        }
    }

    /// Keeps what is in a file, if it is there and there is room.
    fn hold_recording(&self, file: &str) {
        let room = {
            let held = lock(&self.shared.held);
            if matches!(held.get(file), Some(Held::Open(_) | Held::Bytes(_))) {
                return;
            }
            let bytes = held.values().map(|held| match held {
                Held::Bytes(bytes) => bytes.len() as u64,
                Held::Open(_) | Held::Found => 0,
            });
            MOST_HELD.saturating_sub(bytes.sum())
        };
        let Ok(found) = self.open_file(file) else {
            return;
        };
        let mut bytes = Vec::new();
        let has_room = found.metadata().is_ok_and(|found| found.len() <= room);
        // The file could still be growing.
        let is_read = has_room && found.take(room + 1).read_to_end(&mut bytes).is_ok();
        let held = if is_read && bytes.len() as u64 <= room {
            Held::Bytes(bytes)
        } else {
            Held::Found
        };
        lock(&self.shared.held).insert(file.to_owned(), held);
    }

    fn open_file(&self, file: &str) -> io::Result<File> {
        let path = self.path(file)?;
        self.check_folder()?;
        safe_file::open(OpenOptions::new().read(true), &path)
    }

    /// Where a file with this name goes, if a song may use the name.
    fn path(&self, file: &str) -> io::Result<PathBuf> {
        if !SoundFile::is_good_file(file) {
            let reason = "a sound file cannot have this name";
            return Err(io::Error::new(ErrorKind::InvalidInput, reason));
        }
        Ok(self.folder.join(file))
    }

    /// Fails if `media/` is a link, which could lead to any of the user's own folders.
    fn check_folder(&self) -> io::Result<()> {
        if fs::symlink_metadata(&self.folder)?.is_dir() {
            return Ok(());
        }
        let reason = "“media” is not an ordinary folder, and could lead to something outside the \
                      project";
        Err(io::Error::new(ErrorKind::InvalidInput, reason))
    }

    /// Makes `media/` if it is not there.
    fn make_folder(&self) -> io::Result<()> {
        match fs::create_dir(&self.folder) {
            Ok(()) => {
                if let Some(project) = self.folder.parent() {
                    sync_folder(project);
                }
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        self.check_folder()
    }

    /// Writes a new file, forces it to the disk, and then gives it its name. So a file that has
    /// its name is whole.
    fn write(
        &self,
        file: &str,
        contents: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        let path = self.path(file)?;
        self.make_folder()?;
        // A crash can leave this behind. It is replaced when the same sound is added again.
        let new = self.folder.join(format!("{file}.new"));
        let written = safe_file::replace(&new)
            .and_then(|mut file| {
                contents(&mut file)?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&new, &path));
        if let Err(error) = written {
            let _ = fs::remove_file(&new);
            return Err(error);
        }
        sync_folder(&self.folder);
        Ok(())
    }
}

/// Something that a copy can be written to, and written again from the start.
trait Restart: Write {
    fn restart(&mut self) -> io::Result<()>;
}

impl Restart for File {
    fn restart(&mut self) -> io::Result<()> {
        self.set_len(0)?;
        self.seek(SeekFrom::Start(0)).map(drop)
    }
}

impl Restart for Vec<u8> {
    fn restart(&mut self) -> io::Result<()> {
        self.clear();
        Ok(())
    }
}

fn copy_checked(from: &mut impl Read, name: &str, to: &mut impl Write) -> io::Result<()> {
    let mut fingerprint = Fingerprint::default();
    let mut piece = vec![0; PIECE];
    let mut length = 0;
    loop {
        let count = match from.read(&mut piece) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        length += count as u64;
        // The length is not checked first, because it could still be growing.
        if length > MOST_BYTES {
            return Err(too_big(name));
        }
        fingerprint.add(&piece[..count]);
        to.write_all(&piece[..count])?;
    }
    if name.split('.').next() != Some(fingerprint.to_string().as_str()) {
        let reason = format!("“{name}” is damaged, or is not the sound that the song used");
        return Err(io::Error::new(ErrorKind::InvalidData, reason));
    }
    Ok(())
}

/// Whether an error means that there is no such sound. Anything else, such as a full disk, may
/// pass.
fn is_lost(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound
            | ErrorKind::NotADirectory
            | ErrorKind::InvalidInput
            | ErrorKind::InvalidData
    )
}

fn too_big(name: &str) -> io::Error {
    let reason = format!("“{name}” is far too big");
    io::Error::new(ErrorKind::InvalidData, reason)
}
/// The files that are held open and never in memory: all of them but recordings.
fn large_files(song: &Song) -> impl Iterator<Item = &String> {
    let sounds = song.zone_files().chain(song.timeline_files());
    sounds.map(|sound| &sound.file)
}
