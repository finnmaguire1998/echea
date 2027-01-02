//! Checks the frequencies that a picture of a sound shows.

use std::f64::consts::TAU;

use fq_dsp::live_spectrum::{LiveSpectrum, SILENCE_DB};

/// As a picture 384 places wide has them.
const PLACES: usize = 384;

fn sine(hertz: f64, rate: f64, size: usize) -> Vec<f32> {
    let sample = |i| ((TAU * hertz * f64::from(i) / rate).sin()) as f32;
    (0..size as u32).map(sample).collect()
}

fn hertz(place: f32) -> f32 {
    20.0 * 1_000.0_f32.powf(place / PLACES as f32)
}

/// The levels of both sounds at each place.
fn picture(spectrum: &LiveSpectrum, rate: f32) -> Vec<[f32; 2]> {
    let places = (0..PLACES).map(|i| i as f32);
    let levels = places.map(|i| spectrum.between(hertz(i), hertz(i + 1.0), rate));
    levels.collect()
}

fn semitones(a: f32, b: f32) -> f32 {
    12.0 * (a / b).log2()
}

/// The size that the app uses at this rate.
fn size(rate: f64) -> usize {
    if rate > 64_000.0 { 8_192 } else { 4_096 }
}

#[test]
fn a_steady_tone_has_its_peak_within_a_quarter_of_a_semitone() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        let mut spectrum = LiveSpectrum::new(size(rate));
        let mut furthest = 0.0_f32;
        let mut tone = 200.0;
        while tone < 18_000.0 {
            spectrum.measure([&sine(tone, rate, size(rate)), &[]]);
            let levels = picture(&spectrum, rate as f32);
            let loudest = (0..PLACES).max_by(|a, b| levels[*a][0].total_cmp(&levels[*b][0]));
            let loudest = loudest.unwrap();
            let off = semitones(hertz(loudest as f32 + 0.5), tone as f32).abs();
            furthest = furthest.max(off);
            // A full sine is at 0 dB.
            let level = levels[loudest][0];
            assert!((-1.5..0.5).contains(&level), "{tone} Hz: {level} dB");
            tone *= 1.013;
        }
        println!("{rate} Hz: at most {furthest:.3} semitones off");
        assert!(furthest < 0.25, "{rate}: {furthest}");
    }
}

#[test]
fn the_two_sounds_do_not_mix() {
    let mut spectrum = LiveSpectrum::new(4_096);
    let (low, high) = (sine(300.0, 48e3, 4_096), sine(5_000.0, 48e3, 4_096));
    spectrum.measure([&low, &high]);
    let [first, second] = spectrum.between(295.0, 305.0, 48e3);
    assert!(first > -1.5 && second < -90.0, "{first} {second}");
    let [first, second] = spectrum.between(4_950.0, 5_050.0, 48e3);
    assert!(first < -90.0 && second > -1.5, "{first} {second}");
}

#[test]
fn silence_and_odd_samples_are_safe() {
    let mut spectrum = LiveSpectrum::new(4_096);
    for sound in [&[][..], &[0.0; 9], &[f32::NAN; 5_000], &[f32::INFINITY; 50]] {
        spectrum.measure([sound, sound]);
        for (low, high) in [(20.0, 21.0), (0.0, 0.0), (19e3, 20e3), (1e9, 2e9)] {
            assert_eq!(spectrum.between(low, high, 48e3), [SILENCE_DB; 2]);
        }
    }
    spectrum.measure([&[f32::MAX; 4_096], &[1e-30; 4_096]]);
    let levels = spectrum.between(20.0, 30.0, 48e3);
    assert!(levels.iter().all(|level| !level.is_nan()), "{levels:?}");
}
