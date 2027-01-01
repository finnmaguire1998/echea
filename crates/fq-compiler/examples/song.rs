//! Writes a short song with clips in several places, to judge by ear.
//!
//! ```bash
//! cargo run --release -p fq-compiler --example song -- song.wav
//! ```
//!
//! A bass line repeats from the start. A melody joins it at bar 5. Bar 9 is silent, and then
//! both play together. The notes are original, and released under CC0 1.0.

use std::error::Error;
use std::fs;

use fq_compiler::{Sounds, render_to_end};
use fq_devices::presets::PRESETS;
use fq_devices::synth::Synth;
use fq_model::{
    Clip, ClipId, ClipTimes, Command, ControlId, LoopRange, Note, NoteId, Song, Track, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start};

const RATE: u32 = 48_000;
const BPM: f64 = 108.0;

/// A pitch, a start and a length in sixteenths, and a velocity.
type Notes = [(u8, i64, i64, u8)];

/// Two bars.
const BASS: &Notes = &[
    (38, 0, 3, 110),
    (38, 4, 1, 70),
    (45, 6, 2, 95),
    (50, 10, 2, 85),
    (48, 13, 3, 100),
    (34, 16, 3, 110),
    (41, 20, 2, 80),
    (46, 22, 2, 95),
    (36, 24, 4, 105),
    (43, 29, 2, 85),
];
/// Four bars.
const MELODY: &Notes = &[
    (69, 0, 4, 95),
    (74, 4, 2, 85),
    (77, 6, 6, 105),
    (76, 13, 2, 75),
    (74, 16, 6, 95),
    (72, 22, 2, 75),
    (70, 24, 7, 90),
    (69, 32, 3, 90),
    (72, 35, 3, 95),
    (77, 38, 6, 110),
    (79, 45, 3, 95),
    (76, 48, 8, 100),
    (74, 58, 6, 85),
];

fn main() -> Result<(), Box<dyn Error>> {
    let mut paths = std::env::args_os().skip(1);
    let path = paths.next().ok_or("say where to write the file")?;
    let song = song()?;
    let synth = |_, _: &Track| Box::new(Synth::new()) as _;
    let sound = render_to_end(&song, &Sounds::default(), synth, RATE, &mut |_| true)?;
    let (left, right) = sound.ok_or("it was cancelled")?;
    fs::write(&path, wav(&left, &right)?)?;
    let seconds = left.len() as f64 / f64::from(RATE);
    println!("{}: {seconds:.1} seconds", path.display());
    Ok(())
}

fn song() -> Result<Song, Box<dyn Error>> {
    let mut song = Song::default();
    song.apply(Command::SetTempo(Tempo::new(BPM).ok_or("no such tempo")?))?;
    let off = LoopRange {
        on: false,
        ..song.loop_range()
    };
    song.apply(Command::SetLoop(off))?;
    // The bass repeats its two bars, and each clip of it is four bars or more.
    add_track(&mut song, "Rubber Step", BASS, 2, &[(0, 8), (9, 4)])?;
    add_track(&mut song, "Village Hall", MELODY, 4, &[(4, 4), (9, 4)])?;
    song.apply(Command::RemoveTrack(TrackId::new(0)))?;
    Ok(song)
}

/// Adds a track that plays these notes in some clips, each with its first bar and its length.
fn add_track(
    song: &mut Song,
    preset: &str,
    notes: &Notes,
    bars: i64,
    clips: &[(i64, i64)],
) -> Result<(), Box<dyn Error>> {
    let (first_clip, first_note) = (song.new_clip_id().number(), song.new_note_id().number());
    let mut ids = (first_note..).map(NoteId::new);
    let mut track = Track::new(song.new_track_info(), song.new_device_id());
    for (id, (start, length)) in (first_clip..).zip(clips) {
        let times = ClipTimes {
            length: bar_start(*length),
            ..ClipTimes::new(bar_start(*start), bar_start(bars))
        };
        let notes = notes.iter().map(|(pitch, start, length, velocity)| Note {
            pitch: *pitch,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
            velocity: *velocity,
        });
        let clip = Clip::new(times).with_notes(ids.by_ref().zip(notes));
        track = track.with_clip(ClipId::new(id), clip);
    }
    let synth = track.instrument().0;
    let index = song.tracks().count();
    song.apply(Command::AddTrack(
        song.new_track_id(),
        index,
        Box::new(track),
    ))?;
    let preset = PRESETS.iter().find(|other| other.name == preset);
    for (id, value) in preset.ok_or("no such preset")?.values {
        song.apply(Command::SetControl(synth, ControlId(id.0), Some(*value)))?;
    }
    Ok(())
}

/// A 16-bit stereo WAV file.
fn wav(left: &[f32], right: &[f32]) -> Result<Vec<u8>, Box<dyn Error>> {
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
        file.extend(((sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16).to_le_bytes());
    }
    Ok(file)
}
