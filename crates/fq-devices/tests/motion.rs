//! Checks that Motion moves the sound as its mode says, leaves what it should alone, never
//! clicks, and cannot harm the audio thread.

#[allow(dead_code)]
mod common;

use common::{RATE, Sound, check_safety, noise, play_from, prepare, run, set, sine};
use fq_devices::motion::{
    BASS, DEPTH, FEEDBACK, FLANGER, ID, MIX, MODE, Motion, PHASER, SPEED, TIME, VIBRATO, WIDTH,
};
use fq_engine::device::{Device, DeviceKind, ParameterId};

const MODES: [f32; 5] = [0.0, 1.0, VIBRATO, FLANGER, PHASER];
const QUARTER: f32 = 9.0;

fn play(values: &[(ParameterId, f32)], sound: &Sound) -> Sound {
    let mut motion = Motion::with_values(values);
    prepare(&mut motion, RATE, 256);
    run(&mut motion, sound, &[], &[256])
}

fn largest_step(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

fn rms(sound: &[f32]) -> f64 {
    let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
    (sum / sound.len() as f64).sqrt()
}

#[test]
fn it_is_an_effect_without_delay() {
    let motion = Motion::new();
    let descriptor = motion.descriptor();
    assert_eq!((&*descriptor.id, &*descriptor.name), (ID, "Motion"));
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    assert_eq!(motion.latency_samples(), 0);
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Motion::new()), 10.0);
}

#[test]
fn with_mix_at_nothing_the_sound_passes_through_unchanged() {
    let mut sound = (noise(20_000, 1), noise(20_000, 2));
    (sound.0[5], sound.1[6]) = (-0.0, 3.7);
    for mode in MODES {
        for bass in [20.0, 500.0] {
            let out = play(
                &[(MODE, mode), (BASS, bass), (MIX, 0.0), (FEEDBACK, 90.0)],
                &sound,
            );
            let same =
                |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
            assert!(
                same(&out.0, &sound.0) && same(&out.1, &sound.1),
                "{mode} {bass}"
            );
        }
    }
}

#[test]
fn every_mode_changes_the_sound_and_differs_from_the_others() {
    let sound = (noise(48_000, 1), noise(48_000, 2));
    let outs: Vec<_> = MODES.map(|mode| play(&[(MODE, mode)], &sound)).into();
    for (i, out) in outs.iter().enumerate() {
        assert!(*out != sound);
        assert!(outs[..i].iter().all(|other| other != out));
    }
}

#[test]
fn width_makes_the_two_speakers_differ() {
    let tone = sine(48_000, 440.0, RATE);
    let sound = (tone.clone(), tone);
    for mode in MODES {
        let narrow = play(&[(MODE, mode), (WIDTH, 0.0)], &sound);
        assert!(narrow.0 == narrow.1, "{mode}");
        let wide = play(&[(MODE, mode), (WIDTH, 100.0)], &sound);
        assert!(wide.0 != wide.1, "{mode}");
    }
}

#[test]
fn in_note_lengths_the_sweep_stays_in_step_with_the_song() {
    // A tone that is the same every beat, so the output is too once the sweep is in step.
    let sound = {
        let tone = sine(144_000, 440.0, RATE);
        (tone.clone(), tone)
    };
    for mode in MODES {
        let values = [(MODE, mode), (TIME, QUARTER), (FEEDBACK, 20.0)];
        let whole = play(&values, &sound);
        // Started 5 beats in, as after a jump or on a later export.
        let mut motion = Motion::with_values(&values);
        prepare(&mut motion, RATE, 256);
        let later = play_from(&mut motion, (120.0, 5.0), &sound, &[], &[64]);
        let apart = (24_000..120_000).map(|i| (whole.0[i] - later.0[i]).abs());
        let apart = apart.fold(0.0, f32::max);
        assert!(apart < 1e-3, "{mode}: {apart}");
        // And two exports are the same, to the last bit.
        assert!(play(&values, &sound) == whole);
    }
}

#[test]
fn a_free_speed_sweeps_at_that_speed() {
    let tone = sine(96_000, 440.0, RATE);
    let sound = (tone.clone(), tone);
    let out = play(&[(SPEED, 2.0), (FEEDBACK, 0.0)], &sound);
    // Half a second later, everything is the same again.
    let apart = (24_000..48_000).map(|i| (out.0[i] - out.0[i + 24_000]).abs());
    assert!(apart.fold(0.0, f32::max) < 0.02);
}

#[test]
fn no_mode_clicks_when_switched_or_swept_at_any_feedback() {
    let tone = sine(96_000, 200.0, RATE);
    let sound = (tone.clone(), tone);
    for feedback in [0.0, 50.0, 90.0] {
        let values = [
            (FEEDBACK, feedback),
            (DEPTH, 100.0),
            (SPEED, 5.0),
            (MIX, 100.0),
        ];
        // How fast the sound moves while nothing changes, in the sharpest mode.
        let steady = MODES.map(|mode| {
            let out = play(&[&values[..], &[(MODE, mode)]].concat(), &sound);
            largest_step(&out.0[4_800..]).max(largest_step(&out.1[4_800..]))
        });
        let steady = steady.into_iter().fold(0.0, f32::max);
        let events: Vec<_> = (1..19)
            .flat_map(|i| {
                let at = i * 4_800;
                [
                    set(at, MODE, MODES[i * 3 % 5]),
                    set(
                        at + 2_000,
                        FEEDBACK,
                        if i % 2 == 0 { feedback } else { 0.0 },
                    ),
                    set(at + 2_400, DEPTH, if i % 3 == 0 { 0.0 } else { 100.0 }),
                ]
            })
            .collect();
        let mut motion = Motion::with_values(&values);
        prepare(&mut motion, RATE, 256);
        let out = run(&mut motion, &sound, &events, &[256]);
        let changing = largest_step(&out.0[4_800..]).max(largest_step(&out.1[4_800..]));
        println!("feedback {feedback}: steady {steady}, changing {changing}");
        assert!(
            changing < 1.5 * steady,
            "{feedback}: {changing} and {steady}"
        );
    }
}

#[test]
fn below_the_bass_setting_the_level_stays() {
    let mut most: f64 = 0.0;
    for bass in [100.0_f64, 300.0, 1_000.0] {
        for hertz in [bass / 4.0, bass / 2.0, bass] {
            let tone = sine(96_000, hertz, RATE);
            let sound = (tone.clone(), tone);
            for mode in MODES {
                for (feedback, mix) in [(0.0, 50.0), (90.0, 100.0)] {
                    let values = [
                        (MODE, mode),
                        (BASS, bass as f32),
                        (FEEDBACK, feedback),
                        (MIX, mix),
                        (DEPTH, 100.0),
                    ];
                    let out = play(&values, &sound);
                    let change = 20.0 * (rms(&out.0[48_000..]) / rms(&sound.0[48_000..])).log10();
                    most = most.max(change.abs());
                    assert!(
                        change.abs() < 0.5,
                        "{bass} {hertz} {mode} {feedback}: {change}"
                    );
                }
            }
        }
    }
    println!("at most {most} dB");
}

#[test]
fn one_enormous_sample_does_not_silence_it() {
    let tone = sine(3 * 48_000, 440.0, RATE);
    let mut sound = (tone.clone(), tone);
    (sound.0[100], sound.1[100]) = (f32::MAX, f32::MAX);
    for mode in MODES {
        let out = play(&[(MODE, mode), (BASS, 20.0), (FEEDBACK, 50.0)], &sound);
        assert!(rms(&out.0[2 * 48_000..]) > 0.1, "{mode}");
    }
}

#[test]
fn the_repeats_die_away_to_nothing_at_all() {
    let mut sound = (noise(12 * 48_000, 1), noise(12 * 48_000, 2));
    sound.0[4_800..].fill(0.0);
    sound.1[4_800..].fill(0.0);
    for mode in MODES {
        let out = play(&[(MODE, mode), (FEEDBACK, 90.0), (MIX, 100.0)], &sound);
        let tiny = |side: &[f32]| side[11 * 48_000..].iter().all(|s| *s == 0.0);
        assert!(tiny(&out.0) && tiny(&out.1), "{mode}");
    }
}
