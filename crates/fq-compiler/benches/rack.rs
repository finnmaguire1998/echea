//! Measures how long it takes to play a drum rack in which every pad is hit on every
//! sixteenth, on one thread. It has 16 and 64 pads, without effects and with an echo on each.
//!
//! ```bash
//! cargo bench -p fq-compiler --bench rack
//! ```
//!
//! There is no limit yet. Each block has 256 samples at 48 kHz, at 120 quarter notes a minute.
//! The usual time is the one in the middle, and the best one is hardly ever interrupted by the
//! system.

use std::time::Instant;

use fq_compiler::{Playback, Sounds, playback};
use fq_devices::{echo, one_drum};
use fq_model::{Chain, Clip, ClipTimes, Command, Effect, Note, Pad, PadInfo, Song, Track};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// How many seconds are played before those that count, so that every echo is at work.
const BEFORE: usize = 2;
const SECONDS: usize = 9;

fn main() {
    println!("Milliseconds of work for each second of sound:");
    for (pads, echoes) in [(0, false), (16, false), (16, true), (64, false), (64, true)] {
        let song = full_rack(pads, echoes);
        let make = |_, track: &Track| fq_devices::create(track.kind()).unwrap();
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
        let mut second = || {
            let start = Instant::now();
            for _ in 0..RATE as usize / BLOCK {
                engine.render(&mut left, &mut right);
                loudest = left.iter().fold(loudest, |peak, s| peak.max(s.abs()));
            }
            // A second is not a whole number of blocks.
            let part = (RATE as usize / BLOCK * BLOCK) as f64 / f64::from(RATE);
            start.elapsed().as_secs_f64() * 1e3 / part
        };
        for _ in 0..BEFORE {
            second();
        }
        let mut times: Vec<_> = (0..SECONDS).map(|_| second()).collect();
        assert!(pads == 0 || loudest > 0.0, "nothing was played");
        times.sort_by(f64::total_cmp);
        let what = if echoes {
            "one echo each"
        } else {
            "no effects"
        };
        println!(
            "{pads:>2} pads, {what:<13}: best {:.1}, usual {:.1}, worst {:.1}",
            times[0],
            times[SECONDS / 2],
            times[SECONDS - 1]
        );
    }
}

fn full_rack(pads: usize, echoes: bool) -> Song {
    let mut song = Song::default();
    let empty = song.tracks().next().unwrap().0;
    let (rack, clip) = (song.new_track_id(), song.new_clip_id());
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(Track::RACK)
        .with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(1))));
    song.apply(Command::AddTrack(rack, 1, Box::new(track)))
        .unwrap();
    song.apply(Command::RemoveTrack(empty)).unwrap();
    for pad in 0..pads {
        let info = PadInfo {
            note: 36 + pad as u8,
            name: format!("Pad {pad}"),
            color: 0,
            volume_db: -18.0,
            pan: 0.0,
            muted: false,
            cut_by: Default::default(),
        };
        let (_, kind) = one_drum::IDS[pad % one_drum::IDS.len()];
        let id = song.new_pad_id();
        let new = Pad::new(info, song.new_device_id()).with_kind(kind);
        song.apply(Command::AddPad(rack, id, Box::new(new)))
            .unwrap();
        if echoes {
            let echo = Box::new(Effect::new(echo::ID));
            let add = Command::AddEffect(Chain::Pad(id), song.new_device_id(), 0, echo);
            song.apply(add).unwrap();
        }
        for step in 0..16 {
            let note = Note {
                pitch: 36 + pad as u8,
                velocity: 100,
                start: step * TICKS_PER_SIXTEENTH,
                length: TICKS_PER_SIXTEENTH,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
    }
    song
}
