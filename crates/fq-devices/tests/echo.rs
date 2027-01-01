//! Checks that the echo is on time, never clicks, and cannot harm the audio thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use fq_devices::echo::{AMOUNT, Echo, ID, REPEATS, SIDE_TO_SIDE, TIME, TONE};
use fq_engine::device::{
    Curve, Device, DeviceEvent, DeviceKind, EventBuffer, ParameterId, ParameterKind, ProcessConfig,
    ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

type Sound = (Vec<f32>, Vec<f32>);

const RATE: f64 = 48_000.0;
/// How many beats each choice of Time lasts.
const BEATS: [f64; 6] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0];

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
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// From 0 to 1.
    fn part(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1 << 24) as f32
    }

    /// Below `end`.
    fn below(&mut self, end: usize) -> usize {
        self.next() as usize % end
    }
}

fn set(frame: usize, id: ParameterId, value: f32) -> TimedEvent {
    let event = DeviceEvent::SetParameter { id, value };
    TimedEvent { frame, event }
}

fn prepare(echo: &mut Echo, rate: f64, max_frames: usize) {
    echo.prepare(&ProcessConfig {
        sample_rate: rate,
        max_frames,
    });
}

fn process(
    echo: &mut Echo,
    input: Stereo<'_>,
    output: StereoMut<'_>,
    events: &[TimedEvent],
    sent: &mut EventBuffer,
    bpm: f64,
) {
    // Old sound, which must be replaced.
    output.left.fill(9.0);
    output.right.fill(9.0);
    echo.process(ProcessContext {
        inputs: &[input],
        output,
        events,
        sent,
        transport: Transport {
            playing: true,
            bpm,
            position: 0.0,
        },
    });
}

/// Gives an echo that is ready this sound, in blocks of these sizes, over and over. Frames
/// count from the start of the sound. A block ends early where the tempo changes, because
/// a block has only one.
fn run(
    echo: &mut Echo,
    (left, right): (&[f32], &[f32]),
    tempos: &[(usize, f64)],
    events: &[TimedEvent],
    blocks: &[usize],
) -> Sound {
    let frames = left.len();
    let mut out = (vec![0.0; frames], vec![0.0; frames]);
    let mut sent = EventBuffer::new(1);
    let (mut start, mut sizes) = (0, blocks.iter().cycle());
    let mut waiting = events;
    while start < frames {
        let bpm = tempos.iter().rev().find(|(at, _)| *at <= start).unwrap().1;
        let change = tempos.iter().map(|(at, _)| *at).find(|at| *at > start);
        let end = (start + sizes.next().unwrap()).min(change.unwrap_or(frames).min(frames));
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
        process(echo, input, output, &now, &mut sent, bpm);
        start = end;
    }
    out
}

fn play_at(echo: &mut Echo, rate: f64, sound: &[f32], bpm: f64, block: usize) -> Sound {
    prepare(echo, rate, block);
    run(echo, (sound, sound), &[(0, bpm)], &[], &[block])
}

fn play(echo: &mut Echo, sound: &[f32], bpm: f64, block: usize) -> Sound {
    play_at(echo, RATE, sound, bpm, block)
}

/// One loud sample, and then silence.
fn click(frames: usize) -> Vec<f32> {
    let mut click = vec![0.0; frames];
    click[0] = 0.5;
    click
}

fn noise(frames: usize, seed: u32) -> Vec<f32> {
    let mut random = Random(seed);
    (0..frames).map(|_| random.part() * 2.0 - 1.0).collect()
}

fn peak((left, right): &Sound) -> f32 {
    let samples = left.iter().chain(right);
    samples.fold(0.0, |peak, sample| peak.max(sample.abs()))
}

#[test]
fn the_heap_counter_works() {
    assert_eq!(heap_calls(|| drop(black_box(Box::new(1)))), 2);
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Echo::new().descriptor();
    assert_eq!(descriptor.id, ID);
    assert_eq!(descriptor.id, "freequency.echo");
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.main && p.group == "Echo" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            (p.id.0, &*p.name, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Time", [0.0, 5.0], 2.0),
        (2, "Repeats", [0.0, 80.0], 40.0),
        (3, "Amount", [0.0, 100.0], 30.0),
        (4, "Tone", [500.0, 18_000.0], 5_000.0),
        (5, "Side to side", [0.0, 1.0], 0.0),
    ];
    assert_eq!(found, expected);

    // Songs store a Time as its place in this list.
    let ParameterKind::Choice { names, .. } = &descriptor.parameters[0].kind else {
        panic!("Time is not a choice");
    };
    let times = ["1/16", "1/8", "1/8 dotted", "1/4", "1/4 dotted", "1/2"];
    assert_eq!(*names, times);
    let numbers: Vec<_> = (descriptor.parameters.iter())
        .filter_map(|p| match &p.kind {
            ParameterKind::Number { unit, curve, .. } => Some((&**unit, *curve)),
            _ => None,
        })
        .collect();
    let expected = [
        ("%", Curve::Linear),
        ("%", Curve::Linear),
        ("Hz", Curve::Exponential),
    ];
    assert_eq!(numbers, expected);
}

#[test]
fn echoes_land_on_the_beat() {
    for (bpm, block) in [(120.0, 256), (93.7, 1), (20.0, 1_000), (300.0, 64)] {
        let mut echo = Echo::with_values(&[(TIME, 3.0), (REPEATS, 50.0), (AMOUNT, 100.0)]);
        let beat = (60.0 / bpm * 48_000.0_f64).round() as usize;
        let mut click = vec![0.0; beat * 2 + 1];
        click[0] = 0.5;
        let (left, right) = play(&mut echo, &click, bpm, block);
        assert_eq!(left, right);
        assert_eq!(left[0], 0.5);
        assert_eq!(left[beat], 0.5);
        assert!(left[1..beat].iter().all(|sample| *sample == 0.0));
        // The second is quieter, and dulled by the filter.
        assert!(left[beat * 2] > 0.0 && left[beat * 2] < 0.25);
    }
}

#[test]
fn every_time_is_right_at_every_sample_rate() {
    for rate in [44_100.0, 48_000.0, 192_000.0] {
        for (choice, beats) in BEATS.iter().enumerate() {
            for bpm in [20.0, 97.3, 300.0] {
                let values = [(TIME, choice as f32), (REPEATS, 0.0), (AMOUNT, 100.0)];
                let mut echo = Echo::with_values(&values);
                let wait = (beats * 60.0 / bpm * rate).round() as usize;
                let (left, _) = play_at(&mut echo, rate, &click(wait + 100), bpm, 512);
                let heard: Vec<_> = (left.iter().enumerate())
                    .filter(|(_, sample)| **sample != 0.0)
                    .collect();
                assert_eq!(heard, [(0, &0.5), (wait, &0.5)], "{rate} {beats} {bpm}");
                // Without repeats there is one echo.
                assert_eq!(echo.tail(), Tail::Samples(wait as u64));
            }
        }
    }
}

/// A loop that is steady makes every echo exactly Repeats times the one before.
#[test]
fn each_echo_is_the_one_before_times_repeats() {
    let mut echo = Echo::with_values(&[(TIME, 0.0), (REPEATS, 50.0), (AMOUNT, 100.0)]);
    // One sixteenth lasts 6,000 samples.
    let mut sound = vec![0.0; 30_000];
    sound[..5_000].fill(0.4);
    let (left, _) = play(&mut echo, &sound, 120.0, 256);
    for (at, expected) in [(4_000, 0.4), (10_000, 0.4), (16_000, 0.2), (22_000, 0.1)] {
        assert!((left[at] - expected).abs() < 1e-5, "{at}: {}", left[at]);
    }
    // The fourth echo is 0.5³, and the first below a thousandth is the eleventh.
    assert_eq!(echo.tail(), Tail::Samples(11 * 6_000));
}

#[test]
fn a_lower_tone_makes_later_echoes_duller() {
    let size = |tone| {
        let mut echo = Echo::with_values(&[(TIME, 0.0), (AMOUNT, 100.0), (TONE, tone)]);
        let sine = |i: usize| (i as f32 * 4_000.0 / 48_000.0 * std::f32::consts::TAU).sin();
        let mut sound: Vec<f32> = (0..18_000).map(sine).collect();
        sound[5_000..].fill(0.0);
        let (left, _) = play(&mut echo, &sound, 120.0, 256);
        let loudest = |part: &[f32]| part.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
        // The first is a copy, whatever the tone.
        assert_eq!(left[6_000..11_000], sound[..5_000]);
        loudest(&left[13_000..16_000])
    };
    let (dull, bright) = (size(500.0), size(18_000.0));
    assert!(
        dull < 0.1 && bright > 0.35 && bright <= 0.4,
        "{dull} {bright}"
    );
}

#[test]
fn side_to_side_takes_turns() {
    let values = [
        (TIME, 0.0),
        (REPEATS, 80.0),
        (AMOUNT, 100.0),
        (SIDE_TO_SIDE, 1.0),
    ];
    let mut echo = Echo::with_values(&values);
    prepare(&mut echo, RATE, 256);
    // The average of the two sides is 0.25.
    let (left, right) = (click(25_000), vec![0.0; 25_000]);
    let out = run(&mut echo, (&left, &right), &[(0, 120.0)], &[], &[256]);
    let sound = |side: &[f32], echo: usize| {
        side[echo * 6_000..][..1_000]
            .iter()
            .any(|sample| *sample != 0.0)
    };
    assert_eq!(out.0[6_000], 0.25);
    for echo in 1..=4 {
        let on_the_left = echo % 2 == 1;
        assert_eq!(sound(&out.0, echo), on_the_left, "echo {echo}");
        assert_eq!(sound(&out.1, echo), !on_the_left, "echo {echo}");
    }
}

#[test]
fn no_amount_leaves_the_sound_as_it_was() {
    let mut echo = Echo::with_values(&[(AMOUNT, 0.0), (REPEATS, 80.0)]);
    prepare(&mut echo, RATE, 256);
    let (left, right) = (noise(100_000, 1), noise(100_000, 2));
    let out = run(&mut echo, (&left, &right), &[(0, 120.0)], &[], &[256]);
    assert!(out == (left, right));
}

/// Changes to every control, in order.
fn random_changes(
    random: &mut Random,
    frames: usize,
    most: usize,
    repeats: f32,
) -> Vec<TimedEvent> {
    let mut events = Vec::new();
    let mut frame = 0;
    while frame < frames {
        events.push(match random.below(5) {
            0 => set(frame, TIME, random.below(6) as f32),
            1 => set(frame, REPEATS, random.part() * repeats),
            2 => set(frame, AMOUNT, random.part() * 100.0),
            3 => set(frame, TONE, 500.0 * 36_f32.powf(random.part())),
            _ => set(frame, SIDE_TO_SIDE, random.below(2) as f32),
        });
        frame += random.below(most);
    }
    events
}

#[test]
fn it_sounds_the_same_at_any_block_size() {
    let frames = 200_000;
    let (left, right) = (noise(frames, 3), noise(frames, 4));
    let events = random_changes(&mut Random(5), frames, 3_000, 80.0);
    let tempos = [
        (0, 120.0),
        (70_001, 220.0),
        (71_000, 60.0),
        (150_000, 180.0),
    ];
    let render = |blocks: &[usize]| {
        let mut echo = Echo::new();
        prepare(&mut echo, RATE, 1_000);
        run(&mut echo, (&left, &right), &tempos, &events, blocks)
    };
    let expected = render(&[1_000]);
    for blocks in [&[1][..], &[64], &[256], &[0, 1, 7, 0, 0, 640, 33]] {
        assert!(render(blocks) == expected, "{blocks:?}");
    }
}

/// The largest step between two samples that the glides and fades allow, for sines that
/// reach `size` and move by at most `step`.
///
/// - The memory never holds more than `most = size / (1 - repeats)`.
/// - A new distance fades over 30 ms between two places in the memory, which are at most
///   `2 * most` apart. So what is read moves by at most `fade` more than the memory does.
/// - Each control moves by its whole range in 20 ms at the fastest, so by `glide` of it.
///   Repeats can add `0.8 * most * glide` to the memory, and Side to side `2 * most * glide`.
/// - The filter moves no faster than its input while Tone is still. While it rises, the
///   filter also catches up with what it was behind, which `filter_gain` works out.
/// - What the memory takes in, `memory`, is the sine, the glides, and `repeats` times what
///   the filter lets through. Solving for `memory` gives the division below.
fn largest_step(size: f32, step: f32, repeats: f32) -> f32 {
    let most = size / (1.0 - repeats);
    let glide = 1.0 / 960.0;
    let fade = 2.0 * most / 1_440.0;
    let echo = repeats * filter_gain(glide);
    assert!(echo < 1.0);
    let memory = (step + echo * fade + (0.8 + 2.0) * most * glide) / (1.0 - echo);
    step + memory + fade + most * glide
}

/// How much faster than its input the filter can move, while its strength rises from the
/// lowest Tone to the highest over a glide. For an input that moves by 1 each sample, it is
/// behind by `behind`, and moves by its strength times that.
fn filter_gain(glide: f32) -> f32 {
    let strength = |hertz: f32| 1.0 - (-std::f32::consts::TAU * hertz / RATE as f32).exp();
    let (low, high) = (strength(500.0), strength(18_000.0));
    let (mut now, mut behind, mut most) = (low, 1.0 / low, 1.0_f32);
    while now < high {
        behind = 1.0 + (1.0 - now) * behind;
        now += (high - low) * glide;
        most = most.max(now * behind);
    }
    most
}

#[test]
fn nothing_clicks() {
    let frames = 48_000 * 40;
    let size = 0.5;
    // Low, so that a click stands out. The sides differ, so that they can be swapped.
    let sine = |hertz: f64| -> Vec<f32> {
        let turn = hertz / RATE * std::f64::consts::TAU;
        (0..frames)
            .map(|i| ((i as f64 * turn).sin() * f64::from(size)) as f32)
            .collect()
    };
    let (left, right) = (sine(50.0), sine(37.0));
    let step = size * (50.0 / RATE * std::f64::consts::TAU) as f32;
    for (seed, repeats) in [(6, 0.8), (7, 0.3), (8, 0.0)] {
        let mut random = Random(seed);
        let events = random_changes(&mut random, frames, 4_000, repeats * 100.0);
        let mut tempos = vec![(0, 120.0)];
        while let Some((last, _)) = tempos.last()
            && *last < frames
        {
            let at = last + 1 + random.below(12_000);
            tempos.push((at, 20.0 + 280.0 * f64::from(random.part())));
        }
        let mut echo = Echo::with_values(&[(REPEATS, 0.0)]);
        prepare(&mut echo, RATE, 256);
        let out = run(&mut echo, (&left, &right), &tempos, &events, &[256]);
        let limit = largest_step(size, step, repeats);
        let steps = [&out.0, &out.1].map(|side| {
            let steps = side.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            steps.fold(0.0, f32::max)
        });
        println!("repeats {repeats}: steps of {steps:?}, limit {limit}");
        assert!(
            steps.iter().all(|found| *found <= limit),
            "{steps:?} {limit}"
        );
        assert!(steps[0] > step, "the echo was never heard");
    }
}

/// Low sines hardly notice Tone, so this uses a high one. The later echoes must drift away
/// from how they were, and not jump.
#[test]
fn tone_glides() {
    let sine: Vec<f32> = (0..30_000)
        .map(|i| (i as f32 * 6_000.0 / 48_000.0 * std::f32::consts::TAU).sin())
        .collect();
    let render = |events: &[TimedEvent]| {
        let values = [(TIME, 0.0), (AMOUNT, 100.0), (REPEATS, 80.0), (TONE, 500.0)];
        let mut echo = Echo::with_values(&values);
        prepare(&mut echo, RATE, 256);
        run(&mut echo, (&sine, &sine), &[(0, 120.0)], events, &[256]).0
    };
    let (still, changed) = (render(&[]), render(&[set(13_000, TONE, 18_000.0)]));
    let away: Vec<f32> = (still.iter().zip(&changed))
        .map(|(still, changed)| (still - changed).abs())
        .collect();
    let most = |part: &[f32]| part.iter().copied().fold(0.0, f32::max);
    // The filter is heard one echo later.
    assert_eq!(most(&away[..19_000]), 0.0);
    let (start, end) = (most(&away[19_000..19_010]), most(&away[20_000..]));
    assert!(end > 0.3 && start < end * 0.05, "{start} {end}");
}

#[test]
fn it_never_runs_away() {
    let highest = [(REPEATS, 80.0), (AMOUNT, 100.0), (TONE, 18_000.0)];
    for (time, side_to_side) in [(0.0, 0.0), (0.0, 1.0), (5.0, 1.0)] {
        let mut echo = Echo::with_values(&highest);
        prepare(&mut echo, RATE, 256);
        let events = [set(0, TIME, time), set(0, SIDE_TO_SIDE, side_to_side)];
        let loud = noise(48_000 * 60, 9);
        let out = run(&mut echo, (&loud, &loud), &[(0, 300.0)], &events, &[256]);
        assert!(peak(&out) < 6.0, "{}", peak(&out));
        // 0.8 to the power of 170 is below 1e-15, and each echo takes up to 0.4 seconds.
        let silence = vec![0.0; 48_000 * 75];
        let out = run(&mut echo, (&silence, &silence), &[(0, 300.0)], &[], &[256]);
        let end = (out.0[48_000 * 72..].to_vec(), out.1[48_000 * 72..].to_vec());
        assert_eq!(peak(&end), 0.0);
    }
}

/// One bad sample must not stay in the memory for ever.
#[test]
fn it_recovers_from_sound_that_is_not_a_number() {
    for bad in [f32::NAN, f32::INFINITY, f32::MAX] {
        let mut echo = Echo::with_values(&[(TIME, 0.0), (AMOUNT, 100.0), (REPEATS, 0.0)]);
        let mut sound = click(20_000);
        sound[1] = bad;
        let (left, _) = play(&mut echo, &sound, 120.0, 256);
        assert!(left[2..6_000].iter().all(|sample| *sample == 0.0));
        assert_eq!(left[6_000], 0.5);
        assert!(left[6_002..].iter().all(|sample| *sample == 0.0));
    }
}

#[test]
fn reset_forgets_every_echo_at_once() {
    let values = [(TIME, 5.0), (REPEATS, 80.0), (AMOUNT, 100.0)];
    let mut echo = Echo::with_values(&values);
    let loud = noise(48_000 * 13, 10);
    play_at(&mut echo, RATE, &loud, 20.0, 256);
    echo.reset();
    let out = run(&mut echo, (&loud, &loud), &[(0, 33.0)], &[], &[256]);
    // Just as a new one sounds, so nothing is left of the old sound or tempo.
    let mut new = Echo::with_values(&values);
    assert!(out == play(&mut new, &loud, 33.0, 256));

    // The time must not depend on how much there is to forget. Clearing the larger of these
    // full memories, which is 9 MB, would take hundreds of microseconds.
    let time = |rate: f64| {
        let mut echo = Echo::with_values(&values);
        prepare(&mut echo, rate, 256);
        let sound = &loud[..loud.len().min((rate * 6.0) as usize)];
        let best = (0..5).map(|_| {
            // Twice is enough to fill the larger memory.
            for _ in 0..2 {
                run(&mut echo, (sound, sound), &[(0, 20.0)], &[], &[256]);
            }
            let start = Instant::now();
            black_box(&mut echo).reset();
            start.elapsed()
        });
        best.min().unwrap()
    };
    let (small, large) = (time(1_000.0), time(192_000.0));
    assert!(
        large < small + Duration::from_micros(20),
        "{small:?} {large:?}"
    );
}

#[test]
fn playing_never_uses_the_heap() {
    let mut echo = Echo::new();
    prepare(&mut echo, RATE, 256);
    let sound = noise(256, 11);
    let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
    let mut sent = EventBuffer::new(1);
    let mut random = Random(12);
    let calls = heap_calls(|| {
        for block in 0..20_000 {
            let events: [TimedEvent; 4] = std::array::from_fn(|i| {
                // Any bits at all, so this includes values that are not numbers, and
                // controls that do not exist.
                let value = match random.below(2) {
                    0 => f32::from_bits(random.next()),
                    _ => random.part() * 100.0,
                };
                set(i * 85, ParameterId(random.below(7) as u32), value)
            });
            let bpm = match random.below(4) {
                0 => f64::from(f32::from_bits(random.next())),
                1 => f64::NAN,
                _ => 20.0 + 280.0 * f64::from(random.part()),
            };
            let input = Stereo {
                left: &sound,
                right: &sound,
            };
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            process(&mut echo, input, output, &events, &mut sent, bpm);
            assert!(left.iter().chain(&right).all(|s| s.abs() <= 6.0));
            black_box(echo.tail());
            if block % 1_000 == 999 {
                echo.reset();
            }
        }
    });
    assert_eq!(calls, 0);
}

/// It has no memory yet, so the sound passes through. It must not fail.
#[test]
fn an_echo_that_is_not_ready_changes_nothing() {
    let mut echo = Echo::new();
    echo.reset();
    let sound = noise(1_000, 13);
    let events = [set(0, AMOUNT, 100.0)];
    let out = run(&mut echo, (&sound, &sound), &[(0, 120.0)], &events, &[256]);
    assert!(out == (sound.clone(), sound));
}

#[test]
fn without_input_it_plays_only_echoes() {
    let mut echo = Echo::with_values(&[(TIME, 0.0), (AMOUNT, 100.0)]);
    play(&mut echo, &click(5_990), 120.0, 256);
    let (mut left, mut right) = ([9.0; 256], [9.0; 256]);
    echo.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events: &[],
        sent: &mut EventBuffer::new(1),
        transport: Transport {
            // Stopping the song does not cut the echoes off.
            playing: false,
            bpm: 120.0,
            position: 0.0,
        },
    });
    assert_eq!(left[10], 0.5);
    assert_eq!(left.iter().filter(|sample| **sample != 0.0).count(), 1);
}
