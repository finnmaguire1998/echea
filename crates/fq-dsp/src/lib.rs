//! Sound building blocks. It has no dependencies and also builds for WebAssembly.
//!
//! Each part's `new` may allocate, and panics unless the sample rate is a
//! positive number, so call it away from the audio thread. Everything else, apart
//! from [`spectrum`], is safe to call there: it never allocates, waits or panics. Settings that are
//! not finite are ignored, and the rest are limited to the range they allow.

pub mod convert;
pub mod envelope;
pub mod eq;
pub mod filter;
pub mod lfo;
pub mod live_spectrum;
pub mod loudness;
pub mod noise;
pub mod oscillator;
pub mod oversample;
pub mod resample;
pub mod smoother;
pub mod spectrum;

mod phase;

/// Checks a sample rate, and widens it for accurate sums.
fn checked_rate(sample_rate: f32) -> f64 {
    assert!(
        sample_rate.is_finite() && sample_rate > 0.0,
        "the sample rate must be a positive number"
    );
    f64::from(sample_rate)
}

/// Limits a setting to a range, or gives `None` if it is not finite.
/// Unlike `f32::clamp`, this cannot panic.
fn limited(value: f32, low: f32, high: f32) -> Option<f32> {
    value.is_finite().then(|| value.max(low).min(high))
}

/// A length of time as a whole number of samples, and at least one.
fn samples(seconds: f32, sample_rate: f64) -> u64 {
    // This cast cannot overflow: it stops at the largest `u64`.
    ((f64::from(seconds) * sample_rate).round() as u64).max(1)
}

/// The level of a steady sine out of a state-variable filter, in dB. The filter gives
/// `mix[0]` of its input, `mix[1]` of its band and `mix[2]` of its low part. `warped` is its
/// frequency as the bilinear transform has it, and `turns` is the sine's, in turns per sample.
fn response_db(mix: [f64; 3], warped: f64, damping: f64, turns: f64) -> f32 {
    use std::f64::consts::PI;
    // Short of half the sample rate, where the sums stop working.
    let turns = turns.clamp(0.0, 0.499_9);
    let w = (PI * turns).tan() / warped;
    let [input, band, low] = mix;
    // The input, band and low parts over their common denominator.
    let real = input * (1.0 - w * w) + low;
    let imaginary = (input * damping + band) * w;
    let size = real.hypot(imaginary) / (1.0 - w * w).hypot(damping * w);
    (20.0 * size.max(1e-12).log10()) as f32
}
