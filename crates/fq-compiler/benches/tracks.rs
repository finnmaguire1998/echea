//! Measures 16 tracks that each play 16 notes at once, on one thread. Then it does so again
//! with two echoes after each instrument, and with eight, which is the most.
//!
//! ```bash
//! cargo bench -p fq-compiler --bench tracks
//! ```
//!
//! Each block has 256 samples at 48 kHz, so there are 5,333 µs for it. The target allows
//! half of that without effects. With effects, there is no limit yet.
//!
//! The system may interrupt any block, which makes the worst run look slow. Every run plays
//! exactly the same, so a block that is slow because of the sound itself is slow in every
//! run. The last number is the slowest block when each counts with its best run.

use std::time::Instant;

use fq_compiler::{Playback, Sounds, playback};
use fq_devices::{presets::PRESETS, synth::Synth};
use fq_engine::device::ParameterId;
use fq_model::{Chain, Clip, ClipTimes, Command, ControlId, Effect, Note, Song, Track};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// Five seconds of sound, which is more than one loop.
const BLOCKS: usize = 940;
const RUNS: usize = 5;
const NOTES: u8 = 16;
/// What one thread has to manage. `full_song` in `fq-devices` measures 64 tracks, on several.
const TRACKS: usize = 16;

fn main() {
    let available = BLOCK as f64 / f64::from(RATE) * 1e6;
    println!("{available:.0} µs for each block. Without echoes, the limit is 50%.");
    let all = [0, 2, 8]
        .into_iter()
        .flat_map(|echoes| PRESETS.iter().map(move |p| (p, echoes)));
    for (preset, echoes) in all {
        let song = full_song(preset.values, echoes);
        let mut times = Vec::new();
        let mut each_best = vec![f64::INFINITY; BLOCKS];
        for _ in 0..RUNS {
            let make = |_, _: &Track| Box::new(Synth::new()) as Box<_>;
            let Playback {
                mut engine,
                mut band,
                clock: _clock,
            } = playback(RATE, BLOCK, make);
            band.play_from(0);
            while !band.update(&song, &Sounds::default()).unwrap() {
                engine.render(&mut [0.0], &mut [0.0]);
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut loudest = 0.0_f32;
            for best in &mut each_best {
                let start = Instant::now();
                engine.render(&mut left, &mut right);
                let time = start.elapsed().as_secs_f64() * 1e6;
                times.push(time);
                *best = best.min(time);
                loudest = left.iter().fold(loudest, |peak, s| peak.max(s.abs()));
            }
            assert!(loudest > 0.0, "nothing was played");
        }
        times.sort_by(f64::total_cmp);
        let slowest = each_best.into_iter().fold(0.0, f64::max);
        let [best, middle, worst, slowest] = [
            times[0],
            times[times.len() / 2],
            times[times.len() - 1],
            slowest,
        ]
        .map(|time| format!("{time:.0} µs ({:.0}%)", time / available * 100.0));
        println!(
            "{:<20} {echoes} echoes: best {best}, middle {middle}, worst {worst}, slowest block {slowest}",
            preset.name
        );
    }
}

/// A song with 16 tracks, and 16 notes that last the whole loop, and this many
/// echoes.
fn full_song(values: &[(ParameterId, f32)], echoes: usize) -> Song {
    let mut song = Song::default();
    while song.tracks().count() < TRACKS {
        let clip = Clip::new(ClipTimes::new(0, song.loop_length()));
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let track = track.with_clip(song.new_clip_id(), clip);
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }
    let clips: Vec<_> = song
        .tracks()
        .flat_map(|(_, track)| track.clips().map(|(id, _)| id))
        .collect();
    for clip in clips {
        for i in 0..NOTES {
            let note = Note {
                pitch: 40 + 2 * i,
                velocity: 100,
                start: 0,
                length: song.loop_length(),
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
    }
    let instruments: Vec<_> = song.tracks().map(|(_, t)| t.instrument().0).collect();
    for instrument in instruments {
        for (id, value) in values {
            let set = Command::SetControl(instrument, ControlId(id.0), Some(*value));
            song.apply(set).unwrap();
        }
    }
    let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    for track in tracks {
        for _ in 0..echoes {
            let echo = Box::new(Effect::new(fq_devices::echo::ID));
            let add = Command::AddEffect(Chain::Track(track), song.new_device_id(), 0, echo);
            song.apply(add).unwrap();
        }
    }
    song
}
