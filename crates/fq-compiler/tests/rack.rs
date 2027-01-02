//! Checks that a drum rack never uses the heap where that could hold up the sound.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use fq_compiler::{ClickPattern, FilePlay, FileStart, Playback, Sounds, playback};
use fq_devices::{
    compressor, crush, drive, drum_kit, echo, equaliser, filter, one_drum, reverb, sampler, synth,
};
use fq_engine::player::{LiveAction, LiveKey, LiveNote};
use fq_model::{
    Chain, Clip, ClipTimes, Command, Effect, Note, Pad, PadId, PadInfo, Song, SoundFile, Track,
    TrackId, Zone,
};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

/// Counts how often each thread uses the heap.
struct CountingAllocator;

thread_local! {
    static HEAP_CALLS: Cell<usize> = const { Cell::new(0) };
}

fn count_heap_call() {
    // Fails only while a thread is closing, when no test is counting.
    let _ = HEAP_CALLS.try_with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: every call goes to `System` unchanged, and counting does not allocate.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_heap_call();
        // SAFETY: the caller keeps the promises that `alloc` asks for.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_heap_call();
        // SAFETY: `ptr` came from `System` with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn heap_calls(work: impl FnOnce()) -> usize {
    let before = HEAP_CALLS.get();
    work();
    HEAP_CALLS.get() - before
}

#[test]
fn the_heap_counter_works() {
    assert_eq!(heap_calls(|| drop(black_box(Box::new(1)))), 2);
}

fn info(note: u8) -> PadInfo {
    PadInfo {
        note,
        name: format!("Pad {note}"),
        color: 1,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: Default::default(),
    }
}

/// A rack with a note on each of 8 pitches in every sixteenth.
fn song() -> (Song, TrackId) {
    let mut song = Song::default();
    let (track, clip) = (song.new_track_id(), song.new_clip_id());
    let new = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(Track::RACK)
        .with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(1))));
    song.apply(Command::AddTrack(track, 1, Box::new(new)))
        .unwrap();
    for step in 0..16 {
        for pitch in 40..48 {
            let note = Note {
                pitch,
                velocity: 100,
                start: step * TICKS_PER_SIXTEENTH,
                length: TICKS_PER_SIXTEENTH,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
    }
    (song, track)
}

#[test]
fn playing_and_changing_pads_never_uses_the_heap() {
    let (mut song, track) = song();
    let make = |_, _: &Track| fq_devices::create(synth::ID).unwrap();
    let Playback {
        mut engine,
        mut band,
        clock,
    } = playback(48_000, 256, make);
    band.play_from(0);
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    let mut kinds: Vec<_> = one_drum::IDS.iter().map(|(_, id)| *id).collect();
    kinds.extend([synth::ID, "org.example.missing"]);
    // As many again have sounds of their own, and one of the three is never ready.
    kinds.extend([sampler::ID; 8]);
    let files = ["1.wav", "2.wav", "3.wav"];
    let mut sounds = Sounds::default();
    for (file, level) in files.into_iter().zip([0.2, 0.3]) {
        let sound = sampler::prepare(48_000, vec![level; 5_000], None).unwrap();
        sounds.insert(file.into(), sound);
    }
    let mut new_sounds = 0;
    let (mut edits, mut peak) = (0, 0.0_f32);
    for round in 0..4_000_u64 {
        let pads: Vec<PadId> = song
            .track(track)
            .unwrap()
            .pads()
            .map(|(id, _)| id)
            .collect();
        let note = 40 + below(8) as u8;
        let id = song.new_device_id();
        let pad = pads.get(below(pads.len().max(1))).copied();
        let effect = pad.and_then(|pad| song.pad(pad)?.effects().next());
        let effect = effect.map(|(id, _)| id);
        let command = match (below(9), pad, effect) {
            (0 | 1, ..) => {
                let new = Pad::new(info(note), id).with_kind(kinds[below(kinds.len())]);
                Some(Command::AddPad(track, song.new_pad_id(), Box::new(new)))
            }
            (2, Some(pad), _) => Some(Command::RemovePad(pad)),
            (3 | 4, Some(pad), _) => {
                let mut info = song.pad(pad).unwrap().info().clone();
                info.note = note;
                info.muted = below(2) == 0;
                let others = pads.iter().filter(|other| **other != pad);
                info.cut_by = others.filter(|_| below(2) == 0).copied().collect();
                Some(Command::ChangePad(pad, info))
            }
            (5, Some(pad), _) => {
                let effect = Effect::new([echo::ID, filter::ID][below(2)]);
                let chain = Chain::Pad(pad);
                Some(Command::AddEffect(chain, id, 0, Box::new(effect)))
            }
            (8, Some(pad), _) if song.pad(pad).unwrap().kind() == sampler::ID => {
                new_sounds += 1;
                let zone = files.get(below(4)).map(|file| {
                    let mut zone = Zone::whole(SoundFile {
                        file: (*file).into(),
                        name: "Snare.wav".into(),
                        sample_rate: 48_000,
                        frames: 5_000,
                    });
                    zone.start = below(100) as u64;
                    Box::new(zone)
                });
                Some(Command::SetZone(
                    song.pad(pad).unwrap().instrument().0,
                    zone,
                ))
            }
            (6, _, Some(effect)) => Some(Command::RemoveEffect(effect)),
            _ => None,
        };
        edits += usize::from(command.is_some_and(|command| song.apply(command).is_ok()));
        band.update(&song, &sounds).unwrap();
        let action = match round % 2 {
            0 => LiveAction::Start {
                pitch: note,
                velocity: 90,
            },
            _ => LiveAction::End,
        };
        let live = LiveNote {
            key: LiveKey(round / 2),
            time_nanos: 0,
            action,
        };
        // It may be busy.
        let _ = band.play_live(track, live);
        if round % 200 == 100 {
            band.silence();
            band.play_from(0);
        }
        while band.next_played().is_some() {}
        clock.set(0);
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        let frames = 1 + below(256);
        let calls = heap_calls(|| engine.render(&mut left[..frames], &mut right[..frames]));
        assert_eq!(calls, 0, "round {round}");
        peak = left.iter().fold(peak, |peak, s| peak.max(s.abs()));
        band.collect_garbage();
    }
    assert_eq!(band.fault(), None);
    assert!(new_sounds > 50, "{new_sounds}");
    assert!(edits > 1_000 && peak > 0.1, "{edits} {peak}");
}

#[test]
fn stopping_all_sound_never_uses_the_heap() {
    let (mut song, rack) = song();
    let pad = Pad::new(info(40), song.new_device_id()).with_kind(one_drum::IDS[1].1);
    let pad = Command::AddPad(rack, song.new_pad_id(), Box::new(pad));
    song.apply(pad).unwrap();
    for kind in [Track::SYNTH, drum_kit::ID] {
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(kind);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
    }
    let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    // One track has every effect, and the others wait for it.
    for kind in [
        fq_devices::arpeggiator::ID,
        reverb::ID,
        echo::ID,
        filter::ID,
        drive::ID,
        compressor::ID,
        equaliser::ID,
        crush::ID,
    ] {
        let chain = Chain::Track(tracks[tracks.len() - 1]);
        let effect =
            Command::AddEffect(chain, song.new_device_id(), 0, Box::new(Effect::new(kind)));
        song.apply(effect).unwrap();
    }
    let make = |_, track: &Track| fq_devices::create(track.kind()).unwrap();
    let Playback {
        mut engine,
        mut band,
        ..
    } = playback(48_000, 256, make);
    band.set_metronome(true);
    let sound = sampler::prepare(48_000, vec![0.1; 48_000], None).unwrap();
    for _ in 0..20 {
        band.play_from(0);
        band.play_file(FilePlay {
            sound: sound.clone(),
            start: FileStart::Now,
            through: None,
            tune: 0.0,
        });
        for round in 0..30 {
            band.update(&song, &Sounds::default()).unwrap();
            match round {
                10 => tracks.iter().zip(0..).for_each(|(track, key)| {
                    let action = LiveAction::Start {
                        pitch: 40,
                        velocity: 100,
                    };
                    let live = LiveNote {
                        key: LiveKey(key),
                        time_nanos: 0,
                        action,
                    };
                    band.play_live(*track, live).unwrap();
                }),
                20 => band.silence(),
                _ => {}
            }
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            let calls = heap_calls(|| engine.render(&mut left, &mut right));
            assert_eq!(calls, 0);
            let sounds = left.iter().chain(&right).any(|sample| *sample != 0.0);
            assert!(round != 19 || sounds);
            assert!(round < 22 || !sounds, "round {round}");
            while band.next_played().is_some() {}
            band.collect_garbage();
        }
    }
    assert_eq!(band.fault(), None);
}

#[test]
fn waiting_for_a_note_and_clicking_between_beats_never_uses_the_heap() {
    let (song, track) = song();
    let make = |_, _: &Track| fq_devices::create(synth::ID).unwrap();
    let Playback {
        mut engine,
        mut band,
        clock,
    } = playback(48_000, 256, make);
    let (_sender, keeper) = fq_engine::live::live_queue();
    band.hear(keeper.starts());
    band.set_metronome(true);
    band.set_click_pattern(ClickPattern {
        parts: 4,
        ..ClickPattern::default()
    });
    band.start_on_note(0);
    let sounds = Sounds::default();
    let mut peak = 0.0_f32;
    for round in 0..600 {
        band.update(&song, &sounds).unwrap();
        if round == 100 {
            let action = LiveAction::Start {
                pitch: 60,
                velocity: 90,
            };
            let note = LiveNote {
                key: LiveKey(1),
                time_nanos: 0,
                action,
            };
            band.play_live(track, note).unwrap();
        } else if round == 300 {
            band.set_speed(0.5);
        }
        clock.set(0);
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        let calls = heap_calls(|| engine.render(&mut left, &mut right));
        assert_eq!(calls, 0, "round {round}");
        assert_eq!(band.is_waiting(), round < 100, "round {round}");
        peak = left.iter().fold(peak, |peak, s| peak.max(s.abs()));
        while band.next_played().is_some() {}
        band.collect_garbage();
    }
    assert!(peak > 0.1, "{peak}");
}
