//! Writes sound files of the echo, to judge by ear.
//!
//! ```bash
//! cargo run --release -p fq-compiler --example echo
//! ```
//!
//! They go to `target/echo/`. The phrase is original, and released under CC0 1.0.

use std::error::Error;
use std::fs;
use std::path::Path;

use fq_compiler::{Sounds, render_offline};
use fq_devices::echo::{AMOUNT, Echo, REPEATS, SIDE_TO_SIDE, SWING, TIME};
use fq_devices::presets::{Category, PRESETS};
use fq_devices::synth::Synth;
use fq_engine::device::{
    Device, EventBuffer, ParameterId, ProcessConfig, ProcessContext, Transport,
};
use fq_engine::plan::{Stereo, StereoMut};
use fq_model::{ClipId, Command, Note, Song};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const BPM: f64 = 100.0;
/// How long to listen to the echoes after the phrase.
const REST_SECONDS: usize = 5;

/// Each has a pitch, a start and a length in sixteenths, and a velocity. There are gaps to
/// hear the echoes in. It lasts two bars, as a song does.
const NOTES: [(u8, i64, i64, u8); 10] = [
    (57, 0, 2, 110),
    (64, 3, 1, 80),
    (72, 6, 2, 100),
    (71, 11, 1, 70),
    (53, 16, 2, 110),
    (60, 18, 1, 60),
    (69, 19, 2, 100),
    (67, 22, 1, 75),
    (64, 24, 2, 105),
    (76, 26, 1, 90),
];

type Sound = (Vec<f32>, Vec<f32>);

fn main() -> Result<(), Box<dyn Error>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/echo");
    fs::create_dir_all(&folder)?;
    let folder = folder.canonicalize()?;
    let steady = [BPM];

    save(&folder, "01 No echo", &play(None, &steady)?)?;
    let echoes: [(&str, &[(ParameterId, f32)]); 19] = [
        ("02 As it starts", &[]),
        ("03 Time 1-16", &[(TIME, 0.0)]),
        ("04 Time 1-8", &[(TIME, 1.0)]),
        ("05 Time 1-8 dotted", &[(TIME, 2.0)]),
        ("06 Time 1-4", &[(TIME, 3.0)]),
        ("07 Time 1-4 dotted", &[(TIME, 4.0)]),
        ("08 Time 1-2", &[(TIME, 5.0)]),
        ("09 Repeats 10 percent", &[(REPEATS, 10.0)]),
        ("10 Repeats 80 percent, the most", &[(REPEATS, 80.0)]),
        ("11 Side to side", &[(SIDE_TO_SIDE, 1.0)]),
        (
            "12 Side to side, louder and longer",
            &[(SIDE_TO_SIDE, 1.0), (AMOUNT, 60.0), (REPEATS, 60.0)],
        ),
        ("13 Time 1-8 triplet", &[(TIME, 6.0)]),
        ("14 Time 1-4 triplet", &[(TIME, 7.0)]),
        ("15 Time 1-16 dotted", &[(TIME, 8.0)]),
        ("16 Time 5-16", &[(TIME, 9.0)]),
        ("17 Time 7-16", &[(TIME, 10.0)]),
        (
            "18 Time 1-8, Swing 30 percent",
            &[(TIME, 1.0), (SWING, 30.0)],
        ),
        (
            "19 Time 1-8, Swing 67 percent",
            &[(TIME, 1.0), (SWING, 67.0)],
        ),
        (
            "20 Time 1-8, Swing 100 percent",
            &[(TIME, 1.0), (SWING, 100.0)],
        ),
    ];
    for (name, values) in echoes {
        save(&folder, name, &play(Some(values), &steady)?)?;
    }
    let name = "21 Tempo goes from 100 to 140 halfway";
    save(&folder, name, &play(Some(&[]), &[BPM, 140.0])?)?;
    println!("The files are in {}", folder.display());
    Ok(())
}

/// Plays the phrase once at each tempo, and then the echoes that are left.
fn play(echo: Option<&[(ParameterId, f32)]>, tempos: &[f64]) -> Result<Sound, Box<dyn Error>> {
    let mut echo = echo.map(Echo::with_values);
    if let Some(echo) = &mut echo {
        echo.prepare(&ProcessConfig {
            sample_rate: f64::from(RATE),
            max_frames: BLOCK,
        });
    }
    let mut sound = Sound::default();
    for (i, bpm) in tempos.iter().enumerate() {
        let (mut left, mut right) = phrase(*bpm)?;
        if i == tempos.len() - 1 {
            let frames = left.len() + REST_SECONDS * RATE as usize;
            left.resize(frames, 0.0);
            right.resize(frames, 0.0);
        }
        if let Some(echo) = &mut echo {
            (left, right) = add_echo(echo, &left, &right, *bpm);
        }
        sound.0.extend(left);
        sound.1.extend(right);
    }
    fade_out(&mut sound, RATE as usize / 2);
    Ok(sound)
}

/// Two bars on the synth, which are quiet by the end.
fn phrase(bpm: f64) -> Result<Sound, Box<dyn Error>> {
    let mut song = Song::default();
    let tempo = Tempo::new(bpm).ok_or("the tempo is out of range")?;
    song.apply(Command::SetTempo(tempo))?;
    for (pitch, start, length, velocity) in NOTES {
        let note = Note {
            pitch,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
            velocity,
        };
        let id = song.new_note_id();
        song.apply(Command::AddNote(ClipId::new(0), id, note))?;
    }
    let preset = PRESETS
        .iter()
        .find(|preset| matches!(preset.category, Category::Pluck))
        .ok_or("there is no plucked preset")?;
    let synth = |_, _: &_| Box::new(Synth::with_values(preset.values)) as _;
    let frames = (8.0 * 60.0 / bpm * f64::from(RATE)) as usize;
    let mut sound = render_offline(&song, &Sounds::default(), 0, synth, RATE, BLOCK, frames)?;
    fade_out(&mut sound, RATE as usize / 20);
    Ok(sound)
}

fn fade_out(sound: &mut Sound, frames: usize) {
    for side in [&mut sound.0, &mut sound.1] {
        for (i, sample) in side.iter_mut().rev().take(frames).enumerate() {
            *sample *= i as f32 / frames as f32;
        }
    }
}

fn add_echo(echo: &mut Echo, left: &[f32], right: &[f32], bpm: f64) -> Sound {
    let mut out = (vec![0.0; left.len()], vec![0.0; right.len()]);
    let mut sent = EventBuffer::new(1);
    let inputs = left.chunks(BLOCK).zip(right.chunks(BLOCK));
    let outputs = (out.0.chunks_mut(BLOCK)).zip(out.1.chunks_mut(BLOCK));
    for ((left, right), (out_left, out_right)) in inputs.zip(outputs) {
        echo.process(ProcessContext {
            inputs: &[Stereo { left, right }],
            output: StereoMut {
                left: out_left,
                right: out_right,
            },
            events: &[],
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm,
                position: 0.0,
            },
        });
    }
    out
}

/// A 16-bit stereo WAV file.
fn save(folder: &Path, name: &str, (left, right): &Sound) -> Result<(), Box<dyn Error>> {
    let peak = (left.iter().chain(right)).fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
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
    println!("{name}: peak {:.1} dBFS", 20.0 * peak.log10());
    Ok(())
}
