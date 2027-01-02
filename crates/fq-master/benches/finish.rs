//! Measures how long it takes to finish a 4-minute song, at each aim. The limit is 6 seconds
//! on an Apple M3, and 3 seconds to work it out again after a dial is turned.
//!
//! ```bash
//! cargo bench -p fq-master --bench finish
//! ```
//!
//! Run it on an otherwise idle computer. It also times the rest that the app does for a song.

#[path = "../tests/common/mod.rs"]
mod common;

use std::hint::black_box;
use std::time::Instant;

use common::{RATE, Sound, mixes, sides, song};
use fq_master::{Aim, LIMITER, average_tone, finish, finish_from, render};

const SECONDS: usize = 240;

fn main() {
    if cfg!(debug_assertions) {
        println!("This is a debug build, so the times mean nothing.");
    }
    for (number, mix) in (1..).zip(mixes()) {
        let mix: Sound = mix.each_ref().map(|side| {
            let side = side.iter().copied().cycle();
            side.take(SECONDS * RATE as usize).collect()
        });
        for aim in Aim::ALL {
            let start = Instant::now();
            let finished = finish(&song(), aim, sides(black_box(&mix)), RATE, &mut |_| true);
            let seconds = start.elapsed().as_secs_f64();
            println!(
                "Song {number}, {aim:?}: {seconds:.2} s, {:?}",
                finished.unwrap()
            );
            // As after a dial is turned: a lower ceiling, starting from the last result.
            // The limit for this is 3 seconds.
            let mut changed = song();
            changed.effects[LIMITER]
                .values
                .insert(fq_devices::limiter::CEILING.0, -3.0);
            let start = Instant::now();
            let again = finish_from(
                &changed,
                aim,
                sides(black_box(&mix)),
                RATE,
                finished.as_ref(),
                &mut |_| true,
            );
            let seconds = start.elapsed().as_secs_f64();
            println!("Song {number}, {aim:?}, ceiling turned: {seconds:.2} s, {again:?}");
        }
        let finished = finish(&song(), Aim::Loud, sides(&mix), RATE, &mut |_| true).unwrap();
        let start = Instant::now();
        black_box(render(&song(), &finished, sides(&mix), RATE, &mut |_| true));
        let rendered = start.elapsed().as_secs_f64();
        let start = Instant::now();
        black_box(average_tone(sides(&mix), RATE));
        let tone = start.elapsed().as_secs_f64();
        println!("Song {number}: render {rendered:.2} s, average tone {tone:.2} s");
    }
}
