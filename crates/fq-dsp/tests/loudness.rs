//! Loudness and peaks, against the test tones of EBU Tech 3341.

use std::f64::consts::TAU;

use fq_dsp::loudness::{Loudness, PeakFinder};

const RATES: [f32; 4] = [44_100.0, 48_000.0, 96_000.0, 192_000.0];

/// A case of the standard: its name, its parts, and what it measures.
type Case = (&'static str, &'static [(f64, f64)], f32);

/// A 1 kHz sine, the same on both sides. Each part is a level in dB and how long it lasts.
fn tone(parts: &[(f64, f64)], rate: f32) -> Vec<f32> {
    let rate = f64::from(rate);
    let mut sound = Vec::new();
    for &(level, seconds) in parts {
        let amplitude = 10f64.powf(level / 20.0);
        for _ in 0..(seconds * rate).round() as usize {
            let turns = 1_000.0 * sound.len() as f64 / rate;
            sound.push((amplitude * (TAU * turns).sin()) as f32);
        }
    }
    sound
}

fn measured(sound: &[f32], rate: f32, block: usize) -> Loudness {
    let mut loudness = Loudness::new(rate);
    for part in sound.chunks(block) {
        loudness.add(part, part);
    }
    loudness
}

fn near(loudness: Option<f32>, expected: f32) -> bool {
    loudness.is_some_and(|loudness| (loudness - expected).abs() <= 0.1)
}

#[test]
fn the_standard_tones_measure_within_a_tenth() {
    let cases: [Case; 5] = [
        ("case 1", &[(-23.0, 20.0)], -23.0),
        ("case 2", &[(-33.0, 20.0)], -33.0),
        (
            "case 3",
            &[(-36.0, 10.0), (-23.0, 60.0), (-36.0, 10.0)],
            -23.0,
        ),
        (
            "case 4",
            &[
                (-72.0, 10.0),
                (-36.0, 10.0),
                (-23.0, 60.0),
                (-36.0, 10.0),
                (-72.0, 10.0),
            ],
            -23.0,
        ),
        (
            "case 5",
            &[(-26.0, 20.0), (-20.0, 20.1), (-26.0, 20.0)],
            -23.0,
        ),
    ];
    for rate in RATES {
        for (name, parts, expected) in cases {
            let whole = measured(&tone(parts, rate), rate, 4_096).whole();
            assert!(near(whole, expected), "{name} at {rate}: {whole:?}");
        }
    }
}

/// Case 9 of the standard.
#[test]
fn the_last_three_seconds_stay_level() {
    for rate in RATES {
        let sound = tone(&[(-20.0, 1.34), (-30.0, 1.66)].repeat(5), rate);
        let hop = (f64::from(rate) * 0.1).round() as usize;
        let mut loudness = Loudness::new(rate);
        for (i, part) in sound.chunks(hop).enumerate() {
            loudness.add(part, part);
            let recent = loudness.recent();
            if i < 29 {
                assert_eq!(recent, None, "{rate}, {i}");
            } else {
                assert!(near(recent, -23.0), "{rate}, {i}: {recent:?}");
            }
        }
    }
}

#[test]
fn the_block_size_changes_nothing() {
    let sound = tone(&[(-20.0, 1.34), (-30.0, 2.5)], 44_100.0);
    let whole = measured(&sound, 44_100.0, sound.len());
    assert!(whole.whole().is_some() && whole.recent().is_some());
    for block in [1, 7, 256, 4_409, 4_411] {
        let other = measured(&sound, 44_100.0, block);
        assert_eq!(other.whole(), whole.whole(), "{block}");
        assert_eq!(other.recent(), whole.recent(), "{block}");
    }
}

#[test]
fn too_short_or_too_quiet_gives_nothing() {
    let short = tone(&[(-20.0, 0.399)], 48_000.0);
    assert_eq!(measured(&short, 48_000.0, 64).whole(), None);
    let long_enough = tone(&[(-20.0, 0.4)], 48_000.0);
    assert!(measured(&long_enough, 48_000.0, 64).whole().is_some());
    for sound in [vec![0.0; 480_000], tone(&[(-80.0, 5.0)], 48_000.0)] {
        let loudness = measured(&sound, 48_000.0, 512);
        assert_eq!((loudness.whole(), loudness.recent()), (None, None));
    }
}

/// A sample that is not a number counts as silence, and does not spoil what follows.
#[test]
fn samples_that_are_not_numbers_are_silence() {
    let mut sound = tone(&[(-23.0, 5.0)], 48_000.0);
    let mut silenced = sound.clone();
    for (i, bad) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]
        .into_iter()
        .enumerate()
    {
        sound[1_000 + i] = bad;
        silenced[1_000 + i] = 0.0;
    }
    let bad = measured(&sound, 48_000.0, 100);
    let good = measured(&silenced, 48_000.0, 100);
    assert_eq!((bad.whole(), bad.recent()), (good.whole(), good.recent()));
    assert!(near(bad.whole(), -23.0));

    let mut peaks = PeakFinder::new();
    for _ in 0..100 {
        assert_eq!(peaks.next(f32::NAN, f32::INFINITY), 0.0);
    }
}

#[test]
fn reset_forgets() {
    let mut loudness = measured(&tone(&[(-6.0, 5.0)], 48_000.0), 48_000.0, 512);
    loudness.reset();
    assert_eq!((loudness.whole(), loudness.recent()), (None, None));
    let quiet = tone(&[(-33.0, 5.0)], 48_000.0);
    loudness.add(&quiet, &quiet);
    let new = measured(&quiet, 48_000.0, quiet.len());
    assert_eq!(loudness.whole(), new.whole());
    assert_eq!(loudness.recent(), new.recent());
}

/// Cases 15 to 19: sines whose highest points lie between the samples.
#[test]
fn peaks_between_samples_are_found() {
    // How many samples one turn lasts, where it starts in degrees, and its height.
    let cases = [
        (4.0, 0.0, 0.5),
        (4.0, 45.0, 0.5),
        (6.0, 60.0, 0.5),
        (8.0, 67.5, 0.5),
        (4.0, 45.0, 1.41),
    ];
    for (turn, start, height) in cases {
        let mut peaks = PeakFinder::new();
        let mut highest = 0.0f32;
        for i in 0..4_800 {
            let phase = TAU * i as f64 / turn + f64::to_radians(start);
            let sample = (height * phase.sin()) as f32;
            let peak = peaks.next(sample, sample);
            // A tone that starts suddenly has a real peak there.
            if i >= 64 {
                highest = highest.max(peak);
            }
        }
        let off = 20.0 * (f64::from(highest) / height).log10();
        assert!((-0.4..=0.2).contains(&off), "{turn} {start}: {off} dB");
    }
}

#[test]
fn a_peak_is_reported_after_the_delay_from_either_side() {
    for side in [0, 1] {
        let mut peaks = PeakFinder::new();
        let heard: Vec<f32> = (0..64)
            .map(|i| {
                let mut sample = [0.0, 0.0];
                if i == 0 {
                    sample[side] = -0.8;
                }
                peaks.next(sample[0], sample[1])
            })
            .collect();
        assert!((heard[PeakFinder::DELAY] - 0.8).abs() < 1e-6, "{heard:?}");
        assert!(heard.iter().all(|peak| *peak <= heard[PeakFinder::DELAY]));
    }
}
