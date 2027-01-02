//! Plays 64 synth tracks while another thread edits the project 20 times a
//! second, and fails if there is a single dropout.
//!
//! ```bash
//! cargo run --release -p audio-soak -- [--seconds 60] [--workers 3] [--volume 0] \
//!     [--frames 64] [--rate 48000] [--alone 0] [--full 0]
//! ```
//!
//! With `--alone 0.2`, the workers sleep while the callback needs less than that part of a
//! block by itself, as in the app. With 0, every block wakes them.
//!
//! With `--full 1`, each track has the app's own synth with a chord of four notes, an equaliser
//! and a compressor. That is the song of the `full_song` benchmark in `fq-devices`, whose
//! threads do not have the audio device's priority. Here they do. Use `--frames 128` to
//! compare the two.
//!
//! It is silent unless given a volume. Keep the Mac awake with
//! `caffeinate -d -i`, and leave it otherwise idle. The exit code is 1 if any
//! limit was broken.
//!
//! # Looking for calls that could block
//!
//! RealtimeSanitizer ends the program at the first call on an audio thread that
//! could block. That includes the `yield_now` that the callback is allowed after
//! waiting about 35 µs for a worker, so a report of `sched_yield` is no fault.
//! Rust's own copy of the sanitizer saves downloading another, but needs the name
//! that the linker expects:
//!
//! ```bash
//! mkdir -p target/rtsan
//! cp "$(rustc --print sysroot)/lib/librustc-stable_rt.rtsan.dylib" \
//!     target/rtsan/libclang_rt.rtsan_osx_dynamic.dylib
//! RTSAN_ENABLE=1 RTSAN_LIB_PATH=$PWD/target/rtsan/libclang_rt.rtsan_osx_dynamic.dylib \
//!     cargo run --release -p audio-soak --features rtsan --target-dir target/rtsan
//! ```
//!
//! # Proving that it can fail
//!
//! `--fault stall` holds up one callback for 5 ms, and `--fault allocate` makes
//! one allocate memory, which only RealtimeSanitizer notices.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod probe;
mod report;
#[cfg(target_os = "macos")]
mod soak;
mod song;
mod sys;

use std::process::ExitCode;

use fq_platform::audio::StreamConfig;

use probe::Fault;

/// Full scale is 1. Anything near it is painful on headphones.
const LOUDEST: f32 = 0.25;
/// On an Apple M3, half the blocks finished within 83 µs with 3 workers, 72 with 7,
/// 82 with 8 and 132 with none. So more than 3 gain little, and 3 leave processor
/// cores for the rest of the app.
const DEFAULT_WORKERS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    seconds: f64,
    workers: usize,
    volume: f32,
    config: StreamConfig,
    /// The part of a block that the callback works alone.
    alone: f64,
    /// Each track has an equaliser and a compressor.
    full: bool,
    fault: Fault,
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    #[cfg(target_os = "macos")]
    return soak::run(options);
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("{options:?} cannot run here, because audio output needs macOS");
        ExitCode::FAILURE
    }
}

fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        seconds: 60.0,
        workers: DEFAULT_WORKERS,
        volume: 0.0,
        config: StreamConfig {
            sample_rate: 48_000,
            buffer_frames: 64,
        },
        alone: 0.0,
        full: false,
        fault: Fault::None,
    };
    while let Some(name) = arguments.next() {
        let value = arguments.next().unwrap_or_default();
        if name == "--fault" {
            options.fault = match value.as_str() {
                "stall" => Fault::Stall,
                "allocate" => Fault::Allocate,
                _ => return Err("--fault needs stall or allocate".into()),
            };
            continue;
        }
        let number = value.parse::<f64>().ok();
        let number = number
            .filter(|number| number.is_finite() && *number >= 0.0)
            .ok_or_else(|| format!("{name} needs a number"))?;
        match name.as_str() {
            "--seconds" => options.seconds = number.clamp(2.0, 86_400.0),
            "--workers" => options.workers = number.min(64.0) as usize,
            "--full" => options.full = number > 0.0,
            "--alone" => options.alone = number.min(1.0),
            "--volume" => options.volume = (number as f32).min(LOUDEST),
            "--rate" => options.config.sample_rate = number as u32,
            "--frames" => options.config.buffer_frames = number as u32,
            _ => return Err(format!("unknown option {name}")),
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_all(arguments: &str) -> Result<Options, String> {
        parse(arguments.split_whitespace().map(String::from))
    }

    #[test]
    fn options() {
        let usual = parse_all("").unwrap();
        assert_eq!((usual.volume, usual.fault), (0.0, Fault::None));
        let options = parse_all(
            "--seconds 1800 --workers 8 --volume 1 --frames 128 --alone 0.2 --full 1 --fault stall",
        )
        .unwrap();
        assert_eq!((options.seconds, options.workers), (1800.0, 8));
        assert_eq!((usual.full, options.full), (false, true));
        assert_eq!((usual.alone, options.alone), (0.0, 0.2));
        assert_eq!(options.volume, LOUDEST);
        assert_eq!(options.config.buffer_frames, 128);
        assert_eq!(options.fault, Fault::Stall);
        for wrong in [
            "--seconds",
            "--seconds -1",
            "--volume NaN",
            "--fault x",
            "--x 1",
        ] {
            assert!(parse_all(wrong).is_err(), "{wrong}");
        }
    }
}
