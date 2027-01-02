//! Checks that Pulse dips and moves the level in time with the song, never clicks, and cannot
//! harm the audio thread.

#[allow(dead_code)]
mod common;

use common::{RATE, Sound, check_safety, noise, play_from, prepare, run, sine};
use fq_devices::pulse::{
    DEPTH, ID, KEEP_HITS, PUMP, Pulse, SHAPE, SIDE_TO_SIDE, SPEED, TIME, WHAT,
};
use fq_engine::device::{Device, DeviceKind, ParameterId, Tail};

/// The choices of Time.
const FREE: f32 = 0.0;
const SIXTEENTH: f32 = 3.0;
const QUARTER: f32 = 9.0;
const CHOP: [(ParameterId, f32); 3] = [(TIME, QUARTER), (DEPTH, 100.0), (SHAPE, 100.0)];

fn flat(frames: usize) -> Sound {
    (vec![0.5; frames], vec![0.5; frames])
}

fn largest_step(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn it_is_an_effect_without_delay_or_tail() {
    let mut pulse = Pulse::new();
    let descriptor = pulse.descriptor();
    assert_eq!((&*descriptor.id, &*descriptor.name), (ID, "Pulse"));
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    prepare(&mut pulse, RATE, 256);
    assert_eq!(
        (pulse.latency_samples(), pulse.tail()),
        (0, Tail::Samples(0))
    );
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Pulse::new()), 0.1);
}

#[test]
fn with_no_depth_the_sound_passes_through_unchanged() {
    let mut sound = (noise(20_000, 1), noise(20_000, 2));
    (sound.0[5], sound.1[6]) = (-0.0, 3.7);
    for what in [0.0, SIDE_TO_SIDE] {
        for shape in [0.0, 100.0] {
            let values = [(WHAT, what), (DEPTH, 0.0), (SHAPE, shape)];
            let mut pulse = Pulse::with_values(&values);
            prepare(&mut pulse, RATE, 256);
            let out = run(&mut pulse, &sound, &[], &[256]);
            let same =
                |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(
                same(&out.0, &sound.0) && same(&out.1, &sound.1),
                "{what} {shape}"
            );
        }
    }
}

/// Where each dip starts: the first silent sample of each.
fn dips(sound: &[f32]) -> Vec<usize> {
    let starts = (1..sound.len()).filter(|&i| sound[i] == 0.0 && sound[i - 1] != 0.0);
    starts.collect()
}

#[test]
fn the_dip_lands_on_the_beat_at_every_tempo_and_block_size() {
    for bpm in [20.0, 61.7, 120.0, 174.0, 300.0] {
        for blocks in [&[1][..], &[64], &[977]] {
            for (time, beats) in [(QUARTER, 1.0), (SIXTEENTH, 0.25)] {
                let per_turn = beats * 60.0 / bpm * RATE;
                let frames = (per_turn * 5.5) as usize;
                let mut pulse = Pulse::with_values(&[&CHOP[..], &[(TIME, time)]].concat());
                prepare(&mut pulse, RATE, 1_000);
                let out = play_from(&mut pulse, (bpm, 0.0), &flat(frames), &[], blocks);
                // The first starts silent.
                assert_eq!(out.0[0], 0.0);
                let found = dips(&out.0);
                assert_eq!(found.len(), 5, "{bpm} {beats} {found:?}");
                for (turn, at) in found.iter().enumerate() {
                    let exact = (turn + 1) as f64 * per_turn;
                    assert!((*at as f64 - exact).abs() <= 1.0, "{bpm}: {at} and {exact}");
                }
            }
        }
    }
}

#[test]
fn after_a_jump_each_turn_still_starts_in_its_place() {
    let mut pulse = Pulse::with_values(&CHOP);
    prepare(&mut pulse, RATE, 256);
    play_from(&mut pulse, (120.0, 0.0), &flat(30_000), &[], &[256]);
    // 7.3 beats in, so the next beat is 0.7 of 24,000 samples away.
    let out = play_from(&mut pulse, (120.0, 7.3), &flat(70_000), &[], &[256]);
    let found = dips(&out.0);
    // The first may be the glide that takes away the step of the jump.
    let on_beat: Vec<_> = found.into_iter().filter(|at| *at > 1_000).collect();
    assert_eq!(on_beat.len(), 3, "{on_beat:?}");
    for (turn, at) in on_beat.iter().enumerate() {
        let exact = 16_800 + turn * 24_000;
        assert!(at.abs_diff(exact) <= 1, "{at} and {exact}");
    }
    assert!(largest_step(&out.0) <= 0.5 / 48.0 + 1e-6);
}

#[test]
fn a_hard_chop_does_not_click() {
    for (bpm, time, speed) in [
        (300.0, SIXTEENTH, 4.0),
        (120.0, QUARTER, 4.0),
        (120.0, FREE, 20.0),
    ] {
        for what in [0.0, SIDE_TO_SIDE] {
            let values = [&CHOP[..], &[(TIME, time), (SPEED, speed), (WHAT, what)]].concat();
            let mut pulse = Pulse::with_values(&values);
            prepare(&mut pulse, RATE, 256);
            let out = play_from(&mut pulse, (bpm, 0.0), &flat(96_000), &[], &[256]);
            // From full to silence in no less than 1 ms.
            let most = 0.5 / 48.0 + 1e-6;
            assert!(largest_step(&out.0) <= most && largest_step(&out.1) <= most);
        }
    }
}

#[test]
fn side_to_side_stays_as_loud_all_the_way() {
    for shape in [0.0, 50.0, 100.0] {
        for depth in [30.0, 100.0] {
            let values = [
                (WHAT, SIDE_TO_SIDE),
                (TIME, QUARTER),
                (SHAPE, shape),
                (DEPTH, depth),
            ];
            let mut pulse = Pulse::with_values(&values);
            prepare(&mut pulse, RATE, 256);
            let out = run(&mut pulse, &flat(72_000), &[], &[256]);
            let (mut least, mut most) = (f64::MAX, f64::MIN);
            for (l, r) in out.0.iter().zip(&out.1) {
                let power = f64::from(l * l + r * r) / 0.5;
                (least, most) = (least.min(power), most.max(power));
            }
            let db = |power: f64| 10.0 * power.log10();
            println!(
                "shape {shape} depth {depth}: {} to {} dB",
                db(least),
                db(most)
            );
            assert!(
                db(least) > -0.5 && db(most) < 0.5,
                "{} {}",
                db(least),
                db(most)
            );
            // It does move.
            let apart = out.0.iter().zip(&out.1).map(|(l, r)| (l - r).abs());
            assert!(apart.fold(0.0, f32::max) > 0.1);
        }
    }
}

#[test]
fn pump_dips_as_each_beat_starts_and_swells_back() {
    let values = [(TIME, QUARTER), (DEPTH, 100.0), (PUMP, 1.0)];
    let mut pulse = Pulse::with_values(&values);
    prepare(&mut pulse, RATE, 256);
    let out = run(&mut pulse, &flat(48_000), &[], &[256]);
    assert_eq!(out.0[24_000], 0.0);
    assert!(out.0[23_800] > 0.4 && out.0[23_990] < out.0[23_900]);
    assert!(out.0[27_000] > 0.0 && out.0[27_000] < out.0[32_000]);
    assert_eq!(out.0[45_000], 0.5);
}

#[test]
fn a_free_speed_turns_that_many_times_a_second() {
    let mut pulse = Pulse::with_values(&[&CHOP[..], &[(TIME, FREE), (SPEED, 5.0)]].concat());
    prepare(&mut pulse, RATE, 256);
    let out = run(&mut pulse, &flat(100_000), &[], &[256]);
    let found = dips(&out.0);
    assert_eq!(found.len(), 10);
    assert!(
        found
            .windows(2)
            .all(|two| (two[1] - two[0]).abs_diff(9_600) <= 1)
    );
}

#[test]
fn keeping_hits_leaves_the_start_of_each_at_full_level() {
    // A hit that dies away, each time the level is at its lowest.
    let mut sound = vec![0.0_f32; 96_000];
    let tone = sine(4_800, 2_000.0, RATE);
    for start in [24_000, 48_000, 72_000] {
        for (i, sample) in tone.iter().enumerate() {
            sound[start + i] = sample * (-(i as f32) / 1_000.0).exp();
        }
    }
    let sound = (sound.clone(), sound);
    let loudest = |keep: f32, from: usize| {
        let values = [&CHOP[..], &[(KEEP_HITS, keep)]].concat();
        let mut pulse = Pulse::with_values(&values);
        prepare(&mut pulse, RATE, 256);
        let out = run(&mut pulse, &sound, &[], &[256]);
        let part = out.0[from + 48..from + 480].iter();
        part.fold(0.0_f32, |most, sample| most.max(sample.abs()))
    };
    for start in [24_000, 48_000, 72_000] {
        assert_eq!(loudest(0.0, start), 0.0);
        assert!(loudest(1.0, start) > 0.3, "{}", loudest(1.0, start));
    }
}
