//! Checks that going to a higher rate and back leaves a sound as it was, and removes what is too
//! high.

mod common;

use common::{N, decibels, spectrum};
use fq_dsp::oversample::{MOST_FRAMES, Oversampler};

const RATES: [f32; 6] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];

/// Puts this through in pieces. `bend` gets each sample at the higher rate, and the last one.
fn run(rate: f32, sound: &[f32], piece: usize, bend: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let mut oversampler = Oversampler::new(rate);
    let mut last = 0.0;
    let mut out = sound.to_vec();
    for piece in out.chunks_mut(piece) {
        let frames = piece.len();
        let mut places = 0;
        oversampler.process(piece, |place, sound| {
            assert_eq!(place, places);
            places += 1;
            // The bent rate is always high enough.
            assert!(rate * sound.len() as f32 >= 350_000.0);
            for sample in sound {
                let now = *sample;
                *sample = bend(last, now);
                last = now;
            }
        });
        assert_eq!(places, frames);
    }
    out
}

/// What makes a sound half a sample late.
fn average(last: f32, now: f32) -> f32 {
    (last + now) / 2.0
}

/// A sine with this many turns in [`N`] samples.
fn sine(turns: usize, samples: usize) -> Vec<f32> {
    let turn = std::f64::consts::TAU * turns as f64 / N as f64;
    (0..samples)
        .map(|i| (turn * i as f64).sin() as f32)
        .collect()
}

#[test]
fn a_sound_comes_back_as_it_was_and_as_late_as_it_says() {
    for rate in RATES {
        let late = Oversampler::new(rate).latency_samples() as usize;
        // Up to 0.43 of the sample rate.
        for part in [0.001, 0.02, 0.1, 0.25, 0.4, 0.43] {
            let wave = sine((part * N as f64) as usize, 2_000);
            let out = run(rate, &wave, MOST_FRAMES, average);
            let furthest = (out[500..].iter().zip(&wave[500 - late..]))
                .map(|(out, wave)| (out - wave).abs())
                .fold(0.0, f32::max);
            // The average takes a little of the highest away.
            assert!(furthest < 0.06, "{part} at {rate}: {furthest}");
            assert!(
                part > 0.1 || furthest < 0.005,
                "{part} at {rate}: {furthest}"
            );
        }
    }
}

/// The square of a sine is twice as high, and everything above half the rate must go.
#[test]
fn what_is_too_high_is_removed() {
    for rate in RATES {
        for part in [0.255, 0.3, 0.4] {
            let turns = (part * N as f64) as usize;
            let wave = sine(turns, 2 * N);
            let out = run(rate, &wave, MOST_FRAMES, |last, now| {
                average(last, now).powi(2)
            });
            let levels = spectrum(&out[N..]);
            // It would come back here. A half is what is left at 0 Hz.
            let back = decibels(levels[N - 2 * turns] / levels[0]);
            println!("{part} at {rate}: {back:.1} dB");
            assert!(back < -65.0, "{part} at {rate}: {back}");
        }
    }
}

#[test]
fn pieces_of_any_size_sound_the_same() {
    let wave = sine(1_234, 1_000);
    for rate in [48_000.0, 192_000.0] {
        let expected = run(rate, &wave, MOST_FRAMES, average);
        for piece in [1, 7, 31] {
            assert!(run(rate, &wave, piece, average) == expected, "{piece}");
        }
    }
}

#[test]
fn a_reset_forgets_the_sound() {
    for rate in [48_000.0, 192_000.0] {
        let mut oversampler = Oversampler::new(rate);
        let mut sound = [1.0; MOST_FRAMES];
        for _ in 0..8 {
            oversampler.process(&mut sound, |_, _| {});
        }
        oversampler.reset();
        let mut silence = [0.0; MOST_FRAMES];
        for _ in 0..8 {
            oversampler.process(&mut silence, |_, _| {});
            assert_eq!(silence, [0.0; MOST_FRAMES]);
        }
    }
}

/// It never panics on the audio thread, whatever it is given.
#[test]
fn what_does_not_fit_is_left_alone() {
    let mut oversampler = Oversampler::new(48_000.0);
    oversampler.process(&mut [], |_, _| panic!("there is nothing to bend"));
    let mut long = [1.0; MOST_FRAMES + 5];
    oversampler.process(&mut long, |_, _| {});
    assert_eq!(long[MOST_FRAMES..], [1.0; 5]);
}
