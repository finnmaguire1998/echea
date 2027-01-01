//! Times adding 1,000 and 10,000 notes, one at a time, to one clip. Issue 161 says that
//! the second takes less than 10 times as long as the first, within 20%.
//!
//! Needs a release build, and a quiet Mac for a final result:
//! `cargo run --release -p fq-model --example adding`

use std::hint::black_box;
use std::time::Instant;

use fq_model::{Clip, ClipId, ClipTimes, Command, DeviceId, Note, NoteId, Song, Track, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

const ROUNDS: usize = 7;
const FEW: usize = 1_000;
const MANY: usize = 10_000;

/// The same numbers every time, each below the limit that is asked for.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn shuffle(&mut self, notes: &mut [Note]) {
        for i in (1..notes.len()).rev() {
            notes.swap(i, self.below(i + 1));
        }
    }
}

/// Notes that do not overlap, on this many pitches.
fn notes(count: usize, pitches: usize) -> Vec<Note> {
    let note = |i| Note {
        pitch: (i % pitches) as u8,
        start: (i / pitches) as i64 * STEP,
        length: STEP,
        velocity: 100,
    };
    (0..count).map(note).collect()
}

fn empty_song() -> Song {
    let info = Song::default().new_track_info();
    let clip = Clip::new(ClipTimes::new(0, bar_start(1_000)));
    let track = Track::new(info, DeviceId::new(0)).with_clip(ClipId::new(0), clip);
    Song::with_track(TrackId::new(0), track).expect("the song is allowed")
}

/// Nanoseconds to add all of these.
fn time(notes: &[Note]) -> f64 {
    let mut song = empty_song();
    let start = Instant::now();
    for (id, note) in (0..).zip(notes) {
        let add = Command::AddNote(ClipId::new(0), NoteId::new(id), *note);
        song.apply(add).expect("the note is allowed");
    }
    let time = start.elapsed();
    assert_eq!(black_box(&song).notes().count(), notes.len());
    time.as_secs_f64() * 1e9
}

fn median(times: &mut [f64]) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// Prints the median times of a round, and returns how many times as long the second is.
fn round(random: &mut Random, pitches: usize, repeats: bool) -> f64 {
    let (mut few, mut many) = (notes(FEW, pitches), notes(MANY, pitches));
    random.shuffle(&mut few);
    random.shuffle(&mut many);
    let (mut few_times, mut many_times) = (Vec::new(), Vec::new());
    // The two take turns, so that anything else the Mac does affects both.
    for _ in 0..60 {
        for _ in 0..10 {
            if !repeats {
                random.shuffle(&mut few);
            }
            few_times.push(time(&few));
        }
        if !repeats {
            random.shuffle(&mut many);
        }
        many_times.push(time(&many));
    }
    let (few, many) = (median(&mut few_times), median(&mut many_times));
    println!(
        "  {:.3} ms and {:.3} ms: {:.2} times",
        few / 1e6,
        many / 1e6,
        many / few
    );
    many / few
}

fn main() {
    if cfg!(debug_assertions) {
        println!("This is not a release build, so the times mean little.");
    }
    let mut random = Random(0x2545_F491_4F6C_DD1D);
    for (what, pitches, repeats) in [
        ("A new random order each time", 128, false),
        ("One random order, repeated", 128, true),
        ("All on one pitch, in a new random order", 1, false),
        ("All on one pitch, in one order, repeated", 1, true),
    ] {
        println!("{what}, {FEW} and {MANY} notes:");
        let mut ratios: Vec<_> = (0..ROUNDS)
            .map(|_| round(&mut random, pitches, repeats))
            .collect();
        println!(
            "  median of {ROUNDS} rounds: {:.2} times",
            median(&mut ratios)
        );
    }
}
