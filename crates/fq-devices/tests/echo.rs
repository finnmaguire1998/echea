//! Checks that the echo is on time, never clicks, and cannot harm the audio thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use fq_devices::echo::{
    AMOUNT, Echo, HOLD, ID, NUDGE, REPEATS, RIGHT_TIME, SIDE_TO_SIDE, SWING, TIME, TONE, WOW,
};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceEvent, DeviceKind, EventBuffer, ParameterId, ParameterKind, ProcessConfig,
    ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

type Sound = (Vec<f32>, Vec<f32>);

const RATE: f64 = 48_000.0;
/// How many beats each choice of Time lasts.
const BEATS: [f64; 11] = [
    0.25,
    0.5,
    0.75,
    1.0,
    1.5,
    2.0,
    1.0 / 3.0,
    2.0 / 3.0,
    0.375,
    1.25,
    1.75,
];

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
        (1, "Time", [0.0, 10.0], 2.0),
        (2, "Repeats", [0.0, 80.0], 40.0),
        (3, "Amount", [0.0, 100.0], 30.0),
        (7, "Right time", [0.0, 11.0], 0.0),
        (4, "Tone", [500.0, 18_000.0], 5_000.0),
        (5, "Side to side", [0.0, 1.0], 0.0),
        (6, "Hold", [0.0, 1.0], 0.0),
        (8, "Wow", [0.0, 100.0], 0.0),
        (10, "Swing", [0.0, 100.0], 0.0),
        (9, "Nudge", [-30.0, 30.0], 0.0),
    ];
    assert_eq!(found, expected);

    // Songs store a Time as its place in this list.
    let ParameterKind::Choice { names, .. } = &descriptor.parameters[0].kind else {
        panic!("Time is not a choice");
    };
    let times = [
        "1/16",
        "1/8",
        "1/8 dotted",
        "1/4",
        "1/4 dotted",
        "1/2",
        "1/8 triplet",
        "1/4 triplet",
        "1/16 dotted",
        "5/16",
        "7/16",
    ];
    assert_eq!(*names, times);
    let ParameterKind::Choice { names, .. } = &descriptor.parameters[3].kind else {
        panic!("Right time is not a choice");
    };
    assert_eq!(names[0], "Same");
    assert_eq!(names[1..], times);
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
        ("%", Curve::Linear),
        ("%", Curve::Linear),
        ("ms", Curve::Linear),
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
        events.push(match random.below(10) {
            0 => set(frame, TIME, random.below(11) as f32),
            1 => set(frame, REPEATS, random.part() * repeats),
            2 => set(frame, AMOUNT, random.part() * 100.0),
            3 => set(frame, TONE, 500.0 * 36_f32.powf(random.part())),
            4 => set(frame, HOLD, random.below(2) as f32),
            5 => set(frame, RIGHT_TIME, random.below(12) as f32),
            6 => set(frame, WOW, random.below(3) as f32 * 50.0),
            7 => set(frame, NUDGE, random.part() * 60.0 - 30.0),
            8 => set(frame, SWING, random.below(3) as f32 * 50.0),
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
    for blocks in [&[1][..], &[7], &[64], &[256], &[0, 1, 7, 0, 0, 640, 33]] {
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
///
/// Swing could add another fade on top. It has no allowance here, so the limit is as strict
/// as it was without Swing.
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
                set(i * 85, ParameterId(random.below(12) as u32), value)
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

/// How the echo worked before it had Hold, Right time, Wow and Nudge, written plainly. Songs
/// from then must still sound the same.
struct Before {
    sound: Vec<[f32; 2]>,
    /// Repeats, Amount, Side to side and the strength of the filter.
    controls: [Smoother; 4],
    filtered: [f32; 2],
    /// The old and the new distance, the one wanted, and how much of a fade is done.
    distance: (usize, usize, usize, usize),
}

const FADE: usize = 1_440;

impl Before {
    fn new() -> Self {
        let glide = || Smoother::new(RATE as f32, 0.02, 0.0);
        Self {
            sound: Vec::new(),
            controls: [glide(), glide(), glide(), glide()],
            filtered: [0.0; 2],
            distance: (1, 1, 1, FADE),
        }
    }

    fn follow(&mut self, [time, repeats, amount, tone, side]: [f32; 5], bpm: f64) {
        let wanted = (BEATS[time as usize] * 60.0 / bpm * RATE).round() as usize;
        let strength = 1.0 - (-std::f32::consts::TAU * tone / RATE as f32).exp();
        let values = [repeats / 100.0, amount / 100.0, side, strength];
        for (control, value) in self.controls.iter_mut().zip(values) {
            if self.sound.is_empty() {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
        self.distance.2 = wanted;
        if self.sound.is_empty() {
            self.distance = (wanted, wanted, wanted, FADE);
        }
    }

    fn next(&mut self, input: [f32; 2]) -> [f32; 2] {
        let clean = |s: f32| if s.abs() >= 1e-15 { s } else { 0.0 };
        let mix = |from: [f32; 2], to: [f32; 2], part: f32| {
            [0, 1].map(|side| from[side] * (1.0 - part) + to[side] * part)
        };
        let (from, to, wanted, done) = &mut self.distance;
        if *done >= FADE && to != wanted {
            (*from, *to, *done) = (*to, *wanted, 0);
        }
        *done = (*done + 1).min(FADE);
        let part = *done as f32 / FADE as f32;
        let read = |distance| {
            let place = self.sound.len().checked_sub(distance);
            place.map_or([0.0; 2], |place| self.sound[place])
        };
        let echo = if part < 1.0 {
            mix(read(*from), read(*to), part)
        } else {
            read(*to)
        };
        let [repeats, amount, side, strength] = &mut self.controls;
        let strength = strength.next_sample();
        for (filtered, echo) in self.filtered.iter_mut().zip(echo) {
            *filtered = clean(*filtered + strength * (echo - *filtered));
        }
        let repeats = repeats.next_sample();
        let [left, right] = self.filtered.map(|side| side * repeats);
        let straight = [input[0] + left, input[1] + right];
        let crossed = [0.5 * input[0] + 0.5 * input[1] + right, left];
        let new = mix(straight, crossed, side.next_sample());
        self.sound.push(new.map(clean));
        let amount = amount.next_sample();
        [0, 1].map(|side| input[side] + echo[side] * amount)
    }
}

#[test]
fn old_songs_sound_the_same() {
    let frames = 400_000;
    let (left, right) = (noise(frames, 21), noise(frames, 22));
    let old = [TIME, REPEATS, AMOUNT, TONE, SIDE_TO_SIDE];
    let mut events = random_changes(&mut Random(23), frames, 3_000, 80.0);
    events.retain(|event| {
        let DeviceEvent::SetParameter { id, .. } = event.event else {
            return false;
        };
        old.contains(&id)
    });
    let tempos = [
        (0, 120.0),
        (90_001, 20.0),
        (250_000, 300.0),
        (251_000, 97.3),
    ];
    let mut echo = Echo::new();
    prepare(&mut echo, RATE, 256);
    let out = run(&mut echo, (&left, &right), &tempos, &events, &[256]);

    let mut before = Before::new();
    let mut values = [2.0, 40.0, 30.0, 5_000.0, 0.0];
    let mut bpm = 120.0;
    before.follow(values, bpm);
    let mut waiting = events.iter().peekable();
    for frame in 0..frames {
        if let Some((_, new)) = tempos.iter().find(|(at, _)| *at == frame) {
            bpm = *new;
            before.follow(values, bpm);
        }
        while let Some(event) = waiting.next_if(|event| event.frame == frame) {
            if let DeviceEvent::SetParameter { id, value } = event.event {
                values[old.iter().position(|old| *old == id).unwrap()] = value;
                before.follow(values, bpm);
            }
        }
        let expected = before.next([left[frame], right[frame]]);
        assert_eq!([out.0[frame], out.1[frame]], expected, "{frame}");
    }
}

/// Plays this for a while, and then only the echoes of it.
fn held(values: &[(ParameterId, f32)], bpm: f64, rounds: usize) -> (Echo, usize) {
    let mut echo = Echo::with_values(values);
    prepare(&mut echo, RATE, 1_000);
    // Longer than either side, and no whole number of blocks.
    let frames = (2.0 * 60.0 / bpm * RATE) as usize + 12_345;
    let (left, right) = (noise(frames, 31), noise(frames, 32));
    for _ in 0..rounds {
        run(&mut echo, (&left, &right), &[(0, bpm)], &[], &[256]);
    }
    (echo, frames)
}

fn silence(echo: &mut Echo, frames: usize, bpm: f64, events: &[TimedEvent]) -> Sound {
    let silence = vec![0.0; frames];
    run(echo, (&silence, &silence), &[(0, bpm)], events, &[1_000])
}

/// Ten minutes, in which every round must be exactly the one before.
#[test]
fn a_held_echo_never_fades_or_grows() {
    for (side_to_side, right_time, round) in
        [(0.0, 0.0, 12_000), (1.0, 0.0, 24_000), (0.0, 1.0, 12_000)]
    {
        let values = [
            (TIME, 1.0),
            (REPEATS, 80.0),
            (AMOUNT, 100.0),
            (SIDE_TO_SIDE, side_to_side),
            (RIGHT_TIME, right_time),
        ];
        let (mut echo, _) = held(&values, 120.0, 1);
        // The fade into Hold goes round too, so let that come back first.
        silence(&mut echo, 24_000, 120.0, &[set(0, HOLD, 1.0)]);
        let first = silence(&mut echo, round, 120.0, &[]);
        assert!(peak(&first) > 0.5);
        for again in 0..48_000 * 600 / round {
            let next = silence(&mut echo, round, 120.0, &[]);
            assert!(next == first, "round {again}");
        }
        assert_eq!(echo.tail(), Tail::Infinite);
    }
}

#[test]
fn a_held_echo_never_grows_while_its_controls_move() {
    hold_while_controls_move(false);
}

#[test]
fn a_held_echo_never_grows_while_its_swing_moves_too() {
    hold_while_controls_move(true);
}

/// Ten minutes again, while everything that moves the echoes keeps changing.
fn hold_while_controls_move(with_swing: bool) {
    let values = [
        (TIME, 1.0),
        (REPEATS, 80.0),
        (AMOUNT, 100.0),
        (TONE, 18_000.0),
    ];
    let mut random = Random(33);
    let (mut echo, frames) = held(&values, 120.0, 3);
    // All that is in the memory, so nothing louder can come out of it later.
    let (left, right) = (noise(frames, 31), noise(frames, 32));
    let heard = run(&mut echo, (&left, &right), &[(0, 120.0)], &[], &[256]);
    let most = [(&heard.0, &left), (&heard.1, &right)].map(|(out, dry)| {
        let echoes = out.iter().zip(dry).map(|(out, dry)| (out - dry).abs());
        echoes.fold(0.0, f32::max)
    });
    // What goes in last is not heard yet: full level, and 80% of the echoes.
    let most = (1.0 + 0.8 * most[0].max(most[1])).max(most[0].max(most[1]));
    let most = if with_swing {
        // Swing can move an echo onto the one after it, so the loudest of both can meet. The
        // noise reaches 1. Its late part is 1 + 0.8² + 0.8⁴ and so on, and the rest is 0.8
        // times that.
        1.8 / (1.0 - 0.64)
    } else {
        most
    };
    silence(&mut echo, 1_000, 120.0, &[set(0, HOLD, 1.0)]);
    let mut minutes = Vec::new();
    for _ in 0..10 {
        let mut loudest = 0.0_f32;
        for _ in 0..60 {
            let bpm = 20.0 + 280.0 * f64::from(random.part());
            let mut events = random_changes(&mut random, 48_000, 9_000, 80.0);
            events.retain(|event| {
                !matches!(event.event, DeviceEvent::SetParameter { id, .. }
                    if id == HOLD || id == AMOUNT || id == WOW || (id == SWING && !with_swing))
            });
            loudest = loudest.max(peak(&silence(&mut echo, 48_000, bpm, &events)));
        }
        minutes.push(loudest);
    }
    println!("at most {most}, each minute {minutes:?}");
    assert!(minutes.iter().all(|minute| *minute <= most * 1.000_1));
    assert!(minutes[9] <= minutes[0], "it grew");
    assert!(minutes[9] > 0.01, "it was lost");
}

#[test]
fn new_sound_does_not_join_a_held_echo() {
    let values = [(TIME, 1.0), (AMOUNT, 100.0), (HOLD, 1.0)];
    let (mut echo, _) = held(&values, 120.0, 1);
    assert_eq!(peak(&silence(&mut echo, 48_000, 120.0, &[])), 0.0);

    // Two that hold the same, one with sound on top.
    let hold = || {
        let (mut echo, _) = held(&values[..2], 120.0, 1);
        silence(&mut echo, 24_000, 120.0, &[set(0, HOLD, 1.0)]);
        echo
    };
    let (mut quiet, mut played) = (hold(), hold());
    let mut sound = noise(24_000, 34);
    // Not even one bad sample may make a hole in it.
    sound[5_000] = f32::NAN;
    let alone = silence(&mut quiet, 24_000, 120.0, &[]);
    let over = run(&mut played, (&sound, &sound), &[(0, 120.0)], &[], &[256]);
    for frame in (0..24_000).filter(|frame| *frame != 5_000) {
        assert_eq!(over.0[frame], sound[frame] + alone.0[frame]);
    }
    let [quiet, played] = [&mut quiet, &mut played].map(|e| silence(e, 24_000, 120.0, &[]));
    assert!(quiet == played);
}

#[test]
fn letting_go_lets_the_repeats_fade() {
    let values = [(TIME, 0.0), (REPEATS, 50.0), (AMOUNT, 100.0)];
    let mut echo = Echo::with_values(&values);
    play(&mut echo, &vec![0.4; 12_000], 120.0, 256);
    silence(&mut echo, 48_000, 120.0, &[set(0, HOLD, 1.0)]);
    let out = silence(&mut echo, 24_000, 120.0, &[set(0, HOLD, 0.0)]).0;
    // What goes in after the glide is half of what is heard, one sixteenth before.
    for (echo, before) in [(1, 0), (2, 1), (3, 2)] {
        let [now, before] = [echo, before].map(|echo| out[echo * 6_000 + 4_000]);
        assert!(
            before > 0.05 && (now - before * 0.5).abs() < 1e-4,
            "{now} {before}"
        );
    }
    assert!(matches!(echo.tail(), Tail::Samples(_)));
}

/// Where each side is not silent after a click.
fn places(values: &[(ParameterId, f32)], bpm: f64, frames: usize) -> [Vec<usize>; 2] {
    let mut echo = Echo::with_values(values);
    // The quietest that Repeats lets through is still above 0, so leave out the filter's end.
    let out = play(&mut echo, &click(frames), bpm, 1_000);
    [out.0, out.1].map(|side| {
        let heard = (1..frames).filter(|i| side[*i] != 0.0 && side[*i - 1] == 0.0);
        heard.collect()
    })
}

#[test]
fn the_right_side_keeps_its_own_time() {
    for bpm in [20.0, 300.0] {
        for (choice, beats) in BEATS.iter().enumerate() {
            let right = choice as f32 + 1.0;
            let values = [
                (TIME, 3.0),
                (RIGHT_TIME, right),
                (REPEATS, 0.0),
                (AMOUNT, 100.0),
            ];
            let wait = |beats: f64| (beats * 60.0 / bpm * RATE).round() as usize;
            let most = wait(beats.max(1.0));
            let found = places(&values, bpm, most + 10);
            assert_eq!(
                found,
                [vec![wait(1.0)], vec![wait(*beats)]],
                "{bpm} {beats}"
            );
            let mut echo = Echo::with_values(&values);
            play(&mut echo, &click(10), bpm, 10);
            assert_eq!(echo.tail(), Tail::Samples(most as u64));
        }
    }
}

/// With Side to side, each echo waits as long as the side that it is on.
#[test]
fn echoes_can_bounce_unevenly() {
    let values = [
        (TIME, 1.0),
        (RIGHT_TIME, 1.0),
        (SIDE_TO_SIDE, 1.0),
        (AMOUNT, 100.0),
        // Bright, so that each echo is over before the next.
        (TONE, 18_000.0),
    ];
    // An eighth is 12,000 samples, and a sixteenth 6,000.
    let found = places(&values, 120.0, 40_000);
    assert_eq!(found, [vec![12_000, 30_000], vec![18_000, 36_000]]);
}

/// Every repeat is as far from its beat as the first, and does not drift.
#[test]
fn nudge_moves_every_repeat_by_the_same() {
    for bpm in [20.0, 300.0] {
        for nudge in [-30.0, 30.0] {
            let values = [
                (TIME, 0.0),
                (AMOUNT, 100.0),
                (NUDGE, nudge),
                (TONE, 18_000.0),
            ];
            let wait = (0.25 * 60.0 / bpm * RATE).round() as usize;
            let found = places(&values, bpm, wait * 4);
            let moved = (1_440.0 * nudge / 30.0) as isize;
            let expected: Vec<_> = (1..=4)
                .map(|echo| (echo * wait).strict_add_signed(moved))
                .filter(|place| *place < wait * 4)
                .collect();
            assert_eq!(found, [expected.clone(), expected], "{bpm} {nudge}");
        }
    }
    let mut echo = Echo::with_values(&[(TIME, 0.0), (REPEATS, 0.0), (NUDGE, 30.0)]);
    play(&mut echo, &click(10), 120.0, 10);
    assert_eq!(echo.tail(), Tail::Samples(6_000 + 1_440));
}

/// How far the pitch of the echoes of a 1 kHz sine goes up and down, in cents.
fn waver(wow: f32, bpm: f64) -> [f64; 2] {
    let values = [(TIME, 0.0), (REPEATS, 0.0), (AMOUNT, 100.0), (WOW, wow)];
    let mut echo = Echo::with_values(&values);
    prepare(&mut echo, RATE, 256);
    let sine: Vec<f32> = (0..48_000 * 6)
        .map(|i| (i as f64 / 48.0 * std::f64::consts::TAU).sin() as f32)
        .collect();
    let out = run(&mut echo, (&sine, &sine), &[(0, bpm)], &[], &[256]);
    assert!(out.0 == out.1);
    let echoes: Vec<f32> = out
        .0
        .iter()
        .zip(&sine)
        .map(|(out, dry)| out - dry)
        .collect();
    // Where it goes up through 0, between two samples.
    let ups: Vec<f64> = (echoes.windows(2).enumerate().skip(48_000))
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(i, pair)| i as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    let cents = ups.windows(21).map(|waves| {
        let length = (waves[20] - waves[0]) / 20.0;
        1_200.0 * (48.0 / length).log2()
    });
    cents.fold([0.0, 0.0], |[low, high], now| [now.min(low), now.max(high)])
}

#[test]
fn wow_wavers_the_pitch() {
    for bpm in [20.0, 300.0] {
        let [still, half, full] = [0.0, 50.0, 100.0].map(|wow| waver(wow, bpm));
        println!("cents at {bpm}: {still:?}, {half:?}, {full:?}");
        assert!(still.iter().all(|cents| cents.abs() < 0.5));
        for (side, sign) in [(0, -1.0), (1, 1.0)] {
            assert!((25.0..35.0).contains(&(full[side] * sign)), "{full:?}");
            assert!((half[side] * 2.0 - full[side]).abs() < 1.0);
        }
    }
}

/// Wow changes only what is heard. What goes round stays as it was.
#[test]
fn wow_does_not_wear_out_a_held_echo() {
    let values = [(TIME, 1.0), (AMOUNT, 100.0)];
    let (mut still, _) = held(&values, 120.0, 1);
    let (mut wavering, _) = held(&values, 120.0, 1);
    silence(&mut still, 480_000, 120.0, &[set(0, HOLD, 1.0)]);
    let events = [
        set(0, HOLD, 1.0),
        set(0, WOW, 100.0),
        set(400_000, WOW, 0.0),
    ];
    let out = silence(&mut wavering, 480_000, 120.0, &events);
    // A curve between samples can go a little above them.
    assert!(peak(&out) < 1.5);
    let [still, wavering] = [&mut still, &mut wavering].map(|e| silence(e, 24_000, 120.0, &[]));
    assert!(still == wavering);
}

/// Each new control on its own, all the way from one end to the other and back.
#[test]
fn turning_a_new_control_never_clicks() {
    for bpm in [20.0, 300.0] {
        for (id, low, high) in [
            (HOLD, 0.0, 1.0),
            (RIGHT_TIME, 1.0, 6.0),
            (RIGHT_TIME, 0.0, 2.0),
            (NUDGE, -30.0, 30.0),
            (WOW, 0.0, 100.0),
            (SWING, 0.0, 100.0),
            (SWING, 30.0, 70.0),
        ] {
            let frames = 48_000 * 20;
            let sine: Vec<f32> = (0..frames)
                .map(|i| (i as f64 * 50.0 / RATE * std::f64::consts::TAU).sin() as f32 * 0.5)
                .collect();
            let step = (0.5 * 50.0 / RATE * std::f64::consts::TAU) as f32;
            let values = [(AMOUNT, 100.0), (REPEATS, 50.0), (id, low)];
            let mut echo = Echo::with_values(&values);
            prepare(&mut echo, RATE, 256);
            let events: Vec<_> = (1..100)
                .map(|i| set(i * 9_601, id, if i % 2 == 1 { high } else { low }))
                .collect();
            let out = run(&mut echo, (&sine, &sine), &[(0, bpm)], &events, &[256]);
            let largest = |side: &[f32]| {
                let steps = side.windows(2).map(|pair| (pair[1] - pair[0]).abs());
                steps.fold(0.0, f32::max)
            };
            let found = largest(&out.0).max(largest(&out.1));
            let limit = largest_step(0.5, step, 0.5);
            println!("{bpm} {id:?}: {found}, limit {limit}");
            assert!(found <= limit, "{bpm} {id:?}: {found}, limit {limit}");
        }
    }
}

/// Nothing may be cut off, and nothing may be left over for the next time.
#[test]
fn the_new_controls_end_and_start_again_cleanly() {
    for (wow, nudge) in [(100.0, 30.0), (100.0, -30.0), (0.0, 30.0)] {
        let values = [
            (TIME, 1.0),
            (RIGHT_TIME, 1.0),
            (SIDE_TO_SIDE, 1.0),
            (REPEATS, 0.0),
            (WOW, wow),
            (NUDGE, nudge),
        ];
        let mut echo = Echo::with_values(&values);
        // The click is the last sound, and the waver is somewhere in its cycle.
        let mut sound = noise(60_000, 41);
        sound.extend(click(40_000));
        let first = play(&mut echo, &sound, 120.0, 256);
        let Tail::Samples(tail) = echo.tail() else {
            panic!("it does not hold");
        };
        let after = 60_001 + tail as usize;
        let quiet = |side: &[f32]| side[after..].iter().all(|sample| *sample == 0.0);
        assert!(quiet(&first.0) && quiet(&first.1), "{wow} {nudge}");
        echo.reset();
        assert!(run(&mut echo, (&sound, &sound), &[(0, 120.0)], &[], &[256]) == first);
    }
}

/// Where each of the first echoes of a click is, when a side waits this many samples.
fn swung(wait: f64, swing: f64, echoes: usize) -> Vec<f64> {
    let late = |echo: usize| if echo % 2 == 1 { 0.5 * swing } else { 0.0 };
    (1..=echoes)
        .map(|echo| (echo as f64 + late(echo)) * wait)
        .collect()
}

fn assert_near(found: &[usize], expected: &[f64], what: &str) {
    let near = found.len() == expected.len()
        && (found.iter().zip(expected)).all(|(at, wanted)| (*at as f64 - wanted).abs() <= 1.0);
    assert!(near, "{what}: {found:?}, not {expected:?}");
}

#[test]
fn swing_plays_every_second_echo_late() {
    for bpm in [20.0, 120.0, 300.0] {
        for (choice, beats) in BEATS.iter().enumerate() {
            for swing in [0.0, 67.0, 100.0] {
                let values = [
                    (TIME, choice as f32),
                    (AMOUNT, 100.0),
                    (SWING, swing),
                    // Bright, so that each echo is over before the next.
                    (TONE, 18_000.0),
                ];
                let wait = beats * 60.0 / bpm * RATE;
                let found = places(&values, bpm, (wait * 4.0) as usize + 100);
                let expected = swung(wait, f64::from(swing) / 100.0, 4);
                let what = format!("{beats} beats, {bpm}, {swing}%");
                assert_near(&found[0], &expected, &what);
                assert_eq!(found[0], found[1], "{what}");
            }
        }
    }
}

/// With Side to side off, each side is late by its own time. With it on, only the echoes on
/// the left are late.
#[test]
fn each_side_swings_by_its_own_time() {
    let mut values = [
        (TIME, 1.0),
        (RIGHT_TIME, 1.0),
        (AMOUNT, 100.0),
        (SWING, 50.0),
        (TONE, 18_000.0),
        (SIDE_TO_SIDE, 0.0),
    ];
    // An eighth is 12,000 samples, and a sixteenth 6,000.
    let found = places(&values, 120.0, 25_000);
    assert_eq!(
        found,
        [vec![15_000, 24_000], vec![7_500, 12_000, 19_500, 24_000]]
    );
    values[5].1 = 1.0;
    let found = places(&values, 120.0, 40_000);
    assert_eq!(found, [vec![15_000, 33_000], vec![18_000, 36_000]]);
}

/// Each echo is the same sound as without Swing, only later.
#[test]
fn swing_changes_only_when_an_echo_is_heard() {
    let render = |swing: f32| {
        let values = [
            (TIME, 1.0),
            (REPEATS, 60.0),
            (AMOUNT, 100.0),
            (SWING, swing),
        ];
        // Short, so that no two echoes meet.
        let mut sound = noise(2_000, 51);
        sound.resize(12_000 * 7, 0.0);
        play(&mut Echo::with_values(&values), &sound, 120.0, 256).0
    };
    let (even, late) = (render(0.0), render(100.0));
    for echo in 1..=6 {
        let moved = if echo % 2 == 1 { 6_000 } else { 0 };
        for i in 0..4_000 {
            let [even, late] = [even[echo * 12_000 + i], late[echo * 12_000 + moved + i]];
            assert!((even - late).abs() < 1e-5, "{echo} {i}: {even} {late}");
        }
    }
}

/// Swing set while old echoes still sound must move the notes that come after it.
#[test]
fn swing_can_start_and_stop_at_any_time() {
    let values = [(TIME, 1.0), (AMOUNT, 100.0), (TONE, 18_000.0)];
    let mut echo = Echo::with_values(&values);
    play(&mut echo, &noise(48_000, 52), 120.0, 256);
    silence(&mut echo, 48_000 * 20, 120.0, &[set(5, SWING, 100.0)]);
    let heard = |echo: &mut Echo| -> Vec<usize> {
        let click = click(25_000);
        let out = run(echo, (&click, &click), &[(0, 120.0)], &[], &[256]).0;
        (1..out.len()).filter(|i| out[*i].abs() > 0.1).collect()
    };
    assert_eq!(heard(&mut echo)[0], 18_000);
    silence(&mut echo, 48_000 * 20, 120.0, &[set(5, SWING, 0.0)]);
    assert_eq!(heard(&mut echo)[0], 12_000);
}

/// Ten minutes, in which the echoes keep their uneven places and their level.
#[test]
fn a_held_echo_keeps_its_swing() {
    let values = [
        (TIME, 1.0),
        (REPEATS, 80.0),
        (AMOUNT, 100.0),
        (TONE, 18_000.0),
        (SWING, 67.0),
    ];
    let (mut echo, _) = held(&values, 120.0, 1);
    silence(&mut echo, 48_000, 120.0, &[set(0, HOLD, 1.0)]);
    // Late and early echoes take turns, so the pattern lasts two echoes.
    let round = 24_000;
    let first = silence(&mut echo, round, 120.0, &[]);
    assert!(peak(&first) > 0.5);
    assert!(first.0[..12_000] != first.0[12_000..]);
    for again in 0..48_000 * 600 / round {
        let next = silence(&mut echo, round, 120.0, &[]);
        let furthest = (next.0.iter().zip(&first.0))
            .map(|(next, first)| (next - first).abs())
            .fold(0.0, f32::max);
        assert!(furthest < 1e-5, "round {again}: {furthest}");
    }
    // It is still a swing: a click that was held comes late, then on time.
    let mut echo = Echo::with_values(&values);
    play(&mut echo, &click(1_000), 120.0, 256);
    let out = silence(&mut echo, 72_000, 120.0, &[set(0, HOLD, 1.0)]).0;
    let heard: Vec<_> = (0..out.len()).filter(|i| out[*i].abs() > 0.4).collect();
    assert_eq!(heard, [15_020, 23_000, 39_020, 47_000, 63_020, 71_000]);
}

#[test]
fn a_swung_echo_recovers_and_ends_cleanly() {
    for bad in [f32::NAN, f32::INFINITY, f32::MAX] {
        let values = [(TIME, 0.0), (AMOUNT, 100.0), (REPEATS, 0.0), (SWING, 100.0)];
        let mut sound = click(40_000);
        sound[1] = bad;
        let (left, _) = play(&mut Echo::with_values(&values), &sound, 120.0, 256);
        assert_eq!(left[9_000], 0.5);
        assert!(left[9_002..].iter().all(|sample| *sample == 0.0), "{bad}");
    }
    let values = [
        (TIME, 1.0),
        (REPEATS, 0.0),
        (SWING, 100.0),
        (WOW, 100.0),
        (NUDGE, 30.0),
    ];
    let mut echo = Echo::with_values(&values);
    let mut sound = noise(60_000, 53);
    sound.extend(click(40_000));
    let first = play(&mut echo, &sound, 120.0, 256);
    let Tail::Samples(tail) = echo.tail() else {
        panic!("it does not hold");
    };
    assert!(tail >= 12_000 + 6_000 + 1_440);
    let after = 60_001 + tail as usize;
    assert!(first.0[after..].iter().all(|sample| *sample == 0.0));
    echo.reset();
    assert!(run(&mut echo, (&sound, &sound), &[(0, 120.0)], &[], &[256]) == first);
}
