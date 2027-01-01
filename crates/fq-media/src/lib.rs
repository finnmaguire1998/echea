//! Reads sound files into memory.
//!
//! The files come from anywhere, so no number in one is trusted: each length is checked
//! before it is used, and nothing is reserved for sound that is not there.

mod aiff;
mod compressed;
mod parts;
pub mod peaks;
mod refused;
mod samples;
mod wav;

pub use refused::Refused;

/// A sound in memory, at the sample rate of its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    pub sample_rate: u32,
    pub left: Vec<f32>,
    /// `None` if the file has one channel. Otherwise as long as `left`.
    pub right: Option<Vec<f32>>,
}

/// The endings of files that this can read, in lower case. The app's file window uses it.
pub const EXTENSIONS: &[&str] = &[
    "wav", "wave", "aif", "aiff", "aifc", "mp3", "m4a", "ogg", "flac",
];
/// The most samples for each side. 5 minutes at 48,000 a second.
pub const MOST_FRAMES: usize = 14_400_000;
/// The largest file to read, in bytes. Check this before loading a file for [`read`].
pub const MOST_BYTES: u64 = 512 << 20;

/// Reads a whole file. Looks at what is in it, never at its name.
pub fn read(file: &[u8]) -> Result<Audio, Refused> {
    match (file.get(..4), file.get(8..12)) {
        (Some(b"RIFF"), Some(b"WAVE")) => wav::read(file),
        (Some(b"FORM"), Some(b"AIFF")) => aiff::read(file, false),
        (Some(b"FORM"), Some(b"AIFC")) => aiff::read(file, true),
        _ => compressed::read(file),
    }
}
