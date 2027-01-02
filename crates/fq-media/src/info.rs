//! What a file says about its sound besides the sound itself: its tempo, its key, the note it
//! was recorded at and the part that repeats.
//!
//! The files come from strangers. Every number is checked, and anything that is wrong is left
//! out, so that the sound still plays. Nothing here unpacks any sound, so it is quick.

use std::borrow::Cow;

use crate::parts::Parts;

/// The tempos that a file can give, in beats a minute.
const TEMPOS: std::ops::RangeInclusive<f64> = 20.0..=300.0;
/// The most parts, blocks or tags to go through, so that a file of nothing takes no time.
const MOST_PARTS: usize = 1_000;
/// The longest text of a tag that is worth reading.
const MOST_TEXT: usize = 64;
/// The largest list of comments in an Ogg file to put together, in bytes.
const MOST_COMMENTS: usize = 1 << 20;

/// What a file says. Each is `None` if it says nothing, or something impossible.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// In beats a minute, from 20 to 300.
    pub tempo: Option<f64>,
    /// As it is written, such as "Am" or "F#". It may not be a key at all.
    pub key: Option<String>,
    /// The MIDI note, from 0 to 127, that plays the sound as it was recorded.
    pub root_note: Option<u8>,
    /// The first sample that repeats and the first after it. See [`Info::loop_within`].
    loop_points: Option<(u64, u64)>,
}

impl Info {
    /// The part that repeats, if it is in order and inside a sound of this many samples.
    pub fn loop_within(&self, frames: u64) -> Option<(u64, u64)> {
        self.loop_points
            .filter(|(start, end)| start < end && *end <= frames)
    }

    fn set_tempo(&mut self, tempo: f64) {
        if self.tempo.is_none() && TEMPOS.contains(&tempo) {
            self.tempo = Some(tempo);
        }
    }

    fn set_note(&mut self, note: u32) {
        if self.root_note.is_none() {
            self.root_note = u8::try_from(note).ok().filter(|note| *note <= 127);
        }
    }

    /// A tag with this name says `value`.
    fn tag(&mut self, name: &str, value: &str) {
        let is = |names: &[&str]| names.iter().any(|known| name.eq_ignore_ascii_case(known));
        let value = value.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        if value.is_empty() || value.len() > MOST_TEXT || value.contains(char::is_control) {
            return;
        }
        if is(&["bpm", "tempo", "tbpm", "tbp"]) {
            if let Ok(tempo) = value.parse() {
                self.set_tempo(tempo);
            }
        } else if is(&["key", "initialkey", "initial key", "tkey", "tke"]) && self.key.is_none() {
            self.key = Some(value.to_owned());
        }
    }
}

/// Reads what a file says about itself. Looks at what is in it, never at its name.
pub fn info(file: &[u8]) -> Info {
    let mut info = Info::default();
    match (file.get(..4), file.get(4..8), file.get(8..12)) {
        (Some(b"RIFF"), _, Some(b"WAVE")) => wav(file, &mut info),
        (Some(b"FORM"), _, Some(b"AIFF" | b"AIFC")) => aiff(file, &mut info),
        (_, Some(b"ftyp"), _) => mp4(file, &mut info),
        (Some(b"fLaC"), ..) => flac(file, &mut info),
        (Some(b"OggS"), ..) => ogg(file, &mut info),
        (Some([b'I', b'D', b'3', _]), ..) => {
            let rest = id3(file, &mut info);
            if rest.starts_with(b"fLaC") {
                flac(rest, &mut info);
            }
        }
        _ => {}
    }
    info
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn wav(file: &[u8], info: &mut Info) {
    let Some(parts) = Parts::new(file, u32::from_le_bytes) else {
        return;
    };
    // What a sampler was told counts before what a loop was made with.
    let mut acid_tempo = None;
    for part in parts.take(MOST_PARTS) {
        let bytes = part.contents;
        match &part.name {
            // The note at 12, how many loops at 28, and from 36 each loop of 24 bytes: its
            // kind at 4, its first sample at 8 and its last at 12.
            b"smpl" => {
                if let Some(note) = le32(bytes, 12) {
                    info.set_note(note);
                }
                // Only a loop that goes forwards can be played as it is.
                if le32(bytes, 28).is_some_and(|loops| loops > 0)
                    && le32(bytes, 40) == Some(0)
                    && let (Some(start), Some(last)) = (le32(bytes, 44), le32(bytes, 48))
                {
                    info.loop_points = Some((start.into(), u64::from(last) + 1));
                }
            }
            b"inst" => {
                if let Some(note) = bytes.first() {
                    info.set_note((*note).into());
                }
            }
            // Its flags, then the tempo at 20. A single hit has no tempo.
            b"acid" if le32(bytes, 0).is_some_and(|flags| flags & 1 == 0) => {
                acid_tempo = le32(bytes, 20).map(f32::from_bits);
            }
            _ => {}
        }
    }
    if let Some(tempo) = acid_tempo {
        // It is stored with less precision than it is written with.
        info.set_tempo((f64::from(tempo) * 1_000.0).round() / 1_000.0);
    }
}

fn aiff(file: &[u8], info: &mut Info) {
    let Some(parts) = Parts::new(file, u32::from_be_bytes) else {
        return;
    };
    let mut markers: &[u8] = &[];
    // The two markers of the loop that is held.
    let mut held = None;
    for part in parts.take(MOST_PARTS) {
        let bytes = part.contents;
        match &part.name {
            b"MARK" => markers = bytes,
            // The note, five more bytes, the gain, then how the held loop goes and its
            // first and last markers.
            b"INST" => {
                if let Some(note) = bytes.first() {
                    info.set_note((*note).into());
                }
                // Only a loop that goes forwards can be played as it is.
                if be16(bytes, 8) == Some(1) {
                    held = be16(bytes, 10).zip(be16(bytes, 12));
                }
            }
            _ => {}
        }
    }
    if let Some((start, end)) = held
        && let Some(start) = marker(markers, start)
        && let Some(end) = marker(markers, end)
    {
        info.loop_points = Some((start.into(), end.into()));
    }
}

/// Where the marker with this number is. Markers lie between samples.
fn marker(markers: &[u8], number: u16) -> Option<u32> {
    let mut at = 2;
    for _ in 0..usize::from(be16(markers, 0)?).min(MOST_PARTS) {
        if be16(markers, at)? == number {
            return be32(markers, at + 2);
        }
        // Then its name, with its length before it, and a spare byte if that is odd in all.
        let name = usize::from(*markers.get(at + 6)?) + 1;
        at += 6 + name + name % 2;
    }
    None
}

/// Reads the tags at the start of a file, and gives what comes after them.
fn id3<'a>(file: &'a [u8], info: &mut Info) -> &'a [u8] {
    // Each byte of a length holds 7 bits.
    let small = |bytes: &[u8]| {
        bytes
            .iter()
            .fold(0, |sum, byte| (sum << 7) | usize::from(byte & 0x7F))
    };
    let (Some(head), Some(all)) = (file.get(..10), file.get(6..10).map(small)) else {
        return &[];
    };
    let (version, flags) = (head[3], head[5]);
    let end = 10 + all.min(file.len() - 10);
    let rest = file.get(end + if flags & 0x10 == 0 { 0 } else { 10 }..);
    let mut tags = &file[10..end];
    // A longer start, which has nothing that is wanted.
    if flags & 0x40 != 0 && version > 2 {
        let length = match version {
            3 => be32(tags, 0).map(|length| length as usize + 4),
            _ => tags.get(..4).map(small),
        };
        tags = length
            .and_then(|length| tags.get(length..))
            .unwrap_or_default();
    }
    let (name_length, head_length) = if version == 2 { (3, 6) } else { (4, 10) };
    for _ in 0..MOST_PARTS {
        let Some(head) = tags.get(..head_length) else {
            break;
        };
        let name = &head[..name_length];
        let length = match version {
            2 => head[3..6]
                .iter()
                .fold(0, |sum, byte| (sum << 8) | usize::from(*byte)),
            3 => be32(head, 4).unwrap_or(0) as usize,
            _ => small(&head[4..8]),
        };
        let Some(contents) = tags.get(head_length..head_length.saturating_add(length)) else {
            break;
        };
        if name[0] == 0 {
            break;
        }
        // Packed and locked ones are left alone.
        let is_plain = version == 2 || head[9] == 0;
        if is_plain
            && let Ok(name @ ("TBPM" | "TBP" | "TKEY" | "TKE")) = std::str::from_utf8(name)
            && let Some(text) = id3_text(contents)
        {
            info.tag(name, &text);
        }
        tags = &tags[head_length + length..];
    }
    rest.unwrap_or_default()
}

/// The first byte says how the rest is written.
fn id3_text(contents: &[u8]) -> Option<Cow<'_, str>> {
    let (kind, text) = contents.split_first()?;
    if text.len() > 2 * MOST_TEXT {
        return None;
    }
    let wide = |text: &[u8], number: fn([u8; 2]) -> u16| {
        let units = text.as_chunks().0.iter().map(|unit| number(*unit));
        let units: Vec<_> = units.take_while(|unit| *unit != 0).collect();
        String::from_utf16_lossy(&units)
    };
    Some(match (kind, text) {
        (0 | 3, _) => String::from_utf8_lossy(text),
        (1, [0xFF, 0xFE, rest @ ..]) => wide(rest, u16::from_le_bytes).into(),
        (1, [0xFE, 0xFF, rest @ ..]) | (2, rest) => wide(rest, u16::from_be_bytes).into(),
        _ => return None,
    })
}

fn flac(file: &[u8], info: &mut Info) {
    let mut at = 4;
    for _ in 0..MOST_PARTS {
        let Some(head) = be32(file, at) else { return };
        let length = (head & 0x00FF_FFFF) as usize;
        let Some(block) = file.get(at + 4..at + 4 + length) else {
            return;
        };
        if head >> 24 & 0x7F == 4 {
            return comments(block, info);
        }
        if head >> 31 == 1 {
            return;
        }
        at += 4 + length;
    }
}

/// The comments of a FLAC or an Ogg file: who wrote it, how many there are, and each as
/// "NAME=value" after its length.
fn comments(mut list: &[u8], info: &mut Info) {
    if next_text(&mut list).is_none() {
        return;
    }
    let Some(count) = le32(list, 0) else { return };
    list = &list[4..];
    for _ in 0..(count as usize).min(MOST_PARTS) {
        let Some(comment) = next_text(&mut list) else {
            return;
        };
        // Longer ones hold pictures.
        if comment.len() <= 2 * MOST_TEXT
            && let Ok(comment) = std::str::from_utf8(comment)
            && let Some((name, value)) = comment.split_once('=')
        {
            info.tag(name, value);
        }
    }
}

/// The text after its length, and moves past both.
fn next_text<'a>(list: &mut &'a [u8]) -> Option<&'a [u8]> {
    let end = 4_usize.checked_add(le32(list, 0)? as usize)?;
    let text = list.get(4..end)?;
    *list = &list[end..];
    Some(text)
}

/// The comments are the second packet of the first stream. Packets are spread over pages.
fn ogg(file: &[u8], info: &mut Info) {
    let (mut at, mut packets, mut stream) = (0, 0, None);
    let mut packet = Vec::new();
    for _ in 0..MOST_PARTS {
        let Some(page) = file.get(at..).filter(|page| page.starts_with(b"OggS")) else {
            return;
        };
        let (Some(serial), Some(lines)) = (le32(page, 14), page.get(26)) else {
            return;
        };
        let Some(lengths) = page.get(27..27 + usize::from(*lines)) else {
            return;
        };
        let mine = *stream.get_or_insert(serial) == serial;
        let mut start = 27 + lengths.len();
        for length in lengths {
            let end = start + usize::from(*length);
            let Some(piece) = page.get(start..end) else {
                return;
            };
            start = end;
            if !mine {
                continue;
            }
            if packets == 1 {
                if packet.len() + piece.len() > MOST_COMMENTS {
                    return;
                }
                packet.extend_from_slice(piece);
            }
            // A length below 255 ends a packet.
            if *length < 255 {
                if packets == 1 {
                    if let Some(list) = packet.strip_prefix(b"\x03vorbis") {
                        comments(list, info);
                    }
                    return;
                }
                packets += 1;
            }
        }
        at += start;
    }
}

/// The name and contents of each box of an MP4.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut left = MOST_PARTS;
    std::iter::from_fn(move || {
        left = left.checked_sub(1)?;
        let (mut length, name) = (u64::from(be32(data, 0)?), *data.get(4..)?.first_chunk()?);
        let mut head = 8;
        if length == 1 {
            length = u64::from_be_bytes(*data.get(8..)?.first_chunk()?);
            head = 16;
        } else if length == 0 {
            length = data.len() as u64;
        }
        let length = usize::try_from(length).ok()?;
        let contents = data.get(head..length)?;
        data = &data[length..];
        Some((name, contents))
    })
}

fn inside<'a>(data: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data)
        .find(|(found, _)| found == name)
        .map(|(_, contents)| contents)
}

fn mp4(file: &[u8], info: &mut Info) {
    let list = inside(file, b"moov")
        .and_then(|movie| inside(movie, b"udta"))
        .and_then(|data| inside(data, b"meta"))
        // Four bytes of version come first.
        .and_then(|meta| inside(meta.get(4..)?, b"ilst"));
    for (name, item) in boxes(list.unwrap_or_default()) {
        // What kind of value it is and for which country, then the value.
        let Some(value) = inside(item, b"data").and_then(|data| data.get(8..)) else {
            continue;
        };
        match &name {
            b"tmpo" if value.len() <= 4 => {
                let tempo = value
                    .iter()
                    .fold(0_u32, |sum, byte| (sum << 8) | u32::from(*byte));
                info.set_tempo(tempo.into());
            }
            // A tag with a name of its own.
            b"----" => {
                let name = inside(item, b"name").and_then(|name| name.get(4..));
                if let Some(name) = name.and_then(|name| std::str::from_utf8(name).ok())
                    && value.len() <= MOST_TEXT
                    && let Ok(value) = std::str::from_utf8(value)
                {
                    info.tag(name, value);
                }
            }
            _ => {}
        }
    }
}
