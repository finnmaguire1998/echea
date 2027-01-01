//! Writes a sound file for judging the sampler by ear.
//!
//! ```bash
//! cargo run --release -p fq-devices --example sampler
//! ```
//!
//! It writes `target/sampler/try.wav`. Both sounds in it are our own.

use std::fs;
use std::path::Path;

use fq_devices::controls::SPREAD;
use fq_devices::drum_kit::DrumKit;
use fq_devices::sampler::{self, Sampler};
use fq_devices::synth::Synth;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::Sample;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// The key that plays a sound as it is.
const OWN: u8 = 48;
const SNARE: u8 = 38;

type Sides = (Vec<f32>, Vec<f32>);

/// A key, and when it goes down and comes up, in seconds.
struct Key(u8, f64, f64);

fn frames(seconds: f64) -> usize {
    (seconds * f64::from(RATE)) as usize
}

fn play(device: &mut dyn Device, keys: &[Key], seconds: f64) -> Sides {
    device.prepare(&ProcessConfig {
        sample_rate: f64::from(RATE),
        max_frames: BLOCK,
    });
    let mut events = Vec::new();
    for (i, Key(pitch, down, up)) in keys.iter().enumerate() {
        let key = NoteKey(i as u32);
        let note = DeviceEvent::NoteOn {
            key,
            pitch: *pitch,
            velocity: 110,
        };
        events.push((frames(*down), note));
        events.push((frames(*up), DeviceEvent::NoteOff { key }));
    }
    events.sort_by_key(|(at, _)| *at);
    let (mut left, mut right) = (vec![0.0; frames(seconds)], vec![0.0; frames(seconds)]);
    let mut sent = EventBuffer::new(1);
    let blocks = left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK));
    for (block, (left, right)) in blocks.enumerate() {
        let start = block * BLOCK;
        let due = events
            .iter()
            .filter(|(at, _)| (start..start + BLOCK).contains(at));
        let due: Vec<TimedEvent> = due
            .map(|(at, event)| TimedEvent {
                frame: at - start,
                event: *event,
            })
            .collect();
        device.process(ProcessContext {
            inputs: &[],
            output: StereoMut { left, right },
            events: &due,
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm: 120.0,
                position: 0.0,
            },
        });
    }
    (left, right)
}

/// The same sound with its loudest sample at 0.6, as most recordings are louder than ours.
fn louder((mut left, mut right): Sides) -> Sides {
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |p, s| p.max(s.abs()));
    for sample in left.iter_mut().chain(&mut right) {
        *sample *= 0.6 / peak;
    }
    (left, right)
}

/// A sampler with this sound. `hold` gives its fade out in ms, and otherwise it plays hits.
fn sampler(sound: &Sides, hold: Option<f32>, repeat: Option<(usize, usize)>) -> Sampler {
    let (left, right) = sound.clone();
    let data = sampler::prepare(RATE, left, Some(right)).expect("there is a sound");
    let mut sampler = Sampler::new();
    let end = data.frames();
    let (loop_start, loop_end) = repeat.unwrap_or((0, end));
    sampler.set_sample(Some(Sample {
        data,
        start: 0,
        end,
        loop_start,
        loop_end,
    }));
    let mut values = vec![(8, f32::from(repeat.is_some()))];
    if let Some(fade_out) = hold {
        values.extend([(7, 1.0), (4, fade_out)]);
    }
    sampler.prepare(&ProcessConfig {
        sample_rate: f64::from(RATE),
        max_frames: BLOCK,
    });
    let events: Vec<TimedEvent> = (values.into_iter())
        .map(|(id, value)| TimedEvent {
            frame: 0,
            event: DeviceEvent::SetParameter {
                id: ParameterId(id),
                value,
            },
        })
        .collect();
    sampler.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut [],
            right: &mut [],
        },
        events: &events,
        sent: &mut EventBuffer::new(1),
        transport: Transport {
            playing: false,
            bpm: 120.0,
            position: 0.0,
        },
    });
    sampler
}

fn main() -> std::io::Result<()> {
    let drum = louder(play(&mut DrumKit::new(), &[Key(SNARE, 0.0, 0.1)], 0.6));
    let held = louder(play(
        &mut Synth::with_values(&[(SPREAD, 40.0)]),
        &[Key(OWN, 0.0, 3.0)],
        3.0,
    ));
    // A quarter of a second for each note, up and down two octaves.
    let tune: Vec<Key> = [
        36, 40, 43, 48, 52, 55, 60, 59, 55, 57, 52, 53, 48, 50, 43, 36,
    ]
    .iter()
    .enumerate()
    .map(|(i, pitch)| {
        let start = i as f64 * 0.25;
        Key(*pitch, start, start + 0.22)
    })
    .collect();
    // 120 waves of the note, which is C at 130.81 Hz.
    let start = frames(1.5);
    let repeat = (start, start + frames(120.0 / 130.812_78));

    let parts = [
        (
            "the drum hit, at its own pitch",
            play(&mut sampler(&drum, None, None), &[Key(OWN, 0.0, 0.1)], 1.0),
        ),
        (
            "the held note, at its own pitch",
            play(
                &mut sampler(&held, Some(100.0), None),
                &[Key(OWN, 0.0, 2.5)],
                3.0,
            ),
        ),
        (
            "a tune over two octaves",
            play(&mut sampler(&held, Some(150.0), None), &tune, 5.0),
        ),
        (
            "the held note, repeating a part of 0.9 s for 5 seconds",
            play(
                &mut sampler(&held, Some(300.0), Some(repeat)),
                &[Key(OWN, 0.0, 5.0)],
                6.0,
            ),
        ),
    ];
    let mut data = Vec::new();
    let mut peak = 0.0_f32;
    println!("In target/sampler/try.wav:");
    for (name, (left, right)) in parts {
        let seconds = (data.len() / 8) as f64 / f64::from(RATE);
        println!("{seconds:5.1} s: {name}");
        for sample in left.iter().zip(&right).flat_map(|(l, r)| [l, r]) {
            peak = peak.max(sample.abs());
            data.extend(sample.to_le_bytes());
        }
    }
    println!("The loudest sample is {peak:.2}, where 1 is the most a file should hold.");

    // A WAV file with 32-bit decimals.
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + data.len() as u32).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    for half in [3_u16, 2] {
        file.extend(half.to_le_bytes());
    }
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 8).to_le_bytes());
    for half in [8_u16, 32] {
        file.extend(half.to_le_bytes());
    }
    file.extend(b"data");
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(data);
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sampler");
    fs::create_dir_all(&folder)?;
    fs::write(folder.join("try.wav"), file)
}
