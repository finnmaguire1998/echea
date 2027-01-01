//! Checks that Crush makes a sound rough as its controls say, never makes it louder, never
//! clicks, and cannot harm the audio thread.

mod common;

use common::{
    RATE, RATES, Random, Sound, check_safety, db, noise, prepare, run, set, sine, size_of,
};
use fq_devices::crush::{BITS, Crush, FULL_HERTZ, ID, JITTER, MIX, RATE as SAMPLED, SMOOTH};
use fq_engine::device::{Curve, Device, DeviceKind, ParameterId, ParameterKind, Tail};

/// The controls with which it does nothing.
const CLEAN: [(ParameterId, f32); 2] = [(SAMPLED, FULL_HERTZ), (BITS, 16.0)];

/// Starts clean, apart from these values.
fn with(values: &[(ParameterId, f32)]) -> Crush {
    Crush::with_values(&[&CLEAN, values].concat())
}

fn play(device: &mut dyn Device, sound: &Sound, rate: f64) -> Sound {
    prepare(device, rate, 256);
    run(device, sound, &[], &[256])
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

fn largest(sound: &[f32]) -> f32 {
    sound
        .iter()
        .fold(0.0, |most, sample| most.max(sample.abs()))
}

fn largest_step(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

/// How many samples each value is held for. Noise never has the same value twice in a row.
fn holds(sound: &[f32]) -> Vec<usize> {
    let held = sound.chunk_by(|a, b| a == b).map(<[f32]>::len);
    held.collect()
}

#[test]
fn with_everything_off_the_sound_passes_through_unchanged() {
    let mut sound = (noise(10_000, 1), noise(10_000, 2));
    // Sums would lose the sign of this zero, and the last is above full level.
    (sound.0[5], sound.1[5], sound.0[6]) = (-0.0, -0.0, 3.7);
    for rate in RATES {
        for mix in [0.0, 30.0, 100.0] {
            let mut crush = with(&[(MIX, mix)]);
            let out = play(&mut crush, &sound, rate);
            assert!(same_bits(&out.0, &sound.0) && same_bits(&out.1, &sound.1));
            assert_eq!(
                (crush.latency_samples(), crush.tail()),
                (0, Tail::Samples(0))
            );
        }
    }
}

#[test]
fn turning_everything_off_again_changes_nothing() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    let mut crush = with(&[]);
    prepare(&mut crush, RATE, 256);
    let events = [
        set(100, SAMPLED, 700.0),
        set(100, BITS, 4.0),
        set(100, JITTER, 100.0),
        set(100, SMOOTH, 1.0),
        set(3_000, SAMPLED, FULL_HERTZ),
        set(3_000, BITS, 16.0),
        set(3_000, JITTER, 0.0),
        set(3_000, SMOOTH, 0.0),
    ];
    let out = run(&mut crush, &sound, &events, &[256]);
    assert_eq!(out.0[..100], sound.0[..100]);
    assert_ne!(out.0[2_000..3_000], sound.0[2_000..3_000]);
    assert_eq!(out.0[4_100..], sound.0[4_100..]);
    assert_eq!(out.1[4_100..], sound.1[4_100..]);
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Crush::new().descriptor();
    assert_eq!(
        (&*descriptor.id, ID),
        ("freequency.crush", "freequency.crush")
    );
    assert_eq!(
        (descriptor.kind, &*descriptor.name),
        (DeviceKind::Effect, "Crush")
    );
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.main && p.group == "Crush" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Rate", [500.0, 48_000.0], 12_000.0),
        (2, "Bits", [4.0, 16.0], 10.0),
        (3, "Jitter", [0.0, 100.0], 0.0),
        (4, "Smooth", [0.0, 1.0], 0.0),
        (5, "Mix", [0.0, 100.0], 100.0),
    ];
    assert_eq!(found, expected);
    let units = descriptor.parameters.iter().filter_map(|p| match &p.kind {
        ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
        _ => None,
    });
    let expected = [
        ("Hz", Curve::Exponential),
        ("bits", Curve::Linear),
        ("%", Curve::Linear),
        ("%", Curve::Linear),
    ];
    assert_eq!(units.collect::<Vec<_>>(), expected);
}

#[test]
fn a_new_one_is_heard_at_once() {
    let sound = (noise(1_000, 1), noise(1_000, 2));
    let out = play(&mut Crush::new(), &sound, RATE);
    assert_ne!(out.0[..8], sound.0[..8]);
    assert!(holds(&out.0).iter().all(|held| held % 4 == 0));
}

#[test]
fn rate_is_how_often_the_sound_is_sampled() {
    for rate in RATES {
        let second = rate as usize;
        let sound = (noise(second, 1), noise(second, 2));
        for hertz in [500.0, 3_000.0, 12_000.0, 40_000.0] {
            let out = play(&mut with(&[(SAMPLED, hertz)]), &sound, rate);
            for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
                let holds = holds(out);
                let expected = f64::from(hertz).min(rate);
                let error = (holds.len() as f64 - expected).abs();
                assert!(error <= 1.5, "{hertz} at {rate}: {}", holds.len());
                // As even as whole samples allow, and each is one of the input's.
                let (least, most) = (holds.iter().rev().skip(1).min(), holds.iter().max());
                assert!(most.unwrap() - least.unwrap() <= 1);
                let mut start = 0;
                for held in holds {
                    assert_eq!(out[start], sound[start]);
                    start += held;
                }
            }
        }
    }
}

#[test]
fn bits_is_how_many_steps_of_loudness_there_are() {
    let sound = (noise(50_000, 1), noise(50_000, 2));
    for (bits, steps) in [(4.0, 8.0), (10.0, 512.0), (15.0, 16_384.0)] {
        let out = play(&mut with(&[(BITS, bits)]), &sound, RATE);
        for (out, sound) in out.0.iter().zip(&sound.0) {
            let place = out * steps;
            assert_eq!(place, place.round(), "{bits}");
            assert!((out - sound).abs() < 1.0 / steps, "{bits}");
        }
        assert_ne!(out.0, sound.0);
        if bits == 4.0 {
            let mut places: Vec<_> = out.0.iter().map(|out| (out * 8.0) as i32).collect();
            places.sort_unstable();
            places.dedup();
            assert_eq!(places, (-8..=8).collect::<Vec<_>>());
        }
    }
}

#[test]
fn jitter_makes_the_timing_uneven_but_always_the_same() {
    let second = RATE as usize;
    let sound = (noise(second, 1), noise(second, 2));
    let at = |jitter| {
        play(
            &mut with(&[(SAMPLED, 3_000.0), (JITTER, jitter)]),
            &sound,
            RATE,
        )
    };
    assert!(holds(&at(0.0).0).iter().all(|held| *held == 16));
    for (jitter, most) in [(50.0, 24), (100.0, 32)] {
        let out = at(jitter);
        let found = holds(&out.0);
        let longest = *found.iter().max().unwrap();
        assert!(longest <= most + 1 && longest > most - 3, "{longest}");
        assert!(*found.iter().min().unwrap() < 32 - longest + 4);
        // On average it samples as often as before.
        assert!(found.len().abs_diff(3_000) < 100, "{}", found.len());
        // Both sides are sampled together, so a sound in the middle stays there.
        assert_eq!(found, holds(&out.1));
        assert!(at(jitter) == out);
    }
}

#[test]
fn smooth_softens_the_top() {
    for rate in RATES {
        let second = rate as usize;
        // It follows Rate, up to 8 kHz.
        for (sampled, cutoff) in [(FULL_HERTZ, 8_000.0), (12_000.0, 4_000.0)] {
            let level = |hertz, smooth| {
                let tone = sine(second * 2, hertz, rate);
                let values = [(SAMPLED, sampled), (SMOOTH, smooth)];
                let out = play(&mut with(&values), &(tone.clone(), tone), rate);
                assert_eq!(out.0, out.1);
                db(size_of(&out.0[second..], hertz, rate) / 0.5)
            };
            let change = |hertz| level(hertz, 1.0) - level(hertz, 0.0);
            assert!((change(cutoff) + 3.0).abs() < 0.1, "{}", change(cutoff));
            assert!(change(cutoff / 20.0).abs() < 0.1);
            assert!(change(cutoff * 1.4) < -4.0, "{}", change(cutoff * 1.4));
        }
    }
}

#[test]
fn mix_is_how_much_of_the_crushed_sound_there_is() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    let at = |mix| play(&mut Crush::with_values(&[(MIX, mix)]), &sound, RATE);
    let (none, half, all) = (at(0.0), at(50.0), at(100.0));
    assert!(none == sound);
    for i in 0..10_000 {
        let expected = (sound.0[i] + all.0[i]) / 2.0;
        assert!((half.0[i] - expected).abs() < 1e-6);
    }
}

/// The peak may rise by 1 dB at most, however quiet the sound is, and while controls move.
#[test]
fn it_never_makes_the_peak_much_higher() {
    let (mut random, mut highest) = (Random(7), f64::MIN);
    let square = (0..20_000).map(|i| if i / 50 % 2 == 0 { 1.0 } else { -1.0 });
    let square: Vec<f32> = square.collect();
    for sound in [noise(20_000, 1), sine(20_000, 220.0, RATE), square] {
        for _ in 0..200 {
            let size = 10_f32.powf(-2.5 * random.part() + 0.2);
            let sound: Vec<_> = sound.iter().map(|sample| sample * size).collect();
            let peak = largest(&sound);
            let mut events = Vec::new();
            for frame in (0..20_000).step_by(4_000) {
                events.extend([
                    set(frame, SAMPLED, 500.0 * 96_f32.powf(random.part())),
                    set(frame, BITS, 4.0 + 12.0 * random.part() * random.part()),
                    set(frame, JITTER, 100.0 * random.part()),
                    set(frame, SMOOTH, random.part()),
                    set(frame, MIX, 100.0 * random.part().sqrt()),
                ]);
            }
            let mut crush = Crush::new();
            prepare(&mut crush, RATE, 256);
            let out = run(&mut crush, &(sound.clone(), sound), &events, &[256]);
            highest = highest.max(db(f64::from(largest(&out.0) / peak)));
        }
    }
    println!("the peak rose by {highest:.3} dB at most");
    assert!(highest <= 1.0, "{highest}");
}

/// The effect is made of steps, so moving a control must add none larger than those that
/// are there while it stays still. The others are at their defaults.
#[test]
fn nothing_clicks_while_a_control_moves() {
    let note = sine(48_000, 220.0, RATE);
    let note = (note.clone(), note);
    for (id, from, to) in [
        (SAMPLED, 500.0, FULL_HERTZ),
        (BITS, 4.0, 16.0),
        (JITTER, 0.0, 100.0),
        (SMOOTH, 0.0, 1.0),
        (MIX, 0.0, 100.0),
    ] {
        let at = |value| Crush::with_values(&[(id, value)]);
        let steady = [from, to].map(|value| largest_step(&play(&mut at(value), &note, RATE).0));
        let limit = steady[0].max(steady[1]);
        // There and back, at many places of the wave.
        let events: Vec<_> = (1..45)
            .map(|i| set(i * 1_037, id, if i % 2 == 0 { from } else { to }))
            .collect();
        let mut crush = at(from);
        prepare(&mut crush, RATE, 256);
        let moving = largest_step(&run(&mut crush, &note, &events, &[256]).0);
        println!("{id:?}: {moving:.4} moving, {limit:.4} still");
        assert!(moving <= limit * 1.02, "{id:?}: {moving} is over {limit}");
    }
}

/// On a level that stays the same, the crushed sound has no steps of its own to hide one.
#[test]
fn mix_and_smooth_glide() {
    let sound = (vec![0.46; 10_000], vec![-0.46; 10_000]);
    for (from, to) in [(0.0, 100.0), (100.0, 0.0)] {
        // 4 bits turn 0.46 into 0.5.
        let mut crush = with(&[(BITS, 4.0), (MIX, from)]);
        prepare(&mut crush, RATE, 256);
        let out = run(&mut crush, &sound, &[set(5_000, MIX, to)], &[256]);
        assert!((out.0[4_999] - out.0[9_999]).abs() > 0.039);
        assert!(largest_step(&out.0) <= 0.04 / 960.0 + 1e-6);
        assert!(largest_step(&out.1) <= 0.04 / 960.0 + 1e-6);
    }
    // Switching Smooth as the wave changes side.
    let square = (0..10_000).map(|i| if i < 5_000 { 0.5 } else { -0.5 });
    let square: Vec<f32> = square.collect();
    let mut crush = with(&[(SAMPLED, 500.0), (SMOOTH, 1.0)]);
    prepare(&mut crush, RATE, 256);
    let sound = (square.clone(), square);
    let out = run(&mut crush, &sound, &[set(5_010, SMOOTH, 0.0)], &[256]);
    assert!(largest_step(&out.0) < 0.1, "{}", largest_step(&out.0));
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Crush::new()), 0.05);
}
