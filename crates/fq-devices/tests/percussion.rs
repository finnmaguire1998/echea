//! Checks the cymbals and percussion against their limits. To see the measurements:
//!
//! ```bash
//! cargo test --release -p fq-devices --test percussion -- --nocapture
//! ```

#[path = "../../fq-dsp/tests/common/mod.rs"]
mod common;

use common::{N, decibels, spectrum};
use fq_devices::drum::{Drum, DrumKind, Hit, Shape};
use fq_devices::drum_kit::PLACES;
use fq_devices::one_drum::{DRUMS, IDS, OneDrum};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext, Tail,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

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
};

const NEW: [(DrumKind, &str, &str); 6] = [
    (DrumKind::Rim, "Rim", "Metal"),
    (DrumKind::Shaker, "Shaker", "Grains"),
    (DrumKind::Cowbell, "Cowbell", "Apart"),
    (DrumKind::Crash, "Crash", "Metal"),
    (DrumKind::Ride, "Ride", "Bell"),
    (DrumKind::HandDrum, "Hand drum", "Middle"),
];

fn with_own(own: f32) -> Hit {
    Hit {
        shape: Shape { own, ..FULL.shape },
        ..FULL
    }
}

/// The whole sound of a hit.
fn whole(kind: DrumKind, rate: f32, hit: Hit) -> Vec<f32> {
    let mut drum = Drum::new(kind, rate);
    drum.hit(hit);
    let mut sound = vec![0.0; drum.remaining() as usize];
    drum.add_to(&mut sound);
    sound
}

/// The first `N` samples, with silence after the end.
fn start_of(kind: DrumKind, hit: Hit) -> Vec<f32> {
    let mut sound = whole(kind, RATE, hit);
    sound.resize(N, 0.0);
    sound
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

/// How much of the energy is from one frequency to another, from 0 to 1.
fn part_between(sound: &[f32], low: f64, high: f64) -> f64 {
    let levels = spectrum(sound);
    let energy = |levels: &[f64]| levels.iter().map(|l| l * l).sum::<f64>();
    let at = |hertz: f64| (hertz * N as f64 / f64::from(RATE)) as usize;
    energy(&levels[at(low)..at(high).min(levels.len())]) / energy(&levels)
}

/// Seconds until only this much of the energy is left, in dB.
fn falls_by(sound: &[f32], db: f64) -> f64 {
    let all = energy(sound);
    let mut left = all;
    let end = sound.iter().position(|s| {
        left -= f64::from(*s).powi(2);
        left < all * 10_f64.powf(-db / 10.0)
    });
    end.unwrap_or(sound.len()) as f64 / f64::from(RATE)
}

#[test]
fn names_notes_and_ids_are_permanent() {
    for (place, drum) in PLACES.iter().zip(&DRUMS) {
        assert_eq!((place.kind, place.pitch), (drum.kind, drum.pitch));
        assert_eq!(place.name, drum.name);
    }
    let found = DRUMS[PLACES.len()..].iter().map(|d| (d.pitch, d.name));
    assert_eq!(
        found.collect::<Vec<_>>(),
        [
            (37, "Rim"),
            (44, "Shaker"),
            (47, "Cowbell"),
            (49, "Crash"),
            (51, "Ride"),
            (48, "Hand drum")
        ]
    );
    for (i, (kind, name, own)) in NEW.into_iter().enumerate() {
        let id = IDS[PLACES.len() + i];
        assert_eq!(id.0, kind);
        let expected = format!("freequency.{}", name.to_lowercase().replace(' ', "-"));
        assert_eq!(id.1, expected);
        let descriptor = OneDrum::with_id(id.1).unwrap().descriptor();
        assert_eq!(descriptor.name, name);
        assert_eq!(descriptor.parameters.len(), 6);
        assert_eq!(descriptor.parameters[5].name, own);
    }
}

#[test]
fn every_hit_rings_out_to_silence() {
    for rate in [44_100.0, 48_000.0, 192_000.0] {
        for (kind, name, _) in NEW {
            for length in [0.25, 1.0, 4.0] {
                for own in [-1.0, 0.0, 1.0] {
                    let hit = Hit {
                        length,
                        ..with_own(own)
                    };
                    let mut drum = Drum::new(kind, rate);
                    drum.hit(hit);
                    let remaining = drum.remaining() as usize;
                    let mut sound = vec![0.0; remaining + 1_000];
                    drum.add_to(&mut sound);
                    assert_eq!(drum.remaining(), 0);
                    assert!(peak(&sound[remaining..]) == 0.0, "{name}");
                    // It fades, and does not stop short. 60 dB below its loudest.
                    let last = peak(&sound[remaining - remaining / 100..]);
                    assert!(last < 1e-3 * peak(&sound), "{name} {length} {own}: {last}");
                }
            }
        }
    }
}

/// The loudest sample. Every drum is at its loudest well within the time that this listens.
fn loudest(kind: DrumKind, rate: f32, hit: Hit) -> f64 {
    let mut drum = Drum::new(kind, rate);
    drum.hit(hit);
    let frames = drum.remaining().min((0.3 * rate) as u64);
    let mut sound = vec![0.0; frames as usize];
    drum.add_to(&mut sound);
    f64::from(peak(&sound))
}

/// Compares each drum with a kick that has the same dials, in every combination of these. The
/// kick's own dial stays in the middle.
fn compare_with_the_kick(rate: f32, pitches: &[f32], lengths: &[f32]) {
    const ENDS: [f32; 3] = [-1.0, 0.0, 1.0];
    let hits = pitches.iter().flat_map(|semitones| {
        lengths.iter().flat_map(move |length| {
            (0..27).map(move |i| Hit {
                semitones: *semitones,
                length: *length,
                shape: Shape {
                    attack: ENDS[i % 3],
                    tone: ENDS[i / 3 % 3],
                    dirt: [0.0, 0.5, 1.0][i / 9],
                    own: 0.0,
                },
                ..FULL
            })
        })
    });
    let hits: Vec<_> = hits
        .map(|hit| (hit, loudest(DrumKind::Kick, rate, hit)))
        .collect();
    std::thread::scope(|scope| {
        for (kind, name, _) in NEW {
            let hits = &hits;
            scope.spawn(move || {
                let mut closest = (f64::MIN, FULL);
                for (hit, kick) in hits {
                    for own in ENDS {
                        let shape = Shape { own, ..hit.shape };
                        let hit = Hit { shape, ..*hit };
                        let over = decibels(loudest(kind, rate, hit) / kick);
                        if over > closest.0 {
                            closest = (over, hit);
                        }
                    }
                }
                let (over, hit) = closest;
                println!("{name} at {rate} Hz: {over:+.2} dB from the kick at most, with {hit:?}");
                assert!(over <= 0.0, "{name} at {rate} Hz: {over:+.2} dB, {hit:?}");
            });
        }
    });
}

#[test]
fn none_is_louder_than_the_kick() {
    compare_with_the_kick(RATE, &[0.0], &[1.0]);
    for (kind, name, _) in NEW {
        for own in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let found = loudest(kind, RATE, with_own(own));
            println!("{name} at {own}: peak {:.1} dBFS", decibels(found));
            assert!(found > 0.05, "{name} at {own}");
        }
    }
}

#[test]
fn none_is_louder_than_the_kick_at_any_pitch_or_length() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        compare_with_the_kick(rate, &[-12.0, 0.0, 12.0], &[0.25, 1.0, 4.0]);
    }
}

/// Counted until the sound has lost 40 dB, which is about when it can no longer be heard in
/// a song, and not until its very end.
#[test]
fn the_longest_crash_lasts_four_seconds() {
    for own in [-1.0, 0.0, 1.0] {
        let hit = Hit {
            length: 4.0,
            ..with_own(own)
        };
        let seconds = falls_by(&whole(DrumKind::Crash, RATE, hit), 40.0);
        println!("The longest crash at {own}: {seconds:.1} s");
        assert!(seconds >= 4.0);
    }
}

#[test]
fn each_own_control_does_what_it_says() {
    let ends = |kind| [-1.0, 1.0].map(|own| start_of(kind, with_own(own)));
    let high = |sound: &[f32], from| part_between(sound, from, 24_000.0);

    let [wood, metal] = ends(DrumKind::Rim);
    assert!(high(&metal, 2_500.0) > 3.0 * high(&wood, 2_500.0));
    assert!(falls_by(&metal, 30.0) > 2.0 * falls_by(&wood, 30.0));

    let [tick, rattle] = ends(DrumKind::Shaker);
    assert!(falls_by(&tick, 30.0) < 0.05, "{}", falls_by(&tick, 30.0));
    assert!(falls_by(&rattle, 30.0) > 0.2);

    // The two tones are 1.15 and 1.85 times apart.
    let [close, apart] = ends(DrumKind::Cowbell);
    let wide = |sound: &[f32]| part_between(sound, 450.0, 560.0);
    assert!(wide(&apart) > 0.2 && wide(&close) < 0.1);

    let [wash, metallic] = ends(DrumKind::Crash);
    assert!(high(&wash, 7_000.0) > 2.0 * high(&metallic, 7_000.0));

    let [plain, bell] = ends(DrumKind::Ride);
    let in_bell = |sound: &[f32]| part_between(sound, 790.0, 830.0);
    assert!(in_bell(&bell) > 5.0 * in_bell(&plain));

    let [edge, middle] = ends(DrumKind::HandDrum);
    let low = |sound: &[f32]| part_between(sound, 0.0, 260.0);
    assert!(low(&middle) > 0.8 && low(&edge) < 0.5);
}

/// Every control at an end or in the middle.
#[test]
fn every_corner_stays_in_range() {
    for rate in [44_100.0, 48_000.0, 192_000.0] {
        for (kind, name, _) in NEW {
            for corner in 0..3_i32.pow(5) {
                let at = |digit| (corner / 3_i32.pow(digit) % 3 - 1) as f32;
                let hit = Hit {
                    semitones: 12.0 * at(4),
                    shape: Shape {
                        attack: at(0),
                        tone: at(1),
                        dirt: (at(2) + 1.0) / 2.0,
                        own: at(3),
                    },
                    ..FULL
                };
                let mut drum = Drum::new(kind, rate);
                drum.hit(hit);
                let mut sound = vec![0.0; 4_800];
                drum.add_to(&mut sound);
                let found = peak(&sound);
                assert!(sound.iter().all(|s| s.is_finite()), "{name} {hit:?}");
                assert!((0.001..2.0).contains(&found), "{name} {hit:?}: {found}");
            }
        }
    }
}

#[test]
fn the_controls_do_not_change_the_loudness_much() {
    for (kind, name, _) in NEW {
        let plain = whole(kind, RATE, FULL);
        let shapes = [
            (-1.0, 0.0, 0.0),
            (1.0, 0.0, 0.0),
            (0.0, -1.0, 0.0),
            (0.0, 1.0, 0.0),
            (0.0, 0.0, 1.0),
        ];
        for (attack, tone, dirt) in shapes {
            let shape = Shape {
                attack,
                tone,
                dirt,
                own: 0.0,
            };
            let sound = whole(kind, RATE, Hit { shape, ..FULL });
            let louder = decibels(f64::from(peak(&sound) / peak(&plain)));
            let power = 10.0 * (energy(&sound) / energy(&plain)).log10();
            println!("{name} {shape:?}: peak {louder:+.1} dB, energy {power:+.1} dB");
            assert!(sound != plain, "{name} {shape:?} changes nothing");
            assert!(louder <= 9.5 && power.abs() <= 12.0, "{name} {shape:?}");
        }
    }
}

#[test]
fn the_sample_rate_hardly_changes_the_loudness() {
    for (kind, name, _) in NEW {
        let power = |rate: f32| {
            // Short noise is louder or quieter by chance, so listen to a rattle with many
            // grains.
            let own = f32::from(u8::from(kind == DrumKind::Shaker));
            let sound = whole(kind, rate, with_own(own));
            10.0 * (energy(&sound) / f64::from(rate)).log10()
        };
        let usual = power(48_000.0);
        for rate in [44_100.0, 96_000.0, 192_000.0] {
            let off = power(rate) - usual;
            println!("{name} at {rate}: {off:+.2} dB");
            assert!(off.abs() < 1.5, "{name} at {rate}: {off}");
        }
    }
}

fn play(device: &mut OneDrum, frames: usize, block: usize, hits: &[usize]) -> Vec<f32> {
    device.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: block,
    });
    let (mut sound, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    let blocks = sound.chunks_mut(block).zip(right.chunks_mut(block));
    for (i, (left, right)) in blocks.enumerate() {
        let from = i * block;
        let due = hits
            .iter()
            .filter(|hit| (from..from + left.len()).contains(hit));
        let due: Vec<_> = due
            .map(|hit| TimedEvent {
                frame: hit - from,
                event: DeviceEvent::NoteOn {
                    key: NoteKey(0),
                    pitch: 60,
                    velocity: 100,
                },
            })
            .collect();
        device.process(ProcessContext {
            inputs: &[],
            output: StereoMut { left, right },
            events: &due,
            sent: &mut EventBuffer::new(1),
            transport: Transport {
                playing: false,
                bpm: 120.0,
                position: 0.0,
            },
        });
    }
    sound
}

#[test]
fn the_block_size_and_earlier_hits_change_nothing() {
    for (kind, name, _) in NEW {
        // The second comes while the first rings, and the last long after both.
        let hits = [0, 3_001, 190_000];
        let sound = play(&mut OneDrum::new(kind), 200_000, 256, &hits);
        for block in [1, 7, 1_000] {
            let again = play(&mut OneDrum::new(kind), 200_000, block, &hits);
            assert!(sound == again, "{name} in blocks of {block}");
        }
        assert!(sound[..3_000] == sound[190_000..193_000], "{name}");
    }
}

#[test]
fn the_tail_covers_the_longest_hit() {
    for (kind, name, _) in NEW {
        let mut drum = OneDrum::new(kind);
        let usual = play(&mut drum, 1_000, 1_000, &[0]);
        assert!(peak(&usual) > 0.0);
        let Tail::Samples(tail) = drum.tail() else {
            panic!("{name} never ends");
        };
        let lasts = whole(kind, RATE, FULL).len() as u64;
        assert!(tail >= lasts - 1_000, "{name}: {tail} and {lasts}");
        let set = |id, value| TimedEvent {
            frame: 0,
            event: DeviceEvent::SetParameter {
                id: ParameterId(id),
                value,
            },
        };
        drum.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut [],
                right: &mut [],
            },
            events: &[set(2, 400.0), set(6, 100.0)],
            sent: &mut EventBuffer::new(1),
            transport: Transport {
                playing: false,
                bpm: 120.0,
                position: 0.0,
            },
        });
        let Tail::Samples(tail) = drum.tail() else {
            panic!("{name} never ends");
        };
        let hit = Hit {
            length: 4.0,
            ..with_own(1.0)
        };
        assert_eq!(tail, whole(kind, RATE, hit).len() as u64, "{name}");
    }
}
