//! Checks that Soften S turns down sharp moments by the right amount and at the right speed,
//! leaves everything else alone, never clicks, and cannot harm the audio thread.

mod common;

use std::f64::consts::PI;

use common::{RATE, RATES, Sound, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::soften_s::{AMOUNT, HEAR_WHAT_GOES, ID, SENSITIVE, SoftenS, WHERE};
use fq_dsp::filter::{Filter, FilterMode};
use fq_engine::device::{Curve, Device, DeviceKind, ParameterId, ParameterKind, Tail};
use fq_engine::meter::Reading;

/// The voice that the tests make: one second, with a burst at each of these times.
const BURSTS: [f64; 3] = [0.2, 0.45, 0.7];
const BURST_SECONDS: f64 = 0.08;

fn play(values: &[(ParameterId, f32)], sound: &[f32], rate: f64) -> Vec<f32> {
    let mut device = SoftenS::with_values(values);
    prepare(&mut device, rate, 256);
    let out = run(&mut device, &(sound.to_vec(), sound.to_vec()), &[], &[256]);
    assert_eq!(out.0, out.1);
    out.0
}

/// Takes away nearly everything below this.
fn highs(sound: &[f32], hertz: f32, rate: f64) -> Vec<f32> {
    let mut filters = [0.51, 0.601, 0.9, 2.563].map(|q| {
        let mut filter = Filter::new(rate as f32);
        filter.set_mode(FilterMode::HighPass);
        filter.set(hertz, q);
        filter
    });
    let sound = sound.iter().map(|sample| {
        let all = filters.iter_mut();
        all.fold(*sample, |sample, filter| filter.process(sample))
    });
    sound.collect()
}

/// The open part of a voice: a low tone with weaker and weaker ones above it. It reaches about
/// 0.4, and fades in, as a voice does.
fn open_voice(rate: f64) -> Vec<f32> {
    let frames = rate as usize;
    let mut voice = vec![0.0; frames];
    for part in 1..=20 {
        let tone = sine(frames, 150.0 * f64::from(part), rate);
        let size = 0.6 / part as f32;
        voice.iter_mut().zip(tone).for_each(|(v, t)| *v += size * t);
    }
    for (i, sample) in voice.iter_mut().enumerate() {
        *sample *= (i as f32 / (0.01 * rate as f32)).min(1.0);
    }
    voice
}

fn burst_at(start: f64, rate: f64) -> std::ops::Range<usize> {
    (start * rate) as usize..((start + BURST_SECONDS) * rate) as usize
}

/// The open voice with bursts of high noise, each as loud as `size`.
fn voice(rate: f64, size: f32, from_hertz: f32) -> Vec<f32> {
    let mut voice = open_voice(rate);
    let noise = highs(&noise(rate as usize, 5), from_hertz, rate);
    for start in BURSTS {
        for i in burst_at(start, rate) {
            voice[i] += size * noise[i];
        }
    }
    voice
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

/// How far each burst comes out turned down, in dB, from 1 ms after it starts.
fn burst_turns(out: &[f32], sound: &[f32], from_hertz: f32, rate: f64) -> Vec<f64> {
    let [out, sound] = [out, sound].map(|sound| highs(sound, from_hertz, rate));
    let turns = BURSTS.map(|start| {
        let mut range = burst_at(start, rate);
        range.start += (0.001 * rate) as usize;
        db(energy(&sound[range.clone()]) / energy(&out[range])) / 2.0
    });
    turns.to_vec()
}

#[test]
fn every_burst_is_turned_down_by_the_amount() {
    for rate in RATES {
        let sound = voice(rate, 0.3, 6_500.0);
        for amount in [0.0, 3.0, 6.0, 12.0] {
            let out = play(&[(AMOUNT, amount)], &sound, rate);
            let turns = burst_turns(&out, &sound, 6_500.0, rate);
            println!("{amount} dB at {rate}: {turns:.2?}");
            for turn in turns {
                assert!((turn - f64::from(amount)).abs() < 1.5, "{turn}");
            }
        }
    }
}

#[test]
fn between_the_bursts_the_voice_is_as_it_was() {
    for rate in RATES {
        let sound = voice(rate, 0.3, 6_500.0);
        let out = play(&[(AMOUNT, 12.0)], &sound, rate);
        let mut from = 0;
        for start in BURSTS {
            let burst = burst_at(start, rate);
            assert!(out[from..burst.start] == sound[from..burst.start]);
            assert!(out[burst.clone()] != sound[burst.clone()]);
            // All of the turn has gone by then, and not only most of it.
            from = burst.end + (0.15 * rate) as usize;
        }
        assert!(out[from..] == sound[from..]);
    }
}

#[test]
fn a_quiet_word_is_turned_down_as_far_as_a_loud_one() {
    // The bursts get milder and milder, so that some are only partly turned down.
    for size in [0.3, 0.1, 0.07, 0.05, 0.03] {
        let sound = voice(RATE, size, 6_500.0);
        let quieter: Vec<_> = sound.iter().map(|sample| sample * 0.251_19).collect();
        let turns = [&sound, &quieter].map(|sound| {
            let out = play(&[(AMOUNT, 12.0)], sound, RATE);
            burst_turns(&out, sound, 6_500.0, RATE)
        });
        println!("{size}: {turns:.3?}");
        for (loud, quiet) in turns[0].iter().zip(&turns[1]) {
            assert!((loud - quiet).abs() < 1.0, "{size}: {loud} and {quiet}");
        }
    }
}

#[test]
fn with_nothing_sharp_every_frequency_comes_out_as_it_went_in() {
    for rate in RATES {
        for place in 0..40 {
            let hertz = (20.0 * 1_000_f64.powf(f64::from(place) / 39.0) / 10.0).round() * 10.0;
            // A faint tone over the voice.
            let faint = sine(rate as usize, hertz, rate);
            let sound = open_voice(rate);
            let sound: Vec<_> = sound.iter().zip(faint).map(|(v, f)| v + 0.01 * f).collect();
            let values = [(AMOUNT, 12.0)];
            let out = play(&values, &sound, rate);
            // The last half holds a whole number of turns.
            let half = rate as usize / 2;
            let change =
                db(size_of(&out[half..], hertz, rate) / size_of(&sound[half..], hertz, rate));
            assert!(change.abs() < 0.1, "{hertz} Hz at {rate}: {change}");
        }
    }
}

/// A high tone over a low one. It is loud for a while, and else far too faint to count.
fn loud_then_faint(rate: f64, loud: std::ops::Range<usize>) -> (Vec<f32>, Vec<f32>) {
    let frames = (0.6 * rate) as usize;
    let low = sine(frames, 150.0, rate);
    let high = sine(frames, rate / 6.0, rate);
    let high = high.iter().enumerate().map(|(i, sample)| {
        let size = if loud.contains(&i) { 0.5 } else { 0.002 };
        sample * size
    });
    (low, high.collect())
}

#[test]
fn it_acts_within_1_ms_and_lets_go_within_60() {
    for rate in RATES {
        for amount in [3.0, 12.0] {
            let loud = (0.3 * rate) as usize..(0.4 * rate) as usize;
            let (low, high) = loud_then_faint(rate, loud.clone());
            let sound: Vec<_> = low.iter().zip(&high).map(|(l, h)| l + h).collect();
            let out = play(&[(AMOUNT, amount)], &sound, rate);
            // The low tone is not changed, so the rest is the high one. One turn of it is 6
            // samples.
            let left: Vec<_> = out.iter().zip(&low).map(|(out, low)| out - low).collect();
            let turn = |from: usize| {
                let window = from..from + 12;
                let sizes = [&high, &left].map(|s| size_of(&s[window.clone()], rate / 6.0, rate));
                db(sizes[0] / sizes[1])
            };
            let ms = |ms: f64| (ms / 1_000.0 * rate) as usize;
            let steps = [0.5, 1.0, 50.0].map(|at| turn(loud.start + ms(at)));
            let after = [20.0, 40.0, 60.0].map(|at| turn(loud.end + ms(at)));
            println!("{amount} dB at {rate}: {steps:.2?} then {after:.2?}");
            assert!(turn(loud.start - ms(1.0)).abs() < 0.01);
            assert!((steps[1] - f64::from(amount)).abs() < 1.5);
            // At most a twentieth is left.
            assert!(after[2] < 0.05 * f64::from(amount), "{}", after[2]);
        }
    }
    let mut device = SoftenS::new();
    prepare(&mut device, RATE, 256);
    let times = (device.latency_samples(), device.tail());
    assert_eq!(times, (0, Tail::Samples(0)));
}

#[test]
fn where_and_sensitive_choose_what_counts() {
    let turn = |values: &[_], sound: &[f32], from| {
        let turns = burst_turns(&play(values, sound, RATE), sound, from, RATE);
        turns.iter().sum::<f64>() / turns.len() as f64
    };
    // A mild burst.
    let mild = voice(RATE, 0.04, 6_500.0);
    let turns = [0.0, 50.0, 100.0].map(|s| turn(&[(SENSITIVE, s)], &mild, 6_500.0));
    println!("mild: {turns:.2?}");
    assert!(turns[0] < 0.01 && turns[2] > 5.0, "{turns:?}");
    assert!(turns[0] <= turns[1] && turns[1] <= turns[2]);
    // A whistle at 4 kHz that is as loud as the voice.
    let mut whistle = open_voice(RATE);
    let tone = sine(48_000, 4_000.0, RATE);
    for start in BURSTS {
        burst_at(start, RATE).for_each(|i| whistle[i] += 0.4 * tone[i]);
    }
    let turns = [3_000.0, 10_000.0].map(|at| turn(&[(WHERE, at)], &whistle, 3_800.0));
    println!("whistle: {turns:.2?}");
    assert!(turns[0] > 4.0 && turns[1] < 1.0, "{turns:?}");
}

#[test]
fn faint_hiss_is_left_alone() {
    let hiss: Vec<_> = noise(48_000, 3).iter().map(|s| s * 0.000_03).collect();
    assert!(play(&[], &hiss, RATE) == hiss);
}

#[test]
fn hear_what_goes_is_what_was_taken_away() {
    let sound = voice(RATE, 0.3, 6_500.0);
    let values = [(AMOUNT, 12.0), (HEAR_WHAT_GOES, 1.0)];
    let gone = play(&values, &sound, RATE);
    let left = play(&values[..1], &sound, RATE);
    for ((sound, left), gone) in sound.iter().zip(&left).zip(&gone) {
        assert!((sound - left - gone).abs() < 1e-6);
    }
    let before = burst_at(BURSTS[0], RATE).start;
    assert!(gone[..before].iter().all(|sample| *sample == 0.0));
    assert!(energy(&gone) > 1.0, "{}", energy(&gone));
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = SoftenS::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.soften_s", ID));
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.group == "Soften S" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Amount", [0.0, 12.0], 6.0),
        (2, "Where", [3_000.0, 10_000.0], 6_000.0),
        (3, "Sensitive", [0.0, 100.0], 50.0),
        (4, "Hear what goes", [0.0, 1.0], 0.0),
    ];
    assert_eq!(found, expected);
    let kinds = descriptor.parameters.iter().map(|p| match &p.kind {
        ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
        ParameterKind::Switch { .. } => None,
        ParameterKind::Choice { .. } => panic!("there is no choice"),
    });
    let expected = [
        Some(("dB", Curve::Linear)),
        Some(("Hz", Curve::Exponential)),
        Some(("%", Curve::Linear)),
        None,
    ];
    assert_eq!(kinds.collect::<Vec<_>>(), expected);
}

/// Every control goes from end to end and back while a tone plays that is turned down all the
/// time.
#[test]
fn nothing_clicks() {
    for hertz in [5_000.0, 9_000.0] {
        let tone = sine(96_000, hertz, RATE);
        for parameter in &SoftenS::new().descriptor().parameters {
            let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
            let events = [
                set(20_000, parameter.id, high),
                set(40_000, parameter.id, low),
                set(60_100, parameter.id, high),
                set(80_050, parameter.id, parameter.default_value()),
            ];
            let mut device = SoftenS::new();
            prepare(&mut device, RATE, 256);
            let out = run(&mut device, &(tone.clone(), tone.clone()), &events, &[256]).0;
            let steps = out[10_000..].windows(2).map(|p| (p[1] - p[0]).abs());
            let largest = f64::from(steps.fold(0.0, f32::max));
            // What the tone itself does, and a fade over 960 samples between two sounds that
            // are never further apart than 1.
            let limit = (PI * hertz / RATE).sin() + 1.0 / 960.0;
            println!(
                "{} at {hertz}: {largest:.4}, limit {limit:.4}",
                parameter.name
            );
            assert!(largest <= limit);
        }
    }
}

#[test]
fn the_left_and_the_right_keep_their_balance() {
    let left = voice(RATE, 0.3, 6_500.0);
    let right: Vec<_> = left.iter().map(|sample| sample * 0.25).collect();
    for sound in [(left.clone(), right.clone()), (right, left)] {
        let louder = f64::from(sound.1[10_000] / sound.0[10_000]);
        let mut device = SoftenS::new();
        prepare(&mut device, RATE, 256);
        let out = run(&mut device, &sound, &[], &[256]);
        assert!(out != sound);
        for (left, right) in out.0.iter().zip(&out.1) {
            assert!((f64::from(*left) * louder - f64::from(*right)).abs() < 1e-6);
        }
    }
}

#[test]
fn the_readings_are_what_it_really_did() {
    let side = voice(RATE, 0.3, 6_500.0);
    let sound: Sound = (side.clone(), side.clone());
    let mut device = SoftenS::with_values(&[(AMOUNT, 9.0)]);
    prepare(&mut device, RATE, 256);
    let readings = device.readings().unwrap();
    // With nobody watching, they stay 0.
    run(&mut device, &sound, &[], &[256]);
    assert_eq!(readings.take(), Reading::default());

    readings.watch(true);
    device.reset();
    let out = run(&mut device, &sound, &[], &[256]);
    let reading = readings.take();
    let level = side.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
    assert_eq!(reading.level, level);
    assert!((reading.down_db - 9.0).abs() < 0.1, "{}", reading.down_db);
    for (found, sound) in [(reading.energy_in, &side), (reading.energy_out, &out.0)] {
        assert!((found / (2.0 * energy(sound)) - 1.0).abs() < 1e-5);
    }
    // Before the first burst it did nothing.
    device.reset();
    let calm = side[..9_000].to_vec();
    run(&mut device, &(calm.clone(), calm), &[], &[256]);
    assert_eq!(readings.take().down_db, 0.0);

    // Watching does not change the sound.
    readings.watch(false);
    device.reset();
    assert!(run(&mut device, &sound, &[], &[256]) == out);
}

#[test]
fn it_is_safe() {
    for watched in [false, true] {
        check_safety(
            || {
                let device = SoftenS::new();
                device.readings().unwrap().watch(watched);
                Box::new(device)
            },
            0.1,
        );
    }
}
