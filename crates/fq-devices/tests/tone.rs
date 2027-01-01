//! Checks that Tone turns the right part of a sound up or down, never clicks, and cannot harm
//! the audio thread.

mod common;

use common::{RATE, RATES, Random, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::tone::{self, HIGH, ID, LEVEL, LOW, MID, MID_AT, RUMBLE, Tone};
use fq_engine::device::{Curve, Device, DeviceKind, ParameterId, ParameterKind, Tail};

/// How much louder this frequency comes out once it has settled, in dB.
fn level_after(values: &[(ParameterId, f32)], hertz: f64, rate: f64) -> f64 {
    let mut device = Tone::with_values(values);
    prepare(&mut device, rate, 256);
    // Far longer than it rings.
    let settled = rate as usize / 2;
    // This holds a whole number of turns of every frequency here.
    let wave = sine(settled + rate as usize / 10, hertz, rate);
    let out = run(&mut device, &(wave.clone(), wave), &[], &[256]);
    assert_eq!(out.0, out.1);
    db(size_of(&out.0[settled..], hertz, rate) / 0.5)
}

#[test]
fn a_new_one_changes_nothing() {
    let mut sound = (noise(10_000, 1), noise(10_000, 2));
    // Sums would lose the sign of this zero.
    (sound.0[5], sound.1[5]) = (-0.0, -0.0);
    for block in [1, 64, 256, 1_000] {
        let mut device = Tone::new();
        prepare(&mut device, RATE, block);
        let out = run(&mut device, &sound, &[], &[block]);
        for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
            let same = |(a, b): (&f32, &f32)| a.to_bits() == b.to_bits();
            assert!(out.iter().zip(sound).all(same));
        }
        assert_eq!(
            (device.latency_samples(), device.tail()),
            (0, Tail::Samples(0))
        );
    }
}

/// Once every control is back, the sound is as it was, apart from the last of the ringing.
#[test]
fn going_back_to_the_defaults_changes_nothing() {
    let sound = (noise(40_000, 1), noise(40_000, 2));
    let mut device = Tone::new();
    prepare(&mut device, RATE, 256);
    let turned = [
        (LOW, 9.0),
        (MID, -7.0),
        (HIGH, 5.0),
        (LEVEL, -6.0),
        (RUMBLE, 1.0),
    ];
    let mut events: Vec<_> = turned.map(|(id, value)| set(100, id, value)).into();
    events.extend(turned.map(|(id, _)| set(3_000, id, 0.0)));
    let out = run(&mut device, &sound, &events, &[256]);
    assert_eq!(out.0[..100], sound.0[..100]);
    assert_ne!(out.0[2_000..3_000], sound.0[2_000..3_000]);
    assert_eq!(out.0[20_000..], sound.0[20_000..]);
    assert_eq!(out.1[20_000..], sound.1[20_000..]);
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Tone::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.tone", ID));
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.group == "Tone" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value(), p.main)
        })
        .collect();
    let expected = [
        (1, "Low", [-15.0, 15.0], 0.0, true),
        (2, "Mid", [-12.0, 12.0], 0.0, true),
        (4, "High", [-15.0, 15.0], 0.0, true),
        (3, "Mid at", [120.0, 7_500.0], 1_000.0, false),
        (5, "Cut rumble", [0.0, 1.0], 0.0, false),
        (6, "Level", [-24.0, 24.0], 0.0, false),
    ];
    assert_eq!(found, expected);
    let units = descriptor.parameters.iter().filter_map(|p| match &p.kind {
        ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
        _ => None,
    });
    let expected = [
        ("dB", Curve::Linear),
        ("dB", Curve::Linear),
        ("dB", Curve::Linear),
        ("Hz", Curve::Exponential),
        ("dB", Curve::Linear),
    ];
    assert_eq!(units.collect::<Vec<_>>(), expected);
}

#[test]
fn each_control_changes_its_own_part() {
    for rate in RATES {
        for (id, gain, [low, middle, high]) in [
            (LOW, 12.0, [12.0, 0.0, 0.0]),
            (MID, -12.0, [0.0, -12.0, 0.0]),
            (HIGH, 12.0, [0.0, 0.0, 12.0]),
        ] {
            for (hertz, expected) in [(30.0, low), (1_000.0, middle), (16_000.0, high)] {
                let level = level_after(&[(id, gain)], hertz, rate);
                assert!(
                    (level - expected).abs() < 1.0,
                    "{id:?} {gain} at {hertz} and {rate}: {level}"
                );
            }
        }
        // 80 Hz is where Cut rumble turns, and it is 12 dB an octave below.
        for (hertz, expected) in [(20.0, -24.10), (80.0, -3.01), (1_000.0, 0.0)] {
            let level = level_after(&[(RUMBLE, 1.0)], hertz, rate);
            assert!((level - expected).abs() < 0.1, "{hertz} at {rate}: {level}");
        }
        let level = level_after(&[(LEVEL, -9.0)], 1_000.0, rate);
        assert!((level + 9.0).abs() < 0.01, "{level} at {rate}");
    }
}

#[test]
fn the_worked_out_response_is_what_is_played() {
    let mut random = Random(7);
    let mut between = |low: f32, high: f32| low + (high - low) * random.part();
    for setting in 0..20 {
        let low = between(-15.0, 15.0);
        let mid = between(-12.0, 12.0);
        let mid_at = 120.0 * (7_500.0_f32 / 120.0).powf(between(0.0, 1.0));
        let high = between(-15.0, 15.0);
        let rumble = f32::from(setting % 2 == 0);
        let values = [
            (LOW, low),
            (MID, mid),
            (MID_AT, mid_at),
            (HIGH, high),
            (RUMBLE, rumble),
        ];
        let worked_out = tone::response([low, mid, mid_at, high, rumble], RATE as f32);
        for hertz in [40.0, 100.0, 200.0, 1_000.0, 4_000.0, 12_000.0] {
            let played = level_after(&values, hertz, RATE);
            let found = f64::from(worked_out(hertz as f32));
            assert!(
                (found - played).abs() < 0.5,
                "{values:?} at {hertz}: {found} and {played}"
            );
        }
    }
}

#[test]
fn nothing_clicks() {
    let rate = RATE as usize;
    for hertz in [40.0, 997.0, 9_973.0] {
        let wave = sine(rate, hertz, RATE);
        let sound = (wave.clone(), wave);
        for (id, from, to) in [
            (LOW, -15.0, 15.0),
            (LOW, 15.0, -15.0),
            (MID, -12.0, 12.0),
            (MID, 12.0, -12.0),
            (MID_AT, 120.0, 7_500.0),
            (MID_AT, 7_500.0, 120.0),
            (HIGH, -15.0, 15.0),
            (HIGH, 15.0, -15.0),
            (RUMBLE, 0.0, 1.0),
            (RUMBLE, 1.0, 0.0),
            (LEVEL, -24.0, 24.0),
            (LEVEL, 24.0, -24.0),
        ] {
            let values = [(MID, 12.0), (id, from)];
            let mut device = Tone::with_values(&values);
            prepare(&mut device, RATE, 256);
            let change = rate / 2;
            let out = run(&mut device, &sound, &[set(change, id, to)], &[256]).0;
            let step = |part: &[f32]| {
                let steps = part.windows(2).map(|pair| (pair[1] - pair[0]).abs());
                steps.fold(0.0, f32::max)
            };
            // No step may be bigger than a sine of this frequency takes at the loudest that is
            // heard, with room for a level that glides over 960 samples. A jump would be as
            // big as the sound itself.
            let heard = &out[change - 4_800..];
            let loudest = heard.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
            let turn = std::f64::consts::PI * hertz / RATE;
            let limit = loudest * (2.2 * turn.sin() as f32 + 2.0 / 960.0);
            let moving = step(&out[change - 1..change + 4_800]);
            assert!(
                moving <= limit,
                "{id:?} to {to} at {hertz}: {moving} is over {limit}"
            );
        }
    }
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Tone::new()), 0.1);
}
