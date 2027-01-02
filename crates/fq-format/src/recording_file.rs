//! A sound file that grows while someone records, and survives a crash at any moment.
//!
//! It is an ordinary 24-bit WAV. A WAV says at its start how long it is, which nobody knows
//! yet, so [`save_length`](RecordingFile::save_length) writes that again and again. After a
//! crash, the file holds more sound than it says, and [`repair`] puts that right.
//!
//! The lengths in a WAV have 32 bits, which is enough for 4 GB, or about 8 hours of one
//! channel. A longer recording becomes an RF64, the form of WAV for long files. Room for the
//! larger numbers is there from the start, so nothing has to move.

use std::{
    fs::{File, OpenOptions},
    io::{self, Error, ErrorKind, Read, Seek, SeekFrom, Write},
    ops::Range,
    path::Path,
};

use crate::{
    project::sync_folder,
    safe_file,
    wav::{from_24_bits, in_24_bits},
};

/// Where the sound starts.
const HEADER: usize = 80;
const SAMPLE_BYTES: u64 = 3;
/// How much is read at a time.
const PIECE: u64 = 1 << 20;

/// Where a recording goes. Only tests use anything but a [`File`].
pub trait Store: Read + Write + Seek {
    fn resize(&mut self, length: u64) -> io::Result<()>;
    /// Returns once everything is safely on the disk.
    fn sync(&mut self) -> io::Result<()>;
}

impl Store for File {
    fn resize(&mut self, length: u64) -> io::Result<()> {
        self.set_len(length)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    sample_rate: u32,
    channels: u16,
}

impl Shape {
    fn frame_bytes(self) -> u64 {
        u64::from(self.channels) * SAMPLE_BYTES
    }

    fn header(self, frames: u64) -> [u8; HEADER] {
        let sound = frames.saturating_mul(self.frame_bytes());
        // Everything after the first two fields. A part of an odd length has a spare byte.
        let rest = (sound + sound % 2).saturating_add(HEADER as u64 - 8);
        let is_long = u32::try_from(rest).is_err();
        let short = |number: u64| if is_long { u32::MAX } else { number as u32 };
        let frame = self.channels * SAMPLE_BYTES as u16;

        let mut header = [0; HEADER];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            header[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(if is_long { b"RF64" } else { b"RIFF" });
        put(&short(rest).to_le_bytes());
        put(b"WAVE");
        // Programs skip a part called JUNK.
        put(if is_long { b"ds64" } else { b"JUNK" });
        put(&28_u32.to_le_bytes());
        for number in [rest, sound, frames] {
            put(&(if is_long { number } else { 0 }).to_le_bytes());
        }
        // No other part is long.
        put(&0_u32.to_le_bytes());
        put(b"fmt ");
        put(&16_u32.to_le_bytes());
        put(&1_u16.to_le_bytes());
        put(&self.channels.to_le_bytes());
        put(&self.sample_rate.to_le_bytes());
        put(&self.sample_rate.saturating_mul(frame.into()).to_le_bytes());
        put(&frame.to_le_bytes());
        put(&24_u16.to_le_bytes());
        put(b"data");
        put(&short(sound).to_le_bytes());
        header
    }

    /// `None` unless this is the start of a file that [`header`](Self::header) made. Its
    /// lengths may be wrong.
    fn read(header: &[u8; HEADER]) -> Option<Self> {
        let shape = Self {
            channels: u16::from_le_bytes(*header[58..].first_chunk()?),
            sample_rate: u32::from_le_bytes(*header[60..].first_chunk()?),
        };
        let same = shape.header(0);
        let is_ours = matches!(&header[..4], b"RIFF" | b"RF64")
            && matches!(&header[12..16], b"JUNK" | b"ds64")
            && header[8..12] == same[8..12]
            && header[16..20] == same[16..20]
            && header[48..76] == same[48..76]
            && matches!(shape.channels, 1 | 2)
            && shape.sample_rate > 0;
        is_ours.then_some(shape)
    }
}

/// A recording under way.
pub struct RecordingFile<S: Store = File> {
    store: S,
    shape: Shape,
    /// How many were written whole.
    frames: u64,
    bytes: Vec<u8>,
}

impl RecordingFile {
    /// Makes a new file, and never writes over one that is there.
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> io::Result<Self> {
        let store = File::create_new(path)?;
        let file = Self::on(store, sample_rate, channels)?;
        if let Some(folder) = path.parent() {
            sync_folder(folder);
        }
        Ok(file)
    }
}

impl<S: Store> RecordingFile<S> {
    fn on(store: S, sample_rate: u32, channels: u16) -> io::Result<Self> {
        if !matches!(channels, 1 | 2) || sample_rate == 0 {
            let why = "a recording has one or two channels and a sample rate";
            return Err(Error::new(ErrorKind::InvalidInput, why));
        }
        let shape = Shape {
            sample_rate,
            channels,
        };
        let mut file = Self {
            store,
            shape,
            frames: 0,
            bytes: Vec::new(),
        };
        file.save_length()?;
        Ok(file)
    }

    /// Adds sound, whose channels take turns. If this fails, for example because the disk is
    /// full, the file still holds everything before it, and can be [finished](Self::finish).
    pub fn append(&mut self, samples: &[f32]) -> io::Result<()> {
        let frames = samples.len() as u64 / u64::from(self.shape.channels);
        self.bytes.clear();
        self.bytes
            .extend(samples.iter().flat_map(|sample| in_24_bits(*sample)));
        // An earlier failure may have left a part of a frame here.
        self.store.seek(SeekFrom::Start(self.end()))?;
        let whole = frames.saturating_mul(self.shape.frame_bytes()) as usize;
        self.store.write_all(&self.bytes[..whole])?;
        self.frames += frames;
        Ok(())
    }

    /// Writes down how long the file is now, and waits until all of it is safely on the disk.
    /// Call this about once a second.
    pub fn save_length(&mut self) -> io::Result<()> {
        self.store.seek(SeekFrom::Start(0))?;
        self.store.write_all(&self.shape.header(self.frames))?;
        self.store.sync()
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Ends the file with its last whole frame. Dropping it instead leaves it as a crash would.
    pub fn finish(mut self) -> io::Result<S> {
        finish(&mut self.store, self.shape, self.frames)?;
        Ok(self.store)
    }

    fn end(&self) -> u64 {
        HEADER as u64 + self.frames * self.shape.frame_bytes()
    }
}

fn finish(store: &mut impl Store, shape: Shape, frames: u64) -> io::Result<()> {
    let sound = frames * shape.frame_bytes();
    store.resize(HEADER as u64 + sound)?;
    // The spare byte of an odd length. A full disk may have no room for it, and every program
    // can do without.
    if sound % 2 == 1 {
        let _ = store.resize(HEADER as u64 + sound + 1);
    }
    store.seek(SeekFrom::Start(0))?;
    store.write_all(&shape.header(frames))?;
    store.sync()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repaired {
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: u64,
    /// Whether anything had to be changed, because the recording was cut off.
    pub was_damaged: bool,
}

/// Makes a recording whole that a crash or a power cut may have ended. Keeps every whole frame
/// that reached the disk. Changes nothing in a file that is whole. Fails with
/// [`ErrorKind::InvalidData`], and leaves the file alone, if [`RecordingFile`] did not make it.
///
/// Nobody may be writing to the file.
pub fn repair(path: &Path) -> io::Result<Repaired> {
    let (mut file, shape, sound) = open(OpenOptions::new().read(true).write(true), path)?;
    safe_file::check_only_name(&file, path)?;
    let frames = sound / shape.frame_bytes();
    file.seek(SeekFrom::Start(0))?;
    let mut header = [0; HEADER];
    file.read_exact(&mut header)?;
    let whole = frames * shape.frame_bytes();
    let was_damaged = header != shape.header(frames) || sound > whole + whole % 2;
    if was_damaged {
        finish(&mut file, shape, frames)?;
    }
    Ok(Repaired {
        sample_rate: shape.sample_rate,
        channels: shape.channels,
        frames,
        was_damaged,
    })
}

/// Reads these frames of a recording, or as many of them as there are. The channels take
/// turns. Works while the file is being written, and for any length of file.
pub fn read(path: &Path, frames: Range<u64>) -> io::Result<Vec<f32>> {
    let (mut file, shape, sound) = open(OpenOptions::new().read(true), path)?;
    let frame = shape.frame_bytes();
    let end = frames.end.min(sound / frame);
    let start = frames.start.min(end);
    file.seek(SeekFrom::Start(HEADER as u64 + start * frame))?;
    let mut left = (end - start) * frame;
    let mut samples = Vec::with_capacity((left / SAMPLE_BYTES) as usize);
    let mut piece = Vec::new();
    while left > 0 {
        // Whole samples only.
        let length = left.min(PIECE - PIECE % SAMPLE_BYTES);
        piece.resize(length as usize, 0);
        file.read_exact(&mut piece)?;
        let (stored, _) = piece.as_chunks::<3>();
        samples.extend(stored.iter().map(|stored| from_24_bits(*stored)));
        left -= length;
    }
    Ok(samples)
}

/// Opens a recording, and finds out how many bytes follow its header.
fn open(options: &mut OpenOptions, path: &Path) -> io::Result<(File, Shape, u64)> {
    let mut file = safe_file::open(options, path)?;
    let not_ours = || Error::new(ErrorKind::InvalidData, "this is not one of our recordings");
    let sound = file.metadata()?.len().checked_sub(HEADER as u64);
    let sound = sound.ok_or_else(not_ours)?;
    let mut header = [0; HEADER];
    file.read_exact(&mut header)?;
    let shape = Shape::read(&header).ok_or_else(not_ours)?;
    Ok((file, shape, sound))
}

#[cfg(test)]
mod tests;
