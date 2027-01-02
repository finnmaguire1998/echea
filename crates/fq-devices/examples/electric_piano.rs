//! Writes sound files for judging the electric piano by ear.
//!
//! ```bash
//! cargo run --release -p fq-devices --example electric_piano
//! ```
//!
//! It writes one file for each ready-made sound to `target/electric-piano/`. Each plays a
//! tune softly and then hard, chords with the pedal, and low and high notes.

use std::fs;
use std::path::Path;

use fq_devices::electric_piano::ElectricPiano;
use fq_devices::presets::PIANOS;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

/// A key, when it goes down and comes up in seconds, and how hard.
struct Key(u8, f64, f64, u8);

fn frames(seconds: f64) -> usize {
    (seconds * f64::from(RATE)) as usize
}

fn notes() -> Vec<Key> {
    let mut keys = Vec::new();
    // The same tune, soft, middling and hard.
    for (part, velocity) in [35, 75, 120].into_iter().enumerate() {
        let start = 3.0 * part as f64;
        for (i, pitch) in [60, 64, 67, 72, 71, 67].into_iter().enumerate() {
            let at = start + 0.4 * i as f64;
            keys.push(Key(pitch, at, at + 0.38, velocity));
        }
    }
    // Chords, held as by the pedal.
    let chords: [[u8; 4]; 2] = [[48, 59, 64, 67], [45, 55, 60, 64]];
    for (i, chord) in chords.iter().enumerate() {
        let start = 9.5 + 3.0 * i as f64;
        for (j, pitch) in chord.iter().enumerate() {
            let at = start + 0.03 * j as f64;
            keys.push(Key(*pitch, at, start + 2.9, 85));
        }
    }
    // From the bottom of a piano to the top.
    for (i, pitch) in [21, 33, 45, 57, 69, 81, 93, 105].into_iter().enumerate() {
        let at = 16.0 + 0.6 * i as f64;
        keys.push(Key(pitch, at, at + 0.55, 100));
    }
    keys
}

fn play(device: &mut dyn Device, seconds: f64) -> (Vec<f32>, Vec<f32>) {
    let mut events = Vec::new();
    for (i, Key(pitch, down, up, velocity)) in notes().into_iter().enumerate() {
        let key = NoteKey(i as u32);
        let on = DeviceEvent::NoteOn {
            key,
            pitch,
            velocity,
        };
        events.push((frames(down), on));
        events.push((frames(up), DeviceEvent::NoteOff { key }));
    }
    events.sort_by_key(|event| event.0);
    let total = frames(seconds);
    let (mut left, mut right) = (vec![0.0; total], vec![0.0; total]);
    let mut sent = EventBuffer::new(16);
    let mut waiting = events.into_iter().peekable();
    for start in (0..total).step_by(BLOCK) {
        let end = (start + BLOCK).min(total);
        let mut now = Vec::new();
        while let Some((at, event)) = waiting.next_if(|event| event.0 < end) {
            now.push(TimedEvent {
                frame: at - start,
                event,
            });
        }
        device.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut left[start..end],
                right: &mut right[start..end],
            },
            events: &now,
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

/// A 16-bit stereo file.
fn write(path: &Path, (left, right): &(Vec<f32>, Vec<f32>)) {
    let size = 4 * left.len() as u32;
    let mut bytes = Vec::from(*b"RIFF");
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(RATE.to_le_bytes());
    bytes.extend((4 * RATE).to_le_bytes());
    bytes.extend(4u16.to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    for (l, r) in left.iter().zip(right) {
        for sample in [l, r] {
            let value = (sample.clamp(-1.0, 1.0) * 32_767.0) as i16;
            bytes.extend(value.to_le_bytes());
        }
    }
    fs::write(path, bytes).expect("the file can be written");
}

fn main() {
    let folder = Path::new("target/electric-piano");
    fs::create_dir_all(folder).expect("the folder can be made");
    for preset in PIANOS {
        let mut piano = ElectricPiano::new();
        piano.prepare(&ProcessConfig {
            sample_rate: f64::from(RATE),
            max_frames: BLOCK,
        });
        let settings: Vec<_> = (preset.values.iter())
            .map(|(id, value)| TimedEvent {
                frame: 0,
                event: DeviceEvent::SetParameter {
                    id: *id,
                    value: *value,
                },
            })
            .collect();
        piano.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut [],
                right: &mut [],
            },
            events: &settings,
            sent: &mut EventBuffer::new(1),
            transport: Transport {
                playing: true,
                bpm: 120.0,
                position: 0.0,
            },
        });
        let sound = play(&mut piano, 22.0);
        let peak = (sound.0.iter().chain(&sound.1)).fold(0.0f32, |most, s| most.max(s.abs()));
        let name = preset.name.to_lowercase().replace(' ', "-");
        let path = folder.join(format!("{name}.wav"));
        write(&path, &sound);
        println!("{}: loudest sample {peak:.2}", path.display());
    }
}
