//! What the Cloud effect does to a sound.

// Only some of what the tests of the effects share is needed here.
#[allow(dead_code)]
mod common;

use std::f64::consts::TAU;
use std::sync::Arc;

use common::{RATE, Sound, check_safety, db, noise, prepare, run, set, sine};
use fq_devices::cloud::{
    AMOUNT, BACKWARDS, Cloud, LONGEST_REACH_SECONDS, MIX, MOST_PIECES, OCTAVES, REACH, SIZE, WIDTH,
};
use fq_engine::device::{
    Device, EventBuffer, ParameterId, ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::meter::Piece;
use fq_engine::plan::{Stereo, StereoMut};

fn both(sound: Vec<f32>) -> Sound {
    (sound.clone(), sound)
}

fn cloud(values: &[(ParameterId, f32)]) -> Cloud {
    let mut device = Cloud::with_values(values);
    prepare(&mut device, RATE, 1_000);
    device
}

/// What only the cloud sounds like, with these controls.
fn wet(values: &[(ParameterId, f32)], sound: &Sound) -> Sound {
    let values: Vec<_> = [(MIX, 100.0)].iter().chain(values).copied().collect();
    run(&mut cloud(&values), sound, &[], &[256])
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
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

/// The pieces that started while this sound played, and when.
fn pieces(values: &[(ParameterId, f32)], seconds: usize) -> Vec<(f64, Piece)> {
    let mut device = cloud(values);
    let readings = device.readings().expect("it says what it plays");
    readings.watch(true);
    let sound = both(noise(480, 1));
    let mut all = Vec::new();
    for block in 0..100 * seconds {
        run(&mut device, &sound, &[], &[480]);
        let taken = readings.take_pieces();
        all.extend(taken.into_iter().map(|it| (block as f64 / 100.0, it)));
    }
    all
}

/// Plays a block, with the song playing or stopped.
fn block(device: &mut Cloud, input: &Sound, playing: bool) -> Sound {
    let frames = input.0.len();
    let mut out = (vec![0.0; frames], vec![0.0; frames]);
    device.process(ProcessContext {
        inputs: &[Stereo {
            left: &input.0,
            right: &input.1,
        }],
        output: StereoMut {
            left: &mut out.0,
            right: &mut out.1,
        },
        events: &[],
        sent: &mut EventBuffer::new(1),
        transport: Transport {
            playing,
            bpm: 120.0,
            position: 0.0,
        },
    });
    out
}

#[test]
fn it_is_safe_at_any_setting() {
    let longest = f64::from(LONGEST_REACH_SECONDS) + 0.8;
    check_safety(|| Box::new(Cloud::new()), longest / 5.0);
}

#[test]
fn without_mix_the_sound_stays_exactly_as_it_is() {
    let sound = (noise(48_000, 1), noise(48_000, 2));
    let mut device = cloud(&[(MIX, 0.0)]);
    assert!(run(&mut device, &sound, &[], &[256]) == sound);
    assert_eq!(device.latency_samples(), 0);
    assert_eq!(device.tail(), Tail::Samples(0));
}

#[test]
fn it_is_heard_at_once_and_blocks_of_any_size_sound_the_same() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let play = |block| run(&mut cloud(&[]), &sound, &[], &[block]);
    let whole = play(1_000);
    for size in [1, 7, 64] {
        assert!(play(size) == whole, "{size}");
    }
    let wet = wet(&[], &sound);
    assert!(energy(&wet.0[..9_600]) > 0.1 * energy(&sound.0[..9_600]));
}

#[test]
fn no_piece_clicks_at_any_setting() {
    // A low note has no high sound of its own. An octave higher it bends four times as far.
    let tone = both(sine(5 * RATE as usize, 200.0, RATE));
    for size in [30.0, 180.0, 400.0] {
        for amount in [5.0, 20.0, 60.0] {
            for (octaves, backwards) in [(0.0, 0.0), (100.0, 0.0), (0.0, 100.0), (100.0, 100.0)] {
                for reach in [0.05, 2.0] {
                    let values = [
                        (SIZE, size),
                        (AMOUNT, amount),
                        (OCTAVES, octaves),
                        (BACKWARDS, backwards),
                        (REACH, reach),
                    ];
                    let bend = bend(&wet(&values, &tone));
                    assert!(bend > 1e-5, "{values:?}: nothing is heard");
                    assert!(bend < 0.01, "{values:?}: {bend}");
                }
            }
        }
    }
}

#[test]
fn nothing_is_heard_before_it_happened() {
    // Silence, and then a sound. A piece that looked ahead would be heard too early.
    let mut side = vec![0.0; 72_000];
    side.extend(noise(48_000, 3));
    for octaves in [0.0, 100.0] {
        for backwards in [0.0, 100.0] {
            for size in [30.0, 400.0] {
                let values = [
                    (MIX, 100.0),
                    (OCTAVES, octaves),
                    (BACKWARDS, backwards),
                    (SIZE, size),
                    (REACH, 0.05),
                ];
                let out = run(&mut cloud(&values), &both(side.clone()), &[], &[1_000]);
                assert!(out.0[..72_000].iter().all(|s| *s == 0.0), "{values:?}");
                assert!(energy(&out.0[72_000..]) > 1.0, "{values:?}");
            }
        }
    }
}

#[test]
fn it_stays_about_as_loud_at_every_amount() {
    let sound = (noise(20 * RATE as usize, 1), noise(20 * RATE as usize, 2));
    for size in [30.0, 60.0, 180.0, 400.0] {
        let levels: Vec<_> = [5.0, 10.0, 20.0, 40.0, 60.0]
            .iter()
            .map(|amount| {
                let out = wet(&[(SIZE, size), (AMOUNT, *amount), (OCTAVES, 0.0)], &sound);
                // Without the start, where there is little to take pieces from.
                10.0 * (energy(&out.0[96_000..]) + energy(&out.1[96_000..])).log10()
            })
            .collect();
        let most = levels.iter().copied().fold(f64::MIN, f64::max);
        let least = levels.iter().copied().fold(f64::MAX, f64::min);
        println!("Size {size} ms: {:.2} dB apart", most - least);
        assert!(most - least < 3.0, "{size}: {levels:?}");
    }
}

/// The average frequency of a tone near this one, from how far it turns with each sample.
fn pitch(sound: &[f32], near: f64) -> f64 {
    // Moves the tone to near 0 Hz, and keeps only what is there.
    let turn = near / RATE * TAU;
    let (mut low, mut all) = ([[0.0_f64; 2]; 2], Vec::new());
    for (i, sample) in sound.iter().enumerate() {
        let (sin, cos) = (i as f64 * turn).sin_cos();
        let mut now = [f64::from(*sample) * cos, -f64::from(*sample) * sin];
        for stage in &mut low {
            for (kept, now) in stage.iter_mut().zip(&mut now) {
                *kept += (*now - *kept) * 0.01;
                *now = *kept;
            }
        }
        all.push(now);
    }
    let turns = all.windows(2).fold([0.0; 2], |sum, two| {
        let ([a, b], [c, d]) = (two[0], two[1]);
        [sum[0] + a * c + b * d, sum[1] + a * d - b * c]
    });
    near + turns[1].atan2(turns[0]) / TAU * RATE
}

#[test]
fn a_held_tone_keeps_its_pitch() {
    for hertz in [440.0, 1_000.0] {
        let tone = both(sine(30 * RATE as usize, hertz, RATE));
        for backwards in [0.0, 50.0] {
            let out = wet(&[(OCTAVES, 0.0), (BACKWARDS, backwards)], &tone);
            let cents = 1_200.0 * (pitch(&out.0[48_000..], hertz) / hertz).log2();
            println!("{hertz} Hz, {backwards}% backwards: {cents:.2} cents");
            assert!(cents.abs() < 3.0, "{hertz}: {cents}");
        }
    }
}

#[test]
fn octaves_moves_pieces_up_and_down() {
    let tone = both(sine(20 * RATE as usize, 1_000.0, RATE));
    let out = wet(&[(OCTAVES, 100.0)], &tone).0;
    // How loud everything near a frequency is.
    let near = |hertz: f64| {
        let turn = hertz / RATE * TAU;
        let (mut kept, mut sum) = ([[0.0_f64; 2]; 3], 0.0);
        for (i, sample) in out.iter().enumerate() {
            let (sin, cos) = (i as f64 * turn).sin_cos();
            let mut now = [f64::from(*sample) * cos, f64::from(*sample) * sin];
            for stage in &mut kept {
                for (kept, now) in stage.iter_mut().zip(&mut now) {
                    *kept += (*now - *kept) * 0.01;
                    *now = *kept;
                }
            }
            sum += now[0].powi(2) + now[1].powi(2);
        }
        10.0 * sum.log10()
    };
    let (low, same, high) = (near(500.0), near(1_000.0), near(2_000.0));
    assert!((low - high).abs() < 4.0, "{low} {high}");
    assert!(same < low.min(high) - 15.0, "{low} {same} {high}");
}

#[test]
fn backwards_turns_pieces_round() {
    // It rises slowly and falls at once, so most of its steps go up.
    let saw: Vec<f32> = (0..240_000)
        .map(|i| (i % 480) as f32 / 480.0 - 0.5)
        .collect();
    let rising = |backwards| {
        let out = wet(
            &[(OCTAVES, 0.0), (BACKWARDS, backwards), (AMOUNT, 5.0)],
            &both(saw.clone()),
        )
        .0;
        let steps = out.windows(2).map(|two| f64::from(two[1] - two[0]).powi(3));
        steps.sum::<f64>()
    };
    // The few large steps decide the sum.
    assert!(rising(0.0) < -1.0);
    assert!(rising(100.0) > 1.0);
}

#[test]
fn width_spreads_the_pieces() {
    let sound = both(noise(96_000, 1));
    let (left, right) = wet(&[(WIDTH, 0.0)], &sound);
    assert!(left == right && energy(&left) > 1.0);
    let (left, right) = wet(&[(WIDTH, 100.0)], &sound);
    let apart: Vec<_> = left.iter().zip(&right).map(|(a, b)| a - b).collect();
    assert!(energy(&apart) > 0.2 * energy(&left));
}

#[test]
fn the_pieces_are_as_the_controls_say() {
    let values = [
        (SIZE, 100.0),
        (REACH, 0.5),
        (AMOUNT, 25.0),
        (OCTAVES, 40.0),
        (BACKWARDS, 20.0),
        (WIDTH, 50.0),
    ];
    let all = pieces(&values, 60);
    let count = all.len() as f64;
    assert!((count / 60.0 - 25.0).abs() < 1.5, "{count}");
    let share =
        |is: fn(&Piece) -> bool| all.iter().filter(|(_, piece)| is(piece)).count() as f64 / count;
    assert!((share(|piece| piece.octave != 0) - 0.4).abs() < 0.05);
    assert!((share(|piece| piece.octave > 0) - 0.2).abs() < 0.05);
    assert!((share(|piece| piece.backwards) - 0.2).abs() < 0.05);
    assert!(
        all.iter()
            .all(|(_, piece)| (piece.length - 0.1).abs() < 1e-3)
    );
    assert!(all.iter().all(|(_, piece)| piece.back <= 0.501));
    assert!(all.iter().any(|(_, piece)| piece.back > 0.45));
    assert!(all.iter().all(|(_, piece)| piece.pan.abs() <= 0.501));
    assert!(all.iter().any(|(_, piece)| piece.pan > 0.4));
    assert!(all.iter().any(|(_, piece)| piece.pan < -0.4));
}

#[test]
fn a_few_pieces_play_at_once_and_never_too_many() {
    let all = pieces(&[(SIZE, 400.0), (AMOUNT, 60.0)], 30);
    let most = all.iter().map(|(now, _)| {
        let playing = all
            .iter()
            .filter(|(start, piece)| start <= now && *now < start + f64::from(piece.length) - 0.01);
        playing.count()
    });
    let most = most.max().unwrap();
    assert!((20..=MOST_PIECES).contains(&most), "{most}");
}

#[test]
fn after_stop_only_the_pieces_that_have_started_are_heard() {
    let sound = (noise(480, 1), noise(480, 2));
    let silence = both(vec![0.0; 480]);
    let size = 0.2;
    let mut device = cloud(&[(MIX, 100.0), (SIZE, 200.0), (REACH, 2.0)]);
    (0..300).for_each(|_| drop(block(&mut device, &sound, true)));
    let after: Vec<_> = (0..300)
        .map(|_| energy(&block(&mut device, &silence, false).0))
        .collect();
    assert!(after[0] > 1.0, "what has started goes on");
    let last = (size * 100.0) as usize + 1;
    assert!(after[last..].iter().all(|energy| *energy == 0.0));
    // While the song is stopped, people can still play.
    let live: f64 = (0..100)
        .map(|_| energy(&block(&mut device, &sound, false).0))
        .sum();
    assert!(live > 100.0);
    // Without Stop, the pieces go on as far as Reach.
    let mut device = cloud(&[(MIX, 100.0), (SIZE, 200.0), (REACH, 2.0)]);
    (0..300).for_each(|_| drop(block(&mut device, &sound, true)));
    let Tail::Samples(tail) = device.tail() else {
        panic!("it ends");
    };
    let after: Vec<_> = (0..400)
        .map(|_| energy(&block(&mut device, &silence, true).0))
        .collect();
    assert!(after[100] > 0.0);
    assert!(
        after[tail as usize / 480 + 1..]
            .iter()
            .all(|energy| *energy == 0.0)
    );
}

#[test]
fn a_note_that_dies_away_after_stop_is_not_scattered() {
    // Blocks of 10 ms.
    let loud = |gain: f32| {
        let quieter = |seed| noise(480, seed).iter().map(|s| s * gain).collect();
        (quieter(1), quieter(2))
    };
    // How long it takes to get 60 dB quieter, in blocks.
    for fade in [50, 100, 300] {
        let mut device = cloud(&[(MIX, 100.0), (SIZE, 400.0), (REACH, 2.0)]);
        (0..300).for_each(|_| drop(block(&mut device, &loud(1.0), true)));
        let after: Vec<_> = (0..fade + 300)
            .map(|i| {
                let gain = if i < fade {
                    0.001_f32.powf(i as f32 / fade as f32)
                } else {
                    0.0
                };
                energy(&block(&mut device, &loud(gain), false).0)
            })
            .collect();
        assert!(after[0] > 0.0);
        assert!(after[41..].iter().all(|energy| *energy == 0.0), "{fade}");
        // Somebody who plays now is heard.
        let live: Vec<_> = (0..50)
            .map(|_| energy(&block(&mut device, &loud(0.3), false).0))
            .collect();
        assert!(live.iter().sum::<f64>() > 0.0, "{fade}");
    }
    // And somebody who never paused is heard again soon.
    let mut device = cloud(&[(MIX, 100.0), (SIZE, 100.0), (REACH, 2.0)]);
    (0..300).for_each(|_| drop(block(&mut device, &loud(1.0), true)));
    let after: Vec<_> = (0..150)
        .map(|_| energy(&block(&mut device, &loud(1.0), false).0))
        .collect();
    assert!(after[120..].iter().sum::<f64>() > 0.0);
}

#[test]
fn a_song_sounds_the_same_each_time_it_plays() {
    let sound = (noise(480, 1), noise(480, 2));
    let silence = both(vec![0.0; 480]);
    let mut device = cloud(&[(MIX, 100.0)]);
    let mut play = || -> Vec<_> {
        let heard = (0..200).map(|_| block(&mut device, &sound, true)).collect();
        // Until every piece is over, and not a whole number of them.
        (0..123).for_each(|_| drop(block(&mut device, &silence, false)));
        heard
    };
    let first = play();
    // Pieces that had started just before may still be heard in the first moments. And the
    // pieces may be added up in another order, which can change the last bit.
    for (one, other) in first.iter().zip(&play()).skip(20) {
        let both = one.0.iter().zip(&other.0).chain(one.1.iter().zip(&other.1));
        assert!(both.into_iter().all(|(a, b)| (a - b).abs() < 1e-5));
    }
    let mut other = cloud(&[(MIX, 100.0)]);
    let export: Vec<_> = (0..200).map(|_| block(&mut other, &sound, true)).collect();
    assert!(export == first);
}

#[test]
fn nothing_clicks_while_a_control_moves() {
    let tone = both(sine(4 * RATE as usize, 200.0, RATE));
    let still = bend(&run(&mut cloud(&[]), &tone, &[], &[256]));
    let parameters = Cloud::new().descriptor().parameters.clone();
    for parameter in &parameters {
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        // Both a drag and a jump from end to end.
        let drag = (0..800).map(|i| {
            let part = (i as f32 / 40.0).sin() * 0.5 + 0.5;
            set(i * 240, parameter.id, low + (high - low) * part)
        });
        let jump = (0..8).map(|i| set(i * 24_000, parameter.id, [low, high][i % 2]));
        for events in [drag.collect::<Vec<TimedEvent>>(), jump.collect()] {
            let bend = bend(&run(&mut cloud(&[]), &tone, &events, &[256]));
            assert!(
                bend < 2.0 * still + 0.004,
                "{}: {bend}, {still}",
                parameter.name
            );
        }
    }
}

#[test]
fn two_exports_are_the_same() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let mut device = cloud(&[]);
    let first = run(&mut device, &sound, &[], &[512]);
    device.reset();
    assert!(run(&mut device, &sound, &[], &[512]) == first);
    assert!(run(&mut cloud(&[]), &sound, &[], &[512]) == first);
}

#[test]
fn it_keeps_its_ids_and_ranges() {
    let device = Cloud::new().descriptor();
    assert_eq!(&*device.id, "freequency.cloud");
    let expected = [
        (1, "Size", 30.0, 400.0, 180.0),
        (2, "Reach", 0.05, 2.0, 1.0),
        (3, "Amount", 5.0, 60.0, 40.0),
        (4, "Octaves", 0.0, 100.0, 30.0),
        (5, "Backwards", 0.0, 100.0, 10.0),
        (6, "Width", 0.0, 100.0, 80.0),
        (7, "Mix", 0.0, 100.0, 60.0),
    ];
    assert_eq!(device.parameters.len(), expected.len());
    for (parameter, (id, name, low, high, default)) in device.parameters.iter().zip(expected) {
        assert_eq!((parameter.id.0, &*parameter.name), (id, name));
        let ends = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        assert_eq!((ends, parameter.default_value()), ([low, high], default));
    }
    assert!(Arc::ptr_eq(&device, &device.clone()));
}

#[test]
fn db_of_the_cloud_is_near_that_of_the_sound() {
    let sound = (noise(10 * RATE as usize, 1), noise(10 * RATE as usize, 2));
    let out = wet(&[], &sound);
    let change = db((energy(&out.0[96_000..]) / energy(&sound.0[96_000..])).sqrt());
    assert!(change.abs() < 4.0, "{change}");
}
