//! Checks the filter against its limits. To see the measurements:
//!
//! ```bash
//! cargo test --release -p fq-dsp --test filter -- --nocapture --test-threads 1
//! ```

mod common;

use common::{N, decibels, spectrum, warped};
use fq_dsp::filter::{Filter, FilterMode};

const RATE: f32 = 48_000.0;
const MODES: [FilterMode; 3] = [
    FilterMode::LowPass,
    FilterMode::HighPass,
    FilterMode::BandPass,
];

/// The level of an ideal analogue filter, where `x` is the frequency divided by
/// the cutoff.
fn ideal(mode: FilterMode, x: f64, q: f64) -> f64 {
    let bottom = (1.0 - x * x).hypot(x / q);
    match mode {
        FilterMode::LowPass => 1.0 / bottom,
        FilterMode::HighPass => x * x / bottom,
        FilterMode::BandPass => x / q / bottom,
    }
}

#[test]
fn the_curve_is_within_half_a_decibel_of_the_ideal() {
    let rate = f64::from(RATE);
    for mode in MODES {
        for cutoff in [100.0_f32, 1_000.0, 8_000.0] {
            for q in [0.707_f32, 5.0] {
                let mut filter = Filter::new(RATE);
                filter.set_mode(mode);
                filter.set(cutoff, q);
                // A single 1 followed by silence contains every frequency equally.
                let response: Vec<f32> = (0..N)
                    .map(|i| filter.process(if i == 0 { 1.0 } else { 0.0 }))
                    .collect();
                let spectrum = spectrum(&response);
                let place = |hertz: f64| hertz * N as f64 / rate;
                let mut worst = 0.0_f64;
                let mut compared = 0;
                let first = place(20.0).ceil() as usize;
                let last = place(10_000.0) as usize;
                for (b, level) in spectrum.iter().enumerate().take(last + 1).skip(first) {
                    let hertz = b as f64 * rate / N as f64;
                    let x = warped(hertz, rate) / warped(f64::from(cutoff), rate);
                    let ideal = ideal(mode, x, f64::from(q));
                    if decibels(ideal) > -60.0 {
                        worst = worst.max(decibels(level / ideal).abs());
                        compared += 1;
                    }
                }
                println!("{mode:?}, {cutoff} Hz, q {q}: within {worst:.5} dB at {compared} places");
                assert!(compared > 1_000);
                assert!(worst <= 0.5, "{mode:?}, {cutoff} Hz, q {q}: {worst} dB");
            }
        }
    }
}

/// Repeatable noise from -1 to 1.
fn noise() -> impl FnMut() -> f32 {
    let mut state = 1_u32;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Plays loud noise, then silence, changing the cutoff before every sample.
/// Returns the loudest output.
fn stress(rate: f32, mode: FilterMode, q: f32, cutoff: impl Fn(usize) -> f32) -> f32 {
    let mut filter = Filter::new(rate);
    filter.set_mode(mode);
    let mut noise = noise();
    let mut peak = 0.0_f32;
    // Two seconds of sound.
    let sound = rate as usize * 2;
    for i in 0..sound {
        filter.set(cutoff(i), q);
        peak = peak.max(filter.process(noise()).abs());
    }
    // The slowest setting, 20 Hz with a `q` of 20, falls by 27 dB each second.
    let mut left = 0.0;
    for i in sound..sound * 2 {
        filter.set(cutoff(i), q);
        left = filter.process(0.0);
    }
    assert!(peak.is_finite());
    assert!(
        left.abs() < 0.1,
        "{mode:?}, q {q}: still at {left} after silence"
    );
    peak
}

#[test]
fn it_is_stable_at_every_setting() {
    let mut peak = 0.0_f32;
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for mode in MODES {
            for q in [0.0, 0.707, 5.0, 100.0] {
                for cutoff in [0.0, 100.0, 1_000.0, 8_000.0, 1e9] {
                    peak = peak.max(stress(rate, mode, q, |_| cutoff));
                }
            }
        }
    }
    println!("fixed settings: loudest output {peak:.2}");
    // The most a filter with this `q` can raise one frequency is 20 times.
    assert!(peak < 20.0, "{peak}");
}

#[test]
fn it_is_stable_when_swept_over_its_whole_range() {
    let (mut swept, mut jumped) = (0.0_f32, 0.0_f32);
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for mode in MODES {
            for q in [0.5, 5.0, 20.0] {
                let sweep = |i: usize| {
                    let turn = (i as f32 * 50.0 / rate).fract() * std::f32::consts::TAU;
                    20.0 * 1_000_f32.powf(0.5 + 0.5 * turn.sin())
                };
                let jump = |i: usize| if i.is_multiple_of(2) { 20.0 } else { 20_000.0 };
                swept = swept.max(stress(rate, mode, q, sweep));
                jumped = jumped.max(stress(rate, mode, q, jump));
            }
        }
    }
    println!("swept at 50 Hz: loudest output {swept:.2}");
    println!("jumping every sample: loudest output {jumped:.2}");
    assert!(swept < 20.0, "{swept}");
    // Far harsher than the limit asks for. Such jumps add energy of their own, so
    // this only checks that the sound does not run away. A test in `filter.rs`
    // shows that the filter never makes energy by itself.
    assert!(jumped < 100.0, "{jumped}");
}

#[test]
fn silence_soon_becomes_exactly_zero() {
    for mode in MODES {
        let mut filter = Filter::new(RATE);
        filter.set_mode(mode);
        filter.set(100.0, 5.0);
        filter.process(1.0);
        let mut last = 1.0;
        for _ in 0..RATE as usize * 3 {
            last = filter.process(0.0);
            assert!(last == 0.0 || last.is_normal(), "{last:e}");
        }
        assert_eq!(last, 0.0);
    }
}

#[test]
fn bad_input_counts_as_silence() {
    let mut damaged = Filter::new(RATE);
    let mut silent = Filter::new(RATE);
    for i in 0..1_000 {
        let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY][i % 3];
        let (a, b) = if i % 10 == 0 { (1.0, 1.0) } else { (bad, 0.0) };
        assert_eq!(damaged.process(a), silent.process(b));
    }
}

#[test]
fn reset_forgets_the_past() {
    let mut used = Filter::new(RATE);
    used.process(1.0);
    used.reset();
    assert_eq!(used.process(0.0), 0.0);
}

#[test]
fn a_bad_setting_does_not_stop_a_good_one() {
    let mut mixed = Filter::new(RATE);
    mixed.set(500.0, f32::NAN);
    mixed.set(f32::INFINITY, 4.0);
    let mut plain = Filter::new(RATE);
    plain.set(500.0, 4.0);
    for i in 0..100 {
        let input = (i as f32).sin();
        assert_eq!(mixed.process(input), plain.process(input));
    }
}
