//! Checks that a cut ends every note of every instrument, without a click.

use fq_devices::click::{self, Click};
use fq_devices::drum_kit::{DrumKit, PLACES};
use fq_devices::one_drum::OneDrum;
use fq_devices::organ::{self, Organ};
use fq_devices::recorded::{self, Recorded};
use fq_devices::sampler::{self, Sampler};
use fq_devices::synth::Synth;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use fq_engine::nodes;
use fq_engine::plan::StereoMut;
use fq_engine::sample::{Recording, Recordings, Sample};

const RATE: f64 = 48_000.0;
/// 5 ms.
const LONGEST: usize = 240;
/// Where the cut is. Every instrument still sounds here, even the shortest click.
const AT: usize = 700;
const FRAMES: usize = 6_000;

/// Each instrument, with a note that it plays.
fn instruments() -> Vec<(&'static str, Box<dyn Device>, u8)> {
    let mut sampler = Sampler::new();
    let tone = (0..8_000).map(|i| 0.5 * (i as f32 * 0.05).sin()).collect();
    let data = sampler::prepare(48_000, tone, None).unwrap();
    let end = data.frames();
    sampler.set_sample(Some(Sample {
        data,
        start: 0,
        end,
        loop_start: 0,
        loop_end: end,
    }));
    let mut recorded = Recorded::new();
    let tone = (0..8_000).map(|i| 0.5 * (i as f32 * 0.05).sin()).collect();
    recorded.set_recordings(Some(Recordings::new(vec![Recording {
        sound: recorded::prepare(48_000, tone, None, None).unwrap(),
        key: 60,
        keys: (0, 127),
        soft: false,
        cents: 0.0,
        gain: 1.0,
        plays_on: true,
    }])));
    let mut all: Vec<(_, Box<dyn Device>, _)> = vec![
        ("synth", Box::new(Synth::new()), 60),
        ("sampler", Box::new(sampler), 60),
        ("recorded instrument", Box::new(recorded), 60),
        ("click", Box::new(Click::new()), click::BAR),
        ("test synth", Box::new(nodes::Synth::new(RATE).0), 60),
    ];
    // Its speaker hears everything a little late, so it is off here.
    let still = [(organ::SPEAKER, organ::SPEAKER_OFF)];
    all.push(("organ", Box::new(Organ::with_values(&still)), 60));
    for place in PLACES {
        all.push((place.name, Box::new(DrumKit::new()), place.pitch));
        all.push((place.name, Box::new(OneDrum::new(place.kind)), 60));
    }
    all
}

fn on(frame: usize, key: u32, pitch: u8) -> TimedEvent {
    let event = DeviceEvent::NoteOn {
        key: NoteKey(key),
        pitch,
        velocity: 100,
    };
    TimedEvent { frame, event }
}

fn cut(frame: usize) -> TimedEvent {
    let event = DeviceEvent::Cut;
    TimedEvent { frame, event }
}

fn off(frame: usize, key: u32) -> TimedEvent {
    let event = DeviceEvent::NoteOff { key: NoteKey(key) };
    TimedEvent { frame, event }
}

/// The left side of this instrument, by its place in the list, in blocks of this size.
fn play(place: usize, events: impl Fn(u8) -> Vec<TimedEvent>, block: usize) -> Vec<f32> {
    let (_, mut device, pitch) = instruments().swap_remove(place);
    device.prepare(&ProcessConfig {
        sample_rate: RATE,
        max_frames: block,
    });
    let events = events(pitch);
    let mut sound = vec![9.0; FRAMES];
    let mut right = vec![9.0; block];
    for (i, left) in sound.chunks_mut(block).enumerate() {
        let from = i * block;
        let due = events
            .iter()
            .filter(|e| (from..from + left.len()).contains(&e.frame));
        let due: Vec<_> = due
            .map(|e| TimedEvent {
                frame: e.frame - from,
                ..*e
            })
            .collect();
        let right = &mut right[..left.len()];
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

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

#[test]
fn a_cut_fades_every_note_within_5_ms() {
    for (place, (name, ..)) in instruments().into_iter().enumerate() {
        let whole = play(place, |pitch| vec![on(0, 1, pitch)], 64);
        let short = play(place, |pitch| vec![on(0, 1, pitch), cut(AT)], 64);
        assert!(peak(&whole[AT..][..LONGEST]) > 1e-4, "{name} is silent");
        assert!(short[..AT] == whole[..AT], "{name}");
        assert_eq!(peak(&short[AT + LONGEST..]), 0.0, "{name}");
        // It follows the whole sound, with a gain that falls in a straight line to 0. So
        // there is no jump.
        let apart = |length: usize| {
            let pairs = short[AT..].iter().zip(&whole[AT..]).enumerate();
            pairs.fold(0.0_f32, |most, (i, (short, whole))| {
                let gain = 1.0 - (i as f32 / length as f32).min(1.0);
                most.max((short - whole * gain).abs())
            })
        };
        // The synth and the sampler take 3 ms, and the rest 5 ms. The test synth is quicker for
        // a soft note.
        let apart = [144, 189, 240].map(apart).into_iter().fold(1.0, f32::min);
        assert!(apart < 0.015 * peak(&whole), "{name}: {apart}");
    }
}

#[test]
fn a_note_right_after_a_cut_is_whole() {
    for (place, (name, ..)) in instruments().into_iter().enumerate() {
        let both = |pitch| vec![on(0, 1, pitch), cut(AT), on(AT, 2, pitch), off(AT, 1)];
        let old = play(place, |pitch| vec![on(0, 1, pitch)], 64);
        let new = play(place, |pitch| vec![on(AT, 2, pitch)], 64);
        let sound = play(place, both, 64);
        if name == "test synth" {
            // It glides on from the old note, as it always has.
            assert!(peak(&sound[AT + 1_000..]) > 0.9 * peak(&new));
            continue;
        }
        let most = 1e-3 * peak(&new);
        for (i, sound) in sound.iter().enumerate().skip(AT) {
            // The rest of the old note is all that may be added.
            let old = if i < AT + LONGEST { old[i].abs() } else { 0.0 };
            let apart = (sound - new[i]).abs();
            assert!(apart <= old + most, "{name}: {apart} at sample {i}");
        }
    }
}

#[test]
fn a_cut_is_on_its_exact_sample_at_any_block_size() {
    for (place, (name, ..)) in instruments().into_iter().enumerate() {
        let events = |pitch| {
            let chord = [on(0, 1, pitch), on(3, 2, pitch), cut(AT)];
            let more = [
                cut(AT + 1),
                on(AT + 90, 3, pitch),
                cut(AT + 95),
                off(900, 3),
            ];
            chord.into_iter().chain(more).collect::<Vec<_>>()
        };
        let expected = play(place, events, FRAMES);
        for block in [1, 7, 64, 1_000] {
            assert!(play(place, events, block) == expected, "{name} at {block}");
        }
    }
}
