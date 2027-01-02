//! What the tests of the effects share.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::f64::consts::TAU;
use std::hint::black_box;

use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, ParameterId, ProcessConfig, ProcessContext, TimedEvent,
    Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

pub type Sound = (Vec<f32>, Vec<f32>);

pub const RATE: f64 = 48_000.0;
pub const RATES: [f64; 4] = [44_100.0, 48_000.0, 96_000.0, 192_000.0];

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

/// The same numbers every time.
pub struct Random(pub u32);

impl Random {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// From 0 to 1.
    pub fn part(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1 << 24) as f32
    }

    /// Below `end`.
    pub fn below(&mut self, end: usize) -> usize {
        self.next() as usize % end
    }
}

pub fn set(frame: usize, id: ParameterId, value: f32) -> TimedEvent {
    let event = DeviceEvent::SetParameter { id, value };
    TimedEvent { frame, event }
}

pub fn prepare(device: &mut dyn Device, rate: f64, max_frames: usize) {
    device.prepare(&ProcessConfig {
        sample_rate: rate,
        max_frames,
    });
}

fn process(
    device: &mut dyn Device,
    inputs: &[Stereo<'_>],
    output: StereoMut<'_>,
    events: &[TimedEvent],
    sent: &mut EventBuffer,
    (bpm, position): (f64, f64),
) {
    // Old sound, which must be replaced.
    output.left.fill(9.0);
    output.right.fill(9.0);
    device.process(ProcessContext {
        inputs,
        output,
        events,
        sent,
        transport: Transport {
            playing: true,
            bpm,
            position,
        },
    });
}

/// Gives this sound to an effect, in blocks of these sizes, over and over. Frames count from
/// the start of the sound.
pub fn run(
    device: &mut dyn Device,
    sound: &Sound,
    events: &[TimedEvent],
    blocks: &[usize],
) -> Sound {
    play_from(device, (120.0, 0.0), sound, events, blocks)
}

/// As [`run`], with the song at this tempo, and this many beats in as the sound starts.
pub fn play_from(
    device: &mut dyn Device,
    (bpm, start_beats): (f64, f64),
    (left, right): &Sound,
    events: &[TimedEvent],
    blocks: &[usize],
) -> Sound {
    let frames = left.len();
    let mut out = (vec![0.0; frames], vec![0.0; frames]);
    let mut sent = EventBuffer::new(1);
    let (mut start, mut sizes, mut waiting) = (0, blocks.iter().cycle(), events);
    while start < frames {
        let end = (start + sizes.next().unwrap()).min(frames);
        // An event at the end of a block may go in it, or at the start of the next.
        let now = waiting.iter().take_while(|event| event.frame <= end);
        let (now, later) = waiting.split_at(now.count());
        waiting = later;
        let now: Vec<_> = (now.iter())
            .map(|event| TimedEvent {
                frame: event.frame - start,
                ..*event
            })
            .collect();
        let input = Stereo {
            left: &left[start..end],
            right: &right[start..end],
        };
        let output = StereoMut {
            left: &mut out.0[start..end],
            right: &mut out.1[start..end],
        };
        // Where the song is, at the usual tempo and rate.
        let position = start_beats + start as f64 * bpm / 60.0 / RATE;
        process(device, &[input], output, &now, &mut sent, (bpm, position));
        start = end;
    }
    out
}

pub fn noise(frames: usize, seed: u32) -> Vec<f32> {
    let mut random = Random(seed);
    (0..frames).map(|_| random.part() * 2.0 - 1.0).collect()
}

/// It reaches 0.5.
pub fn sine(frames: usize, hertz: f64, rate: f64) -> Vec<f32> {
    let turn = hertz / rate * TAU;
    (0..frames)
        .map(|i| (0.5 * (i as f64 * turn).sin()) as f32)
        .collect()
}

/// How loud this frequency is, where 1 is a sine that reaches 1. For a length that holds a
/// whole number of its turns.
pub fn size_of(sound: &[f32], hertz: f64, rate: f64) -> f64 {
    let turn = hertz / rate * TAU;
    let (mut sin, mut cos) = (0.0, 0.0);
    for (i, sample) in sound.iter().enumerate() {
        let angle = i as f64 * turn;
        sin += f64::from(*sample) * angle.sin();
        cos += f64::from(*sample) * angle.cos();
    }
    sin.hypot(cos) * 2.0 / sound.len() as f64
}

/// As decibels.
pub fn db(ratio: f64) -> f64 {
    20.0 * ratio.log10()
}

/// Checks everything that is the same for each effect. `make` gives a new one at its defaults,
/// and `silent_after` is how many seconds it can ring at most.
pub fn check_safety(make: impl Fn() -> Box<dyn Device>, silent_after: f64) {
    assert_eq!(heap_calls(|| drop(black_box(Box::new(1)))), 2);
    let parameters = make().descriptor().parameters.clone();
    let any_value = |random: &mut Random| {
        let parameter = &parameters[random.below(parameters.len())];
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        (parameter.id, low + (high - low) * random.part())
    };
    let sound = (noise(100_000, 3), noise(100_000, 4));

    // It sounds the same at any block size.
    let (mut random, mut events, mut frame) = (Random(5), Vec::new(), 0);
    while frame < 100_000 {
        let (id, value) = any_value(&mut random);
        events.push(set(frame, id, value));
        frame += random.below(3_000);
    }
    let render = |blocks: &[usize]| {
        let mut device = make();
        prepare(&mut *device, RATE, 1_000);
        run(&mut *device, &sound, &events, blocks)
    };
    let expected = render(&[1_000]);
    for blocks in [&[1][..], &[64], &[256], &[0, 1, 7, 0, 0, 640, 33]] {
        assert!(render(blocks) == expected, "{blocks:?}");
    }

    // After a reset, it sounds as a new one does with the same values.
    let mut used = make();
    prepare(&mut *used, RATE, 256);
    run(&mut *used, &sound, &events, &[256]);
    // In the middle of a glide.
    let last = parameters
        .iter()
        .map(|p| set(100, p.id, p.limit(1.0).unwrap()));
    let last: Vec<_> = last.collect();
    let short = (sound.0[..200].to_vec(), sound.1[..200].to_vec());
    run(&mut *used, &short, &last, &[200]);
    used.reset();
    let mut new = make();
    prepare(&mut *new, RATE, 256);
    let first: Vec<_> = last.iter().map(|e| TimedEvent { frame: 0, ..*e }).collect();
    let new = run(&mut *new, &sound, &first, &[256]);
    assert!(run(&mut *used, &sound, &[], &[256]) == new);

    // A bad sample is silence, and does not stay in the memory.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let with = |sample: f32| {
            let mut sound = (sound.0[..5_000].to_vec(), sound.1[..5_000].to_vec());
            sound.0[1_000] = sample;
            sound.1[2_000] = sample;
            let mut device = make();
            prepare(&mut *device, RATE, 256);
            run(&mut *device, &sound, &first, &[256])
        };
        assert!(with(bad) == with(0.0), "{bad}");
    }

    // The loudest sound stays finite.
    for (left, right) in [(f32::MAX, f32::MAX), (f32::MAX, f32::MIN)] {
        let loudest = (vec![left; 20_000], vec![right; 20_000]);
        let mut device = make();
        prepare(&mut *device, RATE, 256);
        let out = run(&mut *device, &loudest, &events, &[256]);
        assert!(out.0.iter().chain(&out.1).all(|sample| sample.is_finite()));
    }

    // Without an input, only what is ringing is left, and then nothing.
    let mut device = make();
    prepare(&mut *device, RATE, 256);
    run(&mut *device, &sound, &events, &[256]);
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    // 60 dB is one length of the tail, so this is far past it.
    for _ in 0..(silent_after * 10.0 * RATE) as usize / 256 + 1 {
        let output = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        process(
            &mut *device,
            &[],
            output,
            &[],
            &mut EventBuffer::new(1),
            (120.0, 0.0),
        );
    }
    assert!(left.iter().chain(&right).all(|sample| sample.abs() < 1e-9));

    // One that is not ready lets the sound through, and never fails.
    let mut device = make();
    device.reset();
    assert!(run(&mut *device, &sound, &events, &[256]) == sound);

    never_uses_the_heap(
        &mut *make(),
        &parameters.iter().map(|p| p.id).collect::<Vec<_>>(),
    );
}

fn never_uses_the_heap(device: &mut dyn Device, ids: &[ParameterId]) {
    prepare(device, RATE, 256);
    let sound = noise(256, 11);
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    let mut sent = EventBuffer::new(1);
    let mut random = Random(12);
    let calls = heap_calls(|| {
        for block in 0..5_000 {
            let events: [TimedEvent; 4] = std::array::from_fn(|i| {
                // Any bits at all, so this includes values that are not numbers, and a
                // control that does not exist.
                let id = ids.get(random.below(ids.len() + 1)).copied();
                let value = match random.below(3) {
                    0 => f32::from_bits(random.next()),
                    1 => random.part() * 3.0,
                    _ => random.part() * 20_000.0,
                };
                set(i * 85, id.unwrap_or(ParameterId(99)), value)
            });
            let input = Stereo {
                left: &sound,
                right: &sound,
            };
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            process(device, &[input], output, &events, &mut sent, (120.0, 0.0));
            assert!(left.iter().chain(&right).all(|s| s.is_finite()));
            black_box(device.tail());
            if block % 500 == 499 {
                device.reset();
            }
        }
    });
    assert_eq!(calls, 0);
}
