//! Songs in memory: reading one from its file, changing its rate, and what it looks like.

use std::{fs, io::Read, path::Path};

use fq_dsp::{convert::Converter, loudness::Loudness};
use fq_master::{COMPRESSOR, Chain, Finished, LIMITER, Song};
use fq_media::Refused;

/// The rate that every song is worked on at.
pub const RATE: u32 = 48_000;
/// The longest song, in seconds.
const MOST_SECONDS: u64 = 15 * 60;
/// The largest file. The longest song at 96,000 samples a second with 32 bits for each is
/// smaller than this.
const MOST_BYTES: u64 = 3 << 29;
/// The most samples for each side that any file may have: the longest song at the highest
/// rate that is usual.
const MOST_FRAMES: usize = (MOST_SECONDS * 192_000) as usize;
/// How many parts a picture of a song has.
pub const COLUMNS: usize = 2_400;
const BLOCK: usize = 1_024;

/// A song. Both sides are as long as each other.
#[derive(Debug, Default, PartialEq)]
pub struct Sound {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Sound {
    pub fn frames(&self) -> usize {
        self.left.len()
    }
}

/// Why a song cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// The file has gone.
    Missing,
    Because(String),
}

/// Reads a file, at [`RATE`]. `None` if `carry_on` returned false.
pub fn load(
    path: &Path,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Option<Result<Sound, Unreadable>> {
    let audio = match read(path) {
        Ok(audio) => audio,
        Err(why) => return Some(Err(why)),
    };
    if !carry_on(0.0) {
        return None;
    }
    let right = audio.right;
    let (mut left, rate) = (audio.left, audio.sample_rate);
    if rate != RATE {
        let converter = Converter::new(rate, RATE);
        left = converter.convert(&left, carry_on)?;
        let right = match right {
            Some(right) => converter.convert(&right, carry_on)?,
            None => left.clone(),
        };
        return Some(Ok(Sound { left, right }));
    }
    let right = right.unwrap_or_else(|| left.clone());
    Some(Ok(Sound { left, right }))
}

fn read(path: &Path) -> Result<fq_media::Audio, Unreadable> {
    let failed = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound => Unreadable::Missing,
        _ => Unreadable::Because(error.to_string()),
    };
    // Looked at before it is opened, because opening a pipe would never end.
    let about = fs::metadata(path).map_err(failed)?;
    if !about.is_file() {
        return Err(Unreadable::Because("It is not a file.".into()));
    }
    let too_large = || Unreadable::Because("The file is too large.".into());
    if about.len() > MOST_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(about.len() as usize);
    let file = fs::File::open(path).map_err(failed)?;
    // It may have grown since.
    let read = file.take(MOST_BYTES + 1).read_to_end(&mut bytes);
    read.map_err(failed)?;
    if bytes.len() as u64 > MOST_BYTES {
        return Err(too_large());
    }
    let audio = fq_media::read_up_to(&bytes, MOST_FRAMES).map_err(|refused| {
        Unreadable::Because(match refused {
            Refused::TooLong { .. } => TOO_LONG.into(),
            other => other.to_string(),
        })
    })?;
    if audio.left.len() as u64 > MOST_SECONDS * u64::from(audio.sample_rate.max(1)) {
        return Err(Unreadable::Because(TOO_LONG.into()));
    }
    Ok(audio)
}

const TOO_LONG: &str = "It is longer than 15 minutes.";

/// The same song at another rate.
pub fn at_rate(sound: &Sound, rate: u32, carry_on: &mut dyn FnMut(f32) -> bool) -> Option<Sound> {
    let converter = Converter::new(RATE, rate);
    Some(Sound {
        left: converter.convert(&sound.left, carry_on)?,
        right: converter.convert(&sound.right, carry_on)?,
    })
}

/// How loud it is, in LUFS. `None` if it is silent or too short to measure.
pub fn loudness(sound: &Sound) -> Option<f32> {
    let mut loudness = Loudness::new(RATE as f32);
    loudness.add(&sound.left, &sound.right);
    loudness.whole()
}

/// The lowest and highest that the sound goes in one part of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Column {
    pub low: f32,
    pub high: f32,
}

impl Column {
    fn add(&mut self, left: &[f32], right: &[f32]) {
        for sample in left.iter().chain(right) {
            self.low = self.low.min(*sample);
            self.high = self.high.max(*sample);
        }
    }
}

/// Where each part of a picture starts and ends, in samples.
fn parts(frames: usize) -> impl Iterator<Item = (usize, usize)> {
    let count = COLUMNS.min(frames);
    (0..count).map(move |i| (i * frames / count, (i + 1) * frames / count))
}

pub fn picture(sound: &Sound) -> Vec<Column> {
    parts(sound.frames())
        .map(|(from, to)| {
            let mut column = Column::default();
            column.add(&sound.left[from..to], &sound.right[from..to]);
            column
        })
        .collect()
}

/// The picture of the finished song, how far the limiter turned each part of it down, in
/// dB, and the furthest that the compressor turned it down. It plays the song through the
/// effects without keeping what comes out.
pub fn finished_picture(
    song: &Song,
    finished: &Finished,
    sound: &Sound,
    carry_on: &mut dyn FnMut(f32) -> bool,
) -> Option<(Vec<Column>, Vec<f32>, f32)> {
    let mut chain = Chain::new(song, finished.trim_db, finished.louder_db, RATE, BLOCK);
    let readings = chain.readings(LIMITER);
    if let Some(readings) = &readings {
        readings.watch(true);
    }
    let compressor = chain.readings(COMPRESSOR);
    if let Some(compressor) = &compressor {
        compressor.watch(true);
    }
    let mut evens = 0.0_f32;
    let mut late = chain.latency_samples();
    let frames = sound.frames();
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    let mut fed = 0;
    // Takes the next samples through the effects. Silence follows the song.
    let mut next = |chain: &mut Chain, left: &mut [f32], right: &mut [f32]| {
        for (block, side) in [(&mut *left, &sound.left), (&mut *right, &sound.right)] {
            let from = fed.min(frames);
            let have = block.len().min(frames - from);
            block[..have].copy_from_slice(&side[from..from + have]);
            block[have..].fill(0.0);
        }
        fed += left.len();
        chain.process(left, right);
    };
    while late > 0 {
        let length = late.min(BLOCK);
        next(&mut chain, &mut left[..length], &mut right[..length]);
        late -= length;
    }
    let mut columns = Vec::with_capacity(COLUMNS.min(frames));
    let mut held = Vec::with_capacity(columns.capacity());
    for (from, to) in parts(frames) {
        if !carry_on(from as f32 / frames as f32) {
            return None;
        }
        let mut column = Column::default();
        for start in (from..to).step_by(BLOCK) {
            let length = BLOCK.min(to - start);
            let (left, right) = (&mut left[..length], &mut right[..length]);
            next(&mut chain, left, right);
            column.add(left, right);
        }
        columns.push(column);
        held.push(readings.as_ref().map_or(0.0, |r| r.take().down_db));
        let down = compressor.as_ref().map_or(0.0, |r| r.take().down_db);
        evens = evens.max(down);
    }
    Some((columns, held, evens))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::testing::Folder;

    /// The files that `fq-media` is tested with.
    fn theirs(name: &str) -> PathBuf {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../fq-media/tests/reading");
        PathBuf::from(folder).join(name)
    }

    fn loaded(path: &Path) -> Result<Sound, Unreadable> {
        load(path, &mut |_| true).unwrap()
    }

    /// A silent WAV file with one channel of 16 bits.
    fn silence(rate: u32, frames: usize) -> Vec<u8> {
        let data = frames as u32 * 2;
        let mut file = b"RIFF".to_vec();
        file.extend((36 + data).to_le_bytes());
        file.extend(b"WAVEfmt ");
        file.extend(16_u32.to_le_bytes());
        for half in [1_u16, 1] {
            file.extend(half.to_le_bytes());
        }
        file.extend(rate.to_le_bytes());
        file.extend((rate * 2).to_le_bytes());
        for half in [2_u16, 16] {
            file.extend(half.to_le_bytes());
        }
        file.extend(b"data");
        file.extend(data.to_le_bytes());
        file.resize(file.len() + data as usize, 0);
        file
    }

    #[test]
    fn every_kind_of_file_is_read() {
        for name in [
            "apple/16.wav",
            "apple/16.aiff",
            "sounds/stereo-44100.mp3",
            "sounds/stereo-44100.m4a",
            "sounds/stereo-44100.ogg",
            "sounds/stereo-44100.flac",
        ] {
            let sound = loaded(&theirs(name)).unwrap_or_else(|why| panic!("{name}: {why:?}"));
            assert!(sound.frames() > 0, "{name}");
            assert_eq!(sound.left.len(), sound.right.len(), "{name}");
            assert!(sound.left.iter().any(|s| s.abs() > 0.1), "{name}");
        }
    }

    #[test]
    fn a_song_of_15_minutes_is_read_and_a_longer_one_is_refused() {
        let folder = Folder::new("long");
        let most = 15 * 60 * 48_000;
        let longest = folder.write("longest.wav", &silence(RATE, most));
        assert_eq!(loaded(&longest).unwrap().frames(), most);
        // A low rate keeps the file small. It is refused before its rate is changed.
        let over = 15 * 60 * 8_000 + 1;
        let over = folder.write("over.wav", &silence(8_000, over));
        assert_eq!(loaded(&over), Err(Unreadable::Because(TOO_LONG.into())));
    }
}
