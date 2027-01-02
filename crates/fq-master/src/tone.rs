//! How a song is balanced between low and high, on average.

use fq_dsp::spectrum::Spectrum;

/// How many parts of the sound [`average_tone`] tells apart.
pub const BANDS: usize = 64;

const LOWEST_HERTZ: f64 = 30.0;
const HIGHEST_HERTZ: f64 = 18_000.0;
/// Music gets weaker by about this much with each octave, in dB. Adding it back makes an
/// ordinary song look level.
const RISE_DB: f64 = 4.5;
/// Each band looks this far to both sides, in octaves, so that single notes do not stand out.
const AROUND: f64 = 0.25;
/// It looks at stretches of at least this many seconds, which tells the lowest bands apart.
const STRETCH_SECONDS: f64 = 0.2;
/// Anything further below the strongest band than this, in dB, looks the same.
const FLOOR_DB: f64 = 90.0;

/// The middle of each band. They are evenly spaced to the ear.
pub fn band_hertz(band: usize) -> f32 {
    middle(band) as f32
}

fn middle(band: usize) -> f64 {
    let share = band as f64 / (BANDS - 1) as f64;
    LOWEST_HERTZ * (HIGHEST_HERTZ / LOWEST_HERTZ).powf(share)
}

/// How strong each band of a sound is, in dB, over all of it. The mean of the bands is 0, so
/// that only the balance counts, and not how loud the song is. `None` if it is silent.
///
/// `mix` is the left and the right. If one is longer, the rest of it is left out. It takes a
/// while, so call it in the background.
pub fn average_tone([left, right]: [&[f32]; 2], rate: u32) -> Option<[f32; BANDS]> {
    let frames = left.len().min(right.len());
    let rate = f64::from(rate);
    let length = ((STRETCH_SECONDS * rate) as usize).next_power_of_two();
    let spectrum = Spectrum::new([&left[..frames], &right[..frames]], rate, length, 0);
    let bands: [f64; BANDS] = std::array::from_fn(|band| {
        let middle = middle(band);
        let power = mean_power(&spectrum, middle, AROUND);
        10.0 * power.log10() + RISE_DB * (middle / LOWEST_HERTZ).log2()
    });
    let strongest = bands.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !strongest.is_finite() {
        return None;
    }
    let bands = bands.map(|db| db.max(strongest - FLOOR_DB));
    let mean = bands.iter().sum::<f64>() / BANDS as f64;
    Some(bands.map(|db| (db - mean) as f32))
}

/// The mean power of the frequencies that are this many octaves around one. There are none
/// above half the sample rate.
fn mean_power(spectrum: &Spectrum, middle: f64, around: f64) -> f64 {
    let place = |hertz: f64| hertz / spectrum.hertz;
    let first = place(middle * (-around).exp2()).round() as usize;
    let last = place(middle * around.exp2()).round() as usize;
    let end = (last + 1).min(spectrum.power.len());
    let Some(powers) = spectrum.power.get(first..end) else {
        return 0.0;
    };
    powers.iter().sum::<f64>() / powers.len().max(1) as f64
}
