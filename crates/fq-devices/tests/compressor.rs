//! Checks that Compressor turns down what is too loud by the right amount and at the right
//! speed, says so, never clicks, and cannot harm the audio thread.

mod common;

use std::f64::consts::PI;
use std::thread;

use common::{
    RATE, RATES, Random, Sound, check_safety, db, noise, prepare, run, set, sine, size_of,
};
use fq_devices::compressor::{
    ATTACK, AUTO_RELEASE, BLEND, Compressor, ID, KEEP_BASS_OUT, KEEP_HIGHS_OUT, LEVEL, LISTEN,
    RELEASE, STRENGTH, turned_down,
};
use fq_dsp::filter::{Filter, FilterMode};
use fq_engine::device::{
    Curve, Device, DeviceKind, EventBuffer, ParameterId, ParameterKind, ProcessContext, Tail,
    TimedEvent, Transport,
};
use fq_engine::meter::Reading;
use fq_engine::plan::{Stereo, StereoMut};

fn from_db(db: f64) -> f64 {
    10_f64.powf(db / 20.0)
}

/// A steady sine that reaches this level.
fn sine_at(level_db: f64, frames: usize, hertz: f64, rate: f64) -> Vec<f32> {
    let times = (2.0 * from_db(level_db)) as f32;
    let wave = sine(frames, hertz, rate);
    wave.iter().map(|sample| sample * times).collect()
}

/// How far a steady sine is turned down once it has settled, in dB.
fn settled_turn(values: &[(ParameterId, f32)], hertz: f64, level_db: f64, rate: f64) -> f64 {
    let mut device = Compressor::with_values(values);
    prepare(&mut device, rate, 256);
    // The second part holds a whole number of turns of every frequency here.
    let settled = (rate * 0.4) as usize;
    let wave = sine_at(level_db, settled + rate as usize / 10, hertz, rate);
    let out = run(&mut device, &(wave.clone(), wave.clone()), &[], &[256]);
    assert_eq!(out.0, out.1);
    db(size_of(&wave[settled..], hertz, rate) / size_of(&out.0[settled..], hertz, rate))
}

#[test]
fn at_one_to_one_nothing_changes() {
    let mut sound = (noise(10_000, 1), noise(10_000, 2));
    // Sums would lose the sign of this zero.
    (sound.0[5], sound.1[5]) = (-0.0, -0.0);
    for block in [1, 64, 256, 1_000] {
        let mut device = Compressor::with_values(&[(STRENGTH, 1.0)]);
        prepare(&mut device, RATE, block);
        let out = run(&mut device, &sound, &[], &[block]);
        for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
            assert!(
                out.iter()
                    .zip(sound)
                    .all(|(a, b)| a.to_bits() == b.to_bits())
            );
        }
        assert_eq!(
            (device.latency_samples(), device.tail()),
            (0, Tail::Samples(0))
        );
    }
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Compressor::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.compressor", ID));
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.group == "Compressor" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Starts at", [-60.0, 0.0], -20.0),
        (3, "Strength", [1.0, 20.0], 3.0),
        (4, "Attack", [0.1, 100.0], 10.0),
        (5, "Release", [10.0, 1_000.0], 120.0),
        (6, "Auto release", [0.0, 1.0], 1.0),
        (7, "Keep bass out", [20.0, 500.0], 20.0),
        (10, "Keep highs out", [100.0, 20_000.0], 20_000.0),
        (8, "Blend", [0.0, 100.0], 100.0),
        (9, "Level", [-24.0, 24.0], 0.0),
        (2, "Listen", [0.0, 1.0], 0.0),
    ];
    assert_eq!(found, expected);
    let kinds = descriptor.parameters.iter().map(|p| match &p.kind {
        ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
        ParameterKind::Switch { .. } => None,
        ParameterKind::Choice { .. } => panic!("there is no choice"),
    });
    let expected = [
        Some(("dB", Curve::Linear)),
        Some((":1", Curve::Exponential)),
        Some(("ms", Curve::Exponential)),
        Some(("ms", Curve::Exponential)),
        None,
        Some(("Hz", Curve::Exponential)),
        Some(("Hz", Curve::Exponential)),
        Some(("%", Curve::Linear)),
        Some(("dB", Curve::Linear)),
        None,
    ];
    assert_eq!(kinds.collect::<Vec<_>>(), expected);
}

#[test]
fn the_curve_bends_softly() {
    for (level, expected) in [
        (-60.0, 0.0),
        (-23.0, 0.0),
        // A quarter of the way up the bend: 3 * 3 / 12 = 0.75, of which 3 in 4 are taken.
        (-20.0, 0.5625),
        (-17.0, 2.25),
        (0.0, 15.0),
        (6.0, 19.5),
    ] {
        let down = turned_down(level, -20.0, 4.0);
        assert!((down - expected).abs() < 1e-5, "{level}: {down}");
        assert_eq!(turned_down(level, -20.0, 1.0), 0.0);
    }
}

#[test]
fn the_curve_is_what_is_heard() {
    thread::scope(|scope| {
        for rate in RATES {
            scope.spawn(move || {
                let mut furthest_off = 0.0_f64;
                for hertz in [60.0, 1_000.0, 5_000.0] {
                    for level in [-40.0, -26.0, -20.0, -14.0, -6.0, 0.0] {
                        for strength in [1.5, 4.0, 20.0] {
                            for auto in [0.0, 1.0] {
                                let values = [(STRENGTH, strength), (AUTO_RELEASE, auto)];
                                let heard = settled_turn(&values, hertz, level, rate);
                                let curve = turned_down(level as f32, -20.0, strength);
                                let off = (heard - f64::from(curve)).abs();
                                furthest_off = furthest_off.max(off);
                                assert!(
                                    off < 0.1,
                                    "{hertz} Hz, {level} dB, {strength}:1, auto {auto}, {rate}: \
                                     {heard} and {curve}"
                                );
                            }
                        }
                    }
                }
                println!("at {rate}: at most {furthest_off:.3} dB off");
            });
        }
    });
}

/// A loud sound for this long, and then a quiet one that is far below the curve. Every sample
/// has the same size, so that the turn can be read from each.
fn jump(loud: usize, quiet: usize) -> Vec<f32> {
    let sign = |i: usize| if i.is_multiple_of(2) { 1.0 } else { -1.0 };
    let size = |i: usize| if i < loud { 1.0 } else { 0.001 };
    (0..loud + quiet).map(|i| sign(i) * size(i)).collect()
}

/// How far each sample is turned down, in dB.
fn turns(values: &[(ParameterId, f32)], sound: &[f32], rate: f64) -> Vec<f64> {
    let mut device = Compressor::with_values(values);
    prepare(&mut device, rate, 256);
    let out = run(&mut device, &(sound.to_vec(), sound.to_vec()), &[], &[256]).0;
    let pairs = out.iter().zip(sound);
    pairs
        .map(|(out, sound)| -db(f64::from(*out) / f64::from(*sound)))
        .collect()
}

#[test]
fn attack_and_release_take_their_time() {
    let whole = f64::from(turned_down(0.0, -20.0, 3.0));
    for rate in RATES {
        for (attack, release) in [(0.1, 10.0), (10.0, 120.0), (100.0, 1_000.0)] {
            let samples = |ms: f32| f64::from(ms) / 1_000.0 * rate;
            let near = |found: usize, wanted: f64, what: &str| {
                let room = (wanted * 0.02).max(2.0);
                assert!(
                    (found as f64 - wanted).abs() <= room,
                    "{what} at {rate}: {found} and {wanted} samples"
                );
            };
            // Long enough to arrive within a thousandth.
            let loud = (samples(attack) * 7.0) as usize + 100;
            let quiet = (samples(release) * 1.2 + samples(10.0)) as usize + 100;
            let values = [(ATTACK, attack), (RELEASE, release), (AUTO_RELEASE, 0.0)];
            let turns = turns(&values, &jump(loud, quiet), rate);
            let (up, down) = turns.split_at(loud);
            let left = (-1.0_f64).exp();
            let made = up.iter().position(|turn| *turn >= whole * (1.0 - left));
            near(made.unwrap() + 1, samples(attack), "Attack");
            let gone = down.iter().position(|turn| *turn <= whole * left);
            near(gone.unwrap(), samples(10.0) + samples(release), "Release");
            // It waits before it lets go. The attack is still making its last bit of turn.
            let held = samples(10.0) as usize - 1;
            assert!(down[..held].iter().all(|turn| *turn > whole * 0.998));
        }
    }
}

#[test]
fn auto_release_is_quick_after_a_hit_and_slow_after_a_long_loud_part() {
    let whole = f64::from(turned_down(0.0, -20.0, 3.0));
    for (loud, [soonest, latest]) in [(0.02, [0.0, 0.1]), (2.0, [1.0, 1.5])] {
        let loud = (loud * RATE) as usize;
        let sound = jump(loud, (10.1 * RATE) as usize);
        let turns = turns(&[(ATTACK, 1.0)], &sound, RATE);
        let down = &turns[loud..];
        let half = down.iter().position(|turn| *turn <= whole / 2.0).unwrap();
        let seconds = half as f64 / RATE;
        println!("half is gone after {seconds:.3} s");
        assert!(seconds > soonest && seconds < latest, "{seconds}");
        let last = down[(10.0 * RATE) as usize];
        assert!(last < 0.1, "{last} dB is left");
    }
}

/// Switching Auto release changes only how fast it lets go from there.
#[test]
fn switching_auto_release_does_not_jump() {
    let sound = jump(48_000, 48_000);
    for from in [0.0, 1.0] {
        let mut device = Compressor::with_values(&[(AUTO_RELEASE, from)]);
        prepare(&mut device, RATE, 256);
        let change = [set(50_000, AUTO_RELEASE, 1.0 - from)];
        let out = run(
            &mut device,
            &(sound.clone(), sound.clone()),
            &change,
            &[256],
        );
        let turn = |i: usize| -db(f64::from(out.0[i] / sound[i]));
        let step = (turn(50_000) - turn(49_999)).abs();
        // The fastest here is 80 ms: 1 / 3,840 of the turn with each sample.
        assert!(step < turn(49_999) / 3_800.0, "{step}");
    }
}

#[test]
fn nothing_clicks() {
    // At 48 kHz, and with every control at any value, but Attack at 1 ms or more.
    //
    // The sound is a sine that reaches 0.5. From one sample to the next:
    // - the sine moves by at most 2 * 0.5 * sin(pi * hertz / rate)
    // - Blend and Listen glide over 960 samples, so each moves by at most 1 / 960
    // - Level moves by at most its whole range / 960
    // - the sound is never turned down further than the curve says for -6 dB, with Starts at
    //   -60 dB and Strength 20. The shortest Attack makes 1 - e^(-1 / 48) of that in one
    //   sample. Letting go is slower, because the shortest Release takes 480 samples.
    // Where two of these are multiplied, the other is at its highest. Listen fades between
    // two sounds that are never further apart than both of their sizes.
    let whole = f64::from(turned_down(-6.0, -60.0, 20.0));
    let turn = 1.0 - from_db(-whole * (1.0 - (-1.0_f64 / 48.0).exp()));
    let glide = 1.0 / 960.0;
    let descriptor = Compressor::new().descriptor();
    for most_level in [0.0_f32, 24.0] {
        for hertz in [60.0, 440.0, 5_000.0] {
            let (mut random, mut events) = (Random(9), Vec::new());
            let mut frame = 4_800;
            for _ in 0..2_000 {
                let parameters = &descriptor.parameters;
                let parameter = &parameters[random.below(parameters.len())];
                let limit = |value| parameter.limit(value).unwrap();
                let (mut low, mut high) = (limit(f32::MIN), limit(f32::MAX));
                match parameter.id {
                    ATTACK => low = 1.0,
                    LEVEL => high = most_level,
                    _ => {}
                }
                let value = low + (high - low) * random.part();
                events.push(set(frame, parameter.id, value));
                frame += random.below(600);
            }
            let wave = sine(frame + 4_800, hertz, RATE);
            let mut device = Compressor::new();
            prepare(&mut device, RATE, 256);
            let out = run(&mut device, &(wave.clone(), wave), &events, &[256]).0;
            let steps = out.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            let largest = f64::from(steps.fold(0.0, f32::max));

            let loudest = from_db(most_level.into());
            let sine = (PI * hertz / RATE).sin();
            let limit = loudest * (sine + 0.5 * (turn + glide))
                + 0.5 * loudest * glide
                + 0.5 * (loudest + 1.0) * glide;
            println!("{hertz} Hz, Level up to {most_level} dB: {largest:.4}, limit {limit:.4}");
            assert!(largest <= limit, "{hertz}: {largest} is over {limit}");
        }
    }
}

/// Random values hardly ever reach the lowest, where Keep bass out is off.
#[test]
fn switching_keep_bass_out_does_not_click_while_listening() {
    for hertz in [60.0, 440.0, 5_000.0] {
        let wave = sine(48_000, hertz, RATE);
        for [from, to] in [[20.0, 500.0], [500.0, 20.0], [20.0, 21.0], [21.0, 20.0]] {
            // Wherever the sine is.
            for change in [24_000, 24_100, 24_200, 24_300] {
                let values = [(LISTEN, 1.0), (KEEP_BASS_OUT, from)];
                let mut device = Compressor::with_values(&values);
                prepare(&mut device, RATE, 256);
                let events = [set(change, KEEP_BASS_OUT, to)];
                let out = run(&mut device, &(wave.clone(), wave.clone()), &events, &[256]).0;
                let steps = out[20_000..].windows(2).map(|p| (p[1] - p[0]).abs());
                let largest = f64::from(steps.fold(0.0, f32::max));
                // The sine reaches 0.5, and fades over 960 samples between two sounds that are
                // never further apart than 1. The filter glides in the same time, and a little
                // is added for that.
                let limit = 1.1 * (PI * hertz / RATE).sin() + 1.0 / 960.0;
                assert!(
                    largest <= limit,
                    "{from} to {to} at {hertz}: {largest}, {limit}"
                );
            }
        }
    }
}

#[test]
fn the_left_and_the_right_keep_their_balance() {
    let left = noise(48_000, 1);
    let right: Vec<_> = left.iter().map(|sample| sample * 0.1).collect();
    for sound in [(left.clone(), right.clone()), (right.clone(), left.clone())] {
        let mut device = Compressor::new();
        prepare(&mut device, RATE, 256);
        let out = run(&mut device, &sound, &[], &[256]);
        let mut turned = 0;
        for i in 0..48_000 {
            let [l, r] = [(out.0[i], sound.0[i]), (out.1[i], sound.1[i])]
                .map(|(out, sound)| f64::from(out) / f64::from(sound));
            assert!(
                (l - r).abs() < 1e-6 || sound.0[i] == 0.0,
                "{i}: {l} and {r}"
            );
            turned += usize::from(l < 0.9);
        }
        assert!(turned > 40_000, "{turned}");
    }
}

#[test]
fn bass_that_is_kept_out_does_not_set_it_off() {
    let values = [(KEEP_BASS_OUT, 200.0)];
    for rate in RATES {
        let bass = settled_turn(&values, 50.0, -6.0, rate);
        assert!(bass.abs() < 0.1, "{bass} at {rate}");
        let high = settled_turn(&values, 2_000.0, -6.0, rate);
        let curve = f64::from(turned_down(-6.0, -20.0, 3.0));
        assert!((high - curve).abs() < 0.1, "{high} and {curve} at {rate}");
        // At its lowest it is off, so all of the bass counts.
        let all = settled_turn(&[], 50.0, -6.0, rate);
        assert!((all - curve).abs() < 0.1, "{all} and {curve} at {rate}");
    }
}

fn without_bass(sound: &[f32], hertz: f32) -> Vec<f32> {
    let mut filter = Filter::new(RATE as f32);
    filter.set_mode(FilterMode::HighPass);
    filter.set(hertz, 0.707);
    sound.iter().map(|sample| filter.process(*sample)).collect()
}

#[test]
fn listen_gives_the_sound_that_sets_it_off() {
    let sound: Sound = (noise(40_000, 1), noise(40_000, 2));
    for (hertz, expected) in [
        (20.0, sound.clone()),
        (
            300.0,
            (without_bass(&sound.0, 300.0), without_bass(&sound.1, 300.0)),
        ),
    ] {
        let values = [(KEEP_BASS_OUT, hertz), (BLEND, 50.0), (LEVEL, 12.0)];
        let play = |events: &[_]| {
            let mut device = Compressor::with_values(&values);
            prepare(&mut device, RATE, 256);
            run(&mut device, &sound, events, &[256])
        };
        let without = play(&[]);
        let heard = play(&[set(1_000, LISTEN, 1.0), set(20_000, LISTEN, 0.0)]);
        for (heard, without, expected) in [
            (&heard.0, &without.0, &expected.0),
            (&heard.1, &without.1, &expected.1),
        ] {
            assert!(heard[..1_000] == without[..1_000]);
            // It fades over 960 samples, both ways.
            assert!(heard[1_960..20_000] == expected[1_960..20_000], "{hertz}");
            assert!(heard[1_960..20_000] != without[1_960..20_000]);
            assert!(heard[20_960..] == without[20_960..]);
        }
    }
}

/// The energies of this sound on both sides.
fn energy((left, right): &Sound) -> f64 {
    let samples = left.iter().chain(right);
    samples.map(|sample| f64::from(*sample).powi(2)).sum()
}

#[test]
fn the_readings_are_what_it_really_did() {
    // Loud at first, then quiet.
    let side = |seed| {
        let sound = noise(48_000, seed).into_iter().enumerate();
        let sound = sound.map(|(i, sample)| if i < 9_000 { sample } else { sample * 0.05 });
        sound.collect::<Vec<_>>()
    };
    let sound = (side(1), side(2));
    for blend in [100.0, 40.0] {
        let mut device = Compressor::with_values(&[(BLEND, blend), (LEVEL, 6.0)]);
        prepare(&mut device, RATE, 256);
        let readings = device.readings().unwrap();

        // With nobody watching, they stay 0.
        run(&mut device, &sound, &[], &[256]);
        assert_eq!(readings.take(), Reading::default());

        readings.watch(true);
        device.reset();
        // A block may hold changes to controls, which must not lose or repeat anything.
        let same: Vec<_> = (0..100).map(|i| set(i * 77, BLEND, blend)).collect();
        let out = run(&mut device, &sound, &same, &[256]);
        let reading = readings.take();
        assert_eq!(readings.take(), Reading::default());

        let samples = || sound.0.iter().chain(&sound.1);
        let level = samples().fold(0.0_f32, |most, sample| most.max(sample.abs()));
        assert_eq!(reading.level, level);
        // How far it was turned down before Blend mixed the two.
        let (blend, louder) = (f64::from(blend) / 100.0, from_db(6.0));
        let pairs = samples().zip(out.0.iter().chain(&out.1));
        let furthest = pairs
            // The sums of tiny samples are too coarse to tell.
            .filter(|(sample, _)| sample.abs() > 0.01)
            .map(|(sample, out)| {
                let turned = f64::from(*out) / f64::from(*sample) / louder;
                -db((turned - 1.0) / blend + 1.0)
            })
            .fold(0.0, f64::max);
        let down = f64::from(reading.down_db);
        assert!(
            down > 5.0 && (down - furthest).abs() < 0.01,
            "{down} and {furthest}"
        );
        // It rises slower than it wants to, so this is less than the curve says.
        assert!(reading.down_db < turned_down(db(level.into()) as f32, -20.0, 3.0));

        let half_db = |ratio: f64| 10.0 * ratio.log10();
        let off = half_db(reading.energy_in / energy(&sound));
        assert!(off.abs() < 0.01, "{off}");
        let off = half_db(reading.energy_out / (energy(&out) / louder.powi(2)));
        assert!(off.abs() < 0.01, "{off}");

        // Watching does not change the sound.
        readings.watch(false);
        device.reset();
        assert!(run(&mut device, &sound, &same, &[256]) == out);
    }
}

/// As `run`, with another sound for it to listen to.
fn run_keyed(device: &mut Compressor, sound: &Sound, key: &Sound, events: &[TimedEvent]) -> Sound {
    let frames = sound.0.len();
    let mut out = (vec![0.0; frames], vec![0.0; frames]);
    let mut sent = EventBuffer::new(1);
    for start in (0..frames).step_by(256) {
        let end = (start + 256).min(frames);
        let now: Vec<_> = (events.iter())
            .filter(|event| (start..end).contains(&event.frame))
            .map(|event| TimedEvent {
                frame: event.frame - start,
                ..*event
            })
            .collect();
        let part = |sound: &'_ Sound| (sound.0[start..end].to_vec(), sound.1[start..end].to_vec());
        let (main, heard) = (part(sound), part(key));
        let inputs = [&main, &heard].map(|(left, right)| Stereo { left, right });
        device.process(ProcessContext {
            inputs: &inputs,
            output: StereoMut {
                left: &mut out.0[start..end],
                right: &mut out.1[start..end],
            },
            events: &now,
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm: 120.0,
                position: 0.0,
            },
        });
    }
    out
}

fn both(wave: Vec<f32>) -> Sound {
    (wave.clone(), wave)
}

#[test]
fn another_sound_sets_it_off_instead_of_its_own() {
    // A quiet sound is turned down when the other one is loud.
    let quiet = both(sine_at(-30.0, 48_000, 500.0, RATE));
    let loud = both(sine_at(-6.0, 48_000, 500.0, RATE));
    let silence = both(vec![0.0; 48_000]);
    let mut device = Compressor::new();
    prepare(&mut device, RATE, 256);
    let out = run_keyed(&mut device, &quiet, &loud, &[]);
    let turned =
        db(size_of(&quiet.0[24_000..], 500.0, RATE) / size_of(&out.0[24_000..], 500.0, RATE));
    let curve = f64::from(turned_down(-6.0, -20.0, 3.0));
    assert!((turned - curve).abs() < 0.1, "{turned} and {curve}");
    // A loud one is left alone while the other one is silent.
    let mut device = Compressor::new();
    prepare(&mut device, RATE, 256);
    assert!(run_keyed(&mut device, &loud, &silence, &[]) == loud);
}

#[test]
fn listen_gives_the_other_sound_with_its_highs_and_bass_cut() {
    let sound = both(noise(40_000, 1));
    let key = both(noise(40_000, 2));
    let mut device = Compressor::with_values(&[(LISTEN, 1.0)]);
    prepare(&mut device, RATE, 256);
    assert!(run_keyed(&mut device, &sound, &key, &[]) == key);
}

#[test]
fn highs_that_are_kept_out_do_not_set_it_off() {
    let values = [(KEEP_HIGHS_OUT, 200.0)];
    for rate in RATES {
        let high = settled_turn(&values, 8_000.0, -6.0, rate);
        assert!(high.abs() < 0.1, "{high} at {rate}");
        let bass = settled_turn(&values, 50.0, -6.0, rate);
        let curve = f64::from(turned_down(-6.0, -20.0, 3.0));
        assert!((bass - curve).abs() < 0.3, "{bass} and {curve} at {rate}");
    }
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Compressor::new()), 0.1);
    // The same while someone watches.
    check_safety(
        || {
            let device = Compressor::new();
            device.readings().unwrap().watch(true);
            Box::new(device)
        },
        0.1,
    );
}
