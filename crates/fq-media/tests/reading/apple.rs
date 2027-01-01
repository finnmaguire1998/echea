//! Files that `afconvert`, which comes with macOS, made from a sound of ours.
//!
//! To make them again, on a Mac:
//!
//! ```bash
//! cargo test -p fq-media --test reading -- --ignored make_the_files
//! ```

use std::path::PathBuf;
use std::process::Command;

use fq_media::read;

use crate::files::wav;

/// The bits of our sound, and each file made from it: its name, and what `afconvert` calls
/// its kind of file and way of storing. No file has fewer bits than the sound, so all of
/// them hold exactly the same samples.
const FILES: &[(u16, &str, &str, &str)] = &[
    (8, "8.wav", "WAVE", "UI8"),
    (8, "8.aiff", "AIFF", "BEI8"),
    (16, "16.wav", "WAVE", "LEI16"),
    (16, "16.aiff", "AIFF", "BEI16"),
    (16, "16.aifc", "AIFC", "BEI16"),
    (24, "24.wav", "WAVE", "LEI24"),
    (24, "24.aiff", "AIFF", "BEI24"),
    (24, "24.aifc", "AIFC", "BEI24"),
    (24, "32.wav", "WAVE", "LEI32"),
    (24, "32.aiff", "AIFF", "BEI32"),
    (24, "32.aifc", "AIFC", "BEI32"),
    (24, "32-decimal.wav", "WAVE", "LEF32"),
    (24, "32-decimal.aifc", "AIFC", "BEF32"),
    (24, "64-decimal.wav", "WAVE", "LEF64"),
    (24, "64-decimal.aifc", "AIFC", "BEF64"),
];

fn path(name: &str) -> PathBuf {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reading/apple");
    PathBuf::from(folder).join(name)
}

/// 50 stereo frames that jump about, so that no two bytes in the wrong place look right.
fn our_sound(bits: u16) -> Vec<u8> {
    let samples: Vec<_> = (1..=100_u32)
        .map(|n| n.wrapping_mul(0x9E37_79B9) >> (32 - bits))
        .collect();
    wav(44_100, 2, bits, &samples)
}

/// Every file, with its name.
pub fn files() -> impl Iterator<Item = (&'static str, Vec<u8>)> {
    FILES
        .iter()
        .map(|(_, name, ..)| (*name, std::fs::read(path(name)).unwrap()))
}

#[test]
fn files_from_a_mac_are_read_exactly() {
    for ((bits, ..), (name, file)) in FILES.iter().zip(files()) {
        assert!(file.len() < 10_000, "{name} has {} bytes", file.len());
        let ours = read(&our_sound(*bits)).unwrap();
        assert_eq!(ours.left.len(), 50);
        assert_eq!(read(&file).unwrap(), ours, "{name}");
    }
}

#[test]
#[ignore = "it writes the files that the other test reads, and needs a Mac"]
fn make_the_files() {
    let source = std::env::temp_dir().join(format!("fq-media-{}.wav", std::process::id()));
    std::fs::create_dir_all(path("")).unwrap();
    for (bits, name, kind, storing) in FILES {
        std::fs::write(&source, our_sound(*bits)).unwrap();
        let mut command = Command::new("afconvert");
        command.args(["-f", kind, "-d", storing]);
        let made = command.arg(&source).arg(path(name)).status().unwrap();
        assert!(made.success(), "{name}");
    }
    std::fs::remove_file(source).unwrap();
}
