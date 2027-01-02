//! Songs made with Echea's own sounds, for the tests and the speed test.
//!
//! The notes are original, and released under CC0 1.0.

// Each test uses only some of this.
#![allow(dead_code)]

use std::sync::OnceLock;

use fq_compiler::{Sounds, render_to_end};
use fq_devices::{drum_kit, presets, synth};
use fq_master::{Release, Song, Source};
use fq_model::{
    Clip, ClipId, ClipTimes, Command, ControlId, LoopRange, Note, NoteId, Track, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start};

pub const RATE: u32 = 48_000;

/// The left and the right.
pub type Sound = [Vec<f32>; 2];

/// A pitch, a start and a length in sixteenths, and a velocity.
type Notes = [(u8, i64, i64, u8)];

/// One bar.
const DRUMS: &Notes = &[
    (36, 0, 1, 120),
    (42, 0, 1, 80),
    (42, 2, 1, 60),
    (38, 4, 1, 110),
    (42, 4, 1, 80),
    (46, 6, 1, 70),
    (36, 7, 1, 90),
    (42, 8, 1, 80),
    (36, 10, 1, 115),
    (42, 10, 1, 60),
    (38, 12, 1, 115),
    (42, 12, 1, 80),
    (42, 14, 1, 65),
];
/// Two bars.
const BASS: &Notes = &[
    (33, 0, 3, 110),
    (33, 4, 2, 80),
    (40, 6, 2, 95),
    (45, 10, 4, 90),
    (29, 16, 3, 110),
    (36, 20, 2, 85),
    (41, 22, 2, 95),
    (31, 24, 7, 105),
];
const CHORDS: &Notes = &[
    (57, 0, 15, 80),
    (60, 0, 15, 80),
    (64, 0, 15, 80),
    (53, 16, 8, 80),
    (57, 16, 8, 80),
    (60, 16, 8, 80),
    (55, 24, 7, 80),
    (59, 24, 7, 80),
    (62, 24, 7, 80),
];
/// Short ones, between the beats.
const STABS: &Notes = &[
    (69, 2, 1, 90),
    (72, 2, 1, 90),
    (69, 7, 1, 75),
    (72, 7, 1, 75),
    (65, 18, 1, 90),
    (69, 18, 1, 90),
    (67, 26, 1, 90),
    (71, 26, 1, 90),
];
/// Four bars.
const TUNE: &Notes = &[
    (76, 0, 6, 100),
    (74, 6, 2, 85),
    (72, 8, 7, 95),
    (69, 18, 4, 90),
    (72, 22, 2, 85),
    (74, 24, 7, 100),
    (76, 32, 4, 105),
    (79, 36, 4, 110),
    (81, 40, 7, 105),
    (77, 50, 4, 95),
    (76, 54, 2, 85),
    (74, 56, 7, 100),
];

/// The tempo of each test song, and the sounds of its drums, bass, chords and tune.
const SONGS: [(f64, [&str; 5]); 3] = [
    (
        84.0,
        [
            "Plain Oak",
            "Deep Water",
            "First Light",
            "Dew Drop",
            "Winding Key",
        ],
    ),
    (
        108.0,
        [
            "Plain Oak",
            "Rubber Step",
            "Reed Bed",
            "Hot Kettle",
            "Paper Kite",
        ],
    ),
    (
        124.0,
        [
            "Quick Step",
            "Night Ferry",
            "Fifth Gear",
            "City Limits",
            "Signal Flare",
        ],
    ),
];

/// The mixes of three songs of eight bars. They are made once.
pub fn mixes() -> &'static [Sound; 3] {
    static MIXES: OnceLock<[Sound; 3]> = OnceLock::new();
    MIXES.get_or_init(|| SONGS.map(|(bpm, sounds)| mix(bpm, sounds)))
}

fn mix(bpm: f64, sounds: [&str; 5]) -> Sound {
    let mut song = fq_model::Song::default();
    let tempo = Tempo::new(bpm).unwrap();
    song.apply(Command::SetTempo(tempo)).unwrap();
    let off = LoopRange {
        on: false,
        ..song.loop_range()
    };
    song.apply(Command::SetLoop(off)).unwrap();
    let parts = [(DRUMS, 1), (BASS, 2), (CHORDS, 2), (STABS, 2), (TUNE, 4)];
    for (i, ((notes, bars), sound)) in parts.into_iter().zip(sounds).enumerate() {
        let kind = if i == 0 { drum_kit::ID } else { synth::ID };
        add_track(&mut song, kind, sound, notes, bars);
    }
    song.apply(Command::RemoveTrack(TrackId::new(0))).unwrap();
    let device = |_, track: &Track| fq_devices::create(track.kind()).unwrap();
    let sound = render_to_end(&song, &Sounds::default(), device, RATE, &mut |_| true);
    let (left, right) = sound.unwrap().unwrap();
    [left, right]
}

/// Adds a track that repeats these notes for eight bars.
fn add_track(song: &mut fq_model::Song, kind: &str, sound: &str, notes: &Notes, bars: i64) {
    let times = ClipTimes {
        length: bar_start(8),
        ..ClipTimes::new(0, bar_start(bars))
    };
    let notes = notes.iter().map(|&(pitch, start, length, velocity)| Note {
        pitch,
        start: start * TICKS_PER_SIXTEENTH,
        length: length * TICKS_PER_SIXTEENTH,
        velocity,
    });
    let ids = (song.new_note_id().number()..).map(NoteId::new);
    let clip = Clip::new(times).with_notes(ids.zip(notes));
    let id = ClipId::new(song.new_clip_id().number());
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(kind)
        .with_clip(id, clip);
    let device = track.instrument().0;
    let index = song.tracks().count();
    let add = Command::AddTrack(song.new_track_id(), index, Box::new(track));
    song.apply(add).unwrap();
    let preset = presets::of(kind).iter().find(|other| other.name == sound);
    for (id, value) in preset.unwrap().values {
        let set = Command::SetControl(device, ControlId(id.0), Some(*value));
        song.apply(set).unwrap();
    }
}

pub fn sides(sound: &Sound) -> [&[f32]; 2] {
    [&sound[0], &sound[1]]
}

pub fn song() -> Song {
    Song::new(
        1,
        "Paper lanterns",
        Source::File("/Mixes/Paper lanterns.wav".into()),
    )
}

pub fn release() -> Release {
    Release::new("First light")
}

/// As loud as `by` says, in dB.
pub fn turned(sound: &Sound, by: f32) -> Sound {
    let by = 10_f32.powf(by / 20.0);
    sound
        .each_ref()
        .map(|side| side.iter().map(|sample| sample * by).collect())
}

pub fn bits(sound: &Sound) -> [Vec<u32>; 2] {
    sound
        .each_ref()
        .map(|side| side.iter().map(|sample| sample.to_bits()).collect())
}

/// Makes the same random choices on every run.
pub struct Random(pub u32);

impl Random {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// From -1 to 1.
    pub fn sample(&mut self) -> f32 {
        (f64::from(self.next()) / f64::from(u32::MAX) * 2.0 - 1.0) as f32
    }
}
