//! Checks that the instruments cannot harm the audio thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use fq_devices::arpeggiator::Arpeggiator;
use fq_devices::click::Click;
use fq_devices::controls::{
    FILTER_WAVES, WAVE_3_STATE, WAVE_4_STATE, WAVE_NOT_ADDED, WAVE_OFF, WAVE_ON,
};
use fq_devices::drum_kit::DrumKit;
use fq_devices::one_drum::{IDS, OneDrum};
use fq_devices::recorded::{self, Recorded};
use fq_devices::sampler::{self, Sampler};
use fq_devices::silent::Silent;
use fq_devices::synth::Synth;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteControl, NoteKey, ParameterId, ProcessConfig,
    ProcessContext, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::{Recording, Recordings, Sample, SmallSound, SoundData};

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

/// Plays `events` in one block of 256 samples. Nothing may be louder than `most`.
fn process(device: &mut dyn Device, sent: &mut EventBuffer, events: &[TimedEvent], most: f32) {
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    device.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events,
        sent,
        transport: Transport {
            playing: true,
            bpm: 120.0,
            position: 0.0,
        },
    });
    assert!(left.iter().chain(&right).all(|s| s.abs() <= most));
}

#[test]
fn playing_never_uses_the_heap() {
    fn no_sound(_: &mut dyn Device, _: &mut dyn FnMut() -> u32) {}
    play_at_random(
        &mut Synth::new(),
        5_000,
        1.0,
        |random| random as u8,
        no_sound,
    );
    // Mostly the notes of its drums, and some that it does not have.
    play_at_random(
        &mut DrumKit::new(),
        5_000,
        1.0,
        |random| 35 + (random % 13) as u8,
        no_sound,
    );
    for (kind, _) in IDS {
        // It has no limit of its own.
        let mut drum = OneDrum::new(kind);
        play_at_random(&mut drum, 1_000, 8.0, |random| random as u8, no_sound);
    }
    play_at_random(
        &mut Click::new(),
        5_000,
        1.0,
        |random| 75 + (random % 4) as u8,
        no_sound,
    );
    // It writes no sound, and there is often no room for its notes.
    play_at_random(
        &mut Arpeggiator::new(),
        5_000,
        0.0,
        |random| random as u8,
        no_sound,
    );
}

/// The picture of its sound opens and closes again and again.
#[test]
fn watching_a_synth_never_uses_the_heap() {
    let mut synth = Synth::new();
    let scope = synth.scope().unwrap();
    // This makes the memory, which the audio thread has no part in.
    scope.watch(true);
    let open_and_close = |_: &mut dyn Device, random: &mut dyn FnMut() -> u32| {
        scope.watch(random().is_multiple_of(2));
    };
    play_at_random(
        &mut synth,
        5_000,
        1.0,
        |random| random as u8,
        open_and_close,
    );
    assert!(scope.read(&mut [], &mut []) > 0);
}

/// Waves 3 and 4 come, go silent and leave during a held chord, in every order.
#[test]
fn adding_and_removing_waves_never_uses_the_heap() {
    let mut synth = Synth::new();
    synth.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: 256,
    });
    let mut sent = EventBuffer::new(16);
    let now = |event| TimedEvent { frame: 0, event };
    let set = |id, value| now(DeviceEvent::SetParameter { id, value });
    let chord = [36, 48, 52, 55].map(|pitch| {
        now(DeviceEvent::NoteOn {
            key: NoteKey(pitch.into()),
            pitch,
            velocity: 100,
        })
    });
    let states = [WAVE_NOT_ADDED, WAVE_ON, WAVE_OFF];
    let calls = heap_calls(|| {
        process(&mut synth, &mut sent, &chord, 1.0);
        for from in 0..9 {
            for to in 0..9 {
                for place in [from, to] {
                    let events = [
                        set(WAVE_3_STATE, states[place % 3]),
                        set(WAVE_4_STATE, states[place / 3]),
                        set(FILTER_WAVES, (from + place) as f32 % 16.0),
                    ];
                    process(&mut synth, &mut sent, &events, 1.0);
                    process(&mut synth, &mut sent, &[], 1.0);
                }
            }
        }
    });
    assert_eq!(calls, 0);
}

/// It may be louder than 1, but must stay finite.
#[test]
fn playing_a_sound_never_uses_the_heap() {
    let sound = |rate, frames: usize, stereo: bool| {
        let side = |level: f32| {
            (0..frames)
                .map(|i| level * (i as f32 * 0.1).sin())
                .collect()
        };
        sampler::prepare(rate, side(1.0), stereo.then(|| side(-1.0))).unwrap()
    };
    // Kept until the end, so that only the device's own copies come and go.
    let sounds: [SoundData; 5] = [
        sound(44_100, 20_000, true),
        sound(48_000, 3_000, false),
        sound(192_000, 5_000, true),
        sound(1, 1, false),
        sound(u32::MAX, 70, true),
    ];
    let change = |device: &mut dyn Device, random: &mut dyn FnMut() -> u32| {
        if !random().is_multiple_of(3) {
            return;
        }
        let data = &sounds[random() as usize % 5];
        let mut place = || match random() % 10 {
            0 => usize::MAX - random() as usize,
            _ => random() as usize % (data.frames() + 10),
        };
        let sample = Sample {
            data: data.clone(),
            start: place(),
            end: place(),
            loop_start: place(),
            loop_end: place(),
        };
        device.set_sample((!random().is_multiple_of(10)).then_some(sample));
    };
    play_at_random(
        &mut Sampler::new(),
        1_000,
        f32::MAX,
        |random| random as u8,
        change,
    );
}

#[test]
fn playing_many_recordings_never_uses_the_heap() {
    let sound = |rate, frames: usize, stereo: bool, repeat| {
        let side = |level: f32| {
            (0..frames)
                .map(|i| level * (i as f32 * 0.1).sin())
                .collect()
        };
        recorded::prepare(rate, side(1.0), stereo.then(|| side(-1.0)), repeat).unwrap()
    };
    // Kept until the end, so that only the device's own copies come and go.
    let sounds: [SmallSound; 5] = [
        sound(44_100, 20_000, true, Some((3_000, 17_001))),
        sound(48_000, 3_000, false, None),
        sound(192_000, 5_000, true, Some((0, 64))),
        sound(1, 1, false, None),
        sound(u32::MAX, 70, true, Some((3, 68))),
    ];
    let lists: [Recordings; 6] = std::array::from_fn(|first| {
        let list = (first..5).map(|i| Recording {
            sound: sounds[i].clone(),
            key: 20 + 25 * i as u8,
            keys: if i == 3 { (90, 10) } else { (0, 120) },
            soft: i % 2 == 1,
            cents: if i == 4 { f32::MAX } else { 12.0 },
            gain: 1.0,
            plays_on: i == 1,
        });
        Recordings::new(list.collect())
    });
    let change = |device: &mut dyn Device, random: &mut dyn FnMut() -> u32| {
        if random().is_multiple_of(3) {
            let list = lists[random() as usize % 6].clone();
            device.set_recordings((!random().is_multiple_of(10)).then_some(list));
        }
    };
    play_at_random(
        &mut Recorded::new(),
        3_000,
        f32::MAX,
        |random| random as u8,
        change,
    );
}

/// At its own key and an octave above, a recording is copied until the key is pressed. The
/// notes played at random seldom do that.
#[test]
fn pressing_a_copied_recording_never_uses_the_heap() {
    let side = (0..3_000).map(|i| (i as f32 * 0.1).sin()).collect();
    let sound = recorded::prepare(48_000, side, None, Some((1_000, 2_998)));
    let list = Recordings::new(vec![Recording {
        sound: sound.unwrap(),
        key: 60,
        keys: (0, 120),
        soft: false,
        cents: 0.0,
        gain: 1.0,
        plays_on: false,
    }]);
    let mut device = Recorded::new();
    device.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: 256,
    });
    device.set_recordings(Some(list));
    let mut sent = EventBuffer::new(1);
    let now = |event| TimedEvent { frame: 0, event };
    let press = now(DeviceEvent::Pressure { amount: 1.0 });
    for pitch in [60, 72] {
        let note = now(DeviceEvent::NoteOn {
            key: NoteKey(pitch.into()),
            pitch,
            velocity: 100,
        });
        let still = now(DeviceEvent::Pressure { amount: 0.0 });
        let calls = heap_calls(|| {
            process(
                &mut device,
                &mut sent,
                &[now(DeviceEvent::Cut), still],
                f32::MAX,
            );
            for _ in 0..8 {
                process(&mut device, &mut sent, &[], f32::MAX);
            }
            process(&mut device, &mut sent, &[note], f32::MAX);
            process(&mut device, &mut sent, &[press], f32::MAX);
            for _ in 0..8 {
                process(&mut device, &mut sent, &[], f32::MAX);
            }
        });
        assert_eq!(calls, 0);
    }
}

#[test]
fn a_missing_instrument_is_silent_and_never_uses_the_heap() {
    let mut silent = Silent::new();
    assert!(silent.descriptor().parameters.is_empty());
    silent.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: 256,
    });
    silent_until_ready(&mut silent, 60);
    let mut sent = EventBuffer::new(1);
    let calls = heap_calls(|| {
        process(&mut silent, &mut sent, &[], 0.0);
        silent.reset();
        black_box(silent.tail());
    });
    assert_eq!(calls, 0);
}

/// Checks that nothing it does uses the heap. `pitch` picks a note from random bits, and
/// `change` can change something else before each block.
fn play_at_random(
    device: &mut dyn Device,
    blocks: u32,
    most: f32,
    pitch: fn(u32) -> u8,
    change: impl Fn(&mut dyn Device, &mut dyn FnMut() -> u32),
) {
    let ids: Vec<ParameterId> = (device.descriptor().parameters.iter())
        .map(|parameter| parameter.id)
        .collect();
    device.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: 256,
    });
    let mut sent = EventBuffer::new(16);
    let mut state = 1_u32;
    let mut random = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let calls = heap_calls(|| {
        for block in 0..blocks {
            change(device, &mut random);
            let events: [TimedEvent; 6] = std::array::from_fn(|i| {
                let event = match random() % 8 {
                    0 | 1 => DeviceEvent::NoteOn {
                        key: NoteKey(block * 6 + i as u32),
                        pitch: pitch(random()),
                        velocity: random() as u8,
                    },
                    2 | 3 => DeviceEvent::NoteOff {
                        // One of the latest 60 keys, which may be up already.
                        key: NoteKey((block * 6).saturating_sub(random() % 60)),
                    },
                    // The key of the next event, which joins if that starts a note.
                    6 => DeviceEvent::Join {
                        key: NoteKey(block * 6 + i as u32 + 1),
                    },
                    7 if random().is_multiple_of(8) => DeviceEvent::LetGoKept,
                    4 if random().is_multiple_of(4) => DeviceEvent::Cut,
                    // Any bits at all, so these include values that are not numbers.
                    4 if random() % 2 == 0 => {
                        let mut value = || match random() % 3 {
                            0 => f32::from_bits(random()),
                            _ => (random() % 200) as f32 / 100.0 - 1.0,
                        };
                        DeviceEvent::MoveNote {
                            from: value(),
                            to: value(),
                            samples: value() * 1_000.0,
                            control: NoteControl::ALL[random() as usize % NoteControl::ALL.len()],
                            key: NoteKey((block * 6).saturating_sub(random() % 60)),
                        }
                    }
                    4 => {
                        let amount = match random() % 3 {
                            0 => f32::from_bits(random()),
                            _ => (random() % 200) as f32 / 100.0 - 1.0,
                        };
                        match random() % 3 {
                            0 => DeviceEvent::Bend { amount },
                            1 => DeviceEvent::Pressure { amount },
                            _ => DeviceEvent::Wheel { amount },
                        }
                    }
                    _ => DeviceEvent::SetParameter {
                        // The click has none.
                        id: (ids.get(random() as usize % ids.len().max(1)))
                            .copied()
                            .unwrap_or(ParameterId(0)),
                        value: match random() % 2 {
                            0 => f32::from_bits(random()),
                            _ => (random() % 200) as f32 - 100.0,
                        },
                    },
                };
                // In order, and including the end of the block.
                TimedEvent {
                    frame: i * 51 + (random() % 2) as usize,
                    event,
                }
            });
            process(device, &mut sent, &events, most);
            black_box(device.tail());
            if block % 500 == 499 {
                device.reset();
            }
        }
    });
    assert_eq!(calls, 0);
}

/// It has nothing to play with yet, but it must not fail.
#[test]
fn an_instrument_that_is_not_ready_is_silent() {
    silent_until_ready(&mut Synth::new(), 60);
    silent_until_ready(&mut DrumKit::new(), 36);
    silent_until_ready(&mut Click::new(), 76);
    silent_until_ready(&mut Sampler::new(), 48);
    silent_until_ready(&mut Recorded::new(), 48);
}

fn silent_until_ready(device: &mut dyn Device, pitch: u8) {
    let event = DeviceEvent::NoteOn {
        key: NoteKey(1),
        pitch,
        velocity: 100,
    };
    let (mut left, mut right) = ([9.0; 64], [9.0; 64]);
    device.reset();
    device.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events: &[TimedEvent { frame: 0, event }],
        sent: &mut EventBuffer::new(1),
        transport: Transport {
            playing: false,
            bpm: 120.0,
            position: 0.0,
        },
    });
    assert!(left == [0.0; 64] && right == [0.0; 64]);
}
