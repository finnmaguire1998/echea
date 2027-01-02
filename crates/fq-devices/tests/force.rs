//! Checks Force, which makes softer hits of a drum darker and rounder. To see the
//! measurements:
//!
//! ```bash
//! cargo test --release -p fq-devices --test force -- --nocapture
//! ```

use fq_devices::drum::{Drum, DrumKind, Hit, Shape};
use fq_devices::drum_kit::DrumKit;
use fq_devices::one_drum::{IDS, OneDrum};
use fq_dsp::filter::{Filter, FilterMode};
use fq_engine::device::{Device, ParameterKind};

const RATE: f32 = 48_000.0;

const FULL: Hit = Hit {
    velocity: 127,
    level_db: 0.0,
    semitones: 0.0,
    length: 1.0,
    shape: Shape {
        attack: 0.0,
        tone: 0.0,
        dirt: 0.0,
        own: 0.0,
    },
    force: 0.0,
};

/// Shapes that change the parts Force works with.
const SHAPES: [Shape; 3] = [
    FULL.shape,
    Shape {
        attack: 1.0,
        tone: 1.0,
        dirt: 1.0,
        own: 1.0,
    },
    Shape {
        attack: -1.0,
        tone: -1.0,
        dirt: 0.0,
        own: -1.0,
    },
];

fn whole(kind: DrumKind, hit: Hit) -> Vec<f32> {
    let mut drum = Drum::new(kind, RATE);
    drum.hit(hit);
    let mut sound = vec![0.0; drum.remaining() as usize];
    drum.add_to(&mut sound);
    sound
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

/// How much of the sound's energy is above 2 kHz, from 0 to 1.
fn bright(sound: &[f32]) -> f64 {
    let mut filters: [Filter; 4] = std::array::from_fn(|_| {
        let mut filter = Filter::new(RATE);
        filter.set_mode(FilterMode::HighPass);
        filter.set(2_000.0, 0.707);
        filter
    });
    let above: Vec<_> = sound
        .iter()
        .map(|s| filters.iter_mut().fold(*s, |s, f| f.process(s)))
        .collect();
    energy(&above) / energy(sound)
}

#[test]
fn full_force_of_a_hit_keeps_todays_sound() {
    for (kind, _) in IDS {
        for shape in SHAPES {
            let today = whole(kind, Hit { shape, ..FULL });
            for force in [0.5, 1.0] {
                let sound = whole(
                    kind,
                    Hit {
                        shape,
                        force,
                        ..FULL
                    },
                );
                assert!(sound == today, "{kind:?} {shape:?} {force}");
            }
        }
    }
}

#[test]
fn a_soft_hit_changes_only_when_force_is_up() {
    for (kind, _) in IDS {
        let soft = Hit {
            velocity: 40,
            ..FULL
        };
        let today = whole(kind, soft);
        assert!(whole(kind, Hit { force: 0.5, ..soft }) != today, "{kind:?}");
        // Bad values count as none, and too much as all.
        for force in [-1.0, f32::NAN, f32::INFINITY] {
            assert!(
                whole(kind, Hit { force, ..soft }) == today,
                "{kind:?} {force}"
            );
        }
        assert!(whole(kind, Hit { force: 7.0, ..soft }) == whole(kind, Hit { force: 1.0, ..soft }));
    }
}

#[test]
fn every_step_of_loudness_is_brighter() {
    for (kind, _) in IDS {
        let shares: Vec<_> = (1..=127)
            .map(|velocity| {
                bright(&whole(
                    kind,
                    Hit {
                        velocity,
                        force: 1.0,
                        ..FULL
                    },
                ))
            })
            .collect();
        for (i, pair) in shares.windows(2).enumerate() {
            assert!(pair[1] > pair[0], "{kind:?} at {}: {pair:?}", i + 2);
        }
        println!(
            "{kind:?}: above 2 kHz {:.4} to {:.4}",
            shares[0], shares[126]
        );
        // The softest hits are clearly duller: at most four fifths as much is above 2 kHz. Hats
        // and the shaker are nearly all above that, so the share says less about them.
        if !matches!(
            kind,
            DrumKind::ClosedHat | DrumKind::OpenHat | DrumKind::Shaker
        ) {
            assert!(shares[0] < 0.8 * shares[126], "{kind:?}");
        }
    }
}

#[test]
fn no_hit_is_louder_than_without_force() {
    for (kind, _) in IDS {
        for shape in SHAPES {
            for velocity in 1..=127 {
                let today = whole(
                    kind,
                    Hit {
                        shape,
                        velocity,
                        ..FULL
                    },
                );
                for force in [0.5, 1.0] {
                    let sound = whole(
                        kind,
                        Hit {
                            shape,
                            velocity,
                            force,
                            ..FULL
                        },
                    );
                    assert!(
                        peak(&sound) <= peak(&today),
                        "{kind:?} {velocity} {force} peak"
                    );
                    assert!(
                        energy(&sound) <= energy(&today),
                        "{kind:?} {velocity} {force} energy"
                    );
                }
            }
        }
    }
}

#[test]
fn a_soft_hit_starts_softer() {
    // The first 5 ms, as a share of the whole.
    let start = |sound: &[f32]| energy(&sound[..240]) / energy(sound);
    for (kind, _) in IDS {
        let soft = Hit {
            velocity: 1,
            ..FULL
        };
        let today = whole(kind, soft);
        let sound = whole(kind, Hit { force: 1.0, ..soft });
        assert!(start(&sound) < start(&today), "{kind:?}");
    }
}

#[test]
fn only_a_drum_on_a_pad_has_the_dial() {
    for (_, id) in IDS {
        let descriptor = OneDrum::with_id(id).unwrap().descriptor();
        let force = descriptor.parameters.last().unwrap();
        assert_eq!((force.id.0, &*force.name), (7, "Force"), "{id}");
        assert_eq!(
            force.help.as_deref(),
            Some("How much harder hits change the tone.")
        );
        assert!(force.main);
        let ParameterKind::Number {
            min,
            max,
            default,
            ref unit,
            ..
        } = force.kind
        else {
            panic!("a dial");
        };
        assert_eq!((min, max, default, &**unit), (0.0, 100.0, 0.0, "%"));
    }
    let kit = DrumKit::new().descriptor();
    assert!(kit.parameters.iter().all(|p| p.name != "Force"));
}
