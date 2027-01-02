//! Checks that each drum on its own sounds as it does in the drum kit.

use fq_devices::drum::DrumKind;
use fq_devices::drum_kit::{DrumKit, PLACES};
use fq_devices::one_drum::{IDS, OneDrum};
use fq_engine::device::{
    Device, DeviceEvent, DeviceKind, EventBuffer, NoteKey, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const FRAMES: usize = 30_000;

fn on(frame: usize, pitch: u8, velocity: u8) -> TimedEvent {
    let event = DeviceEvent::NoteOn {
        key: NoteKey(frame as u32),
        pitch,
        velocity,
    };
    TimedEvent { frame, event }
}

fn set(frame: usize, id: u32, value: f32) -> TimedEvent {
    let id = ParameterId(id);
    let event = DeviceEvent::SetParameter { id, value };
    TimedEvent { frame, event }
}

fn play(device: &mut dyn Device, events: &[TimedEvent], block: usize) -> Vec<f32> {
    device.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: block,
    });
    let (mut sound, mut right) = (vec![9.0; FRAMES], vec![9.0; FRAMES]);
    let blocks = sound.chunks_mut(block).zip(right.chunks_mut(block));
    for (i, (left, right)) in blocks.enumerate() {
        let from = i * block;
        let due = (events.iter()).filter(|e| (from..from + left.len()).contains(&e.frame));
        let due: Vec<_> = due
            .map(|e| TimedEvent {
                frame: e.frame - from,
                ..*e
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
    assert!(sound == right);
    sound
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

#[test]
fn each_drum_gives_the_same_samples_as_in_the_kit() {
    // From the first control, which is Pitch: the usual sound, and then some others.
    let settings: [&[(u32, f32)]; 4] = [
        &[],
        &[(1, 5.0), (2, 60.0)],
        &[(3, 40.0), (4, -70.0), (6, -50.0)],
        &[(1, -7.5), (5, 35.0), (6, 45.0)],
    ];
    for (i, place) in PLACES.iter().enumerate() {
        for settings in settings {
            let events = |pitch, first_id: u32| {
                let mut events: Vec<_> = (settings.iter())
                    .map(|(id, value)| set(0, first_id + id, *value))
                    .collect();
                // The third hit comes while the second still sounds.
                events.extend([
                    on(5, pitch, 100),
                    on(9_001, pitch, 60),
                    on(9_500, pitch, 127),
                ]);
                events
            };
            let kit = play(
                &mut DrumKit::new(),
                &events(place.pitch, 10 * (i as u32 + 1)),
                256,
            );
            assert!((0.05..1.0).contains(&peak(&kit)), "{}", peak(&kit));
            // Any note plays it.
            for (pitch, block) in [(place.pitch, 256), (0, 7), (127, 1_000)] {
                let drum = play(&mut OneDrum::new(place.kind), &events(pitch, 0), block);
                assert!(drum == kit, "{} {settings:?} at {block}", place.name);
            }
        }
    }
}

#[test]
fn each_drum_describes_its_own_controls() {
    let kit = DrumKit::new().descriptor();
    for (i, place) in PLACES.iter().enumerate() {
        let drum = OneDrum::new(place.kind).descriptor();
        assert_eq!(drum.name, place.name);
        assert_eq!(drum.kind, DeviceKind::Instrument);
        // Then Force, which the kit does not have. `force.rs` checks it.
        assert_eq!(drum.parameters.len(), 7);
        for (id, control) in (1..=6).zip(&drum.parameters) {
            assert_eq!(control.id, ParameterId(id));
            let same = ParameterId(10 * (i as u32 + 1) + id);
            let same = kit.parameters.iter().find(|p| p.id == same).unwrap();
            assert_eq!(
                (&control.name, &control.help, &control.kind),
                (&same.name, &same.help, &same.kind)
            );
        }
    }
    let ids = IDS.map(|(_, id)| id);
    assert_eq!(
        ids[..PLACES.len()],
        [
            "freequency.kick",
            "freequency.snare",
            "freequency.clap",
            "freequency.closed-hat",
            "freequency.open-hat",
            "freequency.tom"
        ]
    );
}

/// The kit cuts such a sound off at full level. Here the pad's volume comes after it, so it
/// must arrive whole.
#[test]
fn an_extreme_kick_is_not_flattened() {
    let mut kick = OneDrum::new(DrumKind::Kick);
    let events = [
        set(0, 3, 100.0),
        set(0, 4, 100.0),
        set(0, 6, 100.0),
        on(0, 36, 127),
    ];
    let sound = play(&mut kick, &events, 256);
    let peak = peak(&sound);
    assert!(peak > 1.0 && peak < 4.0, "{peak}");
    assert!(sound.iter().filter(|s| s.abs() == peak).count() == 1);
}

#[test]
fn values_are_limited_and_the_tail_is_long_enough() {
    for (kind, id) in IDS {
        let mut drum = OneDrum::with_id(id).unwrap();
        let mut events = Vec::new();
        for control in &OneDrum::new(kind).descriptor().parameters {
            let ParameterKind::Number { max, .. } = control.kind else {
                panic!("every control is a number");
            };
            events.push(set(0, control.id.0, max));
        }
        events.push(on(0, 1, 100));
        let expected = play(&mut drum, &events, 256);
        for event in [
            set(0, 1, 1e9),
            set(0, 2, 1e9),
            set(0, 1, f32::NAN),
            set(0, 0, 1.0),
            set(0, 8, 1.0),
        ] {
            events.insert(events.len() - 1, event);
        }
        let mut again = OneDrum::new(kind);
        assert!(play(&mut again, &events, 256) == expected);
        let Tail::Samples(tail) = again.tail() else {
            panic!("a drum always ends");
        };
        assert!(tail > 0);
        again.reset();
        let mut sound = [9.0; 100];
        again.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut sound,
                right: &mut [9.0; 100],
            },
            events: &[],
            sent: &mut EventBuffer::new(1),
            transport: Transport {
                playing: false,
                bpm: 120.0,
                position: 0.0,
            },
        });
        assert_eq!(sound, [0.0; 100]);
    }
    assert!(OneDrum::with_id("freequency.drum").is_none());
}

#[test]
fn the_force_dial_softens_the_next_soft_hit() {
    for (kind, id) in IDS {
        let hit = |force: Option<f32>, velocity| {
            let mut events: Vec<_> = force.map(|force| set(0, 7, force)).into_iter().collect();
            events.push(on(0, 60, velocity));
            play(&mut OneDrum::new(kind), &events, 256)
        };
        assert!(hit(Some(0.0), 40) == hit(None, 40), "{id}");
        assert!(hit(Some(100.0), 40) != hit(None, 40), "{id}");
        assert!(hit(Some(100.0), 127) == hit(None, 127), "{id}");
    }
}
