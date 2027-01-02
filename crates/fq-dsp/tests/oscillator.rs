//! Checks the oscillator against its limits. To see the measurements:
//!
//! ```bash
//! cargo test --release -p fq-dsp --test oscillator -- --nocapture --test-threads 1
//! ```

mod common;

use common::{N, decibels, spectrum};
use fq_dsp::oscillator::{Oscillator, Waveform};

const BRIGHT: [Waveform; 3] = [Waveform::Triangle, Waveform::Saw, Waveform::Square];

/// The frequency of C in an octave, where C4 is middle C.
fn c(octave: i32) -> f64 {
    440.0 * 2_f64.powf(f64::from(octave - 4) - 0.75)
}

/// The odd number of cycles in `N` samples that is nearest to a frequency. Every
/// true harmonic is then at a multiple of it, and every false tone is not.
fn odd_cycles(hertz: f64, rate: f32) -> usize {
    let exact = hertz * N as f64 / f64::from(rate);
    2 * ((exact - 1.0) / 2.0).round() as usize + 1
}

/// The spectrum of a waveform that repeats `k` times in `N` samples.
fn play(waveform: Waveform, k: usize, rate: f32) -> Vec<f64> {
    let hertz = (k as f64 * f64::from(rate) / N as f64) as f32;
    // Rounding to `f32` must not move the note, or the tones would blur.
    assert_eq!(f64::from(hertz) * N as f64 / f64::from(rate), k as f64);
    let mut oscillator = Oscillator::new(rate);
    oscillator.set_waveform(waveform);
    oscillator.set_frequency(hertz);
    let samples: Vec<f32> = (0..N).map(|_| oscillator.next_sample()).collect();
    spectrum(&samples)
}

/// The strongest false tone from 20 Hz to 20 kHz, in decibels relative to the
/// fundamental.
fn aliasing(spectrum: &[f64], k: usize, rate: f32) -> f64 {
    let place = |hertz: f64| hertz * N as f64 / f64::from(rate);
    let strongest = (place(20.0).ceil() as usize..=place(20_000.0) as usize)
        .filter(|b| b % k != 0)
        .map(|b| spectrum[b])
        .fold(0.0, f64::max);
    decibels(strongest / spectrum[k])
}

#[test]
fn the_measuring_tool_finds_the_aliasing_of_a_simple_saw() {
    for octave in 1..=7 {
        let k = odd_cycles(c(octave), 48_000.0);
        let samples: Vec<f32> = (0..N)
            .map(|i| (i * k % N) as f32 / N as f32 * 2.0 - 1.0)
            .collect();
        let measured = aliasing(&spectrum(&samples), k, 48_000.0);
        println!("simple saw, C{octave}: {measured:.1} dB");
        assert!(measured > -60.0, "C{octave}: {measured}");
    }
}

#[test]
fn aliasing_is_at_least_60_db_below_the_fundamental() {
    // At 44.1 kHz, `f32` cannot hold the highest of these notes exactly.
    for rate in [48_000.0, 96_000.0] {
        for waveform in BRIGHT {
            for octave in 1..=8 {
                let k = odd_cycles(c(octave), rate);
                let measured = aliasing(&play(waveform, k, rate), k, rate);
                println!("{rate} Hz, {waveform:?}, C{octave}: {measured:.1} dB");
                // C8 is for information only.
                assert!(
                    octave == 8 || measured <= -60.0,
                    "{rate} Hz, {waveform:?}, C{octave}: {measured} dB"
                );
            }
        }
    }
}

#[test]
fn harmonics_below_10_khz_keep_their_level() {
    for waveform in BRIGHT {
        for octave in 1..=7 {
            let k = odd_cycles(c(octave), 48_000.0);
            let spectrum = play(waveform, k, 48_000.0);
            let highest = 10_000 * N / 48_000 / k;
            let step = if waveform == Waveform::Saw { 1 } else { 2 };
            let mut worst = 0.0_f64;
            for h in (1..=highest).step_by(step) {
                let slope = if waveform == Waveform::Triangle { 2 } else { 1 };
                let ideal = (h as f64).powi(-slope);
                let error = decibels(spectrum[h * k] / spectrum[k] / ideal);
                worst = worst.max(error.abs());
            }
            println!("{waveform:?}, C{octave}: within {worst:.4} dB up to harmonic {highest}");
            assert!(worst <= 1.0, "{waveform:?}, C{octave}: {worst} dB");
        }
    }
}

#[test]
fn peaks_are_close_to_one() {
    for waveform in [
        Waveform::Sine,
        Waveform::Triangle,
        Waveform::Saw,
        Waveform::Square,
    ] {
        for octave in 1..=7 {
            let mut oscillator = Oscillator::new(48_000.0);
            oscillator.set_waveform(waveform);
            oscillator.set_frequency(c(octave) as f32);
            let peak =
                (0..48_000).fold(0.0_f32, |peak, _| peak.max(oscillator.next_sample().abs()));
            assert!(
                (0.9..=1.2).contains(&peak),
                "{waveform:?}, C{octave}: {peak}"
            );
        }
    }
}

#[test]
fn a_new_pitch_or_waveform_keeps_its_place_in_the_cycle() {
    let mut oscillator = Oscillator::new(48_000.0);
    oscillator.set_waveform(Waveform::Sine);
    oscillator.set_frequency(100.0);
    oscillator.reset(0.0);
    let mut last = oscillator.next_sample();
    assert_eq!(last, 0.0);
    for i in 1..48_000 {
        if i % 100 == 0 {
            oscillator.set_frequency(100.0 + (i / 100) as f32);
        }
        let next = oscillator.next_sample();
        assert!((next - last).abs() < 0.08, "jumped from {last} to {next}");
        last = next;
    }
    oscillator.set_frequency(0.0);
    oscillator.reset(0.25);
    assert!((oscillator.next_sample() - 1.0).abs() < 1e-6);
    oscillator.set_waveform(Waveform::Triangle);
    assert!((oscillator.next_sample() - 1.0).abs() < 0.01);
}

#[test]
fn frequencies_stop_at_half_the_sample_rate() {
    let mut limited = Oscillator::new(48_000.0);
    let mut highest = Oscillator::new(48_000.0);
    limited.set_frequency(1e9);
    highest.set_frequency(24_000.0);
    for oscillator in [&mut limited, &mut highest] {
        oscillator.reset(0.1);
    }
    for _ in 0..100 {
        assert_eq!(limited.next_sample(), highest.next_sample());
    }
}

#[test]
fn skipping_ends_where_playing_does() {
    for samples in [0, 1, 16, 1_000_003] {
        let mut played = Oscillator::new(48_000.0);
        played.set_waveform(Waveform::Saw);
        played.set_frequency(123.4);
        played.next_sample();
        let mut skipped = played.clone();
        for _ in 0..samples {
            played.next_sample();
        }
        skipped.skip(samples);
        assert_eq!(played.next_sample(), skipped.next_sample(), "{samples}");
    }
}

#[test]
fn a_pulse_of_half_the_cycle_is_the_square() {
    for hertz in [30.0, 440.0, 5_000.0] {
        let mut square = Oscillator::new(48_000.0);
        square.set_waveform(Waveform::Square);
        square.set_frequency(hertz);
        let mut pulse = square.clone();
        pulse.set_waveform(Waveform::Saw);
        for _ in 0..4_000 {
            let (square, pulse) = (square.next_sample(), pulse.next_pulse(0.5));
            assert!((square - pulse).abs() < 1e-3, "{hertz}: {square} {pulse}");
        }
    }
}

#[test]
fn a_thin_pulse_is_high_for_its_share_of_each_cycle_and_has_no_offset() {
    let mut pulse = Oscillator::new(48_000.0);
    pulse.set_waveform(Waveform::Saw);
    pulse.set_frequency(48.0);
    let sound: Vec<f32> = (0..1_000).map(|_| pulse.next_pulse(0.1)).collect();
    let high = sound.iter().filter(|s| **s > 0.8).count();
    assert!((90..=110).contains(&high), "{high}");
    let mean: f32 = sound.iter().sum::<f32>() / 1_000.0;
    assert!(mean.abs() < 0.01, "{mean}");
}

#[test]
fn one_follows_another_a_part_of_a_cycle_ahead() {
    let mut first = Oscillator::new(48_000.0);
    first.set_frequency(480.0);
    for _ in 0..37 {
        first.next_sample();
    }
    let mut second = first.clone();
    second.follow(&first, 0.25);
    // A quarter of a cycle of 100 samples.
    let mut later = first.clone();
    later.skip(25);
    for _ in 0..50 {
        assert!((second.next_sample() - later.next_sample()).abs() < 1e-4);
    }
}

/// The limit of the plain square, from C0 to C7. C8 is for information, as for the square.
#[test]
fn a_narrow_pulse_has_no_more_false_tones_than_the_square_may() {
    for rate in [48_000.0, 96_000.0] {
        for width in [0.05, 0.1, 0.3] {
            for octave in 0..=8 {
                let k = odd_cycles(c(octave), rate);
                let hertz = (k as f64 * f64::from(rate) / N as f64) as f32;
                let mut oscillator = Oscillator::new(rate);
                oscillator.set_waveform(Waveform::Saw);
                oscillator.set_frequency(hertz);
                let samples: Vec<f32> = (0..N).map(|_| oscillator.next_pulse(width)).collect();
                let measured = aliasing(&spectrum(&samples), k, rate);
                println!("{rate} Hz, width {width}, C{octave}: {measured:.1} dB");
                assert!(
                    octave == 8 || measured <= -60.0,
                    "{rate} Hz, width {width}, C{octave}: {measured} dB"
                );
            }
        }
    }
}
