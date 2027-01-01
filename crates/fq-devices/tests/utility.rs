//! Checks that Utility changes only what it says, never clicks, and cannot harm the audio
//! thread.

mod common;

use common::{RATE, RATES, Sound, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::utility::{BASS_IN_MIDDLE, ID, LEVEL, Utility, WIDTH};
use fq_engine::device::{Curve, Device, DeviceKind, ParameterKind, Tail};

/// Prepares the effect at 48 kHz, and gives it this sound.
fn play(device: &mut dyn Device, sound: &Sound, block: usize) -> Sound {
    prepare(device, RATE, block);
    run(device, sound, &[], &[block])
}

fn difference(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}

fn largest_step(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn a_new_utility_changes_nothing() {
    let mut sound = (noise(10_000, 1), noise(10_000, 2));
    // Sums would lose the sign of this zero.
    (sound.0[5], sound.1[5]) = (-0.0, -0.0);
    for block in [1, 64, 256, 1_000] {
        let mut utility = Utility::new();
        let out = play(&mut utility, &sound, block);
        for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
            assert!(
                out.iter()
                    .zip(sound)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
        }
        assert_eq!(
            (utility.latency_samples(), utility.tail()),
            (0, Tail::Samples(0))
        );
    }
}

/// Once every control is back, the sound is exactly as it was.
#[test]
fn going_back_to_the_defaults_changes_nothing() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    let mut utility = Utility::new();
    prepare(&mut utility, RATE, 256);
    let events = [
        set(100, LEVEL, -20.0),
        set(100, WIDTH, 0.0),
        set(100, BASS_IN_MIDDLE, 1.0),
        set(3_000, LEVEL, 0.0),
        set(3_000, WIDTH, 100.0),
        set(3_000, BASS_IN_MIDDLE, 0.0),
    ];
    let out = run(&mut utility, &sound, &events, &[256]);
    assert_eq!(out.0[..100], sound.0[..100]);
    assert_ne!(out.0[2_000..3_000], sound.0[2_000..3_000]);
    assert_eq!(out.0[4_000..], sound.0[4_000..]);
    assert_eq!(out.1[4_000..], sound.1[4_000..]);
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Utility::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.utility", ID));
    assert_eq!(descriptor.id, ID);
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.main && p.group == "Utility" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Level", [-60.0, 24.0], 0.0),
        (2, "Width", [0.0, 200.0], 100.0),
        (3, "Bass in middle", [0.0, 1.0], 0.0),
    ];
    assert_eq!(found, expected);
    let units = descriptor.parameters.iter().filter_map(|p| match &p.kind {
        ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
        _ => None,
    });
    let expected = [("dB", Curve::Linear), ("%", Curve::Linear)];
    assert_eq!(units.collect::<Vec<_>>(), expected);
}

#[test]
fn width_changes_only_the_difference_between_the_sides() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    let sum = |(left, right): &Sound| -> Vec<f32> {
        left.iter()
            .zip(right)
            .map(|(left, right)| left + right)
            .collect()
    };
    let most = |sound: &[f32]| sound.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
    for (rate, width) in RATES
        .iter()
        .flat_map(|rate| [0.0, 50.0, 200.0].map(|width| (*rate, width)))
    {
        let mut utility = Utility::with_values(&[(WIDTH, width)]);
        prepare(&mut utility, rate, 256);
        let out = run(&mut utility, &sound, &[], &[256]);
        assert!(
            most(&difference(&sum(&out), &sum(&sound))) <= 1e-6,
            "{width} at {rate}"
        );
        let before = difference(&sound.0, &sound.1);
        let expected: Vec<_> = before.iter().map(|side| side * width / 100.0).collect();
        let after = difference(&out.0, &out.1);
        assert!(
            most(&difference(&after, &expected)) <= 1e-6,
            "{width} at {rate}"
        );
        if width == 0.0 {
            assert_eq!(out.0, out.1);
        }
    }
}

#[test]
fn level_is_right() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    let at = |rate, level| {
        let mut utility = Utility::with_values(&[(LEVEL, level)]);
        prepare(&mut utility, rate, 256);
        run(&mut utility, &sound, &[], &[256])
    };
    for (rate, level) in RATES
        .iter()
        .flat_map(|rate| [-59.0, -6.0, 24.0].map(|level| (*rate, level)))
    {
        let out = at(rate, level);
        for (out, sound) in out.0.iter().zip(&sound.0).filter(|(_, s)| s.abs() > 0.01) {
            let found = db(f64::from(out / sound));
            assert!(
                (found - f64::from(level)).abs() < 0.01,
                "{found} {level} at {rate}"
            );
        }
    }
    for rate in RATES {
        let out = at(rate, -60.0);
        assert!(out.0.iter().chain(&out.1).all(|sample| *sample == 0.0));
    }
}

#[test]
fn bass_goes_to_the_middle() {
    for rate in RATES {
        for (hertz, expected) in [
            (30.0, -24.10),
            (60.0, -12.30),
            (120.0, -3.01),
            (1_000.0, 0.0),
        ] {
            let second = rate as usize;
            let (tone, silence) = (sine(second * 2, hertz, rate), vec![0.0; second * 2]);
            let mut utility = Utility::with_values(&[(BASS_IN_MIDDLE, 1.0)]);
            prepare(&mut utility, rate, 256);
            let out = run(&mut utility, &(tone.clone(), silence.clone()), &[], &[256]);
            let side = difference(&out.0, &out.1);
            let level = db(size_of(&side[second..], hertz, rate) / 0.5);
            assert!((level - expected).abs() < 0.1, "{hertz} at {rate}: {level}");
            // What both sides share stays.
            let sum = out.0.iter().zip(&out.1).map(|(left, right)| left + right);
            assert!(sum.zip(&tone).all(|(sum, tone)| (sum - tone).abs() < 1e-6));

            let same = (tone.clone(), tone);
            prepare(&mut utility, rate, 256);
            assert!(run(&mut utility, &same, &[], &[256]) == same);
        }
    }
    let mut utility = Utility::with_values(&[(BASS_IN_MIDDLE, 1.0)]);
    prepare(&mut utility, RATE, 256);
    assert_eq!(utility.tail(), Tail::Samples(2_400));
}

#[test]
fn nothing_clicks() {
    let sound = (vec![0.5; 10_000], vec![-0.5; 10_000]);
    let loudest = 10_f32.powf(24.0 / 20.0);
    // The last is how far the output travels.
    for (id, from, to, travel) in [
        (LEVEL, -60.0, 24.0, 0.5 * loudest),
        (LEVEL, 24.0, -60.0, 0.5 * loudest),
        (WIDTH, 0.0, 200.0, 1.0),
        (WIDTH, 200.0, 0.0, 1.0),
        (BASS_IN_MIDDLE, 0.0, 1.0, 0.5),
        (BASS_IN_MIDDLE, 1.0, 0.0, 0.5),
    ] {
        let mut utility = Utility::with_values(&[(id, from)]);
        prepare(&mut utility, RATE, 256);
        let out = run(&mut utility, &sound, &[set(5_000, id, to)], &[256]);
        // Before this, the filter is still getting used to the sound.
        let (left, right) = (&out.0[4_900..], &out.1[4_900..]);
        assert!(
            (left[0] - left[5_000]).abs() > 0.99 * travel,
            "{id:?} did nothing"
        );
        let step = largest_step(left).max(largest_step(right));
        let limit = travel / 960.0 + 1e-6;
        assert!(step <= limit, "{id:?} to {to}: {step} is over {limit}");
    }
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Utility::new()), 0.05);
}
