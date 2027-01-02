//! Checks the average tone of a song, which the equaliser's picture shows.

mod common;

use std::f64::consts::TAU;

use common::{RATE, Random, mixes, sides, turned};
use fq_master::{BANDS, average_tone, band_hertz};

fn mean(tone: &[f32]) -> f32 {
    tone.iter().sum::<f32>() / tone.len() as f32
}

/// Noise that is as strong at every frequency.
fn noise(length: usize) -> Vec<f32> {
    let mut random = Random(9);
    (0..length).map(|_| 0.1 * random.sample()).collect()
}

#[test]
fn the_bands_go_from_30_hz_to_18_khz_in_even_steps() {
    assert_eq!(BANDS, 64);
    assert!((band_hertz(0) - 30.0).abs() < 0.001);
    assert!((band_hertz(63) - 18_000.0).abs() < 0.1);
    let step = band_hertz(1) / band_hertz(0);
    for i in 1..BANDS {
        assert!((band_hertz(i) / band_hertz(i - 1) - step).abs() < 0.001);
    }
}

#[test]
fn a_sound_that_is_even_rises_by_4_5_db_an_octave() {
    let noise = noise(20 * RATE as usize);
    let tone = average_tone([&noise, &noise], RATE).unwrap();
    assert!(mean(&tone).abs() < 0.001);
    for from in [4, 20, 36] {
        // 24 bands further on.
        let octaves = (band_hertz(from + 20) / band_hertz(from)).log2();
        let rise = mean(&tone[from + 18..from + 23]) - mean(&tone[from - 2..from + 3]);
        let rise = rise / octaves;
        assert!((rise - 4.5).abs() < 0.15, "{rise} dB an octave from {from}");
    }
}

#[test]
fn a_tone_stands_out_where_it_is() {
    for band in [0, 5, 30, 63] {
        let hertz = f64::from(band_hertz(band));
        let side: Vec<f32> = (0..5 * RATE)
            .map(|i| (TAU * hertz * f64::from(i) / f64::from(RATE)).sin() as f32)
            .collect();
        // The sides are opposite, and must not cancel out.
        let other: Vec<f32> = side.iter().map(|sample| -sample).collect();
        let tone = average_tone([&side, &other], RATE).unwrap();
        let most = tone.iter().copied().fold(f32::MIN, f32::max);
        assert!(tone[band] > most - 1.0, "{band}: {tone:?}");
        for (i, db) in tone.iter().enumerate() {
            assert!(
                i.abs_diff(band) < 6 || *db < most - 20.0,
                "{band}, {i}: {db}"
            );
        }
    }
}

#[test]
fn how_loud_a_song_is_makes_no_difference() {
    for mix in mixes() {
        let tone = average_tone(sides(mix), RATE).unwrap();
        let quiet = average_tone(sides(&turned(mix, -20.0)), RATE).unwrap();
        assert!(mean(&tone).abs() < 0.001);
        for (a, b) in tone.iter().zip(quiet) {
            assert!((a - b).abs() < 0.01);
        }
    }
}

#[test]
fn it_is_always_a_picture_or_nothing() {
    for length in [0, 1, 50_000] {
        let silence = vec![0.0; length];
        assert_eq!(average_tone([&silence, &silence], RATE), None);
    }
    let noise = noise(30_000);
    // At the lowest rate, most bands are higher than any sound can be.
    for (rate, length) in [(8_000, 30_000), (192_000, 30_000), (RATE, 1), (RATE, 100)] {
        let tone = average_tone([&noise[..length], &noise], rate).unwrap();
        assert!(tone.iter().all(|db| db.is_finite()), "{rate}, {length}");
    }
    let mut odd = noise.clone();
    odd[7] = f32::NAN;
    odd[9] = f32::INFINITY;
    assert!(
        average_tone([&odd, &noise], RATE)
            .unwrap()
            .iter()
            .all(|db| db.is_finite())
    );
}
