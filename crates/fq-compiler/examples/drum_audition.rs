//! Writes sound files of the drum kit, to judge by ear.
//!
//! ```bash
//! cargo run --release -p fq-compiler --example drum_audition
//! ```
//!
//! They go to `target/audition/`. The beat is original, and released under CC0 1.0.

use std::error::Error;
use std::fs;
use std::path::Path;

use fq_devices::drum_kit::{DrumKit, PLACES};
use fq_devices::presets::KITS;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: u32 = 48_000;
const BAR: i64 = 16;
const BARS: i64 = 4;

const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const CLOSED_HAT: u8 = 42;
const TOM: u8 = 45;
const OPEN_HAT: u8 = 46;

type Values = [(ParameterId, f32)];
type Stereo = (Vec<f32>, Vec<f32>);
/// A pitch, a start in sixteenths, and a velocity.
type Hit = (u8, i64, u8);

fn main() -> Result<(), Box<dyn Error>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/audition");
    fs::create_dir_all(&folder)?;
    let folder = folder.canonicalize()?;

    for (i, place) in PLACES.iter().enumerate() {
        let name = format!("Drum {} {}", i + 1, place.name);
        // One hit every half second.
        let hits = [
            (place.pitch, 0, 127),
            (place.pitch, 4, 80),
            (place.pitch, 8, 40),
        ];
        let sound = play(&hits, 120.0, 12, &[]);
        save(&folder, &format!("{name}, loud medium soft"), &sound)?;

        // One hit every second, or two when they are long.
        let first = 10 * (i as u32 + 1);
        let own = place.kind.own_name().to_lowercase();
        for (control, id, values) in [
            ("pitch", first + 1, [-12.0, 0.0, 12.0]),
            ("length", first + 2, [25.0, 100.0, 400.0]),
            ("attack", first + 3, [-100.0, 0.0, 100.0]),
            ("tone", first + 4, [-100.0, 0.0, 100.0]),
            // This has no low side.
            ("dirt", first + 5, [0.0, 50.0, 100.0]),
            (&own, first + 6, [-100.0, 0.0, 100.0]),
        ] {
            let mut sound = Stereo::default();
            for value in values {
                let steps = if value == 400.0 { 16 } else { 8 };
                let hit = [(place.pitch, 0, 127)];
                let (left, right) = play(&hit, 120.0, steps, &[(ParameterId(id), value)]);
                sound.0.extend(left);
                sound.1.extend(right);
            }
            save(
                &folder,
                &if control == "dirt" {
                    format!("{name}, dirt none half full")
                } else {
                    format!("{name}, {control} low normal high")
                },
                &sound,
            )?;
        }
    }

    let beat = beat();
    for (name, bpm) in [("slow", 92.0), ("fast", 124.0)] {
        // The four bars, and then the first beat again.
        let sound = play(&beat, bpm, BARS * BAR + 2, &[]);
        save(&folder, &format!("Beat with all six, {name}"), &sound)?;
    }
    for kit in KITS {
        let sound = play(&beat, 120.0, BARS * BAR + 2, kit.values);
        let number = kit.id.0 - 100;
        save(&folder, &format!("Kit {number} {}", kit.name), &sound)?;
    }
    println!("The files are in {}", folder.display());
    Ok(())
}

/// Four bars. The clap joins halfway, and the tom leads back to the start.
fn beat() -> Vec<Hit> {
    let mut hits = Vec::new();
    for bar in 0..=BARS {
        let mut add = |pitch, step, velocity| hits.push((pitch, bar * BAR + step, velocity));
        let kicks: &[i64] = if bar % 2 == 0 {
            &[0, 6, 10]
        } else {
            &[0, 3, 10, 15]
        };
        for step in kicks {
            add(KICK, *step, 118);
        }
        for step in [4, 12] {
            add(SNARE, step, 112);
        }
        if bar >= 2 {
            add(CLAP, 12, 105);
        }
        for step in (0..14).step_by(2) {
            add(CLOSED_HAT, step, if step % 4 == 0 { 110 } else { 85 });
        }
        // The closed hat at the start of the next bar cuts it off.
        add(OPEN_HAT, 14, 100);
        if bar == BARS - 1 {
            for (step, velocity) in [(13, 95), (14, 105), (15, 115)] {
                add(TOM, step, velocity);
            }
        }
    }
    hits
}

/// Plays for some sixteenths. It drives the kit directly, because a song can only be
/// two bars long so far.
fn play(hits: &[Hit], bpm: f64, sixteenths: i64, values: &Values) -> Stereo {
    let frame = |step: i64| (step as f64 / 4.0 * 60.0 / bpm * f64::from(RATE)) as usize;
    let frames = frame(sixteenths);
    let hits = hits.iter().map(|(pitch, step, velocity)| TimedEvent {
        frame: frame(*step),
        event: DeviceEvent::NoteOn {
            key: NoteKey(0),
            pitch: *pitch,
            velocity: *velocity,
        },
    });
    let mut events: Vec<_> = hits.filter(|hit| hit.frame < frames).collect();
    events.sort_by_key(|event| event.frame);

    let mut kit = DrumKit::with_values(values);
    kit.prepare(&ProcessConfig {
        sample_rate: RATE.into(),
        max_frames: frames,
    });
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    kit.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events: &events,
        sent: &mut EventBuffer::new(0),
        transport: Transport {
            playing: true,
            bpm,
            position: 0.0,
        },
    });
    // A drum may still ring, so end it gently.
    let fade = RATE as usize / 20;
    for side in [&mut left, &mut right] {
        for (i, sample) in side.iter_mut().rev().take(fade).enumerate() {
            *sample *= i as f32 / fade as f32;
        }
    }
    (left, right)
}

/// A 16-bit stereo WAV file.
fn save(folder: &Path, name: &str, (left, right): &Stereo) -> Result<(), Box<dyn Error>> {
    let data = u32::try_from(left.len() * 4)?;
    let mut file = Vec::with_capacity(44 + left.len() * 4);
    file.extend(b"RIFF");
    file.extend((36 + data).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    // Plain samples, in two channels.
    file.extend(1_u16.to_le_bytes());
    file.extend(2_u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(4_u16.to_le_bytes());
    file.extend(16_u16.to_le_bytes());
    file.extend(b"data");
    file.extend(data.to_le_bytes());
    for sample in left.iter().zip(right).flat_map(|(l, r)| [l, r]) {
        file.extend(((sample * 32_767.0).round() as i16).to_le_bytes());
    }
    fs::write(folder.join(format!("{name}.wav")), file)?;
    println!(
        "{name}: loudest {:.2}",
        left.iter()
            .chain(right)
            .fold(0.0_f32, |l, s| l.max(s.abs()))
    );
    Ok(())
}
