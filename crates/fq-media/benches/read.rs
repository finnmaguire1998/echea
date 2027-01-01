//! Measures how long it takes to read a 5-minute stereo file, from memory: a WAV and an AIFF
//! of 24 bits, and an MP3 of 128 kbit/s.
//!
//! ```bash
//! cargo bench -p fq-media --bench read
//! ```
//!
//! Loading the file from the disk is not included. Run it on an otherwise idle computer.

use std::hint::black_box;
use std::time::Instant;

const RATE: u32 = 48_000;
const SECONDS: u32 = 5 * 60;
/// Two samples of three bytes.
const FRAME: u32 = 6;
const RUNS: usize = 21;

fn main() {
    if cfg!(debug_assertions) {
        println!("This is a debug build, so the times mean nothing.");
    }
    for (name, file) in [("WAV", wav()), ("AIFF", aiff()), ("MP3", mp3())] {
        let mut times: Vec<_> = (0..RUNS)
            .map(|_| {
                let start = Instant::now();
                let audio = fq_media::read(black_box(&file)).unwrap();
                let time = start.elapsed();
                assert_eq!(black_box(audio).left.len(), (RATE * SECONDS) as usize);
                time
            })
            .collect();
        times.sort();
        println!(
            "{name}, {} MB: usually {:.1} ms, from {:.1} to {:.1} ms in {RUNS} runs",
            file.len() / 1_000_000,
            times[RUNS / 2].as_secs_f64() * 1e3,
            times[0].as_secs_f64() * 1e3,
            times[RUNS - 1].as_secs_f64() * 1e3,
        );
    }
}

fn wav() -> Vec<u8> {
    let length = RATE * SECONDS * FRAME;
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((length + 36).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    // Whole numbers, in two channels.
    file.extend([1, 0, 2, 0]);
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * FRAME).to_le_bytes());
    // Bytes in a frame and bits in a sample.
    file.extend([FRAME as u8, 0, 24, 0]);
    file.extend(b"data");
    file.extend(length.to_le_bytes());
    file.extend(sound(length));
    file
}

fn aiff() -> Vec<u8> {
    let length = RATE * SECONDS * FRAME;
    let mut file = Vec::new();
    file.extend(b"FORM");
    file.extend((length + 46).to_be_bytes());
    file.extend(b"AIFFCOMM");
    file.extend(18_u32.to_be_bytes());
    // Two channels, then the frames, the bits, and 48,000 as a decimal of 80 bits.
    file.extend([0, 2]);
    file.extend((RATE * SECONDS).to_be_bytes());
    file.extend([0, 24, 0x40, 0x0E, 0xBB, 0x80, 0, 0, 0, 0, 0, 0]);
    file.extend(b"SSND");
    file.extend((length + 8).to_be_bytes());
    file.extend([0; 8]);
    file.extend(sound(length));
    file
}

/// A short sound of ours, again and again.
fn mp3() -> Vec<u8> {
    const PIECE: usize = 384;
    const PIECE_FRAMES: u32 = 1_152;
    let short = include_bytes!("../tests/reading/sounds/stereo-48000.mp3");
    // The first piece has no sound. It would say how long the short one is, so leave it out.
    let start = short.windows(4).position(|four| four == b"Info").unwrap() - 36;
    let sound = &short[start + PIECE..];
    let sound = &sound[..sound.len() / PIECE * PIECE];
    let pieces = (RATE * SECONDS / PIECE_FRAMES) as usize;
    sound.iter().copied().cycle().take(pieces * PIECE).collect()
}

/// Any bytes will do.
fn sound(length: u32) -> impl Iterator<Item = u8> {
    (0..length).map(|at| (at.wrapping_mul(0x9E37_79B9) >> 24) as u8)
}
