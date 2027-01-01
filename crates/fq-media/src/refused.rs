use std::error::Error;
use std::fmt::{Display, Formatter, Result};

/// Why a file was refused. Each has a sentence for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not a kind of file that this can read.
    Unknown,
    /// The right kind, but stored in a way that this cannot read, such as "ADPCM".
    Unsupported(String),
    Damaged,
    /// There is no sound in it.
    Empty,
    /// In seconds. `most` depends on the file's sample rate.
    TooLong {
        seconds: u32,
        most: u32,
    },
    /// It has more than two channels.
    TooManyChannels(u16),
}

impl Display for Refused {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        match self {
            Self::Unknown => {
                f.write_str("Echea cannot read this kind of file. Try a WAV or an AIFF.")
            }
            Self::Unsupported(kind) => write!(
                f,
                "This sound is stored as {kind}, which Echea cannot read. Try a plain WAV."
            ),
            Self::Damaged => f.write_str("This sound file is damaged."),
            Self::Empty => f.write_str("There is no sound in this file."),
            Self::TooLong { seconds, most } => write!(
                f,
                "This sound is {} long. The longest that fits is {}.",
                Time(*seconds),
                Time(*most)
            ),
            Self::TooManyChannels(channels) => write!(
                f,
                "This sound has {channels} channels. Echea can read one or two."
            ),
        }
    }
}

impl Error for Refused {}

/// A number of seconds, in words.
struct Time(u32);

impl Display for Time {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let count = |f: &mut Formatter<'_>, number, unit| {
            let plural = if number == 1 { "" } else { "s" };
            write!(f, "{number} {unit}{plural}")
        };
        let (minutes, seconds) = (self.0 / 60, self.0 % 60);
        if minutes > 0 {
            count(f, minutes, "minute")?;
        }
        if minutes > 0 && seconds > 0 {
            f.write_str(" and ")?;
        }
        if minutes == 0 || seconds > 0 {
            count(f, seconds, "second")?;
        }
        Ok(())
    }
}
