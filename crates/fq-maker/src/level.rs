//! How loud a recording is, and where its sound starts and ends.

use std::ops::Range;

/// How many parts a second is cut into. Each is short enough to place the start of a note.
const PARTS_IN_SECOND: u32 = 100;
/// The loudness is that of the loudest this many parts in a row, 0.3 seconds.
const LOUDEST: usize = 30;
/// A recording whose loudest part is below this, 80 dB under full level, is silent.
const SILENT: f64 = 1e-4;
/// Sound this far below the loudest part, 60 dB, counts as silence.
const QUIET: f64 = 1e-3;
/// A recording with hiss has no silence, so what is barely above its quietest part counts as
/// silence too, but never anything within 30 dB of the loudest part.
const ABOVE_HISS: f64 = 1.5;
const NOT_HISS: f64 = 0.0316;

pub struct Level {
    /// From the first sample of the sound to the one after its last.
    pub sound: Range<usize>,
    /// In dB. A square wave at full level has 0.
    pub loudness_db: f32,
}

/// `None` if the recording is silent. The sides must be equally long.
pub fn level(sides: [&[f32]; 2], sample_rate: u32) -> Option<Level> {
    let frames = sides[0].len();
    let length = (sample_rate / PARTS_IN_SECOND).max(1) as usize;
    let centre = sides.map(average);
    let parts: Vec<f64> = (0..frames.div_ceil(length))
        .map(|part| {
            let part = part * length..((part + 1) * length).min(frames);
            let count = 2.0 * part.len() as f64;
            let power = |side: usize| -> f64 {
                let samples = sides[side][part.clone()].iter();
                samples.map(|&s| (sample(s) - centre[side]).powi(2)).sum()
            };
            (power(0) + power(1)) / count
        })
        .collect();

    let loudest = parts.iter().copied().fold(0.0, f64::max).sqrt();
    if loudest < SILENT {
        return None;
    }
    let quietest = parts.iter().copied().fold(f64::INFINITY, f64::min).sqrt();
    let limit = (quietest * ABOVE_HISS)
        .min(loudest * NOT_HISS)
        .max(loudest * QUIET);
    let is_sound = |power: &f64| power.sqrt() > limit;
    let first = parts.iter().position(is_sound)?;
    let last = parts.iter().rposition(is_sound)?;
    // A little more on both sides, for the softest part of the start and the end.
    let start = (first * length).saturating_sub(length / 2);
    let end = ((last + 1) * length + length / 2).min(frames);

    let power = parts
        .windows(LOUDEST.min(parts.len()))
        .map(|parts| parts.iter().sum::<f64>() / parts.len() as f64)
        .fold(0.0, f64::max);
    Some(Level {
        sound: start..end,
        loudness_db: (10.0 * power.log10()) as f32,
    })
}

/// A damaged file can have samples that are not numbers. They count as silence.
pub fn sample(sample: f32) -> f64 {
    if sample.is_finite() {
        f64::from(sample)
    } else {
        0.0
    }
}

/// How far the whole recording is from the centre line, which nobody can hear.
fn average(side: &[f32]) -> f64 {
    side.iter().map(|&s| sample(s)).sum::<f64>() / side.len().max(1) as f64
}
