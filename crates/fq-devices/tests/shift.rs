//! Checks Shift: the pitch it gives, its false tones, its delay, and the audio thread.
//!
//! ```bash
//! cargo test --release -p fq-devices --test shift -- --nocapture
//! ```

mod common;

use std::f64::consts::TAU;

use common::{RATE, RATES, Sound, check_safety, db, prepare, run, set, sine, size_of};
use fq_devices::shift::{FINE, MIX, SEMITONES, SPREAD, Shift, TONE};
use fq_engine::device::{Device, ParameterId, Tail};

/// A limit chosen before the work started: on a single held tone from 110 Hz to 5 kHz,
/// everything else is at least this far below it.
const FALSE_TONES_DB: f64 = -60.0;
const TONES: [f64; 7] = [110.0, 220.0, 329.63, 440.0, 997.0, 2_500.0, 5_000.0];
/// How long each test sound is, in samples at 48 kHz.
const LONG: usize = 1 << 17;

fn both(side: Vec<f32>) -> Sound {
    (side.clone(), side)
}

fn played(values: &[(ParameterId, f32)], sound: &Sound, rate: f64) -> Sound {
    let mut device = Shift::with_values(values);
    prepare(&mut device, rate, 256);
    run(&mut device, sound, &[], &[256])
}

/// How strong each frequency is in the last `length` samples, with their ends faded so
/// softly that one tone does not hide another. `length` is a power of 2.
fn spectrum(sound: &[f32], length: usize) -> Vec<f64> {
    let sound = &sound[sound.len() - length..];
    let mut re: Vec<f64> = (sound.iter().enumerate())
        .map(|(i, sample)| {
            let turn = i as f64 / length as f64 * TAU;
            let window = 0.35875 - 0.48829 * turn.cos() + 0.14128 * (2.0 * turn).cos()
                - 0.01168 * (3.0 * turn).cos();
            f64::from(*sample) * window
        })
        .collect();
    let mut im = vec![0.0; length];
    let mut j = 0;
    for i in 1..length {
        let mut bit = length >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= length {
        for start in (0..length).step_by(size) {
            for k in 0..size / 2 {
                let (sin, cos) = (-(k as f64) / size as f64 * TAU).sin_cos();
                let (a, b) = (start + k, start + k + size / 2);
                let (x, y) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        size *= 2;
    }
    (0..length / 2).map(|i| re[i].hypot(im[i])).collect()
}

/// The pitch of the strongest tone, and how far below it the next strongest thing is.
fn heard(sound: &[f32], rate: f64) -> (f64, f64) {
    let length = 1 << 16;
    let sizes = spectrum(sound, length);
    let peak = (1..sizes.len() - 1)
        .max_by(|a, b| sizes[*a].total_cmp(&sizes[*b]))
        .unwrap();
    let [a, b, c] = [sizes[peak - 1], sizes[peak], sizes[peak + 1]].map(f64::ln);
    let part = 0.5 * (a - c) / (a - 2.0 * b + c);
    let hertz = (peak as f64 + part) * rate / length as f64;
    let away = (sizes.iter().enumerate())
        .filter(|(i, _)| i.abs_diff(peak) > 6)
        .fold(0.0_f64, |most, (_, size)| most.max(*size));
    (hertz, db(away / sizes[peak]))
}

#[test]
fn a_tone_comes_out_at_the_asked_pitch_with_few_false_tones() {
    let asked = [
        (-24.0, 0.0),
        (-12.0, 0.0),
        (-5.0, 0.0),
        (0.0, 7.0),
        (0.0, -50.0),
        (3.0, 0.0),
        (7.0, 0.0),
        (12.0, 0.0),
        (24.0, 0.0),
        (11.0, 33.0),
    ];
    let mut worst = (f64::MIN, String::new());
    let mut furthest = (0.0_f64, String::new());
    for (semitones, cents) in asked {
        for hertz in TONES {
            let values = [(SEMITONES, semitones), (FINE, cents), (MIX, 100.0)];
            let sound = both(sine(LONG, hertz, RATE));
            let out = played(&values, &sound, RATE).0;
            let wanted = hertz * ((f64::from(semitones) + f64::from(cents) / 100.0) / 12.0).exp2();
            let (pitch, false_db) = heard(&out, RATE);
            let off = 1_200.0 * (pitch / wanted).log2();
            let case = format!("{semitones} semitones {cents} cents on {hertz} Hz");
            if off.abs() > furthest.0 {
                furthest = (off.abs(), case.clone());
            }
            if false_db > worst.0 {
                worst = (false_db, case);
            }
        }
    }
    println!("furthest off {:.2} cents: {}", furthest.0, furthest.1);
    println!("loudest false tone {:.1} dB: {}", worst.0, worst.1);
    assert!(furthest.0 < 5.0);
    assert!(worst.0 < FALSE_TONES_DB);
}

#[test]
fn other_sample_rates_are_as_clean() {
    for rate in RATES {
        for semitones in [-12.0, 7.0] {
            let sound = both(sine(LONG, 440.0, rate));
            let out = played(&[(SEMITONES, semitones), (MIX, 100.0)], &sound, rate).0;
            let (pitch, false_db) = heard(&out, rate);
            let wanted = 440.0 * (f64::from(semitones) / 12.0).exp2();
            assert!((1_200.0 * (pitch / wanted).log2()).abs() < 5.0, "{rate}");
            assert!(false_db < FALSE_TONES_DB, "{rate}: {false_db}");
        }
    }
}

#[test]
fn unshifted_it_is_only_late_by_what_it_says() {
    let sound = (common::noise(20_000, 1), common::noise(20_000, 2));
    for rate in RATES {
        for mix in [0.0, 50.0, 100.0] {
            let mut device = Shift::with_values(&[(SEMITONES, 0.0), (MIX, mix)]);
            prepare(&mut device, rate, 256);
            let late = device.latency_samples() as usize;
            assert!(late > 0 && late as f64 / rate < 0.02);
            let out = run(&mut device, &sound, &[], &[256]);
            for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
                assert!(out[..late].iter().all(|s| *s == 0.0));
                assert_eq!(out[late..], sound[..sound.len() - late], "{rate} {mix}");
            }
        }
    }
}

#[test]
fn spread_takes_left_and_right_apart() {
    let sound = both(sine(LONG, 440.0, RATE));
    let together = played(&[(SEMITONES, 7.0)], &sound, RATE);
    assert_eq!(together.0, together.1);
    let apart = played(
        &[(SEMITONES, 7.0), (SPREAD, 100.0), (MIX, 100.0)],
        &sound,
        RATE,
    );
    let [left, right] = [&apart.0, &apart.1].map(|side| heard(side, RATE).0);
    let cents = 1_200.0 * (right / left).log2();
    assert!((cents - 20.0).abs() < 2.0, "{cents}");
}

#[test]
fn tone_takes_away_highs() {
    let sound = both(sine(48_000, 8_000.0, RATE));
    let out = played(&[(SEMITONES, 0.0), (MIX, 100.0), (TONE, 0.0)], &sound, RATE).0;
    assert!(size_of(&out[24_000..], 8_000.0, RATE) < 0.15);
}

#[test]
fn nothing_clicks_while_any_control_moves() {
    let sound = both(sine(96_000, 110.0, RATE));
    let controls = Shift::new().descriptor();
    for parameter in &controls.parameters {
        let [low, high] = [f32::MIN, f32::MAX].map(|v| parameter.limit(v).unwrap());
        let mut device = Shift::new();
        prepare(&mut device, RATE, 256);
        let events: Vec<_> = (1..20)
            .map(|i| set(i * 4_801, parameter.id, if i % 2 == 0 { low } else { high }))
            .collect();
        let out = run(&mut device, &sound, &events, &[256]).0;
        // Two octaves up, 110 Hz moves by 0.06 of its size from one sample to the next.
        let step = out[4_800..]
            .windows(2)
            .fold(0.0_f32, |most, pair| most.max((pair[1] - pair[0]).abs()));
        println!("{}: the biggest step is {step:.4}", parameter.name);
        assert!(step < 0.06, "{}: {step}", parameter.name);
    }
}

#[test]
fn it_rings_no_longer_than_it_says() {
    let mut device = Shift::new();
    prepare(&mut device, RATE, 256);
    let Tail::Samples(tail) = device.tail() else {
        panic!("it ends");
    };
    let mut sound = common::noise(8_000, 3);
    sound.resize(24_000, 0.0);
    let out = run(&mut device, &both(sound), &[], &[256]).0;
    assert!(out[8_000 + tail as usize..].iter().all(|s| s.abs() < 1e-3));
}

#[test]
fn it_cannot_harm_the_audio_thread() {
    check_safety(|| Box::new(Shift::new()), 1.0);
}
