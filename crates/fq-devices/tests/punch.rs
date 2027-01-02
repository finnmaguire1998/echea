//! Checks what Punch promises: nothing changes with everything at nothing, the added low tone
//! is in tune, hits are shaped, nothing clicks, and the audio thread is safe.
//!
//! ```bash
//! cargo test -p fq-devices --test punch -- --nocapture
//! ```

mod common;

use common::{RATE, RATES, Sound, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::punch::{
    CRUNCH, DRIVE, GLUE, HEAR, MIX, NOTE, Punch, RING, SNAP, SOFTEN, TAIL, THUMP,
};
use fq_engine::device::{Device, ParameterId, Tail};

fn both(side: Vec<f32>) -> Sound {
    (side.clone(), side)
}

fn played(values: &[(ParameterId, f32)], sound: &Sound, rate: f64) -> Sound {
    let mut device = Punch::with_values(values);
    prepare(&mut device, rate, 256);
    run(&mut device, sound, &[], &[256])
}

/// A hit every half second: a low tone that dies away, with some noise at its start.
fn hits(seconds: f64, rate: f64) -> Vec<f32> {
    let frames = (seconds * rate) as usize;
    let grit = noise(frames, 9);
    (0..frames)
        .map(|i| {
            let time = (i as f64 / rate) % 0.5;
            let body = (time * 80.0 * std::f64::consts::TAU).sin() * (-time * 12.0).exp();
            let click = f64::from(grit[i]) * (-time * 300.0).exp();
            (0.5 * body + 0.3 * click) as f32
        })
        .collect()
}

fn highest(sound: &[f32]) -> f32 {
    sound
        .iter()
        .fold(0.0, |most, sample| most.max(sample.abs()))
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

#[test]
fn with_everything_at_nothing_the_sound_passes_through_unchanged() {
    let sound = (noise(48_000, 1), hits(1.0, RATE));
    let nothing = [
        (DRIVE, 0.0),
        (CRUNCH, 0.0),
        (SNAP, 0.0),
        (THUMP, 0.0),
        (GLUE, 0.0),
    ];
    assert!(played(&nothing, &sound, RATE) == sound);
    assert!(played(&[(MIX, 0.0), (DRIVE, 80.0), (THUMP, 80.0)], &sound, RATE) == sound);
}

#[test]
fn the_added_low_tone_is_at_the_pitch_of_its_note() {
    for rate in RATES {
        for note in [24.0_f32, 33.0, 45.0, 55.0] {
            let wanted = 440.0 * ((f64::from(note) - 69.0) / 12.0).exp2();
            let values = [(HEAR, 1.0), (THUMP, 100.0), (NOTE, note), (RING, 1_000.0)];
            let out = played(&values, &both(hits(4.0, rate)), rate).0;
            // Counts the rises through nothing, and measures between the first and the last.
            let late = &out[rate as usize..];
            let rises: Vec<f64> = (late.windows(2).enumerate())
                .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
                .map(|(i, pair)| i as f64 + f64::from(-pair[0]) / f64::from(pair[1] - pair[0]))
                .collect();
            let turns = (rises.len() - 1) as f64;
            let hertz = turns * rate / (rises[rises.len() - 1] - rises[0]);
            let off = (hertz / wanted - 1.0).abs();
            println!("note {note} at {rate}: {hertz:.2} Hz, wanted {wanted:.2}");
            assert!(off < 0.01, "{hertz} for {wanted}");
        }
    }
}

#[test]
fn only_the_thump_is_heard_when_asked_and_it_follows_the_low_part() {
    let values = [(HEAR, 1.0), (THUMP, 100.0), (NOTE, 33.0)];
    let low = played(&values, &both(sine(96_000, 60.0, RATE)), RATE).0;
    let high = played(&values, &both(sine(96_000, 4_000.0, RATE)), RATE).0;
    let (low, high) = (&low[48_000..], &high[48_000..]);
    assert!(size_of(low, 55.0, RATE) > 0.1);
    assert!(highest(high) < 0.01, "{}", highest(high));
    assert!(size_of(low, 60.0, RATE) < 0.02);
}

#[test]
fn ring_says_how_long_the_thump_goes_on() {
    let mut sound = hits(0.4, RATE);
    sound.resize(96_000, 0.0);
    let last = |ring: f32| {
        let values = [(HEAR, 1.0), (THUMP, 100.0), (RING, ring)];
        let out = played(&values, &both(sound.clone()), RATE).0;
        out.iter().rposition(|s| s.abs() > 0.005).unwrap()
    };
    assert!(last(800.0) > last(100.0) + 10_000);
}

#[test]
fn snap_makes_hits_sharper_or_softer() {
    let sound = both(hits(2.0, RATE));
    let start = |out: &[f32]| {
        (0..4)
            .map(|hit| energy(&out[hit * 24_000..hit * 24_000 + 480]))
            .sum::<f64>()
    };
    let plain = start(&sound.0);
    let sharper = start(&played(&[(SNAP, 100.0)], &sound, RATE).0);
    let softer = start(&played(&[(SNAP, -100.0)], &sound, RATE).0);
    println!(
        "first 10 ms of each hit: {:+.1} dB and {:+.1} dB",
        db(sharper / plain) / 2.0,
        db(softer / plain) / 2.0
    );
    assert!(sharper > plain * 2.0 && softer < plain / 2.0);
}

#[test]
fn tail_makes_each_hit_ring_longer_or_shorter() {
    let sound = both(hits(2.0, RATE));
    let end = |out: &[f32]| {
        (0..4)
            .map(|hit| energy(&out[hit * 24_000 + 7_200..hit * 24_000 + 16_800]))
            .sum::<f64>()
    };
    let plain = end(&sound.0);
    let longer = end(&played(&[(TAIL, 100.0)], &sound, RATE).0);
    let shorter = end(&played(&[(TAIL, -100.0)], &sound, RATE).0);
    assert!(longer > plain * 2.0 && shorter < plain / 2.0);
}

#[test]
fn snap_and_tail_treat_quiet_and_loud_alike() {
    let loud = both(hits(1.0, RATE));
    let quiet = both(hits(1.0, RATE).iter().map(|s| s * 0.1).collect());
    let values = [(SNAP, 60.0), (TAIL, 60.0), (DRIVE, 0.0), (THUMP, 0.0)];
    let loud = played(&values, &loud, RATE).0;
    let quiet = played(&values, &quiet, RATE).0;
    for (loud, quiet) in loud.iter().zip(&quiet).step_by(97) {
        assert!((loud * 0.1 - quiet).abs() < 0.002, "{loud} {quiet}");
    }
}

#[test]
fn drive_crunch_and_softening_change_what_they_say() {
    let tone = both(sine(48_000, 100.0, RATE));
    for value in [DRIVE, CRUNCH] {
        let frequency = if value == DRIVE { 100.0 } else { 1_000.0 };
        let sound = both(sine(48_000, frequency, RATE));
        let out = played(&[(value, 100.0)], &sound, RATE).0;
        assert!(
            size_of(&out[24_000..], 3.0 * frequency, RATE) > 0.01,
            "{value:?}"
        );
    }
    let high = both(sine(48_000, 12_000.0, RATE));
    let soft = played(&[(SOFTEN, 100.0)], &high, RATE).0;
    assert!(size_of(&soft[24_000..], 12_000.0, RATE) < 0.25);
    let soft = played(&[(SOFTEN, 100.0)], &tone, RATE).0;
    assert!(size_of(&soft[24_000..], 100.0, RATE) > 0.48);
}

#[test]
fn glue_brings_loud_and_quiet_closer() {
    let level = |scale: f32| {
        let sound = both(
            sine(48_000, 200.0, RATE)
                .iter()
                .map(|s| s * scale)
                .collect(),
        );
        size_of(
            &played(&[(GLUE, 1.0)], &sound, RATE).0[24_000..],
            200.0,
            RATE,
        )
    };
    let apart = db(level(1.0) / level(0.1));
    println!("20 dB apart comes out {apart:.1} dB apart");
    assert!(apart < 16.0);
}

#[test]
fn nothing_clicks_while_any_control_moves() {
    let sound = both(sine(96_000, 110.0, RATE));
    let controls = Punch::new().descriptor();
    for parameter in &controls.parameters {
        let [low, high] = [f32::MIN, f32::MAX].map(|v| parameter.limit(v).unwrap());
        let others = [(THUMP, 50.0), (DRIVE, 30.0), (SNAP, 30.0), (TAIL, 30.0)];
        let mut device = Punch::with_values(&others);
        prepare(&mut device, RATE, 256);
        let events: Vec<_> = (1..20)
            .map(|i| set(i * 4_801, parameter.id, if i % 2 == 0 { low } else { high }))
            .collect();
        let out = run(&mut device, &sound, &events, &[256]).0;
        // A tone of 110 Hz, even bent hard, changes gently from one sample to the next.
        let step = out[4_800..]
            .windows(2)
            .fold(0.0_f32, |most, pair| most.max((pair[1] - pair[0]).abs()));
        println!("{}: the biggest step is {step:.4}", parameter.name);
        assert!(step < 0.08, "{}: {step}", parameter.name);
    }
}

#[test]
fn it_says_how_loud_the_thump_is() {
    let mut device = Punch::with_values(&[(THUMP, 100.0)]);
    let readings = device.readings().unwrap();
    readings.watch(true);
    prepare(&mut device, RATE, 256);
    run(&mut device, &both(hits(1.0, RATE)), &[], &[256]);
    assert!(readings.take().level > 0.1);
}

#[test]
fn it_is_not_late_and_rings_as_long_as_it_says() {
    let mut device = Punch::with_values(&[(RING, 500.0)]);
    prepare(&mut device, RATE, 256);
    assert_eq!(device.latency_samples(), 0);
    assert!(matches!(device.tail(), Tail::Samples(samples) if samples >= 24_000));
}

#[test]
fn it_cannot_harm_the_audio_thread() {
    check_safety(|| Box::new(Punch::new()), 2.0);
}
