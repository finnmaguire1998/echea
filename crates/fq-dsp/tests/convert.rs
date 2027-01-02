//! The change of rate that the mastering app reads files with.

use std::f64::consts::TAU;

use fq_dsp::convert::Converter;

const AMPLITUDE: f64 = 0.5;

fn sine(hertz: f64, rate: f64, frames: usize) -> Vec<f32> {
    let sample = |n| (AMPLITUDE * (TAU * hertz * n as f64 / rate).sin()) as f32;
    (0..frames).map(sample).collect()
}

/// How far the sound at the new rate is from the level of the tone, in dB, and how far
/// everything else in it is below the tone, in dB.
fn measure(hertz: f64, from: u32, to: u32) -> (f64, f64) {
    let converter = Converter::new(from, to);
    let input = sine(hertz, from.into(), from as usize);
    let output = converter.convert(&input, &mut |_| true).unwrap();
    // The ends, where the filter reaches past the sound, are left out.
    let middle = 4_096..output.len() - 4_096;
    let phase = |n: usize| TAU * hertz * n as f64 / f64::from(to);
    // The closest tone of this frequency, by least squares.
    let (mut ss, mut cc, mut sc, mut ys, mut yc) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for n in middle.clone() {
        let (s, c) = phase(n).sin_cos();
        let y = f64::from(output[n]);
        (ss, cc, sc) = (ss + s * s, cc + c * c, sc + s * c);
        (ys, yc) = (ys + y * s, yc + y * c);
    }
    let both = ss * cc - sc * sc;
    let (a, b) = ((ys * cc - yc * sc) / both, (yc * ss - ys * sc) / both);
    let rest: f64 = middle
        .clone()
        .map(|n| {
            let (s, c) = phase(n).sin_cos();
            (f64::from(output[n]) - a * s - b * c).powi(2)
        })
        .sum();
    let rest = (2.0 * rest / middle.len() as f64).sqrt();
    let db = |x: f64| 20.0 * x.log10();
    (db(a.hypot(b) / AMPLITUDE), db(rest / AMPLITUDE))
}

#[test]
fn up_to_20_khz_of_44100_nothing_changes_and_nothing_is_added() {
    let (mut most_change, mut most_added) = (0.0_f64, f64::NEG_INFINITY);
    let tones = [
        20.0, 100.0, 997.0, 5_000.0, 10_001.0, 15_000.0, 18_000.0, 19_000.0, 19_500.0, 19_999.0,
        20_000.0,
    ];
    for hertz in tones {
        let (change, added) = measure(hertz, 44_100, 48_000);
        most_change = most_change.max(change.abs());
        most_added = most_added.max(added);
    }
    println!("change {most_change:.5} dB, added {most_added:.1} dB");
    assert!(most_change < 0.1, "{most_change} dB");
    assert!(most_added < -100.0, "{most_added} dB");
}

#[test]
fn other_rates_come_through_too() {
    for (from, to) in [
        (96_000, 48_000),
        (22_050, 48_000),
        (48_000, 44_100),
        (44_099, 48_000),
    ] {
        let (change, added) = measure(997.0, from, to);
        assert!(
            change.abs() < 0.1 && added < -100.0,
            "{from}: {change} {added}"
        );
    }
}

#[test]
fn what_is_too_high_for_the_new_rate_goes() {
    // 30 kHz cannot be in sound at 48,000. Left in, it would sound at 18 kHz.
    for hertz in [24_000.0, 24_500.0, 30_000.0, 40_000.0] {
        let converter = Converter::new(96_000, 48_000);
        let input = sine(hertz, 96_000.0, 96_000);
        let output = converter.convert(&input, &mut |_| true).unwrap();
        let loudest = output[4_096..44_000]
            .iter()
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        let db = 20.0 * (f64::from(loudest) / AMPLITUDE).log10();
        assert!(db < -100.0, "{hertz}: {db} dB");
    }
}

#[test]
fn it_keeps_the_length_and_the_start_and_can_stop() {
    let converter = Converter::new(44_100, 48_000);
    assert_eq!(converter.frames(44_100), 48_000);
    let mut click = vec![0.0; 441];
    click[147] = 1.0;
    let output = converter.convert(&click, &mut |_| true).unwrap();
    assert_eq!(output.len(), 480);
    let loudest = (0..output.len()).max_by(|a, b| output[*a].total_cmp(&output[*b]));
    assert_eq!(loudest, Some(160));
    assert_eq!(converter.convert(&click, &mut |_| false), None);
}
