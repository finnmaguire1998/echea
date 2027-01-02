//! Measures the largest song while its notes change ten times a second. Build it first, and
//! run it on a Mac that does nothing else:
//!
//! ```bash
//! cargo test --release -p fq-compiler large_song -- --ignored --nocapture --test-threads=1
//! ```
//!
//! The system may interrupt any block, so every block has two times: by the clock, and what
//! the thread itself used of the processor. A block that is long by the clock alone was
//! interrupted. Every play is the same, so a block that is slow because of the song is slow in
//! every play.

use std::time::Instant;

use fq_engine::device::Device;
use fq_model::{
    Chain, Clip, ClipTimes, Command, Effect, LoopRange, MoveKind, Note, NoteId, NoteMoveKind,
    NoteMoves, Song, Track,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo};

use crate::{Sounds, playback, track_moves, track_notes};

const RATE: u32 = 48_000;
const FRAMES: usize = 256;
/// Microseconds.
const AVAILABLE: f64 = FRAMES as f64 / RATE as f64 * 1e6;
/// 30 seconds.
const BLOCKS: usize = 5_625;
const PLAYS: usize = 5;
const NOTES: i64 = 16;
/// What one thread has to manage. A song can have more, and then several threads play it.
const TRACKS: usize = 16;

/// Processor time that this thread has used, in nanoseconds.
#[cfg(target_os = "macos")]
fn thread_nanos() -> Option<u64> {
    // From <time.h>. None of the approved libraries has it.
    const CLOCK_THREAD_CPUTIME_ID: u32 = 16;
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    // SAFETY: this only reads a clock, which every thread has.
    Some(unsafe { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) })
}

#[cfg(not(target_os = "macos"))]
fn thread_nanos() -> Option<u64> {
    None
}

/// Microseconds.
#[derive(Clone, Copy)]
struct Block {
    clock: f64,
    /// What the thread itself used of the processor, if the system says.
    own: Option<f64>,
}

/// A song with 16 tracks, where each has these clips. Each has this many beats of 16
/// notes, which it repeats until it has lasted `length`.
fn song(clips: i64, beats: i64, length: i64, repeat: LoopRange) -> Song {
    let mut song = Song::default();
    while song.tracks().count() < TRACKS {
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }
    let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    for id in tracks {
        let old: Vec<_> = song.track(id).unwrap().clips().map(|(id, _)| id).collect();
        for clip in old {
            song.apply(Command::RemoveClip(clip)).unwrap();
        }
        for i in 0..clips {
            let times = ClipTimes {
                length,
                ..ClipTimes::new(i * length, beats * 4 * STEP)
            };
            let note = |n: i64| Note {
                pitch: 40 + (n % NOTES) as u8,
                velocity: 60,
                start: (n / NOTES * 4 + n % 4) * STEP,
                length: STEP,
            };
            let ids = (song.new_note_id().number()..).map(NoteId::new);
            let clip = Clip::new(times).with_notes(ids.zip((0..beats * NOTES).map(note)));
            let add = Command::AddClip(id, song.new_clip_id(), Box::new(clip));
            song.apply(add).unwrap();
        }
    }
    song.apply(Command::SetLoop(repeat)).unwrap();
    song
}

/// Plays a song once. Returns every block, and how many milliseconds each update took.
fn play(mut song: Song) -> (Vec<Block>, Vec<f64>) {
    let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
    let mut playback = playback(RATE, FRAMES, synth);
    playback.band.play_from(0);
    assert!(playback.band.update(&song, &Sounds::default()).unwrap());
    let note = song.notes().next().unwrap();
    let mut blocks = Vec::with_capacity(BLOCKS);
    let mut updates = Vec::with_capacity(BLOCKS);
    let (mut left, mut right) = ([0.0; FRAMES], [0.0; FRAMES]);
    let mut loudness = 0.0;
    // A tenth of a second is about 19 blocks.
    for i in 0..BLOCKS {
        if i % 19 == 0 {
            let velocity = 60 + (i / 19 % 2) as u8;
            let change = Command::ChangeNote(note.0, Note { velocity, ..note.1 });
            song.apply(change).unwrap();
            let start = Instant::now();
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            updates.push(start.elapsed().as_secs_f64() * 1e3);
        }
        let (start, own) = (Instant::now(), thread_nanos());
        playback.engine.render(&mut left, &mut right);
        let own = own.zip(thread_nanos());
        blocks.push(Block {
            clock: start.elapsed().as_secs_f64() * 1e6,
            own: own.map(|(before, after)| after.saturating_sub(before) as f64 / 1e3),
        });
        assert!(left.iter().any(|sample| *sample != 0.0) || i == 0);
        loudness += left.iter().map(|x| f64::from(x * x)).sum::<f64>();
    }
    println!("loudness {loudness}");
    (blocks, updates)
}

fn middle_and_longest(times: impl Iterator<Item = f64>) -> (f64, f64) {
    let mut times: Vec<_> = times.collect();
    times.sort_by(f64::total_cmp);
    (times[times.len() / 2], times[times.len() - 1])
}

/// Plays a song several times and prints what it finds. Returns the longest block of the
/// first play.
fn measure(song: &Song) -> f64 {
    let mut plays = Vec::new();
    for number in 1..=PLAYS {
        let (blocks, updates) = play(song.clone());
        let (middle, longest) = middle_and_longest(blocks.iter().map(|block| block.clock));
        println!("play {number}: middle {middle:.0} µs, longest {longest:.0} µs by the clock");
        if blocks[0].own.is_some() {
            let own = blocks.iter().filter_map(|block| block.own);
            let (middle, longest) = middle_and_longest(own);
            println!("        middle {middle:.0} µs, longest {longest:.0} µs of processor time");
        }
        let (middle, longest) = middle_and_longest(updates.into_iter());
        println!("        each update: middle {middle:.1} ms, longest {longest:.1} ms");
        plays.push(blocks);
    }
    let over = |block: &Block| block.clock >= AVAILABLE;
    let numbers = (0..BLOCKS).filter(|i| plays.iter().any(|play| over(&play[*i])));
    println!("blocks over {AVAILABLE:.0} µs, as clock/processor in each play:");
    for i in numbers {
        let times = plays.iter().map(|play| {
            let own = play[i].own.map_or("?".into(), |own| format!("{own:.0}"));
            format!("{:.0}/{own}", play[i].clock)
        });
        println!("  block {i}: {}", times.collect::<Vec<_>>().join(", "));
    }
    let best = |i: usize| {
        plays
            .iter()
            .map(|play| play[i].clock)
            .fold(f64::MAX, f64::min)
    };
    let slowest = (0..BLOCKS).map(best).fold(0.0, f64::max);
    println!("slowest block, when each counts with its best play: {slowest:.0} µs");
    middle_and_longest(plays[0].iter().map(|block| block.clock)).1
}

/// 1,024 clips, which each play their notes 8 times.
fn largest_song() -> Song {
    let repeat = LoopRange {
        start: 6 * STEP,
        length: 32 * STEP,
        on: true,
    };
    song(1_024 / TRACKS as i64, 1, 8 * 4 * STEP, repeat)
}

#[test]
#[ignore = "a measurement, not a check"]
fn time_the_largest_song_while_its_notes_change() {
    let song = largest_song();
    let tracks = song.tracks().map(|(id, _)| id);
    let heard: usize = tracks.map(|id| track_notes(&song, id).len()).sum();
    assert_eq!(
        (song.notes().count(), heard),
        (Song::MOST_NOTES, Song::MOST_HEARD)
    );
    let longest = measure(&song);
    // Only the first play counts, so that more plays make this neither easier nor harder.
    assert!(longest < AVAILABLE, "a dropout");
}

/// Every wheel moves as often as a song allows, on every track at once. The pedal goes down and
/// up as well.
#[test]
#[ignore = "a measurement, not a check"]
fn time_the_largest_song_with_the_most_movements() {
    let mut song = largest_song();
    let clips: Vec<_> = song
        .tracks()
        .flat_map(|(_, track)| track.clips().map(|(id, _)| id))
        .collect();
    let each = (Song::MOST_MOVES_HEARD / clips.len() / 8) as i64;
    let length = 4 * STEP;
    for clip in clips {
        // The last of each goes back to rest, so that nothing is added there.
        let mut set = |kind, moves: Vec<(i64, i16)>| {
            let command = Command::SetMoves(clip, kind, 0..length, moves);
            song.apply(command).unwrap();
        };
        set(MoveKind::Pedal, vec![(0, 1), (length - 1, 0)]);
        let half = (each - 2) / 2;
        let ticks = (1..half).map(|i| i * length / half);
        let bends = ticks.clone().map(|tick| (tick, 100 + (tick / 100) as i16));
        set(MoveKind::Bend, bends.chain([(length - 1, 0)]).collect());
        let turns = ticks.map(|tick| (tick, 1 + (tick % 127) as i16));
        set(MoveKind::Wheel, turns.chain([(length - 1, 0)]).collect());
    }
    let heard: usize = song
        .tracks()
        .flat_map(|(_, track)| track.clips())
        .map(|(_, clip)| {
            let moves = MoveKind::ALL.map(|kind| clip.moves(kind).count());
            moves.iter().sum::<usize>() * clip.times().passes().count()
        })
        .sum();
    assert_eq!(heard, Song::MOST_MOVES_HEARD);
    let tracks = song.tracks().map(|(id, _)| id);
    let sent: usize = tracks.map(|id| track_moves(&song, id).len()).sum();
    println!("{heard} movements, and {sent} of them reach the engine");
    let longest = measure(&song);
    assert!(longest < AVAILABLE, "a dropout");
}

/// All the movements that a song can hold, as close together as they can be. Nobody can play
/// this, but a damaged file could hold it.
#[test]
#[ignore = "a measurement, not a check"]
fn time_the_most_movements_in_one_moment() {
    let repeat = LoopRange {
        start: 0,
        length: 32 * STEP,
        on: true,
    };
    // No clip repeats, or they could not have as many.
    let mut song = song(1, 8, 32 * STEP, repeat);
    // All of them then fall within one block.
    let fastest = Tempo::new(Tempo::MAX).unwrap();
    song.apply(Command::SetTempo(fastest)).unwrap();
    let each = (Song::MOST_MOVES / TRACKS / 2) as i64;
    let first = |(_, track): (_, &Track)| track.clips().next().unwrap().0;
    let clips: Vec<_> = song.tracks().map(first).collect();
    for clip in clips {
        for kind in [MoveKind::Bend, MoveKind::Wheel] {
            let moves = (1..each).map(|i| (i, 1 + (i % 2) as i16));
            let moves = moves.chain([(each, 0)]).collect();
            let command = Command::SetMoves(clip, kind, 0..4 * STEP, moves);
            song.apply(command).unwrap();
        }
    }
    let longest = measure(&song);
    assert!(longest < AVAILABLE, "a dropout");
}

/// How long it takes to send one changed note, in a song with one track and in one with the
/// most. Each track has four notes and two effects. The second may take 5 ms longer.
#[test]
#[ignore = "a measurement, not a check"]
fn time_one_changed_note_with_one_track_and_with_the_most() {
    let times = [1, Song::MOST_TRACKS].map(|count| {
        let mut song = Song::default();
        while song.tracks().count() < count {
            let track = Track::new(song.new_track_info(), song.new_device_id());
            let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
            song.apply(add).unwrap();
        }
        let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        for id in tracks {
            let old: Vec<_> = song.track(id).unwrap().clips().map(|(id, _)| id).collect();
            for clip in old {
                song.apply(Command::RemoveClip(clip)).unwrap();
            }
            let note = |pitch| Note {
                pitch,
                velocity: 60,
                start: 0,
                length: 32 * STEP,
            };
            let ids = (song.new_note_id().number()..).map(NoteId::new);
            let notes = ids.zip([40, 44, 47, 52].map(note));
            let clip = Clip::new(ClipTimes::new(0, 32 * STEP)).with_notes(notes);
            let add = Command::AddClip(id, song.new_clip_id(), Box::new(clip));
            song.apply(add).unwrap();
            for kind in [fq_devices::compressor::ID, fq_devices::equaliser::ID] {
                let effect = Box::new(Effect::new(kind));
                let add = Command::AddEffect(Chain::Track(id), song.new_device_id(), 0, effect);
                song.apply(add).unwrap();
            }
        }
        let repeat = LoopRange {
            start: 0,
            length: 32 * STEP,
            on: true,
        };
        song.apply(Command::SetLoop(repeat)).unwrap();
        let (_, updates) = play(song);
        let (middle, longest) = middle_and_longest(updates.into_iter());
        println!("{count} tracks: middle {middle:.3} ms, longest {longest:.3} ms");
        middle
    });
    assert!(times[1] - times[0] < 5.0);
}

/// The same notes at the same times, from one clip on each track that does not repeat. The
/// difference is what the size of the song costs.
#[test]
#[ignore = "a measurement, not a check"]
fn time_a_small_song_with_the_same_sound() {
    let repeat = LoopRange {
        start: 0,
        length: 32 * STEP,
        on: true,
    };
    measure(&song(1, 8, 32 * STEP, repeat));
}

/// 16 tracks that each hold a chord of three notes for a whole bar, over 8 bars. With `bends`,
/// every note bends, brightens and swells, with a new point for each sixteenth.
fn chords(bends: bool) -> Song {
    let mut song = Song::default();
    let bar = 16 * STEP;
    while song.tracks().count() < 16 {
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
        song.apply(add).unwrap();
    }
    let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    for id in tracks {
        let old: Vec<_> = song.track(id).unwrap().clips().map(|(id, _)| id).collect();
        for clip in old {
            song.apply(Command::RemoveClip(clip)).unwrap();
        }
        let clip = Clip::new(ClipTimes::new(0, 8 * bar));
        let clip_id = song.new_clip_id();
        song.apply(Command::AddClip(id, clip_id, Box::new(clip)))
            .unwrap();
        for n in 0..24 {
            let note = Note {
                pitch: 48 + (n % 3) as u8 * 4,
                start: n / 3 * bar,
                length: bar,
                velocity: 60,
            };
            let points = |most: i16| (0..16).map(move |i| (i * STEP, (i % 3 - 1) as i16 * most));
            let mut moves = NoteMoves::default();
            if bends {
                moves = moves
                    .with(NoteMoveKind::Pitch, points(200).collect())
                    .with(NoteMoveKind::Brightness, points(50).collect())
                    .with(NoteMoveKind::Loudness, points(50).collect());
            }
            let add = Command::AddMovingNote(clip_id, song.new_note_id(), note, Box::new(moves));
            song.apply(add).unwrap();
        }
    }
    let repeat = LoopRange {
        start: 0,
        length: 8 * bar,
        on: true,
    };
    song.apply(Command::SetLoop(repeat)).unwrap();
    song
}

#[test]
#[ignore = "a measurement, not a check"]
fn time_chords_whose_notes_move() {
    println!("without movements:");
    measure(&chords(false));
    println!("with movements:");
    let longest = measure(&chords(true));
    assert!(longest < AVAILABLE, "a dropout");
}

/// Every point that a song may play, spread over the largest song.
#[test]
#[ignore = "a measurement, not a check"]
fn time_the_largest_song_with_the_most_points() {
    let mut song = largest_song();
    let notes: Vec<_> = song.notes().collect();
    let each = Song::MOST_NOTE_MOVES_HEARD / Song::MOST_HEARD;
    for (id, note) in notes {
        let points = (0..each as i64).map(|i| (i * note.length / each as i64, i as i16 * 20 + 1));
        let set = Command::SetNoteMoves(id, NoteMoveKind::Pitch, points.collect());
        song.apply(set).unwrap();
    }
    let longest = measure(&song);
    assert!(longest < AVAILABLE, "a dropout");
}

/// All the points that a song can hold, as close together as they can be. Nobody can play
/// this, but a damaged file could hold it.
#[test]
#[ignore = "a measurement, not a check"]
fn time_the_most_points_in_one_moment() {
    let repeat = LoopRange {
        start: 0,
        length: 32 * STEP,
        on: true,
    };
    let mut song = song(1, 8, 32 * STEP, repeat);
    // All of them then fall within one block.
    let fastest = Tempo::new(Tempo::MAX).unwrap();
    song.apply(Command::SetTempo(fastest)).unwrap();
    let first: Vec<_> = song.notes().filter(|(_, note)| note.start == 0).collect();
    let each = (Song::MOST_NOTE_MOVES / first.len()).min(NoteMoves::MOST);
    println!("{} notes with {each} points each", first.len());
    for (id, _) in first {
        let points = (0..each as i64).map(|i| (i, 1 + (i % 2) as i16));
        let set = Command::SetNoteMoves(id, NoteMoveKind::Pitch, points.collect());
        song.apply(set).unwrap();
    }
    let longest = measure(&song);
    assert!(longest < AVAILABLE, "a dropout");
}
