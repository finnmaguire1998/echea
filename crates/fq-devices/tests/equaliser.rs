//! Checks that the equaliser turns the right part of a sound up or down, never clicks, and
//! cannot harm the audio thread.

mod common;

use common::{RATE, RATES, Random, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::equaliser::{
    Equaliser, ID, LEVEL, LISTEN, POINTS, Point, frequency, gain, on, response, shape, width,
};
use fq_engine::device::{Curve, Device, DeviceKind, ParameterId, ParameterKind, Tail};

type Values = Vec<(ParameterId, f32)>;

const TYPES: [&str; 6] = [
    "Bell",
    "Low shelf",
    "High shelf",
    "Cut lows",
    "Cut highs",
    "Notch",
];
const BELL: f32 = 0.0;
const CUT_LOWS: f32 = 3.0;

fn point(shape: f32, hertz: f32, gain_db: f32, octaves: f32) -> Point {
    Point {
        shape,
        hertz,
        gain_db,
        octaves,
    }
}

/// The controls that make these points, from this place on.
fn values(first: usize, points: &[Point]) -> Values {
    let values = points.iter().zip(first..).flat_map(|(point, place)| {
        [
            (on(place), 1.0),
            (shape(place), point.shape),
            (frequency(place), point.hertz),
            (gain(place), point.gain_db),
            (width(place), point.octaves),
        ]
    });
    values.collect()
}

/// How much louder this frequency comes out once it has settled, in dB.
fn level_after(values: &[(ParameterId, f32)], hertz: f64, rate: f64) -> f64 {
    let mut device = Equaliser::with_values(values);
    prepare(&mut device, rate, 256);
    let Tail::Samples(tail) = device.tail() else {
        panic!("it rings for ever")
    };
    // By then, the ringing is 120 dB quieter.
    let settled = 2 * tail as usize;
    // This holds a whole number of turns of every frequency here.
    let wave = sine(settled + rate as usize / 10, hertz, rate);
    let out = run(&mut device, &(wave.clone(), wave), &[], &[256]);
    assert_eq!(out.0, out.1);
    db(size_of(&out.0[settled..], hertz, rate) / 0.5)
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

#[test]
fn a_new_one_changes_nothing() {
    let mut sound = (noise(10_000, 1), noise(10_000, 2));
    // Sums would lose the sign of this zero.
    (sound.0[5], sound.1[5]) = (-0.0, -0.0);
    for block in [1, 64, 256, 1_000] {
        let mut device = Equaliser::new();
        prepare(&mut device, RATE, block);
        let out = run(&mut device, &sound, &[], &[block]);
        assert!(same_bits(&out.0, &sound.0) && same_bits(&out.1, &sound.1));
        assert_eq!(
            (device.latency_samples(), device.tail()),
            (0, Tail::Samples(0))
        );
    }
}

#[test]
fn points_at_no_gain_change_nothing() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    for kind in [0.0, 1.0, 2.0] {
        let points: Vec<_> = (0..POINTS)
            .map(|i| point(kind, 50.0 * 2_f32.powi(i as i32), 0.0, 1.0))
            .collect();
        let mut device = Equaliser::with_values(&values(0, &points));
        prepare(&mut device, RATE, 256);
        let out = run(&mut device, &sound, &[], &[256]);
        assert!(same_bits(&out.0, &sound.0) && same_bits(&out.1, &sound.1));
    }
}

/// Once every point is gone, the sound is exactly as it was.
#[test]
fn taking_the_points_away_changes_nothing() {
    let sound = (noise(10_000, 1), noise(10_000, 2));
    let mut device = Equaliser::new();
    prepare(&mut device, RATE, 256);
    let points = [point(BELL, 300.0, -9.0, 1.0), point(5.0, 900.0, 0.0, 2.0)];
    let mut events: Vec<_> = (values(2, &points).into_iter())
        .chain([(LEVEL, -6.0)])
        .map(|(id, value)| set(100, id, value))
        .collect();
    events.extend([(on(2), 0.0), (on(3), 0.0), (LEVEL, 0.0)].map(|(id, v)| set(3_000, id, v)));
    let out = run(&mut device, &sound, &events, &[256]);
    assert!(same_bits(&out.0[..100], &sound.0[..100]));
    assert_ne!(out.0[2_000..3_000], sound.0[2_000..3_000]);
    // 20 ms later.
    assert!(same_bits(&out.0[3_961..], &sound.0[3_961..]));
    assert!(same_bits(&out.1[3_961..], &sound.1[3_961..]));
    assert_eq!(device.tail(), Tail::Samples(0));
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Equaliser::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.equaliser", ID));
    assert_eq!(
        (&*descriptor.name, descriptor.kind),
        ("Equaliser", DeviceKind::Effect)
    );
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            let unit = match &p.kind {
                ParameterKind::Number { unit, curve, .. } => Some((unit.to_string(), *curve)),
                _ => None,
            };
            (p.id.0, p.name.to_string(), limits, p.default_value(), unit)
        })
        .collect();
    let (even, by_octave) = (Curve::Linear, Curve::Exponential);
    let mut expected = vec![
        (
            1,
            "Level".into(),
            [-24.0, 24.0],
            0.0,
            Some(("dB".into(), even)),
        ),
        (2, "Listen".into(), [0.0, 8.0], 0.0, None),
    ];
    for number in 1..=8 {
        let name = |what: &str| format!("Point {number} {what}");
        let unit = |unit: &str, curve| Some((unit.to_string(), curve));
        let first = 10 * number;
        expected.extend([
            (first, name("on"), [0.0, 1.0], 0.0, None),
            (first + 1, name("type"), [0.0, 5.0], 0.0, None),
            (
                first + 2,
                name("frequency"),
                [20.0, 20_000.0],
                1_000.0,
                unit("Hz", by_octave),
            ),
            (
                first + 3,
                name("gain"),
                [-18.0, 18.0],
                0.0,
                unit("dB", even),
            ),
            (
                first + 4,
                name("width"),
                [0.2, 4.0],
                1.0,
                unit("oct", by_octave),
            ),
        ]);
    }
    assert_eq!(found, expected);
    for place in 0..POINTS {
        let first = 10 * (place as u32 + 1);
        let ids = [
            on(place),
            shape(place),
            frequency(place),
            gain(place),
            width(place),
        ];
        assert_eq!(ids.map(|id| id.0), [0, 1, 2, 3, 4].map(|i| first + i));
        let kind = descriptor.parameters.iter().find(|p| p.id == shape(place));
        let ParameterKind::Choice { names, .. } = &kind.unwrap().kind else {
            panic!("the type is a choice")
        };
        assert_eq!(names, &TYPES);
    }
}

#[test]
fn each_type_changes_its_own_part() {
    for (kind, expected) in [
        (0.0, [0.0, 12.0, 0.0]),
        (1.0, [12.0, 6.0, 0.0]),
        (2.0, [0.0, 6.0, 12.0]),
        (3.0, [-60.0, -3.0, 0.0]),
        (4.0, [0.0, -3.0, -60.0]),
        (5.0, [0.0, -100.0, 0.0]),
    ] {
        for (place, rate) in [(0, 44_100.0), (7, 48_000.0)] {
            let values = values(place, &[point(kind, 1_000.0, 12.0, 1.0)]);
            for (hertz, expected) in [30.0, 1_000.0, 18_000.0].into_iter().zip(expected) {
                let level = level_after(&values, hertz, rate);
                let fits = (level - expected).abs() < 0.3 || expected < -50.0 && level < expected;
                assert!(fits, "{kind} at {hertz} and {rate}: {level}");
            }
        }
    }
}

/// Width is how far apart the two places are where a bell has half its gain.
#[test]
fn width_is_in_octaves() {
    for octaves in [0.2, 1.0, 4.0] {
        for away in [-0.5, 0.5] {
            let hertz = (1_000.0 * 2_f32.powf(octaves * away)).round();
            let points = [point(BELL, 1_000.0, 12.0, octaves)];
            let level = response(&points, 192_000.0)(hertz);
            assert!((level - 6.0).abs() < 0.2, "{octaves} at {hertz}: {level}");
        }
    }
}

#[test]
fn the_curve_is_what_is_heard() {
    let mut random = Random(7);
    let mut between = |low: f32, high: f32| low + (high - low) * random.part();
    let mut all: Vec<Vec<Point>> = (0..6)
        .map(|kind| vec![point(kind as f32, 700.0, -11.0, 0.6)])
        .collect();
    all.push(
        (0..POINTS)
            .map(|i| {
                let hertz = 60.0 * 250_f32.powf(between(0.0, 1.0));
                point(
                    i as f32 % 6.0,
                    hertz,
                    between(-12.0, 12.0),
                    between(0.3, 3.0),
                )
            })
            .collect(),
    );
    for points in all {
        let values = values(0, &points);
        for rate in RATES {
            let curve = response(&points, rate as f32);
            for hertz in [
                20.0, 60.0, 120.0, 250.0, 500.0, 700.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0,
                12_000.0, 18_000.0,
            ] {
                let expected = f64::from(curve(hertz as f32));
                let played = level_after(&values, hertz, rate);
                let fits = (expected - played).abs() < 0.1 || expected < -80.0 && played < -80.0;
                assert!(
                    fits,
                    "{values:?} at {hertz} and {rate}: {expected} and {played}"
                );
            }
        }
    }
}

/// The largest difference between two samples in a row.
fn step(part: &[f32]) -> f32 {
    let steps = part.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

fn loudest(part: &[f32]) -> f32 {
    part.iter().fold(0.0, |most, sample| most.max(sample.abs()))
}

#[test]
fn nothing_clicks() {
    let mut changes = vec![
        (vec![], (LEVEL, -24.0, 24.0)),
        (vec![], (on(0), 0.0, 1.0)),
        (vec![], (gain(0), -18.0, 18.0)),
        (vec![], (width(0), 0.2, 4.0)),
        (vec![], (LISTEN, 0.0, 1.0)),
    ];
    for kind in 0..6 {
        changes.push((vec![(shape(0), kind as f32)], (on(0), 0.0, 1.0)));
        changes.push((vec![(shape(0), kind as f32)], (LISTEN, 0.0, 1.0)));
        changes.push((
            vec![(shape(0), kind as f32)],
            (frequency(0), 20.0, 20_000.0),
        ));
        changes.push((
            vec![(shape(0), kind as f32), (LISTEN, 1.0)],
            (frequency(0), 100.0, 5_000.0),
        ));
        for other in 0..kind {
            let kinds = (shape(0), kind as f32, other as f32);
            changes.push((vec![], kinds));
            changes.push((vec![(LISTEN, 1.0)], kinds));
        }
    }
    // From one point to another.
    let second = values(1, &[point(1.0, 4_000.0, 6.0, 1.0)]);
    changes.push((second, (LISTEN, 1.0, 2.0)));
    let change = RATE as usize;
    for hertz in [60.0, 440.0, 5_000.0] {
        let wave = sine(change + 9_600, hertz, RATE);
        let sound = (wave.clone(), wave);
        for (more, (id, one, other)) in &changes {
            for (from, to) in [(*one, *other), (*other, *one)] {
                let mut values = values(0, &[point(BELL, 440.0, 12.0, 1.0)]);
                values.extend(more.iter().copied().chain([(*id, from)]));
                let mut device = Equaliser::with_values(&values);
                prepare(&mut device, RATE, 256);
                let out = run(&mut device, &sound, &[set(change, *id, to)], &[256]).0;
                // No step may be bigger than a sine of this frequency takes at the loudest
                // that is heard, with room for a change that takes 480 samples: that is how
                // long a type takes to fade out. A jump would be as big as the sound itself.
                // A point that sweeps ten octaves in 20 ms lets go of the sound that it was
                // holding, so it has three times the room. Working the filter out for every
                // sample gives the same steps there.
                let turn = std::f64::consts::PI * hertz / RATE;
                let room = if *id == frequency(0) { 6.0 } else { 2.0 } / 480.0;
                let limit = loudest(&out[change - 4_800..]) * (2.2 * turn.sin() as f32 + room);
                let moving = step(&out[change - 1..]);
                assert!(
                    moving <= limit,
                    "{more:?}, {id:?} from {from} to {to} at {hertz}: {moving} is over {limit}"
                );
            }
        }
    }
}

/// Changes that overlap in every way.
#[test]
fn many_changes_at_once_never_click() {
    let mut random = Random(9);
    let parameters = Equaliser::new().descriptor().parameters.clone();
    let (mut events, mut frame) = (Vec::new(), 0);
    for _ in 0..2_000 {
        let parameter = &parameters[random.below(parameters.len())];
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        // Mild, because eight strong points would make almost any step a small part of the
        // loudest one.
        let part = match &parameter.kind {
            ParameterKind::Number { unit, .. } if unit == "dB" => 0.4 + 0.2 * random.part(),
            _ => random.part(),
        };
        events.push(set(frame, parameter.id, low + (high - low) * part));
        frame += random.below(400);
    }
    for hertz in [60.0, 440.0, 5_000.0] {
        let wave = sine(frame + 10_000, hertz, RATE);
        let mut device = Equaliser::new();
        prepare(&mut device, RATE, 256);
        let out = run(&mut device, &(wave.clone(), wave), &events, &[256]).0;
        // The same limit as for one change, with room for ten that overlap. The cuts can take
        // nearly all of the sound away, and then the smallest change is large beside it. So
        // this compares with what goes in where that is louder.
        let turn = std::f64::consts::PI * hertz / RATE;
        for part in 0..out.len() / 1_000 - 9 {
            let part = &out[part * 1_000..][..9_000];
            let loudest = loudest(part).max(0.5);
            let limit = loudest * (2.2 * turn.sin() as f32 + 10.0 * 2.0 / 480.0);
            let moving = step(part);
            assert!(moving <= limit, "at {hertz}: {moving} is over {limit}");
        }
    }
}

#[test]
fn listening_plays_only_the_part_of_that_point() {
    let points = [
        point(BELL, 1_000.0, -18.0, 1.0),
        point(1.0, 1_000.0, 6.0, 1.0),
        point(2.0, 1_000.0, 6.0, 1.0),
        point(3.0, 1_000.0, 0.0, 1.0),
        point(4.0, 1_000.0, 0.0, 1.0),
        point(5.0, 1_000.0, 0.0, 1.0),
    ];
    for (place, passes) in [
        (0, 1_000.0),
        (1, 50.0),
        (2, 18_000.0),
        (3, 50.0),
        (4, 18_000.0),
        (5, 1_000.0),
    ] {
        let mut values = values(0, &points);
        values.extend([(LISTEN, place as f32 + 1.0), (LEVEL, 12.0)]);
        for hertz in [50.0, 1_000.0, 18_000.0] {
            let level = level_after(&values, hertz, RATE);
            if hertz == passes {
                assert!(level.abs() < 0.1, "{place} at {hertz}: {level}");
            } else if passes == 1_000.0 || hertz != 1_000.0 {
                assert!(level < -20.0, "{place} at {hertz}: {level}");
            }
        }
    }
}

/// With every point there, and each change in the middle of others.
#[test]
fn the_size_of_a_block_changes_nothing() {
    let points = [point(BELL, 1_000.0, 6.0, 1.0); POINTS];
    let parameters = Equaliser::new().descriptor().parameters.clone();
    let (mut random, mut events) = (Random(11), Vec::new());
    for change in 0..300 {
        let parameter = &parameters[random.below(parameters.len())];
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        let value = low + (high - low) * random.part();
        events.push(set(change * 61, parameter.id, value));
        // Back again, so that most points stay.
        events.push(set(change * 61 + 30, on(random.below(POINTS)), 1.0));
    }
    let sound = (noise(20_000, 1), noise(20_000, 2));
    let play = |blocks: &[usize]| {
        let mut device = Equaliser::with_values(&values(0, &points));
        prepare(&mut device, RATE, 1_000);
        run(&mut device, &sound, &events, blocks)
    };
    let expected = play(&[1_000]);
    for blocks in [&[1][..], &[3], &[64], &[256], &[0, 1, 7, 0, 0, 640, 33]] {
        let out = play(blocks);
        assert!(same_bits(&out.0, &expected.0), "{blocks:?}");
        assert!(same_bits(&out.1, &expected.1), "{blocks:?}");
    }
}

/// It is only for a moment, so nothing may be left of it.
#[test]
fn the_sound_goes_on_as_if_nobody_had_listened() {
    let sound = (noise(20_000, 1), noise(20_000, 2));
    let points = [
        point(BELL, 300.0, -9.0, 1.0),
        point(CUT_LOWS, 90.0, 0.0, 1.0),
    ];
    let play = |events: &[_]| {
        let mut device = Equaliser::with_values(&values(0, &points));
        prepare(&mut device, RATE, 256);
        run(&mut device, &sound, events, &[256])
    };
    let expected = play(&[]);
    let heard = play(&[set(1_000, LISTEN, 2.0), set(9_000, LISTEN, 0.0)]);
    assert!(same_bits(&heard.0[..1_000], &expected.0[..1_000]));
    assert_ne!(heard.0[5_000..9_000], expected.0[5_000..9_000]);
    assert!(same_bits(&heard.0[9_961..], &expected.0[9_961..]));
    assert!(same_bits(&heard.1[9_961..], &expected.1[9_961..]));
    // A point that is off cannot be listened to.
    let off = play(&[set(1_000, LISTEN, 5.0)]);
    assert!(same_bits(&off.0, &expected.0) && same_bits(&off.1, &expected.1));
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Equaliser::new()), 2.0);
}
