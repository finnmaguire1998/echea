//! Checks the parts that change a sound over time: the smoother and the
//! low-frequency oscillator.

use fq_dsp::lfo::{Lfo, LfoShape};
use fq_dsp::smoother::Smoother;

#[test]
fn the_smoother_moves_in_a_straight_line_for_a_fixed_time() {
    let mut smoother = Smoother::new(1_000.0, 0.01, 1.0);
    assert!(!smoother.is_moving());
    assert_eq!(smoother.next_sample(), 1.0);
    for (from, to) in [(1.0, 2.0), (2.0, -8.0)] {
        smoother.set_target(to);
        for i in 1..=10 {
            assert!(smoother.is_moving());
            let ideal = from + (to - from) * i as f32 / 10.0;
            assert!((smoother.next_sample() - ideal).abs() < 1e-5);
        }
        assert!(!smoother.is_moving());
        assert_eq!(smoother.next_sample(), to);
    }
}

#[test]
fn a_new_target_starts_from_the_current_value() {
    let mut smoother = Smoother::new(1_000.0, 0.01, 0.0);
    smoother.set_target(1.0);
    for _ in 0..5 {
        smoother.next_sample();
    }
    smoother.set_target(0.0);
    assert!((smoother.next_sample() - 0.45).abs() < 1e-6);
}

#[test]
fn repeating_a_target_does_not_slow_the_smoother() {
    let mut smoother = Smoother::new(1_000.0, 0.01, 0.0);
    for _ in 0..10 {
        smoother.set_target(1.0);
        smoother.next_sample();
    }
    assert!(!smoother.is_moving());
}

#[test]
fn the_smoother_can_jump() {
    let mut smoother = Smoother::new(1_000.0, 0.01, 0.0);
    smoother.set_target(1.0);
    smoother.jump(5.0);
    assert!(!smoother.is_moving());
    assert_eq!(smoother.next_sample(), 5.0);
    let mut instant = Smoother::new(1_000.0, 0.0, 0.0);
    instant.set_target(1.0);
    assert_eq!(instant.next_sample(), 1.0);
}

#[test]
fn each_lfo_shape_is_right_at_every_quarter() {
    for (shape, expected) in [
        (LfoShape::Sine, [0.0, 1.0, 0.0, -1.0]),
        (LfoShape::Triangle, [0.0, 1.0, 0.0, -1.0]),
        (LfoShape::RampUp, [-1.0, -0.5, 0.0, 0.5]),
        (LfoShape::RampDown, [1.0, 0.5, 0.0, -0.5]),
        (LfoShape::Square, [1.0, 1.0, -1.0, -1.0]),
    ] {
        let mut lfo = Lfo::new(4.0);
        lfo.set_shape(shape);
        lfo.set_frequency(1.0);
        for _ in 0..3 {
            for level in expected {
                let next = lfo.next_sample();
                assert!(
                    (next - level).abs() < 1e-6,
                    "{shape:?}: {next}, not {level}"
                );
            }
        }
        lfo.reset(0.25);
        assert!((lfo.next_sample() - expected[1]).abs() < 1e-6);
    }
}

#[test]
fn lfo_frequencies_are_accurate_and_limited() {
    for (set, actual) in [
        (0.0, 0.01),
        (0.01, 0.01),
        (5.0, 5.0),
        (50.0, 50.0),
        (1e9, 50.0),
    ] {
        let mut lfo = Lfo::new(48_000.0);
        lfo.set_shape(LfoShape::RampUp);
        lfo.set_frequency(set);
        // Half a cycle, which goes from -1 to 0.
        let half = (24_000.0 / actual) as usize;
        let level = (0..=half).map(|_| lfo.next_sample()).last().unwrap();
        assert!(level.abs() < 0.001, "{set} Hz: {level}");
    }
}

#[test]
fn an_lfo_says_where_it_is_in_its_cycle() {
    let mut lfo = Lfo::new(1_000.0);
    lfo.set_frequency(2.0);
    lfo.reset(0.0);
    for place in [0.0, 0.25, 0.5, 0.75, 0.0] {
        // The step is rounded down, so it may still be just before the end.
        let off = (lfo.place() - place + 0.5).rem_euclid(1.0) - 0.5;
        assert!(off.abs() < 1e-5, "{place}: {}", lfo.place());
        (0..125).for_each(|_| _ = lfo.next_sample());
    }
}
