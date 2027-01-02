//! WAV files. The smallest byte of every number comes first.

use crate::parts::Parts;
use crate::samples::{Format, Numbers};
use crate::{LongAudio, Most, Refused};

const WHOLE: u16 = 1;
const DECIMAL: u16 = 3;
/// The real kind is further on.
const EXTENSIBLE: u16 = 0xFFFE;
/// What follows the real kind when it is one of the numbers above.
const ORDINARY: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];

pub(crate) fn read(file: &[u8], most: Most) -> Result<LongAudio, Refused> {
    let mut format = None;
    let mut sound = None;
    for part in Parts::new(file, u32::from_le_bytes).ok_or(Refused::Damaged)? {
        match &part.name {
            b"fmt " if format.is_none() => format = Some(read_format(part.contents)?),
            b"data" if sound.is_none() => sound = Some(part.sound(0)),
            _ => {}
        }
        if let (Some(format), Some(sound)) = (&format, sound) {
            return format.read(sound, most);
        }
    }
    // Nothing says that it has sound.
    format.ok_or(Refused::Damaged)?.read(&[], most)
}

fn read_format(part: &[u8]) -> Result<Format, Refused> {
    let two = |at| two_bytes(part, at).ok_or(Refused::Damaged);
    let rate = part.get(4..).and_then(|p| p.first_chunk());
    let sample_rate = u32::from_le_bytes(*rate.ok_or(Refused::Damaged)?);
    let (channels, frame, bits) = (two(2)?, two(12)?, two(14)?);
    let kind = match two(0)? {
        EXTENSIBLE if part.get(26..40) == Some(&ORDINARY) => two(24)?,
        kind => kind,
    };
    let numbers = match kind {
        WHOLE if bits == 8 => Numbers::Unsigned8,
        WHOLE => Numbers::whole(bits)?,
        DECIMAL => Numbers::decimal(bits)?,
        _ => return Err(Refused::Unsupported(name(kind))),
    };
    let format = Format {
        sample_rate,
        channels,
        numbers,
        largest_first: false,
    };
    // If they disagree, either could be right, and the wrong one gives very loud noise.
    // More channels are refused later, for a clearer reason.
    if channels <= 2 && format.frame() != usize::from(frame) {
        return Err(Refused::Damaged);
    }
    Ok(format)
}

fn name(kind: u16) -> String {
    match kind {
        0x02 | 0x11 => "ADPCM".into(),
        0x06 => "A-law".into(),
        0x07 => "µ-law".into(),
        0x55 => "MP3".into(),
        _ => format!("WAV type {kind}"),
    }
}

fn two_bytes(part: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*part.get(at..)?.first_chunk()?))
}
