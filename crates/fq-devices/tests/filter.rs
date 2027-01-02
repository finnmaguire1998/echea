//! Checks that Filter takes away the right part of a sound, never clicks, and cannot harm the
//! audio thread.

mod common;

use std::f64::consts::PI;

use common::{RATE, RATES, check_safety, db, noise, prepare, run, set, sine, size_of};
use fq_devices::filter::{CUTOFF, Filter, ID, RESONANCE, TYPE, response};
use fq_dsp::filter::{Filter as Plain, FilterMode};
use fq_dsp::live_spectrum::LiveSpectrum;
use fq_engine::device::{Curve, Device, DeviceKind, ParameterId, ParameterKind, Tail};

const HIGHS: f32 = 0.0;
const LOWS: f32 = 1.0;
const MIDDLE: f32 = 2.0;

/// How much louder this frequency comes out once it has settled, in dB.
fn level_after(filter: &mut Filter, hertz: f64, rate: f64) -> f64 {
    prepare(filter, rate, 256);
    let Tail::Samples(tail) = filter.tail() else {
        panic!("it rings for ever")
    };
    // By then, the ringing is 120 dB quieter.
    let settled = 2 * tail as usize;
    // This holds a whole number of turns of every frequency here.
    let tone = sine(settled + rate as usize / 10, hertz, rate);
    let out = run(filter, &(tone.clone(), tone), &[], &[256]);
    assert_eq!(out.0, out.1);
    // Counting from here only turns the sine, and leaves its size.
    db(size_of(&out.0[settled..], hertz, rate) / 0.5)
}

#[test]
fn each_type_keeps_its_part_of_the_sound() {
    for (kind, hertz, expected) in [
        (HIGHS, 100.0, 0.0),
        (HIGHS, 1_000.0, -3.01),
        (HIGHS, 4_000.0, -24.48),
        (LOWS, 250.0, -24.12),
        (LOWS, 1_000.0, -3.01),
        (LOWS, 4_000.0, -0.02),
        (MIDDLE, 250.0, -9.06),
        (MIDDLE, 1_000.0, 0.0),
    ] {
        let mut filter = Filter::with_values(&[(TYPE, kind), (CUTOFF, 1_000.0)]);
        let level = level_after(&mut filter, hertz, RATE);
        assert!((level - expected).abs() < 0.1, "{kind} at {hertz}: {level}");
    }
}

/// The picture on the Sound tab is drawn from this.
#[test]
fn the_worked_out_response_is_what_is_played() {
    let mut settings = 0;
    for kind in [HIGHS, LOWS, MIDDLE] {
        for (cutoff, resonance) in [
            (40.0, 0.0),
            (150.0, 24.0),
            (500.0, 6.0),
            (1_000.0, 12.0),
            (2_500.0, 3.0),
            (6_000.0, 18.0),
            (16_000.0, 9.0),
        ] {
            settings += 1;
            let values = [(TYPE, kind), (CUTOFF, cutoff), (RESONANCE, resonance)];
            let worked_out = response(kind, cutoff, resonance, RATE as f32);
            for hertz in [cutoff / 4.0, cutoff, cutoff * 2.0] {
                // A whole number of turns must fit in a tenth of a second.
                let hertz = (hertz / 10.0).round().clamp(2.0, 2_000.0) * 10.0;
                let found = worked_out(hertz);
                // Below this, the picture ends.
                if found > -45.0 {
                    let mut filter = Filter::with_values(&values);
                    let played = level_after(&mut filter, hertz.into(), RATE);
                    assert!(
                        (f64::from(found) - played).abs() < 0.5,
                        "{values:?} at {hertz}: {found} and {played}"
                    );
                }
            }
        }
    }
    assert!(settings >= 20);
}

#[test]
fn the_level_is_right_at_every_sample_rate() {
    for rate in RATES {
        for kind in [HIGHS, LOWS, MIDDLE] {
            for cutoff in [50.0, 1_000.0, 12_000.0] {
                for resonance in [0.0_f64, 12.0, 24.0] {
                    let mut filter = Filter::with_values(&[
                        (TYPE, kind),
                        (CUTOFF, cutoff as f32),
                        (RESONANCE, resonance as f32),
                    ]);
                    let q = 0.707 * 10_f64.powf(resonance / 20.0);
                    for hertz in [40.0, 1_000.0, 9_000.0] {
                        let w = (PI * hertz / rate).tan() / (PI * cutoff / rate).tan();
                        let low = 1.0 / (1.0 - w * w).hypot(w / q);
                        let expected = db(match kind {
                            HIGHS => low,
                            LOWS => low * w * w,
                            _ => low * w / q,
                        });
                        // Quieter than this, rounding is as loud as the sound.
                        if expected > -90.0 {
                            let level = level_after(&mut filter, hertz, rate);
                            assert!(
                                (level - expected).abs() < 0.1,
                                "{kind} {cutoff} {resonance} {hertz} {rate}: {level} {expected}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn resonance_is_louder_by_what_it_says() {
    for kind in [HIGHS, LOWS] {
        let level = |resonance| {
            let mut filter = Filter::with_values(&[(TYPE, kind), (RESONANCE, resonance)]);
            level_after(&mut filter, 1_000.0, RATE)
        };
        let flat = level(0.0);
        for resonance in [12.0, 24.0] {
            let more = level(resonance) - flat;
            assert!((more - f64::from(resonance)).abs() < 0.1, "{more}");
        }
    }
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Filter::new().descriptor();
    assert_eq!(ID, "freequency.filter");
    assert_eq!(descriptor.id, ID);
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.main && p.group == "Filter" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Type", [0.0, 2.0], 0.0),
        (2, "Cutoff", [20.0, 20_000.0], 1_000.0),
        (3, "Resonance", [0.0, 24.0], 0.0),
    ];
    assert_eq!(found, expected);
    // Songs store a Type as its place in this list.
    let ParameterKind::Choice { names, .. } = &descriptor.parameters[0].kind else {
        panic!("Type is not a choice");
    };
    assert_eq!(*names, ["Cut highs", "Cut lows", "Keep middle"]);
    let units = descriptor.parameters.iter().filter_map(|p| match &p.kind {
        ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
        _ => None,
    });
    let expected = [("Hz", Curve::Exponential), ("dB", Curve::Linear)];
    assert_eq!(units.collect::<Vec<_>>(), expected);
}

/// Follows a filter whose cutoff and `q` are worked out here for every sample.
#[test]
fn cutoff_glides_by_octave() {
    let sound = (noise(5_000, 1), noise(5_000, 2));
    let mut filter = Filter::with_values(&[(CUTOFF, 200.0)]);
    prepare(&mut filter, RATE, 256);
    let events = [set(1_000, CUTOFF, 20_000.0), set(1_000, RESONANCE, 12.0)];
    let out = run(&mut filter, &sound, &events, &[256]);

    let mut plain = Plain::new(RATE as f32);
    for (i, (input, out)) in sound.0.iter().zip(&out.0).enumerate() {
        // From 0 to 1 in 20 ms. Halfway, the cutoff is 2 kHz and not 10.1 kHz.
        let part = (i as f32 - 999.0).clamp(0.0, 960.0) / 960.0;
        let q = 0.707 * 10_f32.powf(12.0 * part / 20.0);
        plain.set(200.0 * 100_f32.powf(part), q);
        let expected = plain.process(*input);
        assert!((out - expected).abs() < 1e-4, "{i}: {out} {expected}");
    }
}

/// The types share one memory, so a change is a plain fade between filters that never change.
#[test]
fn changing_the_type_fades() {
    let sound = (noise(8_000, 1), noise(8_000, 2));
    let mut filter = Filter::new();
    prepare(&mut filter, RATE, 256);
    // The third arrives during the fade to the second, and has to wait for it.
    let events = [
        set(1_000, TYPE, LOWS),
        set(1_500, TYPE, HIGHS),
        set(1_600, TYPE, MIDDLE),
    ];
    let out = run(&mut filter, &sound, &events, &[256]);
    let [highs, lows, middle] = [
        FilterMode::LowPass,
        FilterMode::HighPass,
        FilterMode::BandPass,
    ]
    .map(|mode| {
        let mut plain = Plain::new(RATE as f32);
        plain.set_mode(mode);
        let sound = sound.1.iter().map(|sample| plain.process(*sample));
        sound.collect::<Vec<_>>()
    });
    for (i, out) in out.1.iter().enumerate() {
        let part = |start: usize| ((i + 1).saturating_sub(start).min(960)) as f32 / 960.0;
        let first = highs[i] + (lows[i] - highs[i]) * part(1_000);
        let expected = first + (middle[i] - first) * part(1_960);
        assert!((out - expected).abs() < 1e-6, "{i}: {out} {expected}");
    }
}

#[test]
fn a_steady_sound_stays_steady() {
    let sound = (vec![0.5; 100_000], vec![0.5; 100_000]);
    let mut filter = Filter::new();
    prepare(&mut filter, RATE, 256);
    let mut events = Vec::new();
    for (i, cutoff) in [20.0, 20_000.0, 20.0, 700.0, 20_000.0]
        .into_iter()
        .enumerate()
    {
        events.push(set(10_000 + i * 3_000, CUTOFF, cutoff));
        events.push(set(10_500 + i * 3_000, RESONANCE, 24.0 * (i % 2) as f32));
    }
    let out = run(&mut filter, &sound, &events, &[256]);
    assert!(
        out.0[9_000..]
            .iter()
            .all(|sample| (sample - 0.5).abs() < 1e-5)
    );
}

#[test]
fn it_says_how_long_it_rings() {
    let tail = |values: &[(ParameterId, f32)]| {
        let mut filter = Filter::with_values(values);
        prepare(&mut filter, RATE, 256);
        assert_eq!(filter.latency_samples(), 0);
        let mut click = vec![0.0; 100_000];
        click[0] = 1.0;
        let out = run(&mut filter, &(click.clone(), click), &[], &[256]).0;
        let Tail::Samples(tail) = filter.tail() else {
            panic!("it rings for ever")
        };
        let most = |part: &[f32]| part.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
        // It fades by 60 dB. But the first peak of the dullest ringing is already 10 dB
        // below where the fading starts, so 50 dB is left of that.
        assert!(most(&out[tail as usize..]) < 3.5e-3 * most(&out), "{tail}");
        tail
    };
    let longest = tail(&[(CUTOFF, 20.0), (RESONANCE, 24.0)]);
    assert!((50_000..60_000).contains(&longest), "{longest}");
    assert!(tail(&[]) < 100);
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Filter::new()), 1.3);
}

/// For the picture of its sound.
#[test]
fn someone_who_watches_gets_the_sound_before_and_after() {
    let sound = (noise(20_000, 5), noise(20_000, 6));
    let events = [set(7_003, CUTOFF, 400.0), set(9_000, RESONANCE, 12.0)];
    const LAST: usize = 16_384;
    let play = |watched: bool| {
        let mut filter = Filter::new();
        let scope = filter.scope().unwrap();
        scope.watch(watched);
        prepare(&mut filter, RATE, 1_000);
        let out = run(&mut filter, &sound, &events, &[256, 1, 1_000, 63]);
        let (mut before, mut after) = (vec![0.0; LAST], vec![0.0; LAST]);
        let heard = scope.read(&mut before, &mut after);
        (out, before, after, heard)
    };
    let middle = |(left, right): &(Vec<f32>, Vec<f32>)| -> Vec<f32> {
        let both = left.iter().zip(right);
        both.map(|(left, right)| 0.5 * (left + right)).collect()
    };
    let (out, before, after, heard) = play(true);
    assert_eq!(heard, 20_000);
    // The copy for the picture is exact to 1 part in 4,096.
    let is_copy = |copy: &[f32], real: &[f32]| {
        let mut both = copy.iter().zip(real);
        both.all(|(copy, real)| (copy - real).abs() <= real.abs() / 4_096.0)
    };
    assert!(is_copy(&before, &middle(&sound)[20_000 - LAST..]));
    assert!(is_copy(&after, &middle(&out)[20_000 - LAST..]));
    // Watching changes no sample, and nothing is sent while nobody does.
    let unwatched = play(false);
    assert!(unwatched.0 == out);
    assert_eq!(unwatched.3, 0);
}

/// Its picture must not show that it takes something away when it does not.
#[test]
fn fully_open_the_two_sounds_look_the_same() {
    for rate in RATES {
        let mut filter = Filter::with_values(&[(CUTOFF, 20_000.0), (RESONANCE, 0.0)]);
        let scope = filter.scope().unwrap();
        scope.watch(true);
        prepare(&mut filter, rate, 256);
        run(
            &mut filter,
            &(noise(20_000, 7), noise(20_000, 8)),
            &[],
            &[256],
        );
        let mut spectrum = LiveSpectrum::new(4_096);
        let (mut before, mut after) = ([0.0; 4_096], [0.0; 4_096]);
        scope.read(&mut before, &mut after);
        spectrum.measure([&before, &after]);
        // A quarter of an octave wide each.
        for place in 0..=30 {
            let low = 50.0 * (place as f32 / 4.0).exp2();
            let [before, after] = spectrum.between(low, low * 0.25_f32.exp2(), rate as f32);
            assert!((before - after).abs() < 1.0, "{low} Hz: {before}, {after}");
        }
    }
}

#[test]
fn it_is_safe_while_someone_watches() {
    let make = || {
        let filter = Filter::new();
        filter.scope().unwrap().watch(true);
        Box::new(filter) as Box<dyn Device>
    };
    check_safety(make, 1.3);
}
