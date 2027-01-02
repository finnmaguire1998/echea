//! What a sound file says about itself: title, artist, album, year and cover picture.
//!
//! A WAV keeps them in two blocks after the sound, because programs differ in which one they
//! read: an information block of plain texts, and an ID3v2.3 tag that can also hold a
//! picture. Only what is given here is written, so nothing about the computer or the person
//! who made the file gets in.

use fq_model::Details;

/// What to write into a file. Empty texts are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    /// A square JPEG.
    pub picture: Option<Vec<u8>>,
}

impl Tags {
    /// The texts of a song. The picture has to be cut and encoded first.
    pub fn new(details: &Details, picture: Option<Vec<u8>>) -> Self {
        Self {
            title: details.title.clone(),
            artist: details.artist.clone(),
            album: details.album.clone(),
            year: details.year.clone(),
            picture,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The blocks that go after the sound in a WAV, which has an even number of bytes so
    /// far. Empty if there is nothing to say.
    pub(crate) fn wav_blocks(&self) -> Vec<u8> {
        let mut blocks = Vec::new();
        if self.is_empty() {
            return blocks;
        }
        let mut info = b"INFO".to_vec();
        for (name, text) in [
            (b"INAM", &self.title),
            (b"IART", &self.artist),
            (b"IPRD", &self.album),
            (b"ICRD", &self.year),
        ] {
            if !text.is_empty() {
                // The text ends with a 0.
                block(&mut info, name, &[text.as_bytes(), &[0]].concat());
            }
        }
        if info.len() > 4 {
            block(&mut blocks, b"LIST", &info);
        }
        block(&mut blocks, b"id3 ", &self.id3());
        blocks
    }

    fn id3(&self) -> Vec<u8> {
        let mut frames = Vec::new();
        for (name, text) in [
            (b"TIT2", &self.title),
            (b"TPE1", &self.artist),
            (b"TALB", &self.album),
            (b"TYER", &self.year),
        ] {
            if !text.is_empty() {
                // UTF-16 with a mark for the order of its bytes. This version of the tag
                // knows no UTF-8.
                let mut body = vec![1, 0xFF, 0xFE];
                body.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                frame(&mut frames, name, &body);
            }
        }
        if let Some(picture) = &self.picture {
            // A plain text encoding, the kind of picture, 3 for the front cover, and no
            // description.
            let mut body = b"\0image/jpeg\0\x03\0".to_vec();
            body.extend_from_slice(picture);
            frame(&mut frames, b"APIC", &body);
        }
        let mut tag = b"ID3\x03\0\0".to_vec();
        // Seven bits in each byte.
        let size = frames.len() as u32;
        tag.extend([21, 14, 7, 0].map(|shift| (size >> shift) as u8 & 0x7F));
        tag.extend(frames);
        tag
    }
}

/// A block of a WAV: its name, how long it is, and what is in it, made even.
fn block(to: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    to.extend_from_slice(name);
    // Far less than 4 GB, because the texts are short and the picture is small.
    to.extend_from_slice(&(body.len() as u32).to_le_bytes());
    to.extend_from_slice(body);
    if body.len() % 2 == 1 {
        to.push(0);
    }
}

fn frame(to: &mut Vec<u8>, name: &[u8; 4], body: &[u8]) {
    to.extend_from_slice(name);
    to.extend_from_slice(&(body.len() as u32).to_be_bytes());
    to.extend_from_slice(&[0, 0]);
    to.extend_from_slice(body);
}
