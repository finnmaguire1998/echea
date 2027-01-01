//! Checks the quality of sounds that are played at another pitch.
//!
//! The limit, for a device at 48 kHz: play tones of 100 Hz to 20 kHz, recorded at 44.1, 48
//! and 96 kHz, on every key from 24 below their own pitch to 24 above. Everything below
//! 20 kHz that is not the tone is at least 80 dB below the tone at its own pitch. Tones
//! that end up below 18 kHz are within 0.5 dB of their level.

mod common;

use std::f64::consts::{PI, TAU};
use std::sync::Mutex;
use std::thread;

use common::{decibels, spectrum};
use fq_dsp::resample::{Reader, halve, level};

const DEVICE: f64 = 48_000.0;
/// The samples that each measurement looks at.
const N: usize = 8_192;

/// A window whose own spread is more than 120 dB down after `NEAR` places.
fn window(i: usize) -> f64 {
    let turn = TAU * i as f64 / N as f64;
    // The seven-term Blackman-Harris window, which is 163 dB down.
    [
        0.271_051_400_693_424,
        -0.433_297_939_234_485,
        0.218_122_999_543_11,
        -0.065_925_446_388_031,
        0.010_811_742_098_371,
        -0.000_776_584_825_226,
        0.000_013_887_217_352,
    ]
    .iter()
    .enumerate()
    .map(|(k, a)| a * (k as f64 * turn).cos())
    .sum()
}
const NEAR: usize = 8;
/// Where the measurements begin, in samples of the sound. The tone begins suddenly before.
const LEAD: f64 = 2_000.0;

/// A sound that holds several tones, each at full level on its own.
struct Recording {
    rate: f64,
    levels: Vec<Vec<f32>>,
}

/// With only the copies that steps up to `fastest` need.
fn recording(rate: f64, hertz: f64, frames: usize, fastest: f64) -> Recording {
    let mut levels = vec![
        (0..frames)
            .map(|i| (TAU * (hertz * i as f64 / rate).fract()).sin() as f32)
            .collect::<Vec<_>>(),
    ];
    for _ in 0..level(fastest, 7) {
        levels.push(halve(levels.last().unwrap()));
    }
    Recording { rate, levels }
}

/// How loud the tone is, and everything else below 20 kHz together, in dB of the tone
/// that was recorded. `None` if the tone cannot be heard.
fn measure(reader: &Reader, sound: &Recording, hertz: f64, key: i32) -> (Option<f64>, f64) {
    let pitch = (f64::from(key) / 12.0).exp2();
    let step = pitch * sound.rate / DEVICE;
    let chosen = level(step, sound.levels.len());
    let scale = 0.5_f64.powi(chosen as i32);
    let stretch = Reader::stretch(step * scale);
    let played: Vec<f32> = (0..N)
        .map(|i| {
            let place = (LEAD + i as f64 * step) * scale;
            let (left, right) = reader.read(stretch, &sound.levels[chosen], None, place);
            assert_eq!(left, right);
            (f64::from(left) * window(i)) as f32
        })
        .collect();
    let strengths = spectrum(&played);
    // A tone at full level adds up to this, spread over the places near it.
    let full: f64 = (0..N).map(|i| window(i).powi(2)).sum::<f64>().sqrt() * (N as f64).sqrt() / 2.0;
    let tone = hertz * pitch;
    let place = (tone * N as f64 / DEVICE).round() as usize;
    let near = |b: usize| b.abs_diff(place) <= NEAR;
    let last = (20_000.0 * N as f64 / DEVICE) as usize;
    let power = |wanted: bool, last: usize| {
        let places = (0..=last).filter(|b| near(*b) == wanted);
        places.map(|b| strengths[b].powi(2)).sum::<f64>().sqrt() / full
    };
    let heard = tone < 18_000.0;
    let loudness = heard.then(|| decibels(power(true, N / 2)));
    (loudness, decibels(power(false, last)))
}

/// Measures every tone on every key, on several threads. Gives the worst change of level,
/// and the worst of what does not belong.
fn worst(tones: &[f64], keys: &[i32]) -> (f64, f64) {
    let reader = Reader::shared();
    let jobs = Mutex::new(Vec::new());
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        jobs.lock()
            .unwrap()
            .extend(tones.iter().map(|tone| (rate, *tone)));
    }
    let result = Mutex::new((0.0_f64, f64::NEG_INFINITY));
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let Some((rate, tone)) = jobs.lock().unwrap().pop() else {
                        return;
                    };
                    let top = f64::from(*keys.iter().max().unwrap());
                    let fastest = (top / 12.0).exp2() * rate / DEVICE;
                    let frames = LEAD + (N + 200) as f64 * fastest;
                    let sound = recording(rate, tone, frames as usize, fastest);
                    for key in keys {
                        let (loudness, rest) = measure(reader, &sound, tone, *key);
                        let change = loudness.unwrap_or(0.0).abs();
                        if rest > -80.0 || change > 0.5 {
                            println!("{tone} Hz at {rate}, key {key}: {change:.2} {rest:.1} dB");
                        }
                        let mut result = result.lock().unwrap();
                        result.0 = result.0.max(change);
                        result.1 = result.1.max(rest);
                    }
                }
            });
        }
    });
    result.into_inner().unwrap()
}

/// The hardest cases, because all of them take a few minutes without optimising.
#[test]
fn tones_stay_clean_on_other_keys() {
    let (change, rest) = worst(
        &[1_000.0, 19_800.0, 20_000.0],
        &[-24, -12, -11, -1, 1, 13, 24],
    );
    println!("level within {change:.2} dB, everything else {rest:.1} dB");
    assert!(change <= 0.5 && rest <= -80.0);
}

/// `cargo test --release -p fq-dsp --test resample -- --ignored --nocapture`
#[test]
#[ignore = "slow, and tones_stay_clean_on_other_keys covers the hardest cases"]
fn every_tone_stays_clean_on_every_key() {
    let tones: Vec<f64> = (1..=200).map(|i| f64::from(i) * 100.0).collect();
    let keys: Vec<i32> = (-24..=24).collect();
    let (change, rest) = worst(&tones, &keys);
    println!("level within {change:.2} dB, everything else {rest:.1} dB");
    assert!(change <= 0.5 && rest <= -80.0);
}

fn noise(samples: usize) -> Vec<f32> {
    let mut state = 1_u32;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    (0..samples).map(|_| next()).collect()
}

#[test]
fn a_step_of_one_copies_the_samples() {
    let (left, right) = (noise(100), noise(200)[100..].to_vec());
    let one = Reader::stretch(1.0);
    let reader = Reader::shared();
    for i in 0..100 {
        let read = reader.read(one, &left, Some(&right), i as f64);
        assert_eq!(read, (left[i], right[i]));
        let mono = reader.read(one, &left, None, i as f64);
        assert_eq!(mono, (left[i], left[i]));
    }
}

#[test]
fn there_is_silence_around_a_sound_and_nothing_panics() {
    let sound = noise(50);
    let reader = Reader::shared();
    for step in [0.0, 0.3, 1.0, 1.3, 2.0, 9.0, f64::NAN, f64::INFINITY] {
        let stretch = Reader::stretch(step);
        for place in [
            -1e300,
            -40.0,
            90.0,
            1e300,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(
                reader.read(stretch, &sound, None, place),
                (0.0, 0.0),
                "{step} {place}"
            );
        }
        for i in -400..900 {
            for sound in [&sound[..], &sound[..1], &[]] {
                let (left, _) = reader.read(stretch, sound, Some(&[1.0]), f64::from(i) / 10.0);
                assert!(left.abs() < 4.0);
            }
        }
    }
}

#[test]
fn a_steady_level_stays_as_it_is() {
    let reader = Reader::shared();
    for step in [0.1, 0.99, 1.01, 1.5, 2.0] {
        for i in 0..1_000 {
            let place = 100.0 + f64::from(i) * 0.0437;
            let (left, _) = reader.read(Reader::stretch(step), &[1.0; 300], None, place);
            // 70 dB down, and too slow to hear.
            assert!((left - 1.0).abs() < 3e-4, "{step} {place} {left}");
        }
    }
}

#[test]
fn each_level_is_used_for_one_octave() {
    for (step, levels, chosen) in [
        (0.1, 7, 0),
        (1.0, 7, 0),
        (1.99, 7, 0),
        (2.0, 7, 1),
        (3.99, 7, 1),
        (4.0, 7, 2),
        (4.0, 2, 1),
        (1e9, 7, 6),
        (4.0, 1, 0),
        (4.0, 0, 0),
        (f64::NAN, 7, 0),
        (f64::INFINITY, 7, 6),
    ] {
        assert_eq!(level(step, levels), chosen, "{step} {levels}");
    }
}

#[test]
fn halving_keeps_what_fits_and_removes_the_rest() {
    for (frames, half) in [(0, 0), (1, 1), (2, 1), (3, 2), (1_000, 500)] {
        assert_eq!(halve(&noise(frames)).len(), half);
    }
    // Measured as a share of the old sample rate. The new one can hold up to 0.25.
    for (frequency, keeps) in [(0.001, true), (0.1, true), (0.21, true), (0.251, false)] {
        let wave = |i: usize, share: f64| (TAU * share * i as f64 + PI / 5.0).sin();
        let tone: Vec<f32> = (0..4_000).map(|i| wave(i, frequency) as f32).collect();
        let halved = halve(&tone);
        for (i, found) in halved.iter().enumerate().take(1_800).skip(200) {
            // Sample `i` is where sample `2 * i` was.
            let expected = if keeps { wave(2 * i, frequency) } else { 0.0 };
            let error = (f64::from(*found) - expected).abs();
            assert!(error < 1e-4, "{frequency} {i} {error}");
        }
    }
}
