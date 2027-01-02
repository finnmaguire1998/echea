//! The ready-made settings of the effects.

// Only some of what the tests of the effects share is needed here.
#[allow(dead_code)]
mod common;

use std::thread;

use common::{RATE, noise, prepare, run, sine};
use fq_devices::effect_presets::{EffectPreset, effect_presets};
use fq_devices::{
    chop, cloud, compressor, create, crush, drive, echo, equaliser, filter, halo, limiter, punch,
    reverb, shift, smear, soften_s, tone, utility,
};

const EFFECTS: [&str; 16] = [
    echo::ID,
    filter::ID,
    utility::ID,
    tone::ID,
    equaliser::ID,
    reverb::ID,
    crush::ID,
    drive::ID,
    compressor::ID,
    soften_s::ID,
    cloud::ID,
    halo::ID,
    smear::ID,
    limiter::ID,
    punch::ID,
    shift::ID,
];

#[test]
fn every_effect_has_five_or_six_and_the_first_is_how_it_starts() {
    for kind in EFFECTS {
        let presets = effect_presets(kind);
        // The designs of Cloud, Halo and Smear name exactly four. Soften S does one thing and a
        // limiter has less to set, so they need fewer.
        let many = match kind {
            cloud::ID | halo::ID | smear::ID => 4..=4,
            limiter::ID => 3..=3,
            soften_s::ID => 3..=6,
            _ => 5..=6,
        };
        assert!(many.contains(&presets.len()), "{kind}");
        assert!(presets[0].values.is_empty(), "{kind}");
        for (i, preset) in presets.iter().enumerate() {
            assert!(!preset.name.is_empty());
            for other in &presets[i + 1..] {
                assert_ne!(preset.id, other.id, "{kind}");
                assert_ne!(preset.name, other.name, "{kind}");
                assert_ne!(preset.values, other.values, "{kind}: {}", preset.name);
            }
        }
    }
}

#[test]
fn every_value_is_one_that_its_control_allows_and_is_not_the_default() {
    for kind in EFFECTS {
        let parameters = create(kind).unwrap().descriptor().parameters.clone();
        for preset in effect_presets(kind) {
            for (place, (id, value)) in preset.values.iter().enumerate() {
                let what = format!("{kind}: {}: {id:?}", preset.name);
                let parameter = parameters.iter().find(|p| p.id == *id).expect(&what);
                assert_eq!(parameter.limit(*value), Some(*value), "{what}");
                assert_ne!(parameter.default_value(), *value, "{what}");
                let later = &preset.values[place + 1..];
                assert!(later.iter().all(|(other, _)| other != id), "{what}");
            }
        }
    }
}

#[test]
fn nothing_else_has_settings() {
    for kind in [
        fq_devices::synth::ID,
        fq_devices::drum_kit::ID,
        "",
        "unknown",
    ] {
        assert!(effect_presets(kind).is_empty(), "{kind}");
    }
}

/// Half of full level: noise, and steady notes from low to high.
fn material() -> Vec<Vec<f32>> {
    let frames = 4 * RATE as usize;
    let mut all = vec![noise(frames, 7).iter().map(|s| s * 0.5).collect()];
    for hertz in [
        40.0, 80.0, 150.0, 350.0, 600.0, 1_000.0, 1_500.0, 2_500.0, 5_000.0, 10_000.0,
    ] {
        all.push(sine(frames, hertz, RATE));
    }
    all
}

/// The highest that this setting reaches with any of the material.
fn highest(kind: &str, preset: &EffectPreset, material: &[Vec<f32>]) -> f32 {
    let mut highest = 0.0_f32;
    for sound in material {
        let mut device = create(kind).unwrap();
        prepare(&mut *device, RATE, 256);
        let events: Vec<_> = (preset.values.iter())
            .map(|(id, value)| common::set(0, *id, *value))
            .collect();
        // The other side is different, so that Width has something to widen.
        let other = sound.iter().rev().copied().collect();
        let out = run(&mut *device, &(sound.clone(), other), &events, &[256]);
        for sample in out.0.iter().chain(&out.1) {
            highest = highest.max(sample.abs());
        }
    }
    highest
}

#[test]
fn every_setting_keeps_the_sound_under_full_level() {
    let material = material();
    thread::scope(|scope| {
        for kind in EFFECTS {
            for preset in effect_presets(kind) {
                let material = &material;
                scope.spawn(move || {
                    let highest = highest(kind, preset, material);
                    println!("{kind} {}: {highest:.3}", preset.name);
                    assert!(highest < 1.0, "{kind} {}: {highest:.3}", preset.name);
                });
            }
        }
    });
}

#[test]
fn chop_has_about_fifteen_patterns_of_our_own() {
    let patterns = effect_presets(chop::ID);
    assert_eq!(patterns.len(), 16);
    assert!(patterns[0].values.is_empty());
    let device = create(chop::ID).unwrap().descriptor();
    for (i, pattern) in patterns.iter().enumerate() {
        for (id, value) in pattern.values {
            let control = device.parameters.iter().find(|p| p.id == *id).unwrap();
            assert_eq!(control.limit(*value), Some(*value), "{}", pattern.name);
            assert_ne!(*value, control.default_value(), "{}", pattern.name);
        }
        for other in &patterns[i + 1..] {
            assert_ne!(pattern.id, other.id);
            assert_ne!(pattern.name, other.name);
            assert_ne!(pattern.values, other.values, "{}", pattern.name);
        }
    }
}
