//! Checks that nothing here can harm the audio thread.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

use fq_dsp::envelope::{Envelope, EnvelopeSettings};
use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::lfo::{Lfo, LfoShape};
use fq_dsp::loudness::{Loudness, PeakFinder};
use fq_dsp::oscillator::{Oscillator, Waveform};
use fq_dsp::oversample::Oversampler;
use fq_dsp::smoother::Smoother;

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

const WAVEFORMS: [Waveform; 4] = [
    Waveform::Sine,
    Waveform::Triangle,
    Waveform::Saw,
    Waveform::Square,
];
const MODES: [FilterMode; 3] = [
    FilterMode::LowPass,
    FilterMode::HighPass,
    FilterMode::BandPass,
];
const SHAPES: [LfoShape; 5] = [
    LfoShape::Sine,
    LfoShape::Triangle,
    LfoShape::RampUp,
    LfoShape::RampDown,
    LfoShape::Square,
];

/// Makes the same random choices on every run.
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.next() as usize % from.len()]
    }

    /// Any number at all: special, ordinary, or made of random bits.
    fn number(&mut self) -> f32 {
        const SPECIAL: [f32; 12] = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            1e-45,
            0.0,
            -0.0,
            1.0,
            -1.0,
            24_000.0,
        ];
        match self.next() % 3 {
            0 => self.pick(&SPECIAL),
            1 => self.next() as f32 / u32::MAX as f32 * 2.0 - 0.5,
            _ => f32::from_bits(self.next()),
        }
    }
}

struct Parts {
    oscillator: Oscillator,
    filter: Filter,
    envelope: Envelope,
    lfo: Lfo,
    smoother: Smoother,
}

impl Parts {
    fn new(rate: f32) -> Self {
        Self {
            oscillator: Oscillator::new(rate),
            filter: Filter::new(rate),
            envelope: Envelope::new(rate),
            lfo: Lfo::new(rate),
            smoother: Smoother::new(rate, 0.01, 0.0),
        }
    }

    /// Calls one setter with random numbers.
    fn change(&mut self, random: &mut Random) {
        let (a, b) = (random.number(), random.number());
        match random.next() % 14 {
            0 => self.oscillator.set_waveform(random.pick(&WAVEFORMS)),
            1 => self.oscillator.set_frequency(a),
            2 => self.oscillator.reset(a),
            3 => self.filter.set_mode(random.pick(&MODES)),
            4 => self.filter.set(a, b),
            5 => self.filter.reset(),
            6 => self.envelope.set(EnvelopeSettings {
                attack: a,
                decay: b,
                sustain: random.number(),
                release: random.number(),
            }),
            7 => self.envelope.press(),
            8 => self.envelope.release(),
            9 => self.lfo.set_shape(random.pick(&SHAPES)),
            10 => self.lfo.set_frequency(a),
            11 => self.lfo.reset(a),
            12 => self.smoother.set_target(a),
            _ => self.smoother.jump(a),
        }
    }

    /// The next sample from each part. The filter is given `input`.
    fn next(&mut self, input: f32) -> [f32; 5] {
        black_box((self.envelope.is_active(), self.smoother.is_moving()));
        [
            self.oscillator.next_sample(),
            self.filter.process(input),
            self.envelope.next_sample(),
            self.lfo.next_sample(),
            self.smoother.next_sample(),
        ]
    }
}

#[test]
fn output_is_always_finite_and_in_range() {
    let mut random = Random(1);
    for rate in [48_000.0, 44_100.0, 192_000.0, 1.0, 1e-45, f32::MAX] {
        let mut parts = Parts::new(rate);
        for i in 0..200_000 {
            parts.change(&mut random);
            for _ in 0..random.next() % 4 {
                let output = parts.next(random.number());
                assert!(
                    output.iter().all(|s| s.is_finite()),
                    "{rate} Hz, {i}: {output:?}"
                );
                let [oscillator, _, envelope, lfo, _] = output;
                assert!(oscillator.abs() < 1.3, "{rate} Hz, {i}: {oscillator}");
                assert!(
                    (0.0..=1.0).contains(&envelope),
                    "{rate} Hz, {i}: {envelope}"
                );
                assert!((-1.0..=1.0).contains(&lfo), "{rate} Hz, {i}: {lfo}");
            }
        }
    }
}

#[test]
fn settings_that_are_not_finite_change_nothing() {
    let mut touched = Parts::new(48_000.0);
    touched.oscillator.set_frequency(1_000.0);
    touched.filter.set(500.0, 3.0);
    touched.envelope.set(EnvelopeSettings {
        attack: 0.001,
        decay: 0.002,
        sustain: 0.5,
        release: 0.1,
    });
    touched.envelope.press();
    touched.lfo.set_frequency(7.0);
    touched.smoother.set_target(1.0);
    let mut same = Parts {
        oscillator: touched.oscillator.clone(),
        filter: touched.filter.clone(),
        envelope: touched.envelope.clone(),
        lfo: touched.lfo.clone(),
        smoother: touched.smoother.clone(),
    };
    for i in 0..1_000 {
        let bad = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY][i % 3];
        touched.oscillator.set_frequency(bad);
        touched.oscillator.reset(bad);
        touched.filter.set(bad, bad);
        touched.envelope.set(EnvelopeSettings {
            attack: bad,
            decay: bad,
            sustain: bad,
            release: bad,
        });
        touched.lfo.set_frequency(bad);
        touched.lfo.reset(bad);
        touched.smoother.set_target(bad);
        touched.smoother.jump(bad);
        let input = (i as f32).sin();
        assert_eq!(touched.next(input), same.next(input));
    }
}

#[test]
fn the_heap_counter_works() {
    assert_eq!(heap_calls(|| drop(black_box(Box::new(1)))), 2);
}

#[test]
fn only_new_uses_the_heap() {
    let mut parts = Parts::new(48_000.0);
    let mut random = Random(2);
    let calls = heap_calls(|| {
        for _ in 0..100_000 {
            parts.change(&mut random);
            black_box(parts.next(random.number()));
        }
    });
    assert_eq!(calls, 0);
    let mut oversampler = Oversampler::new(48_000.0);
    let calls = heap_calls(|| {
        oversampler.process(black_box(&mut [0.5; 32]), |_, _| {});
        oversampler.reset();
    });
    assert_eq!(calls, 0);
}

#[test]
fn measuring_uses_the_heap_only_in_new() {
    let mut loudness = Loudness::new(48_000.0);
    let mut peaks = PeakFinder::new();
    let mut random = Random(3);
    let calls = heap_calls(|| {
        for _ in 0..1_000 {
            let left: [f32; 256] = std::array::from_fn(|_| random.number());
            let right: [f32; 256] = std::array::from_fn(|_| random.number());
            loudness.add(&left, &right);
            for (left, right) in left.into_iter().zip(right) {
                assert!(peaks.next(left, right).is_finite());
            }
            black_box((loudness.recent(), loudness.whole()));
        }
        loudness.reset();
    });
    assert_eq!(calls, 0);
}

#[test]
fn new_refuses_a_bad_sample_rate() {
    for rate in [0.0, -48_000.0, f32::NAN, f32::INFINITY] {
        let makers: [fn(f32); 7] = [
            |rate| _ = Loudness::new(rate),
            |rate| _ = Oscillator::new(rate),
            |rate| _ = Filter::new(rate),
            |rate| _ = Envelope::new(rate),
            |rate| _ = Lfo::new(rate),
            |rate| _ = Smoother::new(rate, 0.01, 0.0),
            |rate| _ = Oversampler::new(rate),
        ];
        for make in makers {
            assert!(std::panic::catch_unwind(|| make(rate)).is_err(), "{rate}");
        }
    }
}

#[test]
fn every_part_can_move_to_another_thread() {
    fn check<T: Send>() {}
    check::<Oscillator>();
    check::<Filter>();
    check::<Envelope>();
    check::<Lfo>();
    check::<Smoother>();
    check::<Loudness>();
    check::<PeakFinder>();
    check::<Oversampler>();
}
