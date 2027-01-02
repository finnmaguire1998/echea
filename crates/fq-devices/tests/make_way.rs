//! Checks that the Echo and the Reverb make way for the sound that goes into them.

// Only some of what the tests of the effects share is needed here.
#[allow(dead_code)]
mod common;

use common::{RATE, Sound, check_safety, noise, prepare, run, set};
use fq_devices::{echo, reverb};
use fq_engine::device::{Device, ParameterId};

/// 24 dB, as a ratio.
const LEAST: f32 = 0.063_095_73;

/// One of the two effects, so that its sound alone is as loud as it gets while the sound that
/// goes in stays as it is.
type Make = fn(make_way: f32, return_ms: f32) -> Box<dyn Device>;

const EFFECTS: [(&str, Make); 2] = [
    ("Echo", |make_way, return_ms| {
        Box::new(echo::Echo::with_values(&[
            // An eighth, which is a quarter of a second here.
            (echo::TIME, 1.0),
            (echo::REPEATS, 80.0),
            (echo::AMOUNT, 100.0),
            (echo::MAKE_WAY, make_way),
            (echo::RETURN, return_ms),
        ]))
    }),
    ("Reverb", |make_way, return_ms| {
        Box::new(reverb::Reverb::with_values(&[
            (reverb::LENGTH, 4.0),
            (reverb::AMOUNT, 50.0),
            (reverb::MAKE_WAY, make_way),
            (reverb::RETURN, return_ms),
        ]))
    }),
];

fn played(mut device: Box<dyn Device>, sound: &Sound) -> Sound {
    prepare(&mut *device, RATE, 256);
    run(&mut *device, sound, &[], &[256])
}

fn seconds(seconds: f64) -> usize {
    (seconds * RATE) as usize
}

/// Noise for a second, and then a gap of two.
fn phrase() -> Sound {
    let mut sound = (noise(seconds(3.0), 1), noise(seconds(3.0), 2));
    for side in [&mut sound.0, &mut sound.1] {
        side.iter_mut().for_each(|sample| *sample *= 0.25);
        side[seconds(1.0)..].fill(0.0);
    }
    sound
}

/// The part of the sound that the effect added.
fn added(out: &Sound, sound: &Sound) -> Vec<f32> {
    out.0
        .iter()
        .zip(&sound.0)
        .map(|(out, dry)| out - dry)
        .collect()
}

fn size(part: &[f32]) -> f32 {
    (part.iter().map(|sample| sample * sample).sum::<f32>() / part.len() as f32).sqrt()
}

#[test]
fn only_the_effect_gets_quieter_and_it_rises_in_the_gap() {
    let sound = phrase();
    for (name, make) in EFFECTS {
        let plain = added(&played(make(0.0, 300.0), &sound), &sound);
        let out = played(make(24.0, 300.0), &sound);
        let quiet = added(&out, &sound);
        // What is left is the effect times one number, so the sound itself stayed the same.
        for (i, (quiet, plain)) in quiet.iter().zip(&plain).enumerate() {
            let [low, high] = [LEAST * plain.abs() - 1e-5, plain.abs() + 1e-5];
            assert!(
                (low..=high).contains(&quiet.abs()),
                "{name}, {i}: {quiet} {plain}"
            );
            assert!(quiet * plain >= -1e-9, "{name}, {i}: {quiet} {plain}");
        }
        // At the end of the word, and in the gap after Return.
        let share = |from: f64, to: f64| {
            let part = seconds(from)..seconds(to);
            size(&quiet[part.clone()]) / size(&plain[part])
        };
        let (during, after) = (share(0.5, 1.0), share(1.9, 2.0));
        println!("{name}: {during:.3} of it during the sound, {after:.3} after it");
        assert!((during - LEAST).abs() < 0.001, "{name}: {during}");
        assert!(after > 0.99, "{name}: {after}");
        // So what went round was never turned down: it is all still there.
        for (quiet, plain) in quiet[seconds(2.9)..].iter().zip(&plain[seconds(2.9)..]) {
            assert!(
                (quiet - plain).abs() <= 0.001 * plain.abs() + 1e-6,
                "{name}"
            );
        }
    }
}

/// Before the first echo is back, only the sound itself can be heard.
#[test]
fn the_sound_itself_keeps_every_bit() {
    let sound = phrase();
    for (name, make) in EFFECTS {
        let out = played(make(24.0, 50.0), &sound);
        // The Reverb waits 10 ms by default.
        let first = seconds(0.01);
        assert!(out.0[..first] == sound.0[..first], "{name}");
        assert!(out.1[..first] == sound.1[..first], "{name}");
    }
}

#[test]
fn a_held_echo_makes_way_and_comes_back_whole() {
    let round = seconds(0.25);
    let [plain, quiet] = [0.0, 24.0].map(|make_way| {
        let mut device = echo::Echo::with_values(&[
            (echo::TIME, 1.0),
            (echo::AMOUNT, 100.0),
            (echo::MAKE_WAY, make_way),
            (echo::RETURN, 50.0),
        ]);
        prepare(&mut device, RATE, 256);
        let start = (noise(round, 3), noise(round, 4));
        run(&mut device, &start, &[], &[256]);
        let silence = (vec![0.0; 4 * round], vec![0.0; 4 * round]);
        run(&mut device, &silence, &[set(0, echo::HOLD, 1.0)], &[256]);
        // A word over what is held, and then only what is held.
        let word = (noise(4 * round, 5), noise(4 * round, 6));
        let over = added(&run(&mut device, &word, &[], &[256]), &word);
        let after = run(&mut device, &silence, &[], &[256]).0;
        (over, after)
    });
    let during = size(&quiet.0[2 * round..]) / size(&plain.0[2 * round..]);
    assert!((during - LEAST).abs() < 0.001, "{during}");
    assert!(size(&plain.1) > 0.1);
    for (quiet, plain) in quiet.1[3 * round..].iter().zip(&plain.1[3 * round..]) {
        assert!((quiet - plain).abs() <= 0.001 * plain.abs());
    }
}

#[test]
fn the_picture_can_follow_it() {
    for (name, make) in EFFECTS {
        for (make_way, expected) in [(0.0, 0.0), (18.0, 18.0)] {
            let mut device = make(make_way, 300.0);
            let readings = device.readings().expect("it has readings");
            readings.watch(true);
            prepare(&mut *device, RATE, 256);
            let sound = (noise(seconds(0.5), 7), noise(seconds(0.5), 8));
            run(&mut *device, &sound, &[], &[256]);
            let reading = readings.take();
            assert!(
                (reading.down_db - expected).abs() < 0.1,
                "{name}: {reading:?}"
            );
        }
    }
}

#[test]
fn it_is_safe() {
    // The Echo's own tests check the rest, because its echoes last far longer.
    check_safety(|| (EFFECTS[1].1)(24.0, 50.0), 12.0);
}

/// What the Reverb came out as before it could make way. The tests of the Echo have a whole
/// model of how it was.
#[test]
fn without_make_way_the_room_sounds_as_it_did_before() {
    let before = [
        -0.159_137_26_f32,
        -0.597_541_9,
        -0.126_545_01,
        0.540_315_3,
        0.182_182_09,
    ];
    let sound = (noise(12_000, 3), noise(12_000, 4));
    let values: [(ParameterId, f32); 1] = [(reverb::AMOUNT, 50.0)];
    let out = played(Box::new(reverb::Reverb::with_values(&values)), &sound).0;
    let now = [2_000, 4_001, 6_002, 8_003, 10_004].map(|i| out[i]);
    for (now, before) in now.into_iter().zip(before) {
        // Other processors may round the last digits of the settings otherwise.
        assert!((now - before).abs() < 1e-5, "{now} {before}");
    }
}
