//! Plays and exports songs in which a whole track is a little earlier or later.

use std::f32::consts::TAU;
use std::sync::Arc;

use fq_compiler::{Playback, Sides, Sounds, playback, render_to_end};
use fq_devices::{arpeggiator, echo, limiter, one_drum, recorded, sampler, sound_track, synth};
use fq_engine::device::Device;
use fq_engine::nodes::Synth;
use fq_engine::player::{LiveAction, LiveKey, LiveNote, Played};
use fq_engine::sample::Side;
use fq_model::{
    Chain, Clip, ClipTimes, Command, Effect, LoopRange, Note, Pad, PadInfo, Recorded, Recording,
    Song, SoundClip, SoundFile, SoundTimes, Track, TrackId, TrackInfo, Zone,
};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_start};

const RATE: u32 = 48_000;
/// Simple sines, so that a click would show.
const SINES: &str = "test.sines";
const KINDS: [&str; 7] = [
    SINES,
    synth::ID,
    Track::RACK,
    sampler::ID,
    Track::RECORDED,
    Track::SOUND,
    "arpeggio",
];

fn device(rate: u32) -> impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static {
    move |_, track| match track.kind() {
        SINES => Box::new(Synth::new(rate.into()).0),
        kind => fq_devices::create(kind).unwrap(),
    }
}

fn file(number: u64) -> SoundFile {
    SoundFile {
        file: format!("{number:016x}.wav"),
        name: "Tone.wav".into(),
        sample_rate: RATE,
        frames: 48_000,
    }
}

/// One second of 100 Hz. It starts and ends at 0.
fn tone() -> Vec<f32> {
    let angle = |i: usize| (i % 480) as f32 / 480.0 * TAU;
    (0..48_000).map(|i| angle(i).sin() * 0.3).collect()
}

fn sounds() -> Sounds {
    let mut sounds = Sounds::default();
    let data = sampler::prepare(RATE, tone(), None).unwrap();
    sounds.insert(file(1).file, data);
    let long = sound_track::prepare(RATE, Side::Decimal(tone().into()), None).unwrap();
    sounds.insert_long(file(2).file, long);
    let small = recorded::prepare(RATE, tone(), None, None).unwrap();
    sounds.insert_recording(file(3).file, None, small);
    sounds
}

/// Adds a track of this kind that plays on these sixteenths, and only on this side.
fn add(song: &mut Song, kind: &str, steps: &[i64], pan: f32) -> TrackId {
    let id = song.new_track_id();
    let info = TrackInfo {
        pan,
        ..song.new_track_info()
    };
    let arpeggio = kind == "arpeggio";
    let kind = if arpeggio { synth::ID } else { kind };
    let mut track = Track::new(info, song.new_device_id()).with_kind(kind);
    if kind == Track::RECORDED {
        let recorded = Recorded {
            name: "Tone".into(),
            recordings: vec![Recording {
                sound: file(3),
                key: 60,
                keys: (0, 127),
                soft: false,
                cents: 0.0,
                gain_db: 0.0,
                repeat: None,
                plays_on: false,
            }],
        };
        track = track.with_recorded(Some(Arc::new(recorded)));
    }
    let clip = song.new_clip_id();
    if kind != Track::SOUND {
        track = track.with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(2))));
    }
    song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
        .unwrap();
    for step in steps {
        let start = step * TICKS_PER_SIXTEENTH;
        if kind == Track::SOUND {
            let mut times = SoundTimes::whole(start, &file(2));
            times.length = 5_000;
            let new = Box::new(SoundClip {
                sound: file(2),
                times,
            });
            let add = Command::AddSoundClip(id, song.new_clip_id(), new);
            song.apply(add).unwrap();
        } else {
            let note = Note {
                pitch: 60,
                start,
                length: TICKS_PER_SIXTEENTH * 3 / 4,
                velocity: 100,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
    }
    let instrument = song.track(id).unwrap().instrument().0;
    if kind == sampler::ID {
        let zone = Box::new(Zone::whole(file(1)));
        song.apply(Command::SetZone(instrument, Some(zone)))
            .unwrap();
    }
    if kind == Track::RACK {
        let info = PadInfo {
            note: 60,
            name: "Kick".into(),
            color: 0,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: Default::default(),
        };
        let pad = Pad::new(info, song.new_device_id()).with_kind(one_drum::IDS[0].1);
        song.apply(Command::AddPad(id, song.new_pad_id(), Box::new(pad)))
            .unwrap();
    }
    if arpeggio {
        effect(song, id, arpeggiator::ID);
    }
    id
}

fn effect(song: &mut Song, track: TrackId, kind: &str) {
    let new = Box::new(Effect::new(kind));
    let add = Command::AddEffect(Chain::Track(track), song.new_device_id(), usize::MAX, new);
    song.apply(add).unwrap();
}

fn set_late(song: &mut Song, track: TrackId, late: i16) {
    let info = song.track(track).unwrap().info().clone();
    song.apply(Command::ChangeTrack(track, TrackInfo { late, ..info }))
        .unwrap();
}

/// A song that only has what is added to it, and does not repeat.
fn empty() -> (Song, TrackId) {
    let mut song = Song::default();
    let old = song.tracks().next().unwrap().0;
    let range = song.loop_range();
    song.apply(Command::SetLoop(LoopRange { on: false, ..range }))
        .unwrap();
    (song, old)
}

fn export(song: &Song, rate: u32) -> Sides {
    let sound = render_to_end(song, &sounds(), device(rate), rate, &mut |_| true);
    sound.unwrap().unwrap()
}

/// How many samples this many tenths of a millisecond last.
fn samples(late: i16, rate: u32) -> usize {
    (f64::from(late.unsigned_abs()) * f64::from(rate) / 10_000.0).round() as usize
}

#[test]
fn every_kind_of_track_is_exported_early_or_late_to_the_exact_sample() {
    for kind in KINDS {
        for rate in [44_100, 48_000, 96_000, 192_000] {
            // At the highest rate, only the longest times. They need the most room.
            let lates = [-1_000, 1_000, -123, 1, 777];
            let lates = if rate > 48_000 { &lates[..2] } else { &lates };
            let (mut song, old) = empty();
            let other = add(&mut song, SINES, &[0, 6, 12], -1.0);
            let moved = add(&mut song, kind, &[0, 3, 4, 10, 31], 1.0);
            song.apply(Command::RemoveTrack(old)).unwrap();
            // Another track's effect holds the sound back as well.
            effect(&mut song, other, limiter::ID);
            let (left, right) = export(&song, rate);
            assert!(right.iter().any(|s| s.abs() > 0.01), "{kind}");
            // Before the end of the file fades.
            let frames = (4.1 * f64::from(rate)) as usize;
            for &late in lates {
                let mut song = song.clone();
                set_late(&mut song, moved, late);
                let (new_left, new_right) = export(&song, rate);
                let by = samples(late, rate);
                let context = format!("{kind} at {rate}, {late}");
                // What is heard first begins the file.
                let (held, early) = if late < 0 {
                    ((new_left, left.as_slice()), (new_right, right.as_slice()))
                } else {
                    ((new_right, right.as_slice()), (new_left, left.as_slice()))
                };
                assert!(held.0[..by].iter().all(|s| *s == 0.0), "{context}");
                let (held, before) = (&held.0[by..][..frames], &held.1[..frames]);
                if late > 0 && ["arpeggio", synth::ID].contains(&kind) {
                    // This synth moves its controls once in every few samples, counted from when
                    // it was made. So its sound depends very slightly on the sample that a note
                    // starts on, also if someone moves the note by hand. The time is exact.
                    let starts = |side: &[f32]| side.iter().position(|s| *s != 0.0);
                    assert_eq!(starts(held), starts(before), "{context}");
                    let apart = |by: usize| {
                        let pairs = held[by..].iter().zip(before);
                        pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
                    };
                    let (exact, one_off) = (apart(0), apart(1));
                    assert!(exact < 0.000_5 && one_off > 10.0 * exact, "{context}");
                } else {
                    assert!(held == before, "{context}");
                }
                assert!(early.0[..frames] == early.1[..frames], "{context}");
            }
        }
    }
}

#[test]
fn an_early_track_that_starts_later_does_not_move_the_start_of_the_file() {
    let (mut song, old) = empty();
    add(&mut song, SINES, &[0, 6], -1.0);
    let moved = add(&mut song, SINES, &[2, 9], 1.0);
    song.apply(Command::RemoveTrack(old)).unwrap();
    let (left, right) = export(&song, RATE);
    set_late(&mut song, moved, -250);
    let (new_left, new_right) = export(&song, RATE);
    assert!(new_left[..90_000] == left[..90_000]);
    assert!(new_right[..90_000] == right[1_200..][..90_000]);
}

#[test]
fn two_tracks_can_be_as_far_apart_as_possible() {
    let (mut song, old) = empty();
    let first = add(&mut song, SINES, &[0], -1.0);
    let last = add(&mut song, SINES, &[0], 1.0);
    song.apply(Command::RemoveTrack(old)).unwrap();
    set_late(&mut song, first, -1_000);
    set_late(&mut song, last, 1_000);
    let (left, right) = export(&song, RATE);
    assert!(left[..9_000].iter().any(|s| s.abs() > 0.01));
    assert!(right[..9_600].iter().all(|s| *s == 0.0));
    assert!(right[9_600..][..20_000] == left[..20_000]);
}

/// Updates and plays one block.
fn block(playback: &mut Playback, song: &Song, sounds: &Sounds, frames: usize) -> Sides {
    playback.band.update(song, sounds).unwrap();
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    playback.engine.render(&mut left, &mut right);
    playback.band.collect_garbage();
    (left, right)
}

#[test]
fn with_every_track_back_at_0_all_is_as_it_was() {
    let (mut song, old) = empty();
    let tracks = KINDS.map(|kind| add(&mut song, kind, &[0, 3, 4, 10, 31], 0.0));
    song.apply(Command::RemoveTrack(old)).unwrap();
    let plain = export(&song, RATE);
    let mut moved = song.clone();
    for (track, late) in tracks.into_iter().zip([-1_000, 5, 70, -3, 1_000, 2, 400]) {
        set_late(&mut moved, track, late);
    }
    assert!(export(&moved, RATE) != plain);
    for track in tracks {
        set_late(&mut moved, track, 0);
    }
    assert_eq!(moved, song);
    assert!(export(&moved, RATE) == plain);
}

fn live(action: LiveAction) -> LiveNote {
    LiveNote {
        key: LiveKey(1),
        time_nanos: 0,
        action,
    }
}

/// Presses a key on a track that plays nothing else, while the song plays. Returns the sample
/// on which it is heard, and the place in samples that is reported.
fn press(other: i16, own: i16) -> (usize, f64) {
    let (mut song, old) = empty();
    let first = add(&mut song, SINES, &[0, 2, 4, 6, 8], -1.0);
    let played = add(&mut song, SINES, &[], 1.0);
    song.apply(Command::RemoveTrack(old)).unwrap();
    set_late(&mut song, first, other);
    set_late(&mut song, played, own);
    let sounds = sounds();
    let mut playback = playback(RATE, 256, device(RATE));
    playback.band.play_from(0);
    for _ in 0..40 {
        block(&mut playback, &song, &sounds, 256);
    }
    let start = LiveAction::Start {
        pitch: 60,
        velocity: 100,
    };
    playback.band.play_live(played, live(start)).unwrap();
    let (_, right) = block(&mut playback, &song, &sounds, 256);
    let heard = right.iter().position(|s| *s != 0.0).unwrap();
    let (_, Played::Note { place, .. }) = playback.band.next_played().unwrap() else {
        panic!("only a note was played");
    };
    let per_tick = song.tempo().samples_per_tick(RATE.into());
    (heard, place.unwrap().tick as f64 * per_tick)
}

#[test]
fn a_live_note_is_as_quick_whatever_is_early_or_late() {
    let (usual, place) = press(0, 0);
    // A tick lasts 0.3 samples, and a place is a whole number of them.
    assert!(usual < 3 && (place - 40.0 * 256.0).abs() < 0.2);
    for (other, own) in [
        (-1_000, 0),
        (1_000, 0),
        (0, 1_000),
        (0, -1_000),
        (-500, 300),
    ] {
        let (heard, place) = press(other, own);
        assert_eq!(heard, usual, "{other} {own}");
        // Someone who plays along hears the song this much later.
        let early = samples(other.min(own).min(0), RATE) as f64;
        let expected = 40.0 * 256.0 - early;
        assert!((place - expected).abs() < 0.2, "{other} {own}: {place}");
    }
}

#[test]
fn the_metronome_stays_with_the_song() {
    let clicks = |late| {
        let (mut song, old) = empty();
        let track = add(&mut song, SINES, &[], 0.0);
        song.apply(Command::RemoveTrack(old)).unwrap();
        set_late(&mut song, track, late);
        let sounds = sounds();
        let mut playback = playback(RATE, 256, device(RATE));
        playback.band.set_metronome(true);
        playback.band.play_from(0);
        let blocks = 0..200;
        let sound: Vec<_> = blocks
            .flat_map(|_| block(&mut playback, &song, &sounds, 256).0)
            .collect();
        (playback.band.latency_samples() as usize, sound)
    };
    let (none, plain) = clicks(0);
    assert!(none == 0 && plain.iter().any(|s| *s != 0.0));
    let (early, held) = clicks(-300);
    assert_eq!(early, 1_440);
    assert!(held[..early].iter().all(|s| *s == 0.0));
    assert!(held[early..] == plain[..plain.len() - early]);
    assert!(clicks(300) == (0, plain));
}

#[test]
fn moving_a_track_while_it_plays_never_clicks() {
    for kind in [SINES, Track::SOUND] {
        let (mut song, old) = empty();
        let steps: Vec<_> = (0..32).collect();
        let tracks = [-1.0, 1.0].map(|pan| add(&mut song, kind, &steps, pan));
        song.apply(Command::RemoveTrack(old)).unwrap();
        let range = song.loop_range();
        song.apply(Command::SetLoop(LoopRange { on: true, ..range }))
            .unwrap();
        let sounds = sounds();
        let largest = |moves: bool| {
            let mut song = song.clone();
            let mut playback = playback(RATE, 256, device(RATE));
            playback.band.play_from(0);
            let mut random = 0x2545_F491_4F6C_DD1D_u64;
            let (mut last, mut largest) = ((0.0, 0.0), 0.0_f32);
            for _ in 0..4_000 {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                if moves && random.is_multiple_of(3) {
                    let late = (random >> 20) % 2_001;
                    let track = tracks[(random >> 50) as usize % 2];
                    set_late(&mut song, track, late as i16 - 1_000);
                }
                let (left, right) = block(&mut playback, &song, &sounds, 256);
                for now in left.into_iter().zip(right) {
                    let (l, r): (f32, f32) = last;
                    largest = largest.max((now.0 - l).abs()).max((now.1 - r).abs());
                    last = now;
                }
            }
            largest
        };
        let (still, moving) = (largest(false), largest(true));
        // A sound that is broken off fades out while the next fades in, for 3 ms each. Up to
        // three overlap if the track moves again within that time, which one block of 256
        // samples rules out. Each adds its own step, and its level over the fade.
        let level = 0.3;
        let sine = level * TAU / 480.0;
        let limit = if kind == Track::SOUND {
            2.0 * (sine + level / 144.0) * 1.01
        } else {
            // Notes that sound go on, so nothing is broken off.
            1.1 * still
        };
        println!("{kind}: {still} still, {moving} moving, {limit} allowed");
        assert!(still > 0.0 && moving <= limit, "{moving} over {limit}");
    }
}

#[test]
fn an_echo_and_the_loop_move_with_their_track() {
    let (mut song, old) = empty();
    let track = add(&mut song, SINES, &[0, 3, 28], 0.0);
    effect(&mut song, track, echo::ID);
    song.apply(Command::RemoveTrack(old)).unwrap();
    let range = song.loop_range();
    song.apply(Command::SetLoop(LoopRange { on: true, ..range }))
        .unwrap();
    assert!(song.loop_length() >= TICKS_PER_QUARTER);
    let sounds = sounds();
    let heard = |song: &Song| {
        let mut playback = playback(RATE, 256, device(RATE));
        playback.band.play_from(0);
        let blocks = (0..1_600).flat_map(|_| block(&mut playback, song, &sounds, 256).0);
        blocks.collect::<Vec<_>>()
    };
    let plain = heard(&song);
    set_late(&mut song, track, 1_000);
    let late = heard(&song);
    assert!(late[4_800..] == plain[..plain.len() - 4_800]);
}
