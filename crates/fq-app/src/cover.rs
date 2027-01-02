//! A song's cover picture, on its way into the song and into an exported file.
//!
//! What reads and writes pictures belongs to the system. The rest is done here.

use std::{fs::File, io::Read, path::Path};

use fq_gfx::Image;
use fq_platform::picture::{self, Picture};

/// The most bytes of a picture file, which is 20 MB.
pub const MOST_BYTES: u64 = 20_000_000;
/// The side of the square in an exported file is at most this.
const SQUARE: u32 = 1_400;
/// The most dots along the longer side of a picture that is kept.
const LONGEST: u32 = 4_200;
/// The shorter and longer sides that are enough to show it in the box.
const SHOWN: [u32; 2] = [352, Image::LARGEST];
/// The ending of a picture's name among the song's files.
pub const EXTENSION: &str = "jpg";

pub const TOO_LARGE: &str = "A picture can be up to 20 MB.";
pub const NOT_A_PICTURE: &str = "Only JPEG and PNG pictures can be used.";
pub const DAMAGED: &str = "This picture is damaged, and cannot be read.";

/// What reads and writes pictures.
#[derive(Clone, Copy)]
pub struct Codec {
    /// As [`picture::decode`].
    pub decode: fn(&[u8], u32, u32) -> Option<Picture>,
    /// As [`picture::encode_jpeg`].
    pub encode: fn(&Picture) -> Option<Vec<u8>>,
}

impl Default for Codec {
    fn default() -> Self {
        Self {
            decode: picture::decode,
            encode: picture::encode_jpeg,
        }
    }
}

/// Whether the name is of a kind of picture that can be used.
pub fn is_picture(path: &Path) -> bool {
    let ending = path.extension().and_then(|ending| ending.to_str());
    ending.is_some_and(|ending| {
        ["jpg", "jpeg", "png"]
            .iter()
            .any(|known| ending.eq_ignore_ascii_case(known))
    })
}

impl Codec {
    /// Reads a file that someone chose, and returns what the song keeps: a JPEG with nothing
    /// in it but the picture. `Err` says why not, in words for the user.
    pub fn import(self, path: &Path) -> Result<Vec<u8>, &'static str> {
        let file = File::open(path).map_err(|_| DAMAGED)?;
        // Only a file can be read without waiting for ever.
        if !file.metadata().is_ok_and(|found| found.is_file()) {
            return Err(NOT_A_PICTURE);
        }
        let mut bytes = Vec::new();
        let read = file.take(MOST_BYTES + 1).read_to_end(&mut bytes);
        read.map_err(|_| DAMAGED)?;
        if bytes.len() as u64 > MOST_BYTES {
            return Err(TOO_LARGE);
        }
        let is_jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
        if !is_jpeg && !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(NOT_A_PICTURE);
        }
        let picture = (self.decode)(&bytes, SQUARE, LONGEST).ok_or(DAMAGED)?;
        (self.encode)(&picture).ok_or(DAMAGED)
    }

    /// The kept picture, small enough to draw.
    pub fn shown(self, kept: &[u8]) -> Option<Image> {
        let [short, long] = SHOWN;
        let picture = (self.decode)(kept, short, long)?;
        Image::new(picture.width, picture.height, &picture.rgba)
    }

    /// The square JPEG for an exported file.
    pub fn square_jpeg(self, kept: &[u8], cut: f32) -> Option<Vec<u8>> {
        let picture = (self.decode)(kept, SQUARE, LONGEST)?;
        (self.encode)(&square(&picture, cut))
    }
}

/// The square that is cut from a picture. `cut` is where: 0 is the left or the top, 1 the
/// right or the bottom.
fn square(picture: &Picture, cut: f32) -> Picture {
    let (width, height) = (picture.width, picture.height);
    let side = width.min(height);
    let at = ((width.max(height) - side) as f32 * cut.clamp(0.0, 1.0)).round() as u32;
    let [left, top] = if width > height { [at, 0] } else { [0, at] };
    let row = |y: u32| {
        let from = ((top + y) * width + left) as usize * 4;
        &picture.rgba[from..from + side as usize * 4]
    };
    Picture {
        width: side,
        height: side,
        rgba: (0..side).flat_map(row).copied().collect(),
    }
}

/// A stand-in for the system, for tests: its "JPEG" is a header, the size and the dots.
#[cfg(test)]
pub mod fake {
    use super::*;

    const HEADER: [u8; 3] = [0xFF, 0xD8, 0xFF];

    pub const CODEC: Codec = Codec { decode, encode };

    fn decode(file: &[u8], _: u32, _: u32) -> Option<Picture> {
        let rest = file.strip_prefix(&HEADER)?;
        let (size, rgba) = rest.split_at_checked(8)?;
        let side = |at: usize| u32::from_le_bytes(size[at..at + 4].try_into().unwrap());
        let (width, height) = (side(0), side(4));
        (rgba.len() == (width * height * 4) as usize).then(|| Picture {
            width,
            height,
            rgba: rgba.to_vec(),
        })
    }

    fn encode(picture: &Picture) -> Option<Vec<u8>> {
        let mut file = HEADER.to_vec();
        file.extend(picture.width.to_le_bytes());
        file.extend(picture.height.to_le_bytes());
        file.extend(&picture.rgba);
        Some(file)
    }

    /// A file of a picture whose dots count up from 0, so that a cut can be told.
    pub fn file(width: u32, height: u32) -> Vec<u8> {
        let rgba = (0..width * height)
            .flat_map(|i| [i as u8, 0, 0, 255])
            .collect();
        encode(&Picture {
            width,
            height,
            rgba,
        })
        .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reds(file: &[u8]) -> Vec<u8> {
        let picture = (fake::CODEC.decode)(file, 0, 0).unwrap();
        picture.rgba.iter().step_by(4).copied().collect()
    }

    #[test]
    fn the_square_is_cut_where_it_was_put() {
        // Three dots across and two down: 0 1 2, then 3 4 5.
        let wide = fake::file(3, 2);
        let cut = |cut| reds(&fake::CODEC.square_jpeg(&wide, cut).unwrap());
        assert_eq!(cut(0.0), [0, 1, 3, 4]);
        assert_eq!(cut(1.0), [1, 2, 4, 5]);
        // Two across and three down.
        let tall = fake::file(2, 3);
        let cut = |cut| reds(&fake::CODEC.square_jpeg(&tall, cut).unwrap());
        assert_eq!(cut(0.0), [0, 1, 2, 3]);
        assert_eq!(cut(1.0), [2, 3, 4, 5]);
    }

    #[test]
    fn only_a_whole_picture_of_a_known_kind_is_taken() {
        let folder = std::env::temp_dir().join(format!("fq-cover-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let import = |name: &str, bytes: &[u8]| {
            let path = folder.join(name);
            std::fs::write(&path, bytes).unwrap();
            fake::CODEC.import(&path)
        };
        let good = fake::file(2, 2);
        assert_eq!(import("good.jpg", &good), Ok(good.clone()));
        assert_eq!(import("text.jpg", b"words"), Err(NOT_A_PICTURE));
        assert_eq!(import("cut.jpg", &good[..9]), Err(DAMAGED));
        let mut large = good;
        large.resize(MOST_BYTES as usize + 1, 0);
        assert_eq!(import("large.jpg", &large), Err(TOO_LARGE));
        assert_eq!(fake::CODEC.import(&folder), Err(NOT_A_PICTURE));
        assert_eq!(fake::CODEC.import(&folder.join("gone.png")), Err(DAMAGED));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn pictures_are_told_by_their_names() {
        for name in ["a.jpg", "b.JPEG", "c.Png"] {
            assert!(is_picture(Path::new(name)), "{name}");
        }
        for name in ["a.wav", "jpg", "a.gif"] {
            assert!(!is_picture(Path::new(name)), "{name}");
        }
    }
}
