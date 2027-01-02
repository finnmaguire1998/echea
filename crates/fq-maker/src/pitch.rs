//! Finds the pitch of a sound.
//!
//! It compares the sound with a pattern for each possible pitch: a strong fundamental, and
//! weaker harmonics at the prime multiples of its frequency, with gaps between them. Leaving
//! out the other harmonics stops a note from also fitting the one an octave below it. The
//! method is SWIPE′, from "A sawtooth waveform inspired pitch estimator for speech and music"
//! by A. Camacho and J. G. Harris, 2008. This is our own version, written for one steady
//! note: it looks at the whole sound at once instead of following it.

use std::f64::consts::TAU;

use fq_dsp::spectrum::Spectrum;

use crate::level::sample;

/// The pitches that it tries, in keys.
const LOWEST: f64 = 11.0;
const HIGHEST: f64 = 110.0;
const STEPS_IN_KEY: usize = 10;
/// Pitches closer than this many steps are the same note, so they are not rivals.
const SAME_NOTE: usize = 7;
/// The harmonics in a pattern.
const HARMONICS: [f64; 13] = [
    1.0, 2.0, 3.0, 5.0, 7.0, 11.0, 13.0, 17.0, 19.0, 23.0, 29.0, 31.0, 37.0,
];
/// The highest frequency that matters, and how far apart the ones it looks at are, in steps of
/// what the ear tells apart.
const TOP: f64 = 12_000.0;
const APART: f64 = 0.1;
/// The lengths of the windows, as powers of two of a second. A pattern fits best with a window
/// of 8 of its waves.
const SHORTEST: i32 = -8;
const LONGEST: i32 = -1;
/// The most samples to look at, for files that claim an extreme sample rate.
const MOST: usize = 1 << 18;

/// The start of a note is often noisy, so its pitch comes from the second after this.
const ATTACK: f64 = 0.15;
const LENGTH: f64 = 1.0;
/// The pitch of the start alone must agree, in seconds.
const START: f64 = 0.3;
/// Anything shorter than this, in seconds, is never clear.
const SHORTEST_SOUND: f64 = 0.03;
/// How well the best pattern must fit to be clear, where 1 is perfect, and how much better than
/// any other, as a part of its own fit. Chosen on two thirds of our recorded instruments. The
/// other third, which `examples/packs.rs` measures, was kept apart.
const FITS: f64 = 0.3;
const BETTER: f64 = 0.15;

pub struct Pitch {
    /// The key, with its tuning as a fraction: 60.1 is 10 cents above middle C.
    pub key: f64,
    pub clear: bool,
}

/// Finds the pitch of a sound that starts at once. The sides must be equally long.
pub fn pitch(sides: [&[f32]; 2], sample_rate: u32) -> Pitch {
    let rate = f64::from(sample_rate.max(1));
    let frames = sides[0].len();
    let samples = |seconds: f64| (seconds * rate) as usize;
    // Short sounds have less of a start to leave out.
    let from = samples(ATTACK).min(frames / 4);
    let cut = |from: usize, length: usize| {
        let to = (from + length.min(MOST)).min(frames);
        sides.map(|side| centred(&side[from..to]))
    };
    let body = cut(from, samples(LENGTH));
    let start = cut(0, samples(START));

    let [body_fits, start_fits] = fits([&body, &start], rate);
    let best = highest(&body_fits);
    let fit = body_fits[best];
    // The fit falls away slowly on both sides of the best pitch, so only other tops count.
    let rival = body_fits.windows(3).enumerate();
    let rival = rival
        .filter(|(i, fits)| {
            let is_top = fits[1] >= fits[0] && fits[1] >= fits[2];
            is_top && (i + 1).abs_diff(best) > SAME_NOTE
        })
        .fold(0.0, |most, (_, fits)| f64::max(most, fits[1]));
    let clear = frames >= samples(SHORTEST_SOUND)
        && fit > FITS
        && fit - rival > BETTER * fit
        && highest(&start_fits).abs_diff(best) < STEPS_IN_KEY / 2;
    Pitch {
        key: tuned(&body, rate, key_of(best)),
        clear,
    }
}

/// A copy of a side, around its own centre line.
fn centred(side: &[f32]) -> Vec<f32> {
    let sum: f64 = side.iter().map(|&s| sample(s)).sum();
    let centre = sum / side.len().max(1) as f64;
    side.iter().map(|&s| (sample(s) - centre) as f32).collect()
}

fn hertz(key: f64) -> f64 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

fn key(hertz: f64) -> f64 {
    69.0 + 12.0 * (hertz / 440.0).log2()
}

fn key_of(step: usize) -> f64 {
    LOWEST + step as f64 / STEPS_IN_KEY as f64
}

fn highest(fits: &[f64]) -> usize {
    let all = 0..fits.len();
    all.max_by(|&a, &b| fits[a].total_cmp(&fits[b]))
        .unwrap_or(0)
}

/// The steps that the ear tells apart, known as the ERB scale.
fn ear(hertz: f64) -> f64 {
    21.4 * (1.0 + hertz / 229.0).log10()
}

/// The sizes of the frequencies in a sound, seen through windows of one length.
struct View {
    sizes: Vec<f64>,
    /// All sizes from each place on, squared and added up.
    rest: Vec<f64>,
}

/// How well each pitch fits each sound.
fn fits<const N: usize>(sounds: [&[Vec<f32>; 2]; N], rate: f64) -> [Vec<f64>; N] {
    let lowest = ear(hertz(LOWEST) / 4.0);
    let count = ((ear(TOP.min(rate / 2.0)) - lowest) / APART) as usize;
    let places: Vec<f64> = (0..count)
        .map(|i| 229.0 * (10_f64.powf((lowest + i as f64 * APART) / 21.4) - 1.0))
        .collect();
    let fading: Vec<f64> = places.iter().map(|hertz| hertz.sqrt().recip()).collect();
    let views = sounds.map(|[left, right]| -> Vec<View> {
        let lengths = SHORTEST..=LONGEST;
        let views = lengths.map(|length| {
            let length = (f64::from(length).exp2() * rate) as usize;
            let length = length.min(left.len());
            let spectrum = Spectrum::new([left, right], rate, length, 1);
            let sizes: Vec<_> = places.iter().map(|&p| spectrum.size_at(p).sqrt()).collect();
            let mut rest = sizes.clone();
            let mut sum = 0.0;
            for size in rest.iter_mut().rev() {
                sum += *size * *size;
                *size = sum;
            }
            View { sizes, rest }
        });
        views.collect()
    });

    let steps = (HIGHEST - LOWEST) as usize * STEPS_IN_KEY;
    let mut fits = [(); N].map(|()| Vec::with_capacity(steps + 1));
    let mut pattern = vec![];
    for step in 0..=steps {
        let pitch = hertz(key_of(step));
        let first = places.partition_point(|&place| place < pitch / 4.0);
        pattern.clear();
        let all = places[first..].iter().zip(&fading[first..]);
        pattern.extend(all.map(|(place, fading)| wave(place / pitch) * fading));
        let size: f64 = pattern.iter().map(|p| p.max(0.0).powi(2)).sum();

        // Between two lengths of window, take some of each.
        let length = (8.0 / pitch).log2();
        let length = length.clamp(f64::from(SHORTEST), f64::from(LONGEST)) - f64::from(SHORTEST);
        for (fits, views) in fits.iter_mut().zip(&views) {
            let fit = |view: usize| {
                let Some(view) = views.get(view) else {
                    return 0.0;
                };
                let all = size * view.rest.get(first).copied().unwrap_or(0.0);
                let sizes = view.sizes[first..].iter();
                let sum: f64 = sizes.zip(&pattern).map(|(a, b)| a * b).sum();
                if all > 0.0 { sum / all.sqrt() } else { 0.0 }
            };
            let (view, part) = (length as usize, length.fract());
            fits.push(fit(view) * (1.0 - part) + fit(view + 1) * part);
        }
    }
    fits
}

/// The pattern of a pitch, at a multiple of its frequency. It is a wave with its tops on the
/// harmonics. The dips beside them count half, because each belongs to two harmonics.
fn wave(multiple: f64) -> f64 {
    let harmonic = |h: f64| f64::from(u8::from(HARMONICS.contains(&h)));
    let near = multiple.round();
    let share = if (multiple - near).abs() < 0.25 {
        harmonic(near)
    } else {
        0.5 * (harmonic(multiple.floor()) + harmonic(multiple.floor() + 1.0))
    };
    if share > 0.0 {
        share * (TAU * multiple).cos()
    } else {
        0.0
    }
}

/// The exact key, from the strongest frequencies near the first four harmonics of a rough one.
/// Higher ones count less, because those of strings and bars are often sharp.
fn tuned([left, right]: &[Vec<f32>; 2], rate: f64, rough: f64) -> f64 {
    let spectrum = Spectrum::new([left, right], rate, left.len(), 1);
    // 70 cents either way, because a pure tone fits a little beside its pitch almost as well.
    let near = (0.7_f64 / 12.0).exp2();
    let (mut sum, mut weights) = (0.0, 0.0);
    for harmonic in [1.0, 2.0, 3.0, 4.0] {
        let hertz = hertz(rough) * harmonic;
        if let Some((peak, power)) = spectrum.peak(hertz / near, hertz * near) {
            let weight = power.sqrt() / harmonic;
            sum += weight * key(peak / harmonic);
            weights += weight;
        }
    }
    if weights > 0.0 { sum / weights } else { rough }
}
