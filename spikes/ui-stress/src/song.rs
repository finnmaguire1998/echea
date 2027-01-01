//! A made-up song with 200 tracks and 10,000 clips.

use fq_gfx::Color;
use fq_ui::timeline::Span;

pub const TRACKS: usize = 200;
pub const CLIPS_PER_TRACK: usize = 50;
pub const TICKS_PER_BAR: i64 = 80_640 * 4;

pub struct Song {
    pub tracks: Vec<Track>,
    /// Length in ticks.
    pub length: i64,
}

pub struct Track {
    pub name: String,
    pub color: Color,
    pub spans: Vec<Span>,
    /// Matches `spans`.
    pub clips: Vec<Clip>,
}

pub struct Clip {
    pub name: String,
    pub notes: Vec<Note>,
}

/// Times are relative to the clip. Pitch runs from 0 (low) to 1 (high).
pub struct Note {
    pub start: i64,
    pub len: i64,
    pub pitch: f32,
}

/// Small repeatable random number generator, so every run is identical.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

pub fn generate() -> Song {
    const NAMES: [&str; 8] = [
        "Kick", "Snare", "Hats", "Bass", "Pad", "Lead", "Vocal", "Strings",
    ];
    const COLORS: [u32; 8] = [
        0x4F7CDB, 0x3FA796, 0xC98A3A, 0xB85C8E, 0x7A68C9, 0x5A9E4B, 0xC25B4E, 0x4A9BC4,
    ];
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut length = 0;
    let tracks = (0..TRACKS)
        .map(|t| {
            let name = NAMES[t % NAMES.len()];
            let mut at = 0;
            let mut spans = Vec::new();
            let mut clips = Vec::new();
            for c in 0..CLIPS_PER_TRACK {
                at += random.below(3) as i64 * TICKS_PER_BAR;
                let len = (1 + random.below(8) as i64) * TICKS_PER_BAR;
                let notes = 8 + random.below(41) as i64;
                spans.push(Span::new(at, len));
                clips.push(Clip {
                    // Every name differs, as a worst case for text.
                    name: format!("{name} {}", t * CLIPS_PER_TRACK + c),
                    notes: (0..notes)
                        .map(|n| Note {
                            start: len * n / notes,
                            len: len / notes * 3 / 4,
                            pitch: random.below(24) as f32 / 23.0,
                        })
                        .collect(),
                });
                at += len;
            }
            length = length.max(at);
            Track {
                name: format!("{} {name}", t + 1),
                color: Color::hex(COLORS[t % COLORS.len()]),
                spans,
                clips,
            }
        })
        .collect();
    Song { tracks, length }
}
