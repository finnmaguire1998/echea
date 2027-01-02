//! Checks the envelope against its limits.

use fq_dsp::envelope::{Envelope, EnvelopeSettings, left_after};

const RATE: f32 = 48_000.0;

fn settings(attack: f32, decay: f32, sustain: f32, release: f32) -> EnvelopeSettings {
    EnvelopeSettings {
        attack,
        decay,
        sustain,
        release,
    }
}

fn envelope(rate: f32, settings: EnvelopeSettings) -> Envelope {
    let mut envelope = Envelope::new(rate);
    envelope.set(settings);
    envelope
}

/// The shape that decay and release follow, from 1 to 0 as `p` goes from 0 to 1.
fn curve(p: f64) -> f64 {
    ((-5.0 * p).exp() - (-5_f64).exp()) / (1.0 - (-5_f64).exp())
}

#[test]
fn each_stage_ends_within_one_sample_of_its_time() {
    let mut worst = 0.0_f64;
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for time in [0.0, 0.000_01, 0.001, 0.012_34, 0.5, 1.7] {
            let exact = f64::from(time) * f64::from(rate);
            let mut check = |name: &str, count: usize| {
                let error = (count as f64 - exact).abs();
                worst = worst.max(error);
                assert!(error <= 1.0, "{name}: {count} samples, not {exact}");
            };
            let mut envelope = envelope(rate, settings(time, time, 0.25, time));
            envelope.press();
            let until = |envelope: &mut Envelope, level: f32| {
                (1..1_000_000)
                    .find(|_| envelope.next_sample() == level)
                    .expect("the stage should end")
            };
            check("attack", until(&mut envelope, 1.0));
            check("decay", until(&mut envelope, 0.25));
            assert_eq!(envelope.next_sample(), 0.25);
            envelope.release();
            assert!(envelope.is_active());
            check("release", until(&mut envelope, 0.0));
            assert!(!envelope.is_active());
        }
    }
    println!("furthest from the set time: {worst:.3} samples");
}

#[test]
fn a_long_stage_ends_on_time() {
    let mut envelope = envelope(RATE, settings(60.0, 60.0, 0.5, 60.0));
    envelope.press();
    let n = 60 * RATE as usize;
    let levels: Vec<f32> = (0..2 * n).map(|_| envelope.next_sample()).collect();
    assert!(levels[n - 2] < 1.0);
    assert_eq!(levels[n - 1], 1.0);
    assert!(levels[2 * n - 100] > 0.5);
    assert_eq!(levels[2 * n - 1], 0.5);
}

#[test]
fn stages_follow_their_shapes() {
    let n = 480;
    let mut envelope = envelope(RATE, settings(0.01, 0.01, 0.4, 0.01));
    envelope.press();
    let mut check = |ideal: f64, i: usize| {
        let level = f64::from(envelope.next_sample());
        assert!(
            (level - ideal).abs() < 1e-6,
            "sample {i}: {level}, not {ideal}"
        );
    };
    for i in 1..=n {
        check(i as f64 / n as f64, i);
    }
    for i in 1..=n {
        check(0.4 + 0.6 * curve(i as f64 / n as f64), i);
    }
    envelope.release();
    for i in 1..=n {
        let level = f64::from(envelope.next_sample());
        assert!((level - 0.4 * curve(i as f64 / n as f64)).abs() < 1e-6);
    }
}

#[test]
fn pressing_and_releasing_never_jump() {
    // Attack, decay and release each take a different number of samples.
    let (attack, decay, release) = (100, 150, 200);
    let seconds = |samples: i32| samples as f32 / RATE;
    let settings = settings(seconds(attack), seconds(decay), 0.5, seconds(release));
    // The largest step in each stage when it covers its whole range. Curves are
    // steepest at the start.
    let line = 1.0 / f64::from(attack);
    let falling = |n: i32| 1.0 - curve(1.0 / f64::from(n));
    // Levels are `f32`, so differences between them carry this much rounding.
    let rounding = f64::from(f32::EPSILON);
    let mut largest = 0.0_f64;

    for first in 0..300 {
        for second in (0..450).step_by(7) {
            let mut envelope = envelope(RATE, settings);
            let mut last = 0.0;
            // Press, release and press again, and see how far each sample moves.
            for (samples, pressed) in [(first, true), (second, false), (300, true)] {
                if pressed {
                    envelope.press()
                } else {
                    envelope.release()
                }
                for i in 0..samples {
                    let next = f64::from(envelope.next_sample());
                    let limit = match (pressed, i < attack) {
                        (true, true) => line,
                        (true, false) => 0.5 * falling(decay),
                        (false, _) => falling(release),
                    };
                    let step = (next - last).abs();
                    assert!(
                        step <= limit + rounding,
                        "{first}, {second}: {last} to {next}"
                    );
                    largest = largest.max(step / limit);
                    last = next;
                }
            }
        }
    }
    println!("largest step: {largest:.6} of the stage's normal step");
}

#[test]
fn a_stage_takes_its_full_time_from_any_level() {
    let mut envelope = envelope(RATE, settings(0.01, 0.01, 1.0, 0.01));
    envelope.press();
    for _ in 0..240 {
        envelope.next_sample();
    }
    envelope.release();
    for _ in 0..479 {
        assert!(envelope.next_sample() > 0.0);
    }
    assert_eq!(envelope.next_sample(), 0.0);
}

#[test]
fn a_held_note_glides_to_a_new_sustain_level() {
    // With no decay time, using it for the glide would jump.
    let mut envelope = envelope(RATE, settings(0.0, 0.0, 0.2, 0.0));
    envelope.press();
    envelope.next_sample();
    let mut last = 0.2;
    assert_eq!(envelope.next_sample(), last);
    envelope.set(settings(0.0, 0.0, 0.9, 0.0));
    for _ in 0..4_800 {
        let next = envelope.next_sample();
        assert!(next >= last && next - last < 0.01, "{last} to {next}");
        last = next;
    }
    assert_eq!(last, 0.9);
}

#[test]
fn new_settings_wait_for_the_next_stage() {
    let mut changed = envelope(RATE, settings(0.01, 0.01, 0.5, 0.01));
    let mut same = changed.clone();
    changed.press();
    same.press();
    for i in 0..480 {
        if i == 100 {
            changed.set(settings(1.0, 0.02, 0.3, 1.0));
        }
        assert_eq!(changed.next_sample(), same.next_sample());
    }
    // The decay uses the new time and level.
    for _ in 0..959 {
        assert!(changed.next_sample() > 0.3);
    }
    assert_eq!(changed.next_sample(), 0.3);
}

#[test]
fn a_sustain_change_during_decay_glides_afterwards() {
    let mut envelope = envelope(RATE, settings(0.0, 0.01, 0.5, 0.0));
    envelope.press();
    envelope.next_sample();
    envelope.next_sample();
    envelope.set(settings(0.0, 0.01, 0.8, 0.0));
    let levels: Vec<f32> = (0..4_800).map(|_| envelope.next_sample()).collect();
    assert_eq!(levels[478], 0.5);
    assert!(
        levels
            .windows(2)
            .all(|pair| (pair[1] - pair[0]).abs() < 0.01)
    );
    assert_eq!(levels[4_799], 0.8);
}

#[test]
fn it_is_active_only_while_it_can_be_heard() {
    let mut envelope = envelope(RATE, settings(0.01, 0.01, 0.0, 0.01));
    assert!(!envelope.is_active());
    envelope.release();
    assert!(!envelope.is_active());
    assert_eq!(envelope.next_sample(), 0.0);
    envelope.press();
    assert!(envelope.is_active());
    for _ in 0..959 {
        envelope.next_sample();
        assert!(envelope.is_active());
    }
    // It has faded to a sustain level of nothing.
    assert_eq!(envelope.next_sample(), 0.0);
    assert!(!envelope.is_active());
}

#[test]
fn a_silent_held_note_can_come_back_until_it_is_released() {
    let mut held = envelope(RATE, settings(0.0, 0.0, 0.0, 0.0));
    held.press();
    for _ in 0..3 {
        held.next_sample();
    }
    assert!(!held.is_active());
    let mut released = held.clone();
    released.release();
    for envelope in [&mut held, &mut released] {
        envelope.set(settings(0.0, 0.0, 0.5, 0.0));
        for _ in 0..4_800 {
            envelope.next_sample();
        }
    }
    assert!(held.is_active());
    assert_eq!(held.next_sample(), 0.5);
    assert!(!released.is_active());
    assert_eq!(released.next_sample(), 0.0);
}

#[test]
fn releasing_twice_does_not_make_the_note_longer() {
    let mut envelope = envelope(RATE, settings(0.0, 0.0, 1.0, 0.01));
    envelope.press();
    envelope.next_sample();
    envelope.release();
    for _ in 0..240 {
        envelope.next_sample();
    }
    envelope.release();
    for _ in 0..240 {
        envelope.next_sample();
    }
    assert!(!envelope.is_active());
}

#[test]
fn a_drawn_fall_is_the_one_that_is_heard() {
    for (sustain, seconds) in [(0.0, 0.05), (0.3, 0.4), (0.9, 2.0)] {
        let mut envelope = envelope(RATE, settings(0.0, seconds, sustain, seconds));
        envelope.press();
        let count = (seconds * RATE) as usize;
        for i in 0..count {
            let level = envelope.next_sample();
            // The attack takes the first sample.
            let part = i as f32 / count as f32;
            let drawn = sustain + (1.0 - sustain) * left_after(part);
            assert!(
                (level - drawn).abs() < 0.001,
                "{level} and {drawn} at {part}"
            );
        }
    }
    assert_eq!([left_after(-1.0), left_after(0.0)], [1.0, 1.0]);
    assert_eq!([left_after(1.0), left_after(2.0)], [0.0, 0.0]);
}

#[test]
fn a_note_says_how_far_it_is() {
    let mut envelope = Envelope::new(1_000.0);
    assert_eq!(envelope.place(), 4.0, "silent");
    envelope.set(EnvelopeSettings {
        attack: 0.1,
        decay: 0.2,
        sustain: 0.5,
        release: 0.4,
    });
    let after = |envelope: &mut Envelope, samples: usize| {
        (0..samples).for_each(|_| _ = envelope.next_sample());
        envelope.place()
    };
    envelope.press();
    assert_eq!(envelope.place(), 0.0);
    for (samples, place) in [(50, 0.5), (50, 1.0), (100, 1.5), (100, 2.0), (500, 2.0)] {
        assert!((after(&mut envelope, samples) - place).abs() < 1e-6);
    }
    envelope.release();
    for (samples, place) in [(0, 3.0), (100, 3.25), (300, 4.0), (100, 4.0)] {
        assert!((after(&mut envelope, samples) - place).abs() < 1e-6);
    }
}
