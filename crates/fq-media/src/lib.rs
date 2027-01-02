//! Reads sound files into memory.
//!
//! The files come from anywhere, so no number in one is trusted: each length is checked
//! before it is used, and nothing is reserved for sound that is not there.

mod aiff;
mod compressed;
mod long;
mod overview;
mod parts;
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
/// The longest sound that [`read`] gives, in seconds.
pub const MOST_SECONDS: u32 = 300;
/// The same for [`read_long`].
pub const MOST_LONG_SECONDS: u32 = 600;
/// The samples for each side of [`MOST_SECONDS`] at 48,000 a second.
pub const MOST_FRAMES: usize = 14_400_000;
/// The same for [`MOST_LONG_SECONDS`].
pub const MOST_LONG_FRAMES: usize = 28_800_000;
/// The largest file to read, in bytes. Check this before loading a file for [`read`]. Ten
/// minutes of stereo at 192,000 samples a second, with 32 bits each, fit.
pub const MOST_BYTES: u64 = 1 << 30;

/// How many samples each side of a sound can have.
#[derive(Clone, Copy, Debug)]
struct Most {
    seconds: u32,
    /// This many, even if they last longer than `seconds`.
    frames: usize,
}

impl Most {
    fn minutes(seconds: u32) -> Self {
        Self { seconds, frames: 0 }
    }

    /// At this rate, which is one that a file can have.
    fn at(self, rate: u32) -> usize {
        self.frames
            .max((u64::from(self.seconds) * u64::from(rate)) as usize)
    }
}

/// Reads a whole file. Looks at what is in it, never at its name. The sound can last
/// [`MOST_SECONDS`] at any sample rate.
pub fn read(file: &[u8]) -> Result<Audio, Refused> {
    read_decimals(file, Most::minutes(MOST_SECONDS))
}

/// As [`read`], for a file that a song already has. It may also have [`MOST_FRAMES`] samples
/// that last longer, as songs from before do.
pub fn read_saved(file: &[u8]) -> Result<Audio, Refused> {
    let most = Most {
        seconds: MOST_SECONDS,
        frames: MOST_FRAMES,
    };
    read_decimals(file, most)
}

/// As [`read`], for a sound with up to this many samples on each side. Nothing is reserved
/// for samples that are not there.
pub fn read_up_to(file: &[u8], most_frames: usize) -> Result<Audio, Refused> {
    let most = Most {
        seconds: 0,
        frames: most_frames,
    };
    read_decimals(file, most)
}

fn read_decimals(file: &[u8], most: Most) -> Result<Audio, Refused> {
    let sound = read_within(file, most)?;
    Ok(Audio {
        sample_rate: sound.sample_rate,
        left: sound.left.into_decimals(),
        right: sound.right.map(Samples::into_decimals),
    })
}

/// As [`read`], for a sound on the timeline. It may be longer, and takes as little memory as it
/// can without changing any sample.
pub fn read_long(file: &[u8]) -> Result<LongAudio, Refused> {
    Ok(read_within(file, Most::minutes(MOST_LONG_SECONDS))?.smaller())
}

/// As [`read_saved`], for the timeline.
pub fn read_saved_long(file: &[u8]) -> Result<LongAudio, Refused> {
    let most = Most {
        seconds: MOST_LONG_SECONDS,
        frames: MOST_LONG_FRAMES,
    };
    Ok(read_within(file, most)?.smaller())
}

fn read_within(file: &[u8], most: Most) -> Result<LongAudio, Refused> {
    match (file.get(..4), file.get(8..12)) {
        (Some(b"RIFF"), Some(b"WAVE")) => wav::read(file, most),
        (Some(b"FORM"), Some(b"AIFF")) => aiff::read(file, false, most),
        (Some(b"FORM"), Some(b"AIFC")) => aiff::read(file, true, most),
        _ => compressed::read(file, most),
    }
}
