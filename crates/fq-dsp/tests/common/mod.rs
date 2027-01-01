//! Tools for measuring sound in tests.

use std::f64::consts::{PI, TAU};

/// How many samples most measurements use. A sine that repeats a whole number of
/// times in this many samples shows up in exactly one place, with no blurring.
#[allow(dead_code)] // Not every test file uses it.
pub const N: usize = 65_536;

/// The strength of each frequency in the samples, from 0 up to half the sample
/// rate. Place `b` is `b * rate / samples.len()` hertz. The length is a power of two.
pub fn spectrum(samples: &[f32]) -> Vec<f64> {
    let length = samples.len();
    assert!(length.is_power_of_two());
    // Put the samples in the order the FFT needs: their positions with the bits reversed.
    let mut re: Vec<f64> = (0..length as u32)
        .map(|i| f64::from(samples[(i.reverse_bits() >> (32 - length.ilog2())) as usize]))
        .collect();
    let mut im = vec![0.0; length];
    let turns: Vec<(f64, f64)> = (0..length / 2)
        .map(|i| (-TAU * i as f64 / length as f64).sin_cos())
        .collect();
    let mut half = 1;
    while half < length {
        for start in (0..length).step_by(half * 2) {
            for i in 0..half {
                let (sin, cos) = turns[i * (length / 2 / half)];
                let (a, b) = (start + i, start + i + half);
                let (r, m) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - r, im[a] - m);
                (re[a], im[a]) = (re[a] + r, im[a] + m);
            }
        }
        half *= 2;
    }
    // The comparisons in the tests would skip levels that are not numbers.
    assert!(re.iter().chain(&im).all(|level| level.is_finite()));
    (0..=length / 2).map(|b| re[b].hypot(im[b])).collect()
}

pub fn decibels(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

/// `tan(pi * f / rate)`, which is how the bilinear transform adjusts frequencies.
#[allow(dead_code)] // Not every test file uses it.
pub fn warped(hertz: f64, rate: f64) -> f64 {
    (PI * hertz / rate).tan()
}
