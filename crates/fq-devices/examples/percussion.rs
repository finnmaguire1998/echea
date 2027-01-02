//! Writes the cymbals and percussion as raw 32-bit samples at 48 kHz, to judge by ear.
//!
//! ```bash
//! cargo run --release -p fq-devices --example percussion -- <folder>
//! ```

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use fq_devices::drum::{Drum, DrumKind, Hit, Shape};

const KINDS: [(DrumKind, &str); 9] = [
    (DrumKind::Kick, "kick"),
    (DrumKind::Snare, "snare"),
    (DrumKind::ClosedHat, "hat"),
    (DrumKind::Rim, "rim"),
    (DrumKind::Shaker, "shaker"),
    (DrumKind::Cowbell, "cowbell"),
    (DrumKind::Crash, "crash"),
    (DrumKind::Ride, "ride"),
    (DrumKind::HandDrum, "hand"),
];

fn main() -> Result<(), Box<dyn Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).ok_or("give a folder")?);
    fs::create_dir_all(&folder)?;
    for (kind, name) in KINDS {
        for (own, label) in [(-1.0, "low"), (0.0, "mid"), (1.0, "high")] {
            for (length, long) in [(1.0, ""), (4.0, "-long")] {
                let mut drum = Drum::new(kind, 48_000.0);
                drum.hit(Hit {
                    velocity: 127,
                    level_db: 0.0,
                    semitones: 0.0,
                    length,
                    shape: Shape {
                        own,
                        ..Shape::default()
                    },
                    force: 0.0,
                });
                let mut sound = vec![0.0; drum.remaining() as usize];
                let start = Instant::now();
                for block in sound.chunks_mut(128) {
                    drum.add_to(block);
                }
                let part = start.elapsed().as_secs_f64() / (sound.len() as f64 / 48_000.0);
                println!("{name}-{label}{long}: {:.3} % of a core", 100.0 * part);
                let bytes: Vec<u8> = sound.iter().flat_map(|s| s.to_le_bytes()).collect();
                fs::write(folder.join(format!("{name}-{label}{long}.f32")), bytes)?;
            }
        }
    }
    Ok(())
}
