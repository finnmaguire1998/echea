//! Writes a sound file in which the effects change while a melody plays, to listen for clicks.
//!
//! ```bash
//! cargo run --release -p fq-compiler --example effects
//! ```
//!
//! It goes to `target/effects/changes.wav`. The melody is original, and released under
//! CC0 1.0.

use std::error::Error;
use std::fs;
use std::path::Path;

use fq_compiler::{Playback, Sounds, playback};
use fq_devices::echo;
use fq_devices::presets::{Category, PRESETS};
use fq_devices::synth::Synth;
use fq_engine::device::ParameterId;
use fq_model::{Chain, Command, ControlId, Effect, Note, Song};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
const BPM: f64 = 100.0;

/// Each has a pitch, a start and a length in sixteenths, and a velocity. The melody lasts two
/// bars, and then starts again. Long notes make a click easy to hear.
const NOTES: [(u8, i64, i64, u8); 9] = [
    (45, 0, 16, 90),
    (57, 0, 6, 110),
    (64, 6, 2, 90),
    (69, 10, 6, 100),
    (41, 16, 16, 90),
    (65, 16, 5, 105),
    (60, 21, 3, 80),
    (72, 26, 2, 100),
    (69, 28, 4, 90),
];

fn main() -> Result<(), Box<dyn Error>> {
    let mut song = melody()?;
    let track = song.tracks().next().ok_or("the song has no track")?.0;
    let first = song.new_device_id();
    let echo = || Box::new(Effect::new(echo::ID));
    let set =
        |echo, id: ParameterId, value| Command::SetControl(echo, ControlId(id.0), Some(value));

    let mut film = Film::new();
    film.play_until(6.0, &song)?;
    println!("Listen for a click or a gap at each of these times:");
    film.mark("An echo is added.");
    song.apply(Command::AddEffect(Chain::Track(track), first, 0, echo()))?;
    song.apply(set(first, echo::REPEATS, 60.0))?;
    film.play_until(12.0, &song)?;
    film.mark("It is turned off.");
    song.apply(Command::SwitchEffect(first, false))?;
    film.play_until(18.0, &song)?;
    film.mark("It is turned on.");
    song.apply(Command::SwitchEffect(first, true))?;
    film.play_until(24.0, &song)?;
    film.mark("A second echo is added after it, which goes from side to side.");
    let second = song.new_device_id();
    song.apply(Command::AddEffect(Chain::Track(track), second, 1, echo()))?;
    song.apply(set(second, echo::SIDE_TO_SIDE, 1.0))?;
    song.apply(set(second, echo::AMOUNT, 60.0))?;
    film.play_until(30.0, &song)?;
    film.mark("The first echo moves past the second.");
    song.apply(Command::MoveEffect(first, 1))?;
    film.play_until(36.0, &song)?;
    film.mark("The first echo is removed.");
    song.apply(Command::RemoveEffect(first))?;
    film.play_until(42.0, &song)?;
    film.playback.band.stop();
    film.play_until(46.0, &song)?;

    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/effects");
    fs::create_dir_all(&folder)?;
    let file = folder.canonicalize()?.join("changes.wav");
    save(&file, &film.left, &film.right)?;
    println!("The file is {}", file.display());
    Ok(())
}

fn melody() -> Result<Song, Box<dyn Error>> {
    let mut song = Song::default();
    let (_, track) = song.tracks().next().ok_or("the song has no track")?;
    let synth = track.instrument().0;
    let clip = track.clips().next().ok_or("the track has no clip")?.0;
    let tempo = Tempo::new(BPM).ok_or("the tempo is out of range")?;
    song.apply(Command::SetTempo(tempo))?;
    for (pitch, start, length, velocity) in NOTES {
        let note = Note {
            pitch,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
            velocity,
        };
        let id = song.new_note_id();
        song.apply(Command::AddNote(clip, id, note))?;
    }
    let preset = PRESETS
        .iter()
        .find(|preset| matches!(preset.category, Category::Keys))
        .ok_or("there is no preset for keys")?;
    for (id, value) in preset.values {
        song.apply(Command::SetControl(synth, ControlId(id.0), Some(*value)))?;
    }
    Ok(song)
}

/// Plays a song that changes, and keeps the sound.
struct Film {
    playback: Playback,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl Film {
    fn new() -> Self {
        let mut playback = playback(RATE, BLOCK, |_, _| Box::new(Synth::new()));
        playback.band.play_from(0);
        Self {
            playback,
            left: Vec::new(),
            right: Vec::new(),
        }
    }

    /// Says what happens now.
    fn mark(&self, what: &str) {
        println!("{:6.2} s  {what}", self.left.len() as f64 / f64::from(RATE));
    }

    /// Plays until this second. It updates before each block, as the app does regularly.
    fn play_until(&mut self, seconds: f64, song: &Song) -> Result<(), Box<dyn Error>> {
        while (self.left.len() as f64) < seconds * f64::from(RATE) {
            self.playback.band.update(song, &Sounds::default())?;
            self.playback.band.collect_garbage();
            let from = self.left.len();
            self.left.resize(from + BLOCK, 0.0);
            self.right.resize(from + BLOCK, 0.0);
            let (left, right) = (&mut self.left[from..], &mut self.right[from..]);
            self.playback.engine.render(left, right);
        }
        Ok(())
    }
}

/// A 16-bit stereo WAV file.
fn save(path: &Path, left: &[f32], right: &[f32]) -> Result<(), Box<dyn Error>> {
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
    fs::write(path, file)?;
    println!("The loudest sample is {:.1} dBFS.", 20.0 * peak.log10());
    Ok(())
}
