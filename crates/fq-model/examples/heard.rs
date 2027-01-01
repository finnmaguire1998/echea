//! Times working out where 16,384 notes are heard, for the timing of a clip. The target asks
//! for this number, and sets no limit.
//!
//! Needs a release build, and a quiet Mac for a final result:
//! `cargo run --release -p fq-model --example heard`

use std::hint::black_box;
use std::time::Instant;

use fq_model::{Clip, ClipTimes, Note, NoteId, Timing};
use fq_time::{bar_start, grid::GridSize};

const ROUNDS: usize = 21;
const NOTES: i64 = 16_384;

/// A clip with its notes on this many pitches, each starting `apart` ticks after the last one
/// of its pitch.
fn clip(pitches: i64, apart: i64) -> Clip {
    let note = |i| Note {
        pitch: (i % pitches) as u8,
        start: i / pitches * apart + 7,
        length: apart.min(500),
        velocity: 100,
    };
    let notes = (0..NOTES).map(|i| (NoteId::new(i as u64), note(i)));
    Clip::new(ClipTimes::new(0, bar_start(4_000))).with_notes(notes)
}

fn main() {
    let grids = [GridSize::Sixteenth, GridSize::Bar];
    for (name, pitches, apart) in [
        ("A chord of 8 notes every 1/16", 8, 20_000),
        ("One pitch, as close as notes can be", 1, 1),
    ] {
        for grid in grids {
            let timing = Timing { grid, strength: 75 };
            let clip = clip(pitches, apart).with_timing(Some(timing));
            let mut times = Vec::new();
            for _ in 0..ROUNDS {
                let start = Instant::now();
                black_box(black_box(&clip).heard_notes());
                times.push(start.elapsed().as_secs_f64() * 1_000.0);
            }
            times.sort_by(f64::total_cmp);
            let (middle, slowest) = (times[ROUNDS / 2], times[ROUNDS - 1]);
            println!(
                "{name}, grid of {}: {middle:.2} ms, slowest {slowest:.2} ms",
                grid.name()
            );
        }
    }
}
