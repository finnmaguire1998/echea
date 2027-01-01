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
/// This many names must be off by the same octaves before it counts as a habit.
const HABIT: usize = 3;

/// Puts the recordings of one instrument in their places, in the same order.
///
/// A name decides the key if the sound agrees or is not clear. If a clear sound disagrees, the
/// sound decides and the place is not sure. Some people count octaves from another number, so
/// if most names are off by the same octaves, all of them are read that way.
pub fn place(recordings: &[(Heard, Named)]) -> Vec<Placed> {
    let octaves = octaves_off(recordings);
    let mut placed: Vec<Placed> = recordings
        .iter()
        .map(|(heard, named)| {
            let named = named.key.map(|key| i32::from(key) + octaves);
            let named = named.and_then(|key| u8::try_from(key).ok());
            let named = named.filter(|key| *key <= 127);
            let (key, cents, sure) = match named {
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

/// By how many keys the names are off, if most of those with a clear sound are off by the same
/// whole octaves. Otherwise 0.
fn octaves_off(recordings: &[(Heard, Named)]) -> i32 {
    let clear = recordings.iter().filter(|(heard, _)| heard.clear);
    let off: Vec<i32> = clear
        .filter_map(|(heard, named)| Some(i32::from(heard.key) - i32::from(named.key?)))
        .collect();
    let same = |octaves: i32| off.iter().filter(|off| **off == octaves).count();
    let habit = [-24, -12, 12, 24].into_iter().find(|&octaves| {
        let same = same(octaves);
        same >= HABIT && same * 2 > off.len()
    });
    habit.unwrap_or(0)
}

/// From keys to hundredths of a semitone.
fn cents(keys: f64) -> f32 {
    (keys * 100.0) as f32
}
