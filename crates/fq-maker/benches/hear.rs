//! Measures how long it takes to read and listen to 50 recordings of 5 seconds, one after
//! another. The limit is 5 seconds on an Apple M3.
//!
//! `cargo bench -p fq-maker --bench hear`
//!
//! Loading the files from the disk is not included. Run it on an otherwise idle computer.

use std::f64::consts::TAU;
use std::hint::black_box;
use std::time::Instant;

const RATE: u32 = 48_000;
const SECONDS: u32 = 5;
const RECORDINGS: u32 = 50;
const RUNS: usize = 5;

fn main() {
    if cfg!(debug_assertions) {
        println!("This is a debug build, so the times mean nothing.");
    }
    let files: Vec<_> = (0..RECORDINGS).map(|i| (36 + i, wav(36 + i))).collect();
    let mut times: Vec<_> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            for (key, file) in &files {
                let audio = fq_media::read(black_box(file)).unwrap();
                let heard = fq_maker::hear(&audio).unwrap();
                assert_eq!(u32::from(black_box(heard).key), *key);
            }
            start.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{RECORDINGS} recordings: usually {:.2} s, from {:.2} to {:.2} s in {RUNS} runs",
        times[RUNS / 2],
        times[0],
        times[RUNS - 1],
    );
}

/// A note that fades, with 10 harmonics, in two channels of 16 bits.
fn wav(key: u32) -> Vec<u8> {
    let hertz = 440.0 * ((f64::from(key) - 69.0) / 12.0).exp2();
    let length = RATE * SECONDS * 4;
    let mut file = b"RIFF".to_vec();
    file.extend((length + 36).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(b"\x04\0\x10\0data");
    file.extend(length.to_le_bytes());
    for i in 0..RATE * SECONDS {
        let time = f64::from(i) / f64::from(RATE);
        let harmonics = (1..=10).map(f64::from);
        let sum: f64 = harmonics.map(|n| (TAU * n * hertz * time).sin() / n).sum();
        let sample = (8_000.0 * sum * (-time).exp()) as i16;
        file.extend(sample.to_le_bytes());
        file.extend(sample.to_le_bytes());
    }
    file
}
