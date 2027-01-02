//! What the Smear effect does to a sound.

// Only some of what the tests of the effects share is needed here.
#[allow(dead_code)]
mod common;

use std::f64::consts::TAU;
use std::thread;

use common::{RATE, Sound, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::smear::{LONGEST_MS, MIX, MOVEMENT, SPREAD, Smear, TONE, WIDTH, after_a_hit};
use fq_engine::device::{Device, ParameterId, Tail, TimedEvent};

const OPEN: (ParameterId, f32) = (TONE, 20_000.0);

fn both(sound: Vec<f32>) -> Sound {
    (sound.clone(), sound)
}

fn smear(values: &[(ParameterId, f32)], rate: f64) -> Smear {
    let mut device = Smear::with_values(values);
    prepare(&mut device, rate, 1_000);
    device
}

/// Only the smeared sound, with these controls.
fn wet(values: &[(ParameterId, f32)], sound: &Sound) -> Sound {
    let values: Vec<_> = [(MIX, 100.0)].iter().chain(values).copied().collect();
    run(&mut smear(&values, RATE), sound, &[], &[256])
}

/// One sample at full level, and then silence.
fn click(frames: usize) -> Sound {
    let mut sound = vec![0.0; frames];
    sound[0] = 1.0;
    both(sound)
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

fn together((left, right): &Sound) -> Vec<f32> {
    left.iter().zip(right).map(|(l, r)| (l + r) / 2.0).collect()
}

/// The furthest that the sound bends from a straight line between three samples. A click bends
/// far more than a smooth sound.
fn bend((left, right): &Sound) -> f32 {
    let bend = |side: &[f32]| {
        let bends = side.windows(3).map(|s| (s[0] - 2.0 * s[1] + s[2]).abs());
        bends.fold(0.0, f32::max)
    };
    bend(left).max(bend(right))
}

#[test]
fn it_is_safe_at_any_setting() {
    check_safety(|| Box::new(Smear::new()), 1.5 * 5.5);
}

#[test]
fn without_mix_the_sound_stays_exactly_as_it_is() {
    let sound = (noise(48_000, 1), noise(48_000, 2));
    let mut device = smear(&[(MIX, 0.0)], RATE);
    assert!(run(&mut device, &sound, &[], &[256]) == sound);
    assert_eq!(device.latency_samples(), 0);
    assert_eq!(device.tail(), Tail::Samples(0));
}

#[test]
fn blocks_of_any_size_sound_the_same() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let play = |block| run(&mut smear(&[], RATE), &sound, &[], &[block]);
    let whole = play(1_000);
    assert!(whole != sound);
    for size in [1, 7, 64] {
        assert!(play(size) == whole, "{size}");
    }
}

#[test]
fn a_click_is_far_quieter() {
    for width in [0.0, 60.0, 100.0] {
        let (left, right) = wet(&[(SPREAD, 400.0), OPEN, (WIDTH, width)], &click(96_000));
        for side in [left, right] {
            // Any 1 ms of it. The click was 1 by itself.
            let loudest = side.windows(48).map(energy).fold(0.0, f64::max);
            let change = 10.0 * loudest.log10();
            println!("Width {width}%: {change:.1} dB");
            assert!(change <= -20.0, "{width}: {change}");
        }
    }
}

#[test]
fn most_of_a_click_comes_within_twice_the_spread() {
    for spread in [20.0, 50.0, 100.0, 400.0, 800.0, 1_500.0] {
        for (width, movement) in [(0.0, 0.0), (100.0, 100.0)] {
            let frames = (8.0 * f64::from(spread) / 1_000.0 * RATE) as usize;
            let values = [(SPREAD, spread), OPEN, (WIDTH, width), (MOVEMENT, movement)];
            let (left, right) = wet(&values, &click(frames));
            for side in [left, right] {
                let (all, mut sum) = (energy(&side), 0.0);
                let most = side.iter().position(|sample| {
                    sum += f64::from(*sample).powi(2);
                    sum >= 0.9 * all
                });
                let part = most.unwrap() as f64 / RATE * 1_000.0 / f64::from(spread);
                println!("{spread} ms, Width {width}%: 90% within {part:.2} times");
                assert!(part < 2.0, "{spread}: {part}");
                // And it is drawn out at least as far as half of it.
                assert!(part > 0.5, "{spread}: {part}");
            }
        }
    }
}

#[test]
fn every_frequency_of_a_steady_sound_stays_as_loud() {
    for spread in [20.0, 400.0] {
        let values = [(SPREAD, spread), OPEN, (MOVEMENT, 0.0), (WIDTH, 0.0)];
        // How loud a frequency of a click is, is how loud a steady sound of it is.
        let out = wet(&values, &click((12.0 * spread * 48.0) as usize)).0;
        let mut most = 0.0_f64;
        for i in 0..300 {
            let hertz = 20.0 * 1_000.0_f64.powf(f64::from(i) / 299.0);
            let (mut a, mut b) = (0.0, 0.0);
            for (i, sample) in out.iter().enumerate() {
                let (sin, cos) = (i as f64 * hertz / RATE * TAU).sin_cos();
                a += f64::from(*sample) * cos;
                b += f64::from(*sample) * sin;
            }
            most = most.max(db(a.hypot(b)).abs());
        }
        println!("{spread} ms: {most:.3} dB");
        assert!(most < 1.0, "{spread}: {most}");
    }
}

/// How far a held tone is from its pitch at most, in cents, over any tenth of a second and on
/// either side. `values` are the controls. It plays the tone twice, a quarter of a turn apart.
/// Each instant of the two together says how far round the tone is, with nothing to average.
fn cents(values: &[(ParameterId, f32)], hertz: f64) -> f64 {
    // A tenth of a second, and how long it takes until all of the tone has come through.
    let (part, settled) = (RATE as usize / 10, 8 * RATE as usize);
    let turn = hertz / RATE * TAU;
    let [cos, sin] = [0.25, 0.0].map(|ahead| {
        let tone =
            (0..27 * RATE as usize).map(|i| (0.5 * (i as f64 * turn + ahead * TAU).sin()) as f32);
        wet(values, &both(tone.collect()))
    });
    let most = |cos: &[f32], sin: &[f32]| {
        let round: Vec<_> = (cos.iter().zip(sin).enumerate().skip(settled))
            .map(|(i, (cos, sin))| {
                let (s, c) = (i as f64 * turn).sin_cos();
                let (cos, sin) = (f64::from(*cos), f64::from(*sin));
                [cos * c + sin * s, sin * c - cos * s]
            })
            .collect();
        let parts = round.chunks_exact(part).map(|part| {
            let moved = part.windows(2).fold([0.0; 2], |sum, two| {
                let ([a, b], [c, d]) = (two[0], two[1]);
                [sum[0] + a * c + b * d, sum[1] + a * d - b * c]
            });
            let hertz_more = moved[1].atan2(moved[0]) / TAU * RATE;
            (1_200.0 * (1.0 + hertz_more / hertz).log2()).abs()
        });
        parts.fold(0.0, f64::max)
    };
    most(&cos.0, &sin.0).max(most(&cos.1, &sin.1))
}

#[test]
fn a_held_tone_stays_at_its_pitch() {
    // At all but the last five, the two chains nearly cancel at one Spread or another.
    const TONES: [f64; 13] = [
        80.0, 307.0, 382.0, 419.0, 495.0, 631.3, 637.5, 1_018.1, 110.0, 440.0, 1_000.0, 2_088.0,
        3_000.0,
    ];
    let settings = [20.0, 400.0, 1_100.0, 1_500.0]
        .into_iter()
        .flat_map(|spread| [0.0, 100.0].map(|width| (spread, width)));
    thread::scope(|scope| {
        let all: Vec<_> = settings
            .map(|(spread, width)| {
                scope.spawn(move || {
                    let values = [(SPREAD, spread), (MOVEMENT, 100.0), (WIDTH, width)];
                    let all = TONES
                        .map(|hertz| (cents(&values, hertz), hertz))
                        .into_iter();
                    let (most, hertz) = all.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
                    println!(
                        "{spread} ms, Width {width}%: at most {most:.2} cents, at {hertz:.0} Hz"
                    );
                    most
                })
            })
            .collect();
        let most = (all.into_iter().map(|it| it.join().unwrap())).fold(0.0, f64::max);
        assert!(most < 5.0, "{most}");
    });
}

#[test]
fn movement_keeps_changing_the_sound() {
    let values = |movement| [(MOVEMENT, movement), OPEN];
    let sound = click(9 * RATE as usize);
    let mut twice = sound.clone();
    let later = 5 * RATE as usize;
    twice.0[later] = 1.0;
    twice.1[later] = 1.0;
    for (movement, changes) in [(0.0, false), (100.0, true)] {
        let out = wet(&values(movement), &twice).0;
        let apart: Vec<_> = (out[later..later + 48_000].iter().zip(&out))
            .map(|(a, b)| a - b)
            .collect();
        let apart = energy(&apart) / energy(&out[..48_000]);
        assert_eq!(apart > 0.1, changes, "{movement}: {apart}");
    }
}

#[test]
fn folded_down_to_one_speaker_it_is_not_much_quieter() {
    let frames = 10 * RATE as usize;
    for (name, sound) in [
        ("the same on both sides", both(noise(frames, 1))),
        ("different sides", (noise(frames, 1), noise(frames, 2))),
    ] {
        for mix in [50.0, 85.0, 100.0] {
            let out = wet(&[(WIDTH, 100.0), OPEN, (MIX, mix)], &sound);
            let [after, before] = [&out, &sound].map(|it| energy(&together(it)[96_000..]));
            let change = 10.0 * (after / before).log10();
            println!("{name}, Mix {mix}%: {change:.2} dB");
            assert!((-3.0..1.0).contains(&change), "{name}, {mix}: {change}");
        }
    }
}

#[test]
fn a_hit_loses_its_hard_start_and_has_no_long_tail() {
    let frames = 4 * RATE as usize;
    let mut hit = noise(frames, 5);
    for (i, sample) in hit.iter_mut().enumerate() {
        *sample *= (-(i as f32) / 1_000.0).exp();
    }
    let out = wet(&[], &both(hit.clone())).0;
    // The first 20 ms were most of it, and now they are little.
    let start = |sound: &[f32]| energy(&sound[..960]) / energy(sound);
    assert!(start(&hit) > 0.8 && start(&out) < 0.15, "{}", start(&out));
    assert!(energy(&out[96_000..]) < 1e-4 * energy(&out));
}

#[test]
fn width_makes_the_sides_differ() {
    let sound = both(noise(96_000, 1));
    let (left, right) = wet(&[(WIDTH, 0.0)], &sound);
    assert!(left == right && energy(&left) > 1.0);
    let apart = [30.0, 60.0, 100.0].map(|width| {
        let (left, right) = wet(&[(WIDTH, width)], &sound);
        let apart: Vec<_> = left.iter().zip(&right).map(|(a, b)| a - b).collect();
        energy(&apart) / energy(&left)
    });
    assert!(apart[0] > 0.02 && apart[1] > 2.0 * apart[0] && apart[2] > 2.0 * apart[1]);
}

#[test]
fn tone_makes_it_darker() {
    let level = |tone: f32, hertz: f64| {
        let values = [(TONE, tone), (MOVEMENT, 0.0), (WIDTH, 0.0)];
        let out = wet(&values, &both(sine(4 * RATE as usize, hertz, RATE))).0;
        db(size_of(&out[96_000..], hertz, RATE) / 0.5)
    };
    // At Tone itself, it is 3 dB quieter, and it falls from there.
    for tone in [500.0, 2_000.0] {
        assert!(level(tone, 50.0).abs() < 0.2);
        assert!((level(tone, f64::from(tone)) + 3.0).abs() < 0.3);
        assert!(level(tone, 8.0 * f64::from(tone)) < -15.0);
    }
}

#[test]
fn nothing_clicks_while_a_control_moves() {
    let tone = both(sine(4 * RATE as usize, 200.0, RATE));
    let still = bend(&tone);
    let parameters = Smear::new().descriptor().parameters.clone();
    for parameter in &parameters {
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        // Both a drag and a jump from end to end.
        let drag = (0..800).map(|i| {
            let part = (i as f32 / 40.0).sin() * 0.5 + 0.5;
            set(i * 240, parameter.id, low + (high - low) * part)
        });
        let jump = (0..8).map(|i| set(i * 24_000, parameter.id, [low, high][i % 2]));
        for events in [drag.collect::<Vec<TimedEvent>>(), jump.collect()] {
            let bend = bend(&run(&mut smear(&[], RATE), &tone, &events, &[256]));
            println!("{}: {bend:.5}, {still:.5}", parameter.name);
            assert!(
                bend < 2.0 * still + 0.001,
                "{}: {bend}, {still}",
                parameter.name
            );
        }
    }
}

#[test]
fn each_control_is_heard_when_it_alone_is_turned() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let plain = run(&mut smear(&[], RATE), &sound, &[], &[256]);
    for parameter in &Smear::new().descriptor().parameters {
        for value in [f32::MIN, f32::MAX] {
            let value = parameter.limit(value).unwrap();
            let events = [set(1_000, parameter.id, value)];
            let out = run(&mut smear(&[], RATE), &sound, &events, &[256]);
            assert!(out != plain, "{} to {value}", parameter.name);
        }
    }
}

#[test]
fn two_exports_are_the_same() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let mut device = smear(&[], RATE);
    let first = run(&mut device, &sound, &[], &[512]);
    device.reset();
    assert!(run(&mut device, &sound, &[], &[512]) == first);
    assert!(run(&mut smear(&[], RATE), &sound, &[], &[512]) == first);
}

#[test]
fn the_tail_is_honest_at_every_rate() {
    thread::scope(|scope| {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for spread in [20.0, 400.0, LONGEST_MS] {
                scope.spawn(move || {
                    let values = [(SPREAD, spread), (MIX, 100.0), OPEN];
                    let mut device = smear(&values, rate);
                    let Tail::Samples(tail) = device.tail() else {
                        panic!("it ends");
                    };
                    let tail = tail as usize;
                    let out = run(&mut device, &click(tail * 3 / 2), &[], &[256]).0;
                    let left = energy(&out[tail..]) / energy(&out);
                    assert!(left < 1e-6, "{rate} {spread}: {left}");
                    // And it is not far too long.
                    let left = energy(&out[tail / 2..]) / energy(&out);
                    assert!(left > 1e-6, "{rate} {spread}: {left}");
                });
            }
        }
    });
}

#[test]
fn the_picture_shows_what_happens_to_a_hit() {
    for spread in [20.0, 400.0, LONGEST_MS] {
        let picture = after_a_hit(8.0, 40);
        let frames = (8.0 * f64::from(spread) / 1_000.0 * RATE) as usize;
        let out = wet(
            &[(SPREAD, spread), OPEN, (WIDTH, 0.0), (MOVEMENT, 0.0)],
            &click(frames),
        );
        let heard = out.0.chunks(frames / 40).map(|part| energy(part).sqrt());
        assert_eq!(picture.len(), 40);
        for (drawn, heard) in picture.into_iter().zip(heard) {
            let apart = (f64::from(drawn) - heard).abs();
            assert!(apart < 0.12, "{spread}: {drawn} {heard}");
        }
    }
}

#[test]
fn it_keeps_its_ids_and_ranges() {
    let device = Smear::new().descriptor();
    assert_eq!(&*device.id, "freequency.smear");
    let expected = [
        (1, "Spread", 20.0, 1_500.0, 400.0),
        (2, "Movement", 0.0, 100.0, 30.0),
        (3, "Tone", 500.0, 20_000.0, 7_000.0),
        (4, "Width", 0.0, 100.0, 60.0),
        (5, "Mix", 0.0, 100.0, 85.0),
    ];
    assert_eq!(device.parameters.len(), expected.len());
    for (parameter, (id, name, low, high, default)) in device.parameters.iter().zip(expected) {
        assert_eq!((parameter.id.0, &*parameter.name), (id, name));
        let ends = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        assert_eq!((ends, parameter.default_value()), ([low, high], default));
    }
}
