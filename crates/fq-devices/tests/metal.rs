//! Checks that Metal moves a sound by the hertz that it says, follows the notes, never grows
//! without end, and cannot harm the audio thread.

#[allow(dead_code)]
mod common;

use common::{RATE, RATES, Sound, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::metal::{
    DOWN, ECHO, ECHO_TIME, FOLLOW, ID, MIX, Metal, PITCH, SHIFT, WHAT, WHOLE_NOTES, WIDTH,
};
use fq_engine::device::{Device, DeviceEvent, DeviceKind, NoteKey, ParameterId, TimedEvent};

fn play(values: &[(ParameterId, f32)], sound: &Sound, rate: f64) -> Sound {
    let mut metal = Metal::with_values(values);
    prepare(&mut metal, rate, 256);
    run(&mut metal, sound, &[], &[256])
}

fn tone(hertz: f64, rate: f64) -> Sound {
    let tone = sine(rate as usize * 2, hertz, rate);
    (tone.clone(), tone)
}

/// The second half of the left side, after the filters have settled, which is a whole number
/// of turns of every whole frequency.
fn settled(sound: &Sound) -> &[f32] {
    &sound.0[sound.0.len() / 2..]
}

#[test]
fn it_is_an_effect_without_delay_that_follows_notes() {
    let metal = Metal::new();
    let descriptor = metal.descriptor();
    assert_eq!((&*descriptor.id, &*descriptor.name), (ID, "Metal"));
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    assert_eq!(metal.latency_samples(), 0);
    assert!(metal.follows_notes());
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Metal::new()), 25.0);
}

#[test]
fn with_mix_at_nothing_the_sound_passes_through_unchanged() {
    let mut sound = (noise(20_000, 1), noise(20_000, 2));
    (sound.0[5], sound.1[6]) = (-0.0, 3.7);
    for what in [0.0, SHIFT] {
        let out = play(&[(WHAT, what), (MIX, 0.0), (ECHO, 85.0)], &sound, RATE);
        let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits());
        assert!(same(&out.0, &sound.0) && same(&out.1, &sound.1));
    }
}

#[test]
fn a_tone_moves_by_the_hertz_that_pitch_says() {
    for rate in RATES {
        let out = play(&[(WHAT, SHIFT), (PITCH, 100.0)], &tone(1_000.0, rate), rate);
        let size = |hertz| size_of(settled(&out), hertz, rate);
        assert!(
            (size(1_100.0) - 0.5).abs() < 0.005,
            "{rate}: {}",
            size(1_100.0)
        );
        let unwanted = db(size(900.0) / size(1_100.0));
        println!("{rate}: the other copy is {unwanted:.1} dB");
        assert!(unwanted < -60.0, "{rate}: {unwanted}");
        let out = play(
            &[(WHAT, SHIFT), (PITCH, 100.0), (DOWN, 1.0)],
            &tone(1_000.0, rate),
            rate,
        );
        let size = |hertz| size_of(settled(&out), hertz, rate);
        assert!((size(900.0) - 0.5).abs() < 0.005);
        assert!(db(size(1_100.0) / size(900.0)) < -60.0);
    }
}

#[test]
fn the_other_copy_stays_quiet_from_low_to_high() {
    for rate in RATES {
        let mut worst = (f64::MIN, 0.0);
        for hertz in [
            30.0, 60.0, 120.0, 440.0, 3_000.0, 9_000.0, 15_000.0, 19_000.0,
        ] {
            let out = play(&[(WHAT, SHIFT), (PITCH, 7.0)], &tone(hertz, rate), rate);
            let size = |at| size_of(settled(&out), at, rate);
            let unwanted = db(size(hertz - 7.0) / size(hertz + 7.0));
            if unwanted > worst.0 {
                worst = (unwanted, hertz);
            }
        }
        println!("{rate}: worst {:.1} dB at {} Hz", worst.0, worst.1);
        assert!(worst.0 < -60.0, "{rate}: {worst:?}");
    }
}

#[test]
fn ring_gives_the_sum_and_the_difference() {
    let out = play(&[(PITCH, 300.0)], &tone(1_000.0, RATE), RATE);
    let size = |hertz| size_of(settled(&out), hertz, RATE);
    assert!((size(700.0) - 0.25).abs() < 0.005 && (size(1_300.0) - 0.25).abs() < 0.005);
    assert!(size(1_000.0) < 1e-4);
}

/// Not a limit: how loud the false tones are when a move takes a tone past half the sample
/// rate, so that it folds back.
#[test]
fn false_tones_are_measured() {
    for (what, name) in [(0.0, "Ring"), (SHIFT, "Shift")] {
        for (hertz, pitch) in [(1_000.0, 440.0), (15_000.0, 5_000.0), (21_000.0, 5_000.0)] {
            let out = play(&[(WHAT, what), (PITCH, pitch)], &tone(hertz, RATE), RATE);
            let pitch = f64::from(pitch);
            let sum = hertz + pitch;
            if sum > RATE / 2.0 {
                let folded = db(size_of(settled(&out), RATE - sum, RATE) / 0.5);
                println!("{name}: {hertz} Hz by {pitch} Hz folds to a tone at {folded:.1} dB");
            } else {
                let size = |at| size_of(settled(&out), at, RATE);
                let wanted = [sum, hertz - pitch];
                let rest: f64 = [hertz, pitch, sum + pitch, 2.0 * hertz]
                    .iter()
                    .filter(|at| !wanted.contains(at))
                    .map(|&at| size(at))
                    .fold(0.0, f64::max);
                println!(
                    "{name}: {hertz} Hz by {pitch} Hz, loudest false tone {:.1} dB",
                    db(rest / 0.5)
                );
            }
        }
    }
}

#[test]
fn whole_notes_puts_pitch_on_the_nearest_note() {
    let out = play(
        &[(PITCH, 450.0), (WHOLE_NOTES, 1.0)],
        &tone(2_000.0, RATE),
        RATE,
    );
    assert!(size_of(settled(&out), 2_440.0, RATE) > 0.24);
}

#[test]
fn width_moves_the_right_side_further() {
    let out = play(
        &[(PITCH, 200.0), (WIDTH, 100.0)],
        &tone(2_000.0, RATE),
        RATE,
    );
    assert!(size_of(settled(&out), 2_200.0, RATE) > 0.24);
    let right = &out.1[out.1.len() / 2..];
    assert!(size_of(right, 2_300.0, RATE) > 0.24);
}

#[test]
fn following_the_notes_takes_the_pitch_of_the_last_one() {
    let on = |frame, pitch| TimedEvent {
        frame,
        event: DeviceEvent::NoteOn {
            key: NoteKey(1),
            pitch,
            velocity: 100,
        },
    };
    // A chord counts its lowest note. Note 81 is 880 Hz, and note 69 is 440 Hz.
    let events = [on(0, 93), on(0, 81), on(0, 96), on(96_000, 69)];
    let mut metal = Metal::with_values(&[(FOLLOW, 1.0), (PITCH, 100.0)]);
    prepare(&mut metal, RATE, 256);
    let tone = sine(192_000, 3_000.0, RATE);
    let out = run(&mut metal, &(tone.clone(), tone), &events, &[256]);
    assert!(size_of(&out.0[48_000..96_000], 3_880.0, RATE) > 0.24);
    assert!(size_of(&out.0[144_000..], 3_440.0, RATE) > 0.24);
    // Without Follow notes, they change nothing.
    let mut metal = Metal::with_values(&[(PITCH, 100.0)]);
    prepare(&mut metal, RATE, 256);
    let tone = sine(96_000, 3_000.0, RATE);
    let out = run(&mut metal, &(tone.clone(), tone), &events[..3], &[256]);
    assert!(size_of(&out.0[48_000..], 3_100.0, RATE) > 0.24);
}

#[test]
fn with_the_echo_at_its_highest_the_level_never_grows_without_end() {
    for what in [0.0, SHIFT] {
        for pitch in [0.1, 3.0, 440.0] {
            let mut metal = Metal::with_values(&[
                (WHAT, what),
                (PITCH, pitch),
                (ECHO, 100.0),
                (ECHO_TIME, 20.0),
            ]);
            prepare(&mut metal, RATE, 256);
            let loud = (vec![1.0; 480_000], vec![1.0; 480_000]);
            let mut most = 0.0_f32;
            for _ in 0..3 {
                let out = run(&mut metal, &loud, &[], &[256]);
                most = out.0.iter().fold(most, |most, s| most.max(s.abs()));
            }
            assert!(most < 8.0, "{what} {pitch}: {most}");
            // It dies away once the sound stops.
            let silence = (vec![0.0; 480_000], vec![0.0; 480_000]);
            let out = run(&mut metal, &silence, &[], &[256]);
            let left = out.0[432_000..]
                .iter()
                .fold(0.0_f32, |most, s| most.max(s.abs()));
            assert!(left < 1e-3, "{what} {pitch}: {left}");
        }
    }
}

#[test]
fn sweeping_the_pitch_and_the_switches_does_not_click() {
    let sound = tone(200.0, RATE);
    let events: Vec<_> = (1..19)
        .flat_map(|i| {
            let at = i * 4_800;
            [
                set(at, PITCH, if i % 2 == 0 { 50.0 } else { 400.0 }),
                set(at + 1_000, WHAT, (i % 2) as f32),
                set(at + 2_000, DOWN, (i % 3 % 2) as f32),
            ]
        })
        .collect();
    let mut metal = Metal::with_values(&[(PITCH, 100.0)]);
    prepare(&mut metal, RATE, 256);
    let out = run(&mut metal, &sound, &events, &[256]);
    let steps = out.0.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    // The fastest that the sound can be is 0.5 at 600 Hz, which moves by 0.04 a sample.
    assert!(steps.fold(0.0, f32::max) < 0.06);
}

#[test]
fn the_repeats_die_away_to_nothing_at_all() {
    let mut sound = (noise(12 * 48_000, 1), noise(12 * 48_000, 2));
    sound.0[4_800..].fill(0.0);
    sound.1[4_800..].fill(0.0);
    for what in [0.0, SHIFT] {
        let values = [(WHAT, what), (ECHO, 85.0), (ECHO_TIME, 20.0), (MIX, 100.0)];
        let out = play(&values, &sound, RATE);
        let gone = |side: &[f32]| side[11 * 48_000..].iter().all(|s| *s == 0.0);
        assert!(gone(&out.0) && gone(&out.1), "{what}");
    }
}
