//! How well hits are found in drum loops whose hits are known, made with Echea's own drums.
//! Run it with `--nocapture` to see the counts.

use fq_compiler::{Sounds, render_offline};
use fq_devices::drum_kit;
use fq_model::{Clip, ClipTimes, Command, LoopRange, Note, Song, Track};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo, bar_start};

use crate::sound::instrument;

const RATE: u32 = 48_000;
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const HAT: u8 = 42;
const OPEN: u8 = 46;
const TOM: u8 = 45;

/// A drum and the sixteenths of one bar on which it is struck.
type Line = (u8, &'static [i64]);

/// Each loop: its name, its tempo, and what plays.
const LOOPS: [(&str, f64, &[Line]); 5] = [
    (
        "rock",
        100.0,
        &[
            (KICK, &[0, 8, 10]),
            (SNARE, &[4, 12]),
            (HAT, &[0, 2, 4, 6, 8, 10, 12, 14]),
        ],
    ),
    (
        "four to the floor",
        124.0,
        &[
            (KICK, &[0, 4, 8, 12]),
            (CLAP, &[4, 12]),
            (OPEN, &[2, 6, 10, 14]),
        ],
    ),
    (
        "sixteenths",
        95.0,
        &[
            (KICK, &[0, 7, 10]),
            (SNARE, &[4, 12]),
            (HAT, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]),
        ],
    ),
    (
        "break",
        136.0,
        &[
            (KICK, &[0, 2, 10, 11]),
            (SNARE, &[4, 7, 9, 12, 15]),
            (HAT, &[0, 2, 4, 6, 8, 10, 12, 14]),
        ],
    ),
    (
        "toms",
        110.0,
        &[
            (KICK, &[0, 6]),
            (TOM, &[2, 3, 9, 11, 13, 14]),
            (SNARE, &[8]),
        ],
    ),
];

/// The sound of a loop, and where each hit is in samples. Hits at one time count once.
fn played(bpm: f64, lines: &[Line]) -> (Vec<f32>, Vec<usize>) {
    let mut song = Song::default();
    let tempo = Tempo::new(bpm).expect("a good tempo");
    let range = song.loop_range();
    let off = LoopRange { on: false, ..range };
    let (id, clip) = (song.new_track_id(), song.new_clip_id());
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(drum_kit::ID)
        .with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(1))));
    for command in [
        Command::SetTempo(tempo),
        Command::SetLoop(off),
        Command::AddTrack(id, 0, Box::new(track)),
    ] {
        song.apply(command).expect("a good edit");
    }
    let mut places = Vec::new();
    for &(pitch, steps) in lines {
        for &step in steps {
            let note = Note {
                pitch,
                start: step * STEP,
                length: STEP,
                velocity: if pitch == HAT { 70 } else { 110 },
            };
            let note_id = song.new_note_id();
            song.apply(Command::AddNote(clip, note_id, note))
                .expect("a good note");
            places.push((tempo.seconds(step * STEP) * f64::from(RATE)).round() as usize);
        }
    }
    places.sort_unstable();
    places.dedup();
    let frames = (tempo.seconds(bar_start(1)) * f64::from(RATE)) as usize;
    let (left, right) = render_offline(&song, &Sounds::default(), 0, instrument, RATE, 256, frames)
        .expect("the song can be rendered");
    let mono = left
        .iter()
        .zip(&right)
        .map(|(l, r)| (l + r) / 2.0)
        .collect();
    (mono, places)
}

/// How many hits were not found, and how many places were found where there is none. A find
/// within 20 ms of a hit is that hit.
fn count(found: &[usize], hits: &[usize]) -> (usize, usize) {
    let near = RATE as usize / 50;
    let mut unused: Vec<usize> = found.to_vec();
    let mut missed = 0;
    for &hit in hits {
        match unused.iter().position(|&at| at.abs_diff(hit) <= near) {
            Some(i) => {
                unused.remove(i);
            }
            None => missed += 1,
        }
    }
    (missed, unused.len())
}

#[test]
fn hits_of_labelled_drum_loops_are_found() {
    for sensitivity in [0.25, 0.5, 0.75] {
        let (mut all, mut missed, mut false_ones) = (0, 0, 0);
        for (name, bpm, lines) in LOOPS {
            let (sound, hits) = played(bpm, lines);
            let found = fq_dsp::hits::find(&sound, RATE, sensitivity);
            let (lost, extra) = count(&found, &hits);
            println!(
                "sensitivity {sensitivity}, {name}: {} hits, {lost} missed, {extra} false",
                hits.len()
            );
            (all, missed, false_ones) = (all + hits.len(), missed + lost, false_ones + extra);
        }
        println!("sensitivity {sensitivity}: {missed} of {all} missed, {false_ones} false");
        if sensitivity == 0.5 {
            // What it reaches now, so that it does not get worse unseen.
            assert!(missed * 10 <= all && false_ones * 10 <= all);
        }
    }
}
