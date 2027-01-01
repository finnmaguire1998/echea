//! Turns recordings into an instrument: it works out which note each one is, how far out of
//! tune and how loud it is, and where its sound starts and ends.
//!
//! [`hear`] looks at the sound of one recording, and [`Named::read`] at the name of its file.
//! [`place`] then puts all recordings of an instrument together. It takes little time, so call
//! it again whenever one is added or removed.

mod level;
mod name;
mod pitch;
mod spectrum;

use std::collections::BTreeMap;
use std::ops::Range;

use fq_media::{Audio, Refused};

pub use name::Named;

/// What one recording sounds like, whatever its file is called.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    /// The nearest key. It is only a guess unless the sound is `clear`.
    pub key: u8,
    /// How much higher than the key it is, in hundredths of a semitone.
    pub cents: f32,
    /// Whether the sound has one clear pitch. That of noise is not.
    pub clear: bool,
    /// How loud its loudest 0.3 seconds are, in dB. A square wave at full level has 0.
    pub loudness_db: f32,
    /// Its samples without the silence before and after.
    pub sound: Range<usize>,
}

/// Where a recording goes in an instrument.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub key: u8,
    /// How much higher than the key it was recorded, in hundredths of a semitone.
    pub cents: f32,
    /// If not, someone should check the key.
    pub sure: bool,
    /// Whether it is for notes that are played softly.
    pub soft: bool,
}

/// Listens to a recording. Refuses one that is silent. It takes a while, so call it in the
/// background.
pub fn hear(audio: &Audio) -> Result<Heard, Refused> {
    let left = &audio.left[..];
    let right = audio.right.as_deref().unwrap_or(left);
    let frames = left.len().min(right.len());
    let sides = [&left[..frames], &right[..frames]];
    let level = level::level(sides, audio.sample_rate).ok_or(Refused::Empty)?;
    let sound = sides.map(|side| &side[level.sound.clone()]);
    let pitch = pitch::pitch(sound, audio.sample_rate);
    let key = pitch.key.round();
    Ok(Heard {
        key: key as u8,
        cents: cents(pitch.key - key),
        clear: pitch.clear,
        loudness_db: level.loudness_db,
        sound: level.sound,
    })
}

/// A name and a sound agree if they are no further apart than this, in hundredths of a
/// semitone. It is a little over half a semitone, for recordings that are far out of tune.
const AGREE: f32 = 60.0;
/// Recordings of the same key that are closer in loudness than this, in dB, are all loud.
const EQUALLY_LOUD: f32 = 1.0;

/// Puts the recordings of one instrument in their places, in the same order.
///
/// A name decides the key if the sound agrees or is not clear. If a clear sound disagrees, the
/// sound decides and the place is not sure. That includes names that count octaves from another
/// number, because an organ can also sound an octave away from its key.
pub fn place(recordings: &[(Heard, Named)]) -> Vec<Placed> {
    let mut placed: Vec<Placed> = recordings
        .iter()
        .map(|(heard, named)| {
            let (key, cents, sure) = match named.key {
                Some(key) => {
                    let off = f32::from(heard.key) - f32::from(key);
                    let off = off * 100.0 + heard.cents;
                    if off.abs() <= AGREE {
                        (key, off, true)
                    } else if heard.clear {
                        (heard.key, heard.cents, false)
                    } else {
                        // The pitch that was heard is wrong, and so is its tuning.
                        (key, 0.0, true)
                    }
                }
                None => (heard.key, heard.cents, heard.clear),
            };
            Placed {
                key,
                cents,
                sure,
                soft: false,
            }
        })
        .collect();

    let mut keys: BTreeMap<u8, Vec<usize>> = BTreeMap::new();
    for (i, placed) in placed.iter().enumerate() {
        keys.entry(placed.key).or_default().push(i);
    }
    for same in keys.values() {
        let loudness = |i: usize| recordings[i].0.loudness_db;
        let all = same.iter().map(|&i| loudness(i));
        let loudest = all.clone().fold(f32::NEG_INFINITY, f32::max);
        let quietest = all.fold(f32::INFINITY, f32::min);
        let middle = (loudest + quietest) / 2.0;
        for &i in same {
            let is_quiet = loudest - quietest >= EQUALLY_LOUD && loudness(i) < middle;
            placed[i].soft = recordings[i].1.soft.unwrap_or(is_quiet);
        }
    }
    placed
}

/// From keys to hundredths of a semitone.
fn cents(keys: f64) -> f32 {
    (keys * 100.0) as f32
}
