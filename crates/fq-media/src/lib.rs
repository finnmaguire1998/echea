//! Reads sound files into memory.
//!
//! The files come from anywhere, so no number in one is trusted: each length is checked
//! before it is used, and nothing is reserved for sound that is not there.
//!
//! [`recording`] writes them.

mod aiff;
mod compressed;
mod long;
mod overview;
mod parts;
pub mod recording;
mod refused;
mod samples;
mod wav;

pub use long::{LongAudio, Samples};
pub use overview::Overview;
pub use refused::Refused;

/// A sound in memory, at the sample rate of its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    pub sample_rate: u32,
    pub left: Vec<f32>,
    /// `None` if the file has one channel. Otherwise as long as `left`.
    pub right: Option<Vec<f32>>,
}

impl Audio {
    /// The same samples, in as little memory as they fit in without any change.
    pub fn compact(self) -> LongAudio {
        LongAudio {
            sample_rate: self.sample_rate,
            left: Samples::Decimal(self.left),
            right: self.right.map(Samples::Decimal),
        }
        .smaller()
    }
}

/// The endings of files that this can read, in lower case. The app's file window uses it.
pub const EXTENSIONS: &[&str] = &[
    "wav", "wave", "aif", "aiff", "aifc", "mp3", "m4a", "ogg", "flac",
];
/// The most samples for each side that [`read`] gives. 5 minutes at 48,000 a second.
pub const MOST_FRAMES: usize = 14_400_000;
/// The same for [`read_long`]. 10 minutes at 48,000 a second.
pub const MOST_LONG_FRAMES: usize = 28_800_000;
/// The largest file to read, in bytes. Check this before loading a file for [`read`].
pub const MOST_BYTES: u64 = 512 << 20;

/// Reads a whole file. Looks at what is in it, never at its name.
pub fn read(file: &[u8]) -> Result<Audio, Refused> {
    read_up_to(file, MOST_FRAMES)
}

/// As [`read`], for a sound with up to this many samples on each side. Nothing is reserved
/// for samples that are not there.
pub fn read_up_to(file: &[u8], most_frames: usize) -> Result<Audio, Refused> {
    let sound = read_within(file, most_frames)?;
    Ok(Audio {
        sample_rate: sound.sample_rate,
        left: sound.left.into_decimals(),
        right: sound.right.map(Samples::into_decimals),
    })
}

/// As [`read`], for a sound on the timeline. It may be longer, and takes as little memory as it
/// can without changing any sample.
pub fn read_long(file: &[u8]) -> Result<LongAudio, Refused> {
    Ok(read_within(file, MOST_LONG_FRAMES)?.smaller())
}

/// Each side can have `most` samples.
fn read_within(file: &[u8], most: usize) -> Result<LongAudio, Refused> {
    match (file.get(..4), file.get(8..12)) {
        (Some(b"RIFF" | b"RF64"), Some(b"WAVE")) => wav::read(file, most),
        (Some(b"FORM"), Some(b"AIFF")) => aiff::read(file, false, most),
        (Some(b"FORM"), Some(b"AIFC")) => aiff::read(file, true, most),
        _ => compressed::read(file, most),
    }
}
