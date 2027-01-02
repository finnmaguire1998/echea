//! A song sounds the same, sample for sample, however many threads share the work.

use std::cell::Cell;
use std::sync::mpsc::channel;
use std::thread;

use fq_compiler::{Playback, Sounds, playback_with_workers};
use fq_devices::{arpeggiator, compressor, echo, equaliser, filter, one_drum, reverb};
use fq_engine::workers::{Alone, WorkerHandle};
use fq_model::{
    Chain, Clip, ClipTimes, Command, ControlId, Effect, LoopRange, Note, Pad, PadInfo, Song, Track,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

const BLOCK: usize = 256;

/// As many tracks as a song can have. The second is a drum rack. They have different
/// effects, and some of those delay the sound of their track.
fn song() -> Song {
    let mut song = Song::default();
    while song.tracks().count() < Song::MOST_TRACKS {
        let number = song.tracks().count();
        let (id, clip) = (song.new_track_id(), song.new_clip_id());
        let times = ClipTimes::new(0, bar_start(1));
        let mut track = Track::new(song.new_track_info(), song.new_device_id())
            .with_clip(clip, Clip::new(times));
        if number == 1 {
            track = track.with_kind(Track::RACK);
        }
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        for step in 0..16 {
            let note = Note {
                pitch: 40 + ((step * 5 + number as i64) % 24) as u8,
                velocity: 60 + step as u8,
                start: step * STEP,
                length: 3 * STEP,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(add).unwrap();
        }
        let effects = [
            [filter::ID, echo::ID],
            [compressor::ID, equaliser::ID],
            [reverb::ID, arpeggiator::ID],
        ];
        for kind in effects[number % 3] {
            let effect = Box::new(Effect::new(kind));
            // A drum rack cannot have the arpeggiator.
            let id = song.new_device_id();
            let _ = song.apply(Command::AddEffect(
                Chain::Track(track_at(&song, number)),
                id,
                0,
                effect,
            ));
        }
        if number == 1 {
            for (i, (_, kind)) in one_drum::IDS.iter().enumerate() {
                let info = PadInfo {
                    note: 40 + i as u8,
                    name: format!("Pad {i}"),
                    color: 1,
                    volume_db: 0.0,
                    pan: 0.0,
                    muted: false,
                    cut_by: Default::default(),
                };
                let pad = Pad::new(info, song.new_device_id()).with_kind(*kind);
                let add = Command::AddPad(id, song.new_pad_id(), Box::new(pad));
                song.apply(add).unwrap();
            }
        }
    }
    let repeat = LoopRange {
        start: 2 * STEP,
        length: 7 * STEP,
        on: true,
    };
    song.apply(Command::SetLoop(repeat)).unwrap();
    song
}

fn track_at(song: &Song, place: usize) -> fq_model::TrackId {
    song.tracks().nth(place).unwrap().0
}

/// Plays the song, and changes it on the way.
fn play(workers: Vec<WorkerHandle>, alone: Option<Alone>) -> Vec<u32> {
    let mut song = song();
    let make = |_, track: &Track| fq_devices::create(track.kind()).unwrap();
    let Playback {
        mut engine,
        mut band,
        clock: _clock,
    } = playback_with_workers(48_000, BLOCK, make, workers);
    if let Some(alone) = alone {
        engine.set_alone(alone);
    }
    band.play_from(0);
    let mut sound = Vec::new();
    for block in 0..400 {
        match block {
            100 => {
                let gone = track_at(&song, 3);
                song.apply(Command::RemoveTrack(gone)).unwrap();
            }
            150 => band.set_solo([track_at(&song, 0), track_at(&song, 1)].into()),
            200 => band.set_solo(Default::default()),
            250 => {
                let synth = song.tracks().next().unwrap().1.instrument().0;
                let cutoff = ControlId(fq_devices::controls::CUTOFF.0);
                song.apply(Command::SetControl(synth, cutoff, Some(300.0)))
                    .unwrap();
            }
            _ => {}
        }
        band.update(&song, &Sounds::default()).unwrap();
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        engine.render(&mut left, &mut right);
        sound.extend(left.iter().chain(&right).map(|sample| sample.to_bits()));
    }
    assert_eq!(band.fault(), None);
    sound
}

/// Goes up by one at each look, so that help comes partway through a block.
fn steps() -> u64 {
    thread_local!(static LOOKS: Cell<u64> = const { Cell::new(0) });
    LOOKS.replace(LOOKS.get() + 1)
}

#[test]
fn a_song_sounds_the_same_with_any_number_of_workers() {
    let expected = play(Vec::new(), None);
    assert!(expected.iter().any(|bits| *bits != 0));
    let some = Alone {
        clock: steps,
        nanos_per_frame: 4.0 / BLOCK as f64,
    };
    for (count, alone) in [(1, None), (3, None), (3, Some(some))] {
        let (sender, handles) = channel();
        let threads: Vec<_> = (0..count)
            .map(|_| {
                let sender = sender.clone();
                thread::spawn(move || {
                    let (handle, mut worker) = WorkerHandle::for_this_thread();
                    sender.send(handle).unwrap();
                    worker.run();
                })
            })
            .collect();
        let sound = play(handles.iter().take(count).collect(), alone);
        assert!(sound == expected, "{count} workers, {alone:?}");
        for thread in threads {
            thread.join().unwrap();
        }
    }
}
