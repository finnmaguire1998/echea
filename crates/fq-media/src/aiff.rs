//! AIFF files, and AIFC, which can store sound in more ways. The largest byte of every
//! number comes first, except in the sound of some AIFCs.

use crate::parts::Parts;
use crate::samples::{Format, Numbers};
use crate::{LongAudio, Most, Refused};

pub(crate) fn read(file: &[u8], names_its_kind: bool, most: Most) -> Result<LongAudio, Refused> {
    let mut format = None;
    let mut sound = None;
    for part in Parts::new(file, u32::from_be_bytes).ok_or(Refused::Damaged)? {
        match &part.name {
            b"COMM" if format.is_none() => {
                format = Some(read_format(part.contents, names_its_kind)?);
            }
            // Two numbers come before the sound.
            b"SSND" if sound.is_none() => sound = Some(find_sound(part.sound(8))?),
            _ => {}
        }
        if let (Some((format, frames)), Some(sound)) = (&format, sound) {
            // Some recorders never fill this in.
            let sound = match *frames as usize {
                0 => sound,
                frames => &sound[..sound.len().min(frames.saturating_mul(format.frame()))],
            };
            return format.read(sound, most);
        }
    }
    // An AIFF without sound may leave its part out.
    format.ok_or(Refused::Damaged)?.0.read(&[], most)
}

/// The first number says how many bytes to skip. The second is only for the writer.
/// Both may be missing if there is no sound.
fn find_sound(part: &[u8]) -> Result<&[u8], Refused> {
    if part.is_empty() {
        return Ok(part);
    }
    let (skip, _) = part.split_first_chunk().ok_or(Refused::Damaged)?;
    let start = (u32::from_be_bytes(*skip) as usize).saturating_add(8);
    part.get(start..).ok_or(Refused::Damaged)
}

/// How the sound is stored, and how many frames the file says there are.
fn read_format(part: &[u8], names_its_kind: bool) -> Result<(Format, u32), Refused> {
    let (channels, rest) = part.split_first_chunk().ok_or(Refused::Damaged)?;
    let (frames, rest) = rest.split_first_chunk().ok_or(Refused::Damaged)?;
    let (bits, rest) = rest.split_first_chunk().ok_or(Refused::Damaged)?;
    let (sample_rate, rest) = rest.split_first_chunk().ok_or(Refused::Damaged)?;
    let bits = u16::from_be_bytes(*bits);
    let kind = if names_its_kind {
        rest.first_chunk().ok_or(Refused::Damaged)?
    } else {
        b"NONE"
    };
    let numbers = match kind {
        b"NONE" | b"twos" | b"sowt" => Numbers::whole(bits)?,
        // Some writers give another number of bits, but the name is enough.
        b"in24" => Numbers::Whole24,
        b"in32" => Numbers::Whole32,
        b"fl32" | b"FL32" => Numbers::Decimal32,
        b"fl64" | b"FL64" => Numbers::Decimal64,
        _ => return Err(Refused::Unsupported(name(*kind))),
    };
    let format = Format {
        sample_rate: whole_rate(*sample_rate).ok_or(Refused::Damaged)?,
        channels: u16::from_be_bytes(*channels),
        numbers,
        largest_first: kind != b"sowt",
    };
    Ok((format, u32::from_be_bytes(*frames)))
}

fn name(kind: [u8; 4]) -> String {
    match &kind {
        b"ulaw" | b"ULAW" => "µ-law".into(),
        b"alaw" | b"ALAW" => "A-law".into(),
        b"ima4" => "ADPCM".into(),
        b"    " => "an unknown kind".into(),
        _ => {
            // The user will read this, and it could be anything.
            let printable = |b: u8| b == b' ' || b.is_ascii_graphic();
            let name = kind.map(|b| if printable(b) { b.into() } else { '?' });
            String::from_iter(name).trim_end().into()
        }
    }
}

/// The nearest whole number to a decimal of 80 bits: a sign and a power of two in 16 bits,
/// then 64 binary digits, of which the first is worth that power. `None` if it is below 1,
/// or does not fit.
fn whole_rate(bytes: [u8; 10]) -> Option<u32> {
    let [a, b, digits @ ..] = bytes;
    // With the sign set, this is far too large.
    let power = u32::from(u16::from_be_bytes([a, b])).checked_sub(16_383)?;
    if power > 31 {
        return None;
    }
    // One more digit than is needed, to round by.
    let doubled = u64::from_be_bytes(digits) >> (62 - power);
    u32::try_from(doubled.div_ceil(2)).ok()
}
