//! Measures 16 tracks of sound, each with a stereo file at 44.1 kHz, on one thread.
//!
//! ```bash
//! cargo bench -p fq-compiler --bench sounds
//! ```
//!
//! Each block has 128 samples at 48 kHz, so there are 2,667 µs for it. The limit is 5% of that.
//!
//! As in `tracks`, the last number is the slowest block when each counts with its best run.

use std::time::Instant;

use fq_compiler::{Playback, Sounds, playback};
use fq_devices::sound_track::prepare;
use fq_engine::sample::Side;
use fq_model::{Command, Song, SoundClip, SoundFile, SoundTimes, Track};

const RATE: u32 = 48_000;
const FILE_RATE: u32 = 44_100;
const BLOCK: usize = 128;
/// Ten seconds.
const BLOCKS: usize = 3_750;
const RUNS: usize = 5;

fn main() {
    let available = BLOCK as f64 / f64::from(RATE) * 1e6;
    println!("{available:.0} µs for each block. The limit is 5%.");
    for is_small in [true, false] {
        let (song, sounds) = full_song(is_small);
        let mut times = Vec::new();
        let mut each_best = vec![f64::INFINITY; BLOCKS];
        for _ in 0..RUNS {
            let make = |_, track: &Track| fq_devices::create(track.kind()).unwrap();
            let Playback {
                mut engine,
                mut band,
                clock: _clock,
            } = playback(RATE, BLOCK, make);
            band.play_from(0);
            while !band.update(&song, &sounds).unwrap() {
                engine.render(&mut [0.0], &mut [0.0]);
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            for best in &mut each_best {
                let start = Instant::now();
                engine.render(&mut left, &mut right);
                let time = start.elapsed().as_secs_f64() * 1e6;
                times.push(time);
                *best = best.min(time);
            }
            assert!(left.iter().any(|s| *s != 0.0), "nothing was played");
        }
        times.sort_by(f64::total_cmp);
        let slowest = each_best.into_iter().fold(0.0, f64::max);
        let [best, middle, most, slowest] = [
            times[0],
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            slowest,
        ]
        .map(|time| format!("{time:.0} µs ({:.1}%)", time / available * 100.0));
        let bits = if is_small { "16 bits" } else { "24 bits" };
        println!("{bits}: best {best}, middle {middle}, 99 in 100 {most}, slowest block {slowest}");
    }
}

/// As many tracks as a song can have, each with a file of its own that lasts the whole time.
fn full_song(is_small: bool) -> (Song, Sounds) {
    let (mut song, mut sounds) = (Song::default(), Sounds::default());
    let first = song.tracks().next().unwrap().0;
    let frames = 12 * FILE_RATE as usize;
    for number in 0..Song::MOST_TRACKS {
        if number + 1 == Song::MOST_TRACKS {
            song.apply(Command::RemoveTrack(first)).unwrap();
        }
        let side = |speed: f32| {
            let wave = (0..frames).map(|i| (i as f32 * speed * (number + 1) as f32).sin() * 0.04);
            if is_small {
                Side::Whole(wave.map(|s| (s * 32_768.0) as i16).collect())
            } else {
                Side::Decimal(wave.collect())
            }
        };
        let sound = SoundFile {
            file: format!("{number:016x}.wav"),
            name: "Loop.wav".into(),
            sample_rate: FILE_RATE,
            frames: frames as u64,
        };
        let data = prepare(FILE_RATE, side(0.01), Some(side(0.013))).unwrap();
        sounds.insert_long(sound.file.clone(), data);
        let clip = SoundClip {
            times: SoundTimes::whole(0, &sound),
            sound,
            takes: None,
        };
        let track = Track::new(song.new_track_info(), song.new_device_id())
            .with_kind(Track::SOUND)
            .with_sound_clip(song.new_clip_id(), clip);
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }
    assert_eq!(song.tracks().count(), 16);
    (song, sounds)
}
