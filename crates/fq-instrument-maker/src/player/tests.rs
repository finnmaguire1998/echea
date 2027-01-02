use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
};

use super::*;
use crate::{
    instrument::Instrument,
    testing::{Device, Pretend, item},
};

fn player() -> (Player, Device) {
    let (output, device) = Pretend::new();
    (Player::new(Box::new(output)), device)
}

/// Counts what a thread asks of the allocator while it is watched.
struct Counting;

thread_local! {
    static WATCHED: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

fn count() {
    if WATCHED.get() {
        CALLS.set(CALLS.get() + 1);
    }
}

// SAFETY: It only counts, and hands everything on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: The caller keeps the promises that the system's allocator needs.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, place: *mut u8, layout: Layout) {
        count();
        // SAFETY: As above.
        unsafe { System.dealloc(place, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const BLOCK: usize = 256;

/// The left side of the next blocks, and how often the allocator was asked meanwhile.
fn render(device: &Device, blocks: usize) -> (Vec<f32>, usize) {
    let mut device = device.lock().unwrap();
    let render = device.as_mut().expect("the device is open");
    let mut all = Vec::with_capacity(blocks * BLOCK);
    let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    CALLS.set(0);
    for _ in 0..blocks {
        WATCHED.set(true);
        render(
            &mut left,
            &mut right,
            fq_platform::audio::Extra {
                time: now_nanos(),
                more: &mut [],
            },
        );
        WATCHED.set(false);
        all.extend_from_slice(&left);
    }
    (all, CALLS.get())
}

fn piano() -> Instrument {
    let mut instrument = Instrument::default();
    instrument.add(vec![item(1, "C4.wav", 60, 0.5)]);
    instrument
}

fn give(player: &mut Player, instrument: &Instrument) {
    player.set_instrument(instrument.song(None), instrument.sounds());
    player.update();
}

/// The first sample that is heard, and what comes after it.
fn heard(samples: &[f32]) -> &[f32] {
    let start = samples.iter().position(|sample| *sample != 0.0);
    &samples[start.expect("something is heard")..]
}

#[test]
fn nothing_opens_until_there_is_something_to_play() {
    let (mut player, device) = player();
    player.stay_ready();
    player.start(LiveKey(1), 60, 100);
    player.set_instrument(Instrument::default().song(None), Sounds::default());
    assert!(device.lock().unwrap().is_none());
    assert_eq!(player.wake(false), None);
    give(&mut player, &piano());
    assert!(device.lock().unwrap().is_some());
}

#[test]
fn a_note_sounds_as_it_does_in_echea_sample_for_sample() {
    let instrument = piano();
    let (mut player, device) = player();
    give(&mut player, &instrument);
    player.start(LiveKey(1), 64, 100);
    let (ours, _) = render(&device, 64);

    // Echea: a song with this instrument on its track, and the same note.
    let Playback {
        mut engine,
        mut band,
        ..
    } = playback(48_000, BLOCK, |_, track| {
        fq_devices::create(track.kind()).unwrap()
    });
    let song = instrument.song(None);
    while band.update(&song, &instrument.sounds()) == Ok(false) {}
    let track = track_of(&song).unwrap();
    let note = LiveNote {
        key: LiveKey(1),
        time_nanos: 0,
        action: LiveAction::Start {
            pitch: 64,
            velocity: 100,
        },
    };
    band.play_live(track, note).unwrap();
    let mut theirs = Vec::new();
    let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
    for _ in 0..64 {
        engine.render(&mut left, &mut right);
        theirs.extend_from_slice(&left);
    }
    let (ours, theirs) = (heard(&ours), heard(&theirs));
    let length = ours.len().min(theirs.len());
    assert!(length > 10_000);
    assert_eq!(ours[..length], theirs[..length]);
}

#[test]
fn adding_recordings_while_a_note_sounds_makes_no_click_and_allocates_nothing() {
    let mut instrument = piano();
    let (mut player, device) = player();
    give(&mut player, &instrument);
    player.start(LiveKey(1), 60, 100);
    let (before, calls) = render(&device, 20);
    assert_eq!(calls, 0);
    instrument.add(vec![item(2, "C5.wav", 72, 0.5), item(3, "C3.wav", 48, 0.5)]);
    give(&mut player, &instrument);
    let (after, calls) = render(&device, 20);
    assert_eq!(calls, 0);
    let step = |samples: &[f32]| {
        let steps = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0, f32::max)
    };
    let joined: Vec<f32> = before.iter().chain(&after).copied().collect();
    let usual = step(&before[before.len() / 2..]);
    assert!(usual > 0.0);
    assert!(step(&joined[before.len() - 1..]) <= usual * 1.05);
    // The note that was down still sounds.
    assert!(after[after.len() - BLOCK..].iter().any(|s| s.abs() > 0.01));
}

#[test]
fn a_midi_keyboard_plays_and_its_keys_are_known() {
    let (mut player, device) = player();
    let mut keyboard = player.take_midi_sender().unwrap();
    assert!(player.take_midi_sender().is_none());
    give(&mut player, &piano());
    let key = LiveKey(*MIDI_KEYS.start());
    let note = |action| LiveNote {
        key,
        time_nanos: now_nanos(),
        action,
    };
    keyboard.send(note(LiveAction::Start {
        pitch: 64,
        velocity: 90,
    }));
    let (samples, _) = render(&device, 8);
    heard(&samples);
    player.update();
    assert_eq!(player.midi_notes().collect::<Vec<_>>(), [(64, 90)]);
    keyboard.send(note(LiveAction::End));
    render(&device, 8);
    player.update();
    assert_eq!(player.midi_notes().count(), 0);
}

#[test]
fn a_note_ends_and_the_device_closes_when_idle() {
    let (mut player, device) = player();
    give(&mut player, &piano());
    player.start(LiveKey(1), 60, 100);
    render(&device, 4);
    player.end(LiveKey(1));
    // A released note is over after its release.
    let (samples, _) = render(&device, 2_000);
    assert!(samples[samples.len() - BLOCK..].iter().all(|s| *s == 0.0));
    player.last_use = Instant::now().checked_sub(KEEP_OPEN * 2).unwrap();
    player.update();
    assert!(device.lock().unwrap().is_none());
    // The next note opens it again.
    player.start(LiveKey(2), 60, 100);
    let (samples, _) = render(&device, 8);
    heard(&samples);
}
