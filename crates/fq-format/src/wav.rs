//! Sound files that any program can play.

use std::io::{self, Error, ErrorKind, Write};

use crate::Tags;

const CHANNELS: u16 = 2;
/// Each sample takes three bytes.
const SAMPLE_BITS: u16 = 24;
const HEADER: usize = 44;
/// What a sample of 1 is stored as, if it fits. Sound files that are read count in the same way,
/// so what came from one is stored exactly as it was.
const FULL_LEVEL: f32 = 8_388_608.0;
/// The largest number that 24 bits can hold.
const LARGEST: i32 = 8_388_607;

/// Writes a 24-bit stereo WAV. Samples beyond full level are limited to it, and one that is
/// not a number becomes silence. Fails if the sides differ in length, or if the sound is too
/// long for a WAV.
///
/// It writes a few bytes at a time, so give it something that collects them.
pub fn write_stereo(
    out: &mut impl Write,
    sample_rate: u32,
    left: &[f32],
    right: &[f32],
) -> io::Result<()> {
    write_tagged(out, sample_rate, left, right, &Tags::default())
}

/// As [`write_stereo`], with what the file says about itself after the sound. Without
/// anything to say, the file is the same byte for byte.
pub fn write_tagged(
    out: &mut impl Write,
    sample_rate: u32,
    left: &[f32],
    right: &[f32],
    tags: &Tags,
) -> io::Result<()> {
    if left.len() != right.len() {
        return Err(refused("the left and right differ in length"));
    }
    let blocks = tags.wav_blocks();
    out.write_all(&header(sample_rate, left.len(), blocks.len())?)?;
    for (left, right) in left.iter().zip(right) {
        for sample in [left, right] {
            // The cast turns what is not a number into 0.
            let stored = (sample * FULL_LEVEL).round() as i32;
            let stored = stored.clamp(-LARGEST - 1, LARGEST);
            out.write_all(&stored.to_le_bytes()[..3])?;
        }
    }
    out.write_all(&blocks)
}

/// Writes a WAV that holds these 16-bit samples exactly, with one channel, or two if there is
/// a right one.
pub fn write_16_bits(
    out: &mut impl Write,
    sample_rate: u32,
    left: &[i16],
    right: Option<&[i16]>,
) -> io::Result<()> {
    let sides = sides(left, right)?;
    out.write_all(&header_of(sample_rate, sides.len(), 16, left.len(), 0)?)?;
    for at in 0..left.len() {
        for side in &sides {
            out.write_all(&side[at].to_le_bytes())?;
        }
    }
    Ok(())
}

/// As [`write_16_bits`], for samples where 1 is full level, which are kept as they are.
pub fn write_decimals(
    out: &mut impl Write,
    sample_rate: u32,
    left: &[f32],
    right: Option<&[f32]>,
) -> io::Result<()> {
    let sides = sides(left, right)?;
    out.write_all(&header_of(sample_rate, sides.len(), 32, left.len(), 0)?)?;
    for at in 0..left.len() {
        for side in &sides {
            out.write_all(&side[at].to_le_bytes())?;
        }
    }
    Ok(())
}

fn sides<'a, T>(left: &'a [T], right: Option<&'a [T]>) -> io::Result<Vec<&'a [T]>> {
    if right.is_some_and(|right| right.len() != left.len()) {
        return Err(refused("the left and right differ in length"));
    }
    Ok([Some(left), right].into_iter().flatten().collect())
}

/// `after` is how many bytes follow the sound.
fn header(sample_rate: u32, frames: usize, after: usize) -> io::Result<[u8; HEADER]> {
    header_of(sample_rate, CHANNELS.into(), SAMPLE_BITS, frames, after)
}

/// `bits` of 32 means samples with decimals, and fewer mean whole numbers.
fn header_of(
    sample_rate: u32,
    channels: usize,
    bits: u16,
    frames: usize,
    after: usize,
) -> io::Result<[u8; HEADER]> {
    let too_long = || refused("the sound is too long for a WAV");
    let channels = u16::try_from(channels).map_err(|_| refused("too many channels"))?;
    let frame = channels * bits / 8;
    let data = frames.checked_mul(frame.into()).ok_or_else(too_long)?;
    let data = u32::try_from(data).map_err(|_| too_long())?;
    // Everything after these first two fields.
    let after = u32::try_from(after).map_err(|_| too_long())?;
    let rest = data.checked_add(HEADER as u32 - 8);
    let rest = rest.and_then(|rest| rest.checked_add(after));
    let rest = rest.ok_or_else(too_long)?;
    let bytes_a_second = sample_rate.checked_mul(frame.into());
    let bytes_a_second = bytes_a_second.ok_or_else(|| refused("the sample rate is too high"))?;

    let mut header = [0; HEADER];
    let mut at = 0;
    let mut put = |bytes: &[u8]| {
        header[at..at + bytes.len()].copy_from_slice(bytes);
        at += bytes.len();
    };
    put(b"RIFF");
    put(&rest.to_le_bytes());
    put(b"WAVEfmt ");
    // How long the description of the format is.
    put(&16_u32.to_le_bytes());
    // Plain samples, or samples with decimals.
    put(&(if bits == 32 { 3_u16 } else { 1 }).to_le_bytes());
    put(&channels.to_le_bytes());
    put(&sample_rate.to_le_bytes());
    put(&bytes_a_second.to_le_bytes());
    put(&frame.to_le_bytes());
    put(&bits.to_le_bytes());
    put(b"data");
    put(&data.to_le_bytes());
    Ok(header)
}

fn refused(why: &str) -> Error {
    Error::new(ErrorKind::InvalidInput, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_file_has_exactly_these_bytes() {
        let mut file = Vec::new();
        write_stereo(&mut file, 48_000, &[0.5, -0.5], &[0.0, 1.0]).unwrap();
        #[rustfmt::skip]
        let expected = [
            b'R', b'I', b'F', b'F', 48, 0, 0, 0, b'W', b'A', b'V', b'E',
            // 16 bytes about the format: plain samples, 2 channels, 48,000 frames
            // and 288,000 bytes a second, 6 bytes in a frame, 24 bits in a sample.
            b'f', b'm', b't', b' ', 16, 0, 0, 0, 1, 0, 2, 0,
            0x80, 0xBB, 0, 0, 0x00, 0x65, 0x04, 0, 6, 0, 24, 0,
            b'd', b'a', b't', b'a', 12, 0, 0, 0,
            // 4,194,304, 0, -4,194,304 and 8,388,607.
            0, 0, 0x40, 0, 0, 0, 0, 0, 0xC0, 0xFF, 0xFF, 0x7F,
        ];
        assert_eq!(file, expected);
    }

    #[test]
    fn samples_are_limited_and_rounded() {
        let mut file = Vec::new();
        let left = [0.0, 1.0, -1.0, 2.0, f32::NAN];
        write_stereo(&mut file, 48_000, &left, &[0.0; 5]).unwrap();
        assert_eq!(file.len(), 44 + 5 * 6);
        let stored: Vec<_> = file[44..]
            .chunks(6)
            .map(|f| i32::from_le_bytes([0, f[0], f[1], f[2]]) >> 8)
            .collect();
        assert_eq!(stored, [0, 8_388_607, -8_388_608, 8_388_607, 0]);
    }

    #[test]
    fn what_came_from_a_file_is_stored_as_it_was() {
        let numbers = [1, -1, 4_194_305, 8_388_606, -8_388_607, 32_767 * 256];
        let left = numbers.map(|number| number as f32 / 8_388_608.0);
        let mut file = Vec::new();
        write_stereo(&mut file, 48_000, &left, &[0.0; 6]).unwrap();
        let stored = file[44..].chunks(6);
        let stored = stored.map(|f| i32::from_le_bytes([0, f[0], f[1], f[2]]) >> 8);
        assert!(stored.eq(numbers));
    }

    #[test]
    fn what_a_wav_cannot_hold_is_refused() {
        let mut file = Vec::new();
        assert!(write_stereo(&mut file, 48_000, &[0.0; 2], &[0.0; 3]).is_err());
        assert!(file.is_empty());
        // The lengths in the header have 32 bits.
        let most = (u32::MAX as usize - 36) / 6;
        assert!(header(48_000, most, 0).is_ok());
        assert!(header(48_000, most + 1, 0).is_err());
        assert!(header(48_000, usize::MAX, 0).is_err());
        assert!(header(u32::MAX, 1, 0).is_err());
    }

    #[test]
    fn no_sound_is_still_a_file() {
        let mut file = Vec::new();
        write_stereo(&mut file, 48_000, &[], &[]).unwrap();
        assert_eq!(file.len(), HEADER);
    }

    /// The blocks of a file after its header: each name with what is in it.
    fn blocks(mut rest: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut found = Vec::new();
        while !rest.is_empty() {
            let length = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
            let name = String::from_utf8(rest[..4].to_vec()).unwrap();
            found.push((name, rest[8..8 + length].to_vec()));
            rest = &rest[8 + length + length % 2..];
        }
        found
    }

    fn tags() -> Tags {
        Tags {
            title: "Évening – “one”".into(),
            artist: "Zoë".into(),
            album: String::new(),
            year: "2027".into(),
            picture: Some(vec![0xFF, 0xD8, 0xFF, 7, 9]),
        }
    }

    #[test]
    fn tags_follow_the_sound_and_leave_it_alone() {
        let (left, right) = ([0.5, -0.5], [0.0, 1.0]);
        let mut plain = Vec::new();
        write_stereo(&mut plain, 48_000, &left, &right).unwrap();
        let mut tagged = Vec::new();
        write_tagged(&mut tagged, 48_000, &left, &right, &tags()).unwrap();
        // Only the length of the whole differs before the added blocks.
        assert_eq!(tagged[8..plain.len()], plain[8..]);
        let whole = u32::from_le_bytes(tagged[4..8].try_into().unwrap()) as usize;
        assert_eq!(whole + 8, tagged.len());

        let found = blocks(&tagged[plain.len()..]);
        let names: Vec<_> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["LIST", "id3 "]);
        let info = &found[0].1;
        assert_eq!(&info[..4], b"INFO");
        let info = blocks(&info[4..]);
        let text = |name: &str| {
            let (_, body) = info.iter().find(|(found, _)| found == name)?;
            Some(String::from_utf8(body.strip_suffix(&[0])?.to_vec()).unwrap())
        };
        assert_eq!(text("INAM").as_deref(), Some("Évening – “one”"));
        assert_eq!(text("IART").as_deref(), Some("Zoë"));
        assert_eq!(text("ICRD").as_deref(), Some("2027"));
        assert_eq!(text("IPRD"), None);
    }

    #[test]
    fn the_id3_tag_holds_the_texts_and_the_picture() {
        let mut file = Vec::new();
        write_tagged(&mut file, 48_000, &[], &[], &tags()).unwrap();
        let tag = blocks(&file[HEADER..]).pop().unwrap().1;
        assert_eq!(&tag[..6], b"ID3\x03\0\0");
        let size = tag[6..10]
            .iter()
            .fold(0, |size, b| (size << 7) | usize::from(*b));
        assert_eq!(size, tag.len() - 10);
        let mut rest = &tag[10..];
        let mut frames = Vec::new();
        while !rest.is_empty() {
            let length = u32::from_be_bytes(rest[4..8].try_into().unwrap()) as usize;
            let name = String::from_utf8(rest[..4].to_vec()).unwrap();
            frames.push((name, rest[10..10 + length].to_vec()));
            rest = &rest[10 + length..];
        }
        let names: Vec<_> = frames.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["TIT2", "TPE1", "TYER", "APIC"]);
        let title = &frames[0].1;
        assert_eq!(title[..3], [1, 0xFF, 0xFE]);
        let units: Vec<_> = title[3..]
            .chunks(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), "Évening – “one”");
        assert_eq!(frames[3].1, b"\0image/jpeg\0\x03\0\xFF\xD8\xFF\x07\x09");
    }

    #[test]
    fn nothing_to_say_changes_nothing() {
        let mut plain = Vec::new();
        write_stereo(&mut plain, 48_000, &[0.25], &[0.25]).unwrap();
        let mut tagged = Vec::new();
        write_tagged(&mut tagged, 48_000, &[0.25], &[0.25], &Tags::default()).unwrap();
        assert_eq!(plain, tagged);
    }
}
