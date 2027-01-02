//! Recordings that are not in the song yet.
//!
//! While somebody records, the sound goes to a file in `recordings/`. Beside it is a small
//! journal of its own, written before the first sample. It says which track the recording is
//! for, and where each pass through the song begins in the file. It has nothing to do with the
//! journal of the song, which starts again each time that the song is saved.
//!
//! Afterwards the file moves to `media/`, the song gets its clips, and the journal goes. After
//! a crash at any moment in between, [`Project::unfinished_recordings`] finds what there is.

use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Error, ErrorKind, Write},
    path::{Path, PathBuf},
};

use fq_model::{Gap, Performance, PlayedPass, Song, SoundFile, TrackId};
use serde::{Deserialize, Serialize};

use crate::{
    Project,
    media::MOST_BYTES,
    project::sync_folder,
    recording_file::{self, RecordingFile},
    safe_file,
};

const FOLDER: &str = "recordings";
/// Raise this when older versions of the app could not read a journal of a recording.
const VERSION: u32 = 1;
/// The largest journal, in bytes. One of a whole day has less.
const MOST_LOG: u64 = 32 << 20;
/// A file of 24 bits needs a little more than its samples.
const MOST_SOUND_BYTES: u64 = MOST_BYTES - 1_000;
/// How many frames are copied at a time.
const PIECE: u64 = 1 << 18;

/// What a recording is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordingInfo {
    pub track: TrackId,
    /// What its takes are called.
    pub name: String,
    /// Where it goes in the song, in ticks, if the song was not playing.
    pub free: i64,
}

/// The journal of a recording under way. Until this is dropped, nobody takes the recording for
/// one that a crash has left.
#[derive(Debug)]
pub struct RecordingLog {
    path: PathBuf,
    log: File,
}

/// A recording that is whole, and not in the song yet.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedRecording {
    /// Its file in `recordings/`.
    pub path: PathBuf,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub passes: Vec<PlayedPass>,
    pub gaps: Vec<Gap>,
    pub too_loud: Vec<u64>,
}

/// What a crash has left of a recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Unfinished {
    /// `None` if that is lost. Then the sound is still there.
    pub info: Option<RecordingInfo>,
    pub recording: SavedRecording,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    /// Always the first.
    Recording {
        version: u32,
        track: u64,
        name: String,
        free: i64,
    },
    /// A pass has begun or ended. The last line about each of them counts.
    Pass(usize, PassData),
    /// The sound is in these files in `media/`, unless the recording itself is still there.
    Kept {
        name: String,
        sample_rate: u32,
        channels: u16,
        /// Each with how many frames it has.
        files: Vec<(String, u64)>,
        passes: Vec<PassData>,
        gaps: Vec<(u64, u64, u64)>,
        too_loud: Vec<u64>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
struct PassData {
    from: u64,
    /// `null` while it goes on.
    to: Option<u64>,
    tick: Option<i64>,
    skipped: u64,
    captured: i64,
    correction: i64,
}

impl PassData {
    fn new(pass: &PlayedPass, is_over: bool) -> Self {
        Self {
            from: pass.shown.start,
            to: is_over.then_some(pass.shown.end),
            tick: pass.tick,
            skipped: pass.skipped,
            captured: pass.captured,
            correction: pass.correction,
        }
    }

    /// If it has no end, it ends here.
    fn pass(&self, end: u64) -> PlayedPass {
        PlayedPass {
            shown: self.from..self.to.unwrap_or(end).min(end),
            tick: self.tick,
            skipped: self.skipped,
            captured: self.captured,
            correction: self.correction,
        }
    }
}

/// Everything that a journal says.
#[derive(Default)]
struct Notes {
    info: Option<RecordingInfo>,
    passes: Vec<PassData>,
    kept: Option<(SavedRecording, Vec<SoundFile>)>,
}

impl RecordingLog {
    /// Where the sound goes. The file is not there yet.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Notes that a pass has begun, or how it ended. `number` counts from 0.
    pub fn pass(&mut self, number: usize, pass: &PlayedPass, is_over: bool) -> io::Result<()> {
        append(
            &mut self.log,
            &Line::Pass(number, PassData::new(pass, is_over)),
        )
    }
}

/// Adds a line, and waits until it is on the disk.
fn append(log: &mut File, line: &Line) -> io::Result<()> {
    let mut text = serde_json::to_string(line)?;
    text.push('\n');
    log.write_all(text.as_bytes())?;
    log.sync_data()
}

fn log_of(path: &Path) -> PathBuf {
    path.with_extension("log")
}

/// A line that is damaged, or was cut short, is left out.
fn read_notes(path: &Path, media: &Path) -> Notes {
    let mut notes = Notes::default();
    let log = log_of(path);
    let text = safe_file::open(OpenOptions::new().read(true), &log)
        .and_then(|mut file| safe_file::read(&mut file, MOST_LOG, &log));
    let Ok(text) = text else {
        return notes;
    };
    for line in text.split(|byte| *byte == b'\n') {
        match serde_json::from_slice(line) {
            Ok(Line::Recording {
                version,
                track,
                name,
                free,
            }) if version <= VERSION && SoundFile::is_good_name(&name) => {
                let track = TrackId::new(track);
                notes.info = Some(RecordingInfo { track, name, free });
            }
            Ok(Line::Pass(number, pass)) if number == notes.passes.len() => {
                notes.passes.push(pass);
            }
            Ok(Line::Pass(number, pass)) => {
                if let Some(old) = notes.passes.get_mut(number) {
                    *old = pass;
                }
            }
            Ok(Line::Kept {
                name,
                sample_rate,
                channels,
                files,
                passes,
                gaps,
                too_loud,
            }) => {
                let frames = files.iter().map(|(_, frames)| frames).sum();
                let file = |(file, frames): (String, u64)| SoundFile {
                    file,
                    name: name.clone(),
                    sample_rate,
                    frames,
                };
                let files: Vec<_> = files.into_iter().map(file).collect();
                let has = |sound: &SoundFile| {
                    SoundFile::is_good_file(&sound.file) && media.join(&sound.file).is_file()
                };
                if !files.is_empty() && files.iter().all(has) {
                    let recording = SavedRecording {
                        path: path.to_owned(),
                        sample_rate,
                        channels,
                        frames,
                        passes: passes.iter().map(|pass| pass.pass(frames)).collect(),
                        gaps: gaps
                            .into_iter()
                            .map(|(at, silent, cut)| Gap { at, silent, cut })
                            .collect(),
                        too_loud,
                        name: name.clone(),
                    };
                    notes.kept = Some((recording, files));
                }
            }
            _ => {}
        }
    }
    notes
}

impl SavedRecording {
    /// Where to cut it, so that each part is a file that a song can have: where a pass begins,
    /// if one does in the second half of what fits. Returns how many frames each part has.
    fn parts(&self) -> Vec<u64> {
        let frame = u64::from(self.channels.max(1)) * 3;
        let most = (MOST_SOUND_BYTES / frame).min(Song::LONGEST_SOUND);
        let mut parts = Vec::new();
        let mut from = 0;
        while self.frames - from > most {
            let starts = self.passes.iter().map(|pass| pass.shown.start);
            let good = starts.filter(|start| (from + most / 2..=from + most).contains(start));
            let to = good.max().unwrap_or(from + most);
            parts.push(to - from);
            from = to;
        }
        parts.push(self.frames - from);
        parts
    }

    fn performance(&self, files: Vec<SoundFile>) -> Performance {
        Performance {
            files,
            passes: self.passes.clone(),
            gaps: self.gaps.clone(),
            too_loud: self.too_loud.clone(),
        }
    }
}

impl Project {
    fn recordings(&self) -> PathBuf {
        self.folder().join(FOLDER)
    }

    /// Notes down that a recording begins, before its first sample. Give its
    /// [`path`](RecordingLog::path) to the recorder after this.
    pub fn start_recording(&self, info: &RecordingInfo) -> io::Result<RecordingLog> {
        let folder = self.recordings();
        match fs::create_dir(&folder) {
            Ok(()) => sync_folder(self.folder()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        check_folder(&folder)?;
        let used = numbers(&folder)?;
        for number in used.last().map_or(1, |last| last.saturating_add(1)).. {
            let path = folder.join(format!("{number}.wav"));
            let mut log = match File::create_new(log_of(&path)) {
                Ok(log) => log,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            // Some network drives have no locks. Then only the app's own care keeps it safe.
            let _ = log.try_lock();
            let first = Line::Recording {
                version: VERSION,
                track: info.track.number(),
                name: info.name.clone(),
                free: info.free,
            };
            append(&mut log, &first)?;
            sync_folder(&folder);
            return Ok(RecordingLog { path, log });
        }
        Err(Error::other("there are too many recordings"))
    }

    /// Moves a recording to `media/`, in several files if it is too long for one. Then put it
    /// in the song with [`Song::record`], [`record`](Self::record) those edits, and
    /// [forget](Self::forget_recording) the recording. After a crash before that, it is found
    /// again. Fails if the disk does, and then the recording stays where it is.
    pub fn keep_recording(&mut self, recording: &SavedRecording) -> io::Result<Performance> {
        let media = self.media();
        if !recording.path.exists() {
            let notes = read_notes(&recording.path, media.folder());
            let (kept, files) = notes.kept.ok_or(ErrorKind::NotFound)?;
            return Ok(kept.performance(files));
        }
        let parts = recording.parts();
        let mut made = Vec::new();
        if parts.len() > 1 {
            let mut from = 0;
            for (number, frames) in parts.iter().enumerate() {
                let part = recording.path.with_extension(format!("part{number}"));
                copy_part(recording, from, *frames, &part)?;
                made.push((part, *frames));
                from += frames;
            }
        } else {
            made.push((recording.path.clone(), recording.frames));
        }
        let mut files = Vec::new();
        for (path, frames) in &made {
            files.push(SoundFile {
                file: media.name_for(path, "wav")?,
                name: recording.name.clone(),
                sample_rate: recording.sample_rate,
                frames: *frames,
            });
        }
        // Once the recording itself has gone, this says where its sound is.
        let gaps = recording
            .gaps
            .iter()
            .map(|gap| (gap.at, gap.silent, gap.cut));
        let passes = recording.passes.iter();
        let kept = Line::Kept {
            name: recording.name.clone(),
            sample_rate: recording.sample_rate,
            channels: recording.channels,
            files: files.iter().map(|f| (f.file.clone(), f.frames)).collect(),
            passes: passes.map(|pass| PassData::new(pass, true)).collect(),
            gaps: gaps.collect(),
            too_loud: recording.too_loud.clone(),
        };
        let mut options = OpenOptions::new();
        let log = options.append(true).create(true);
        append(&mut safe_file::open(log, &log_of(&recording.path))?, &kept)?;
        for ((path, _), sound) in made.iter().zip(&files) {
            media.adopt(path, &sound.file)?;
        }
        if made.len() > 1 {
            fs::remove_file(&recording.path)?;
        }
        sync_folder(&self.recordings());
        Ok(recording.performance(files))
    }

    /// Removes what is left of a recording in `recordings/`, once the song has it, or if nobody
    /// wants it.
    pub fn forget_recording(&self, path: &Path) -> io::Result<()> {
        let folder = self.recordings();
        check_folder(&folder)?;
        if path.parent() != Some(&folder) {
            let reason = "this is not a recording of this project";
            return Err(Error::new(ErrorKind::InvalidInput, reason));
        }
        for path in [path.to_owned(), log_of(path)] {
            match fs::remove_file(path) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// Finds the recordings that a crash has left, and makes them whole. Then
    /// [keep](Self::keep_recording) each of them. `song` is the one with its unsaved edits. What
    /// it has already is no longer needed here, and goes.
    pub fn unfinished_recordings(&self, song: &Song) -> Vec<Unfinished> {
        let folder = self.recordings();
        let numbers = check_folder(&folder).and_then(|()| numbers(&folder));
        let paths = numbers.unwrap_or_default().into_iter();
        let paths = paths.map(|number| folder.join(format!("{number}.wav")));
        paths
            .filter_map(|path| self.unfinished_recording(path, song))
            .collect()
    }

    fn unfinished_recording(&self, path: PathBuf, song: &Song) -> Option<Unfinished> {
        let log = safe_file::open(OpenOptions::new().read(true), &log_of(&path));
        if let Ok(log) = &log
            && matches!(log.try_lock(), Err(TryLockError::WouldBlock))
        {
            return None;
        }
        // Parts are only needed while they are made.
        for entry in fs::read_dir(self.recordings()).ok()?.flatten() {
            let other = entry.path();
            let ending = other
                .extension()
                .and_then(OsStr::to_str)
                .unwrap_or_default();
            if ending.starts_with("part") && other.file_stem() == path.file_stem() {
                let _ = fs::remove_file(other);
            }
        }
        let notes = read_notes(&path, self.media().folder());
        let repaired = match recording_file::repair(&path) {
            Ok(repaired) if repaired.frames > 0 => repaired,
            // Nothing was recorded.
            Ok(_) => {
                let _ = self.forget_recording(&path);
                return None;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let kept = notes.kept.filter(|(_, files)| {
                    let has = |file: &SoundFile| song.sound_files().any(|f| f.file == file.file);
                    !files.iter().all(has)
                });
                if kept.is_none() {
                    let _ = self.forget_recording(&path);
                }
                let (recording, _) = kept?;
                let info = notes.info;
                return Some(Unfinished { info, recording });
            }
            Err(_) => return None,
        };
        let end = repaired.frames;
        let nexts = notes.passes.iter().skip(1).map(|pass| pass.from.min(end));
        let ends = nexts.chain([end]);
        let passes = notes
            .passes
            .iter()
            .zip(ends)
            .map(|(pass, end)| pass.pass(end));
        let mut passes: Vec<_> = passes.filter(|pass| !pass.shown.is_empty()).collect();
        if passes.is_empty() {
            passes.push(PlayedPass {
                shown: 0..end,
                tick: None,
                skipped: 0,
                captured: 0,
                correction: 0,
            });
        }
        let name = notes.info.as_ref().map(|info| info.name.clone());
        Some(Unfinished {
            info: notes.info,
            recording: SavedRecording {
                path,
                name: name.unwrap_or_else(|| "Recording".into()),
                sample_rate: repaired.sample_rate,
                channels: repaired.channels,
                frames: end,
                passes,
                gaps: Vec::new(),
                too_loud: Vec::new(),
            },
        })
    }
}

/// Fails unless it is an ordinary folder. A link could lead to any of the user's own.
fn check_folder(folder: &Path) -> io::Result<()> {
    if fs::symlink_metadata(folder)?.is_dir() {
        return Ok(());
    }
    let reason = "“recordings” is not an ordinary folder, and could lead to something outside \
                  the project";
    Err(Error::new(ErrorKind::InvalidInput, reason))
}

/// Those of the recordings that are there, in order.
fn numbers(folder: &Path) -> io::Result<Vec<u64>> {
    let mut numbers = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let is_ours = path.extension().is_some_and(|e| e == "wav" || e == "log");
        let name = path.file_stem().and_then(OsStr::to_str).unwrap_or_default();
        // Only as it would be written here.
        let number = name.parse::<u64>().ok();
        numbers.extend(number.filter(|number| is_ours && number.to_string() == name));
    }
    numbers.sort_unstable();
    numbers.dedup();
    Ok(numbers)
}

/// Copies these frames of a recording to a file of their own. Not one bit of them changes.
fn copy_part(recording: &SavedRecording, from: u64, frames: u64, to: &Path) -> io::Result<()> {
    safe_file::replace(to)?;
    fs::remove_file(to)?;
    let mut file = RecordingFile::create(to, recording.sample_rate, recording.channels)?;
    let end = from + frames;
    let mut at = from;
    while at < end {
        let next = end.min(at + PIECE);
        file.append(&recording_file::read(&recording.path, at..next)?)?;
        at = next;
    }
    file.finish().map(drop)
}

#[test]
fn a_pass_is_written_in_a_form_that_people_can_read() {
    let pass = PassData::new(
        &PlayedPass {
            shown: 5..9,
            tick: Some(7),
            skipped: 0,
            captured: -3,
            correction: 441,
        },
        false,
    );
    let text = serde_json::to_string(&Line::Pass(2, pass)).unwrap();
    assert_eq!(
        text,
        "{\"pass\":[2,{\"from\":5,\"to\":null,\"tick\":7,\"skipped\":0,\"captured\":-3,\
         \"correction\":441}]}"
    );
}
