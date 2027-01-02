//! Checks the deep bass: its tuning, its hit, its slide, its Drive, and that it cannot harm
//! the audio thread.

// Each test file uses some of what the tests share.
#[allow(dead_code)]
mod common;

use std::f64::consts::TAU;

use common::{RATE, RATES, Random, Sound, heap_calls, prepare, set};
use fq_devices::deep_bass::{DRIVE, DeepBass, HIT, ID, LENGTH, LEVEL, SLIDE, TONE};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteControl, NoteKey, ParameterId, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

fn on(frame: usize, key: u32, pitch: u8) -> TimedEvent {
    let event = DeviceEvent::NoteOn {
        key: NoteKey(key),
        pitch,
        velocity: 127,
    };
    TimedEvent { frame, event }
}

fn off(frame: usize, key: u32) -> TimedEvent {
    let event = DeviceEvent::NoteOff { key: NoteKey(key) };
    TimedEvent { frame, event }
}

/// What a prepared device plays, in blocks of these sizes, over and over.
fn play(device: &mut DeepBass, frames: usize, events: &[TimedEvent], blocks: &[usize]) -> Sound {
    let mut out = (vec![9.0; frames], vec![9.0; frames]);
    let mut sent = EventBuffer::new(1);
    let (mut start, mut sizes, mut waiting) = (0, blocks.iter().cycle(), events);
    let mut now = Vec::with_capacity(events.len());
    while start < frames {
        let end = (start + sizes.next().unwrap()).min(frames);
        let count = waiting
            .iter()
            .take_while(|event| event.frame <= end)
            .count();
        now.clear();
        now.extend(waiting[..count].iter().map(|event| TimedEvent {
            frame: event.frame - start,
            ..*event
        }));
        waiting = &waiting[count..];
        device.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut out.0[start..end],
                right: &mut out.1[start..end],
            },
            events: &now,
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm: 120.0,
                position: 0.0,
            },
        });
        start = end;
    }
    out
}

fn bass(values: &[(ParameterId, f32)], rate: f64) -> DeepBass {
    let mut device = DeepBass::with_values(values);
    prepare(&mut device, rate, 512);
    device
}

/// The average frequency of the upward crossings of zero.
fn hertz(sound: &[f32], rate: f64) -> f64 {
    let crossings: Vec<f64> = sound
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(i, pair)| {
            let (a, b) = (f64::from(pair[0]), f64::from(pair[1]));
            i as f64 + a / (a - b)
        })
        .collect();
    let whole = crossings[crossings.len() - 1] - crossings[0];
    (crossings.len() - 1) as f64 / whole * rate
}

fn cents(heard: f64, wanted: f64) -> f64 {
    1_200.0 * (heard / wanted).log2()
}

fn of_pitch(pitch: u8) -> f64 {
    440.0 * 2_f64.powf((f64::from(pitch) - 69.0) / 12.0)
}

/// The largest step from one sample to the next.
fn largest_step(sound: &[f32]) -> f32 {
    let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn every_note_from_c1_to_c4_is_within_2_cents_once_the_hit_is_over() {
    for (rate, hit, drive) in RATES
        .into_iter()
        .flat_map(|rate| [(rate, 0.0, 0.0), (rate, 100.0, 100.0), (rate, 40.0, 25.0)])
    {
        let mut worst = 0.0_f64;
        for pitch in 24..=60 {
            let mut device = bass(&[(HIT, hit), (DRIVE, drive), (LENGTH, 10.0)], rate);
            let frames = (1.7 * rate) as usize;
            let sound = play(&mut device, frames, &[on(0, 1, pitch)], &[512]).0;
            let from = (0.3 * rate) as usize;
            let off = cents(hertz(&sound[from..], rate), of_pitch(pitch));
            worst = worst.max(off.abs());
        }
        println!("{rate}, hit {hit}, drive {drive}: {worst:.3} cents");
        assert!(worst <= 2.0, "{rate}, hit {hit}, drive {drive}: {worst}");
    }
}

#[test]
fn a_tuned_a_measures_its_new_frequency_to_within_half_a_cent() {
    for tuned in [415.0_f64, 442.0, 466.0] {
        let mut device = bass(&[(LENGTH, 10.0)], RATE);
        device.set_tuning((12.0 * (tuned / 440.0).log2()) as f32);
        let sound = play(&mut device, 96_000, &[on(0, 1, 45)], &[256]).0;
        let off = cents(hertz(&sound[24_000..], RATE), tuned / 4.0);
        assert!(off.abs() < 0.5, "{tuned}: {off}");
    }
}

#[test]
fn the_hit_starts_high_and_falls() {
    let mut device = bass(&[(HIT, 100.0), (DRIVE, 0.0), (TONE, 100.0)], RATE);
    let sound = play(&mut device, 48_000, &[on(0, 1, 36)], &[256]).0;
    let early = hertz(&sound[..1_000], RATE);
    let late = hertz(&sound[24_000..], RATE);
    assert!(early > 3.0 * late, "{early} {late}");
}

#[test]
fn overlapping_notes_slide_and_separate_ones_hit_again() {
    let values = [(HIT, 100.0), (DRIVE, 0.0), (TONE, 100.0), (SLIDE, 200.0)];
    // The second note starts before the first ends.
    let events = [on(0, 1, 33), on(24_000, 2, 45), off(24_100, 1)];
    let sound = play(&mut bass(&values, RATE), 72_000, &events, &[256]).0;
    let just_after = hertz(&sound[24_100..26_000], RATE);
    assert!((55.0..80.0).contains(&just_after), "sliding: {just_after}");
    assert!(cents(hertz(&sound[48_000..], RATE), of_pitch(45)).abs() < 2.0);
    // After a gap, the hit comes again.
    let events = [on(0, 1, 33), off(12_000, 1), on(24_000, 2, 33)];
    let sound = play(&mut bass(&values, RATE), 72_000, &events, &[256]).0;
    assert!(hertz(&sound[24_000..25_000], RATE) > 3.0 * of_pitch(33));
}

#[test]
fn lifting_the_top_key_slides_back_to_the_one_below() {
    let events = [on(0, 1, 33), on(12_000, 2, 45), off(36_000, 2)];
    let mut device = bass(&[(DRIVE, 0.0), (LENGTH, 10.0)], RATE);
    let sound = play(&mut device, 96_000, &events, &[256]).0;
    assert!(cents(hertz(&sound[60_000..], RATE), of_pitch(33)).abs() < 2.0);
}

#[test]
fn a_slide_never_clicks_at_any_speed_and_block_size() {
    // A click is a step that no steady note has.
    let steady = |pitch| {
        let mut device = bass(&[(HIT, 0.0), (DRIVE, 100.0), (TONE, 100.0)], RATE);
        let sound = play(&mut device, 24_000, &[on(0, 1, pitch)], &[256]).0;
        largest_step(&sound[4_800..])
    };
    let most = steady(60) * 1.05;
    for slide in [0.0, 1.0, 10.0, 80.0, 500.0] {
        let values = [(HIT, 0.0), (DRIVE, 100.0), (TONE, 100.0), (SLIDE, slide)];
        let events = [
            on(0, 1, 24),
            on(5_003, 2, 60),
            on(9_001, 3, 36),
            off(13_007, 3),
            off(13_008, 2),
            off(13_009, 1),
            // While the last one is still fading.
            on(14_000, 4, 48),
        ];
        let render = |blocks: &[usize]| play(&mut bass(&values, RATE), 24_000, &events, blocks);
        let sound = render(&[256]);
        for blocks in [&[1][..], &[7, 511, 64], &[24_000]] {
            assert_eq!(render(blocks), sound, "{slide} ms, {blocks:?}");
        }
        let step = largest_step(&sound.0);
        assert!(step <= most, "{slide} ms: {step} over {most}");
    }
}

#[test]
fn the_middle_holds_the_bass_and_each_control_changes_it() {
    let render = |values: &[(ParameterId, f32)]| {
        let sound = play(&mut bass(values, RATE), 48_000, &[on(0, 1, 36)], &[256]);
        assert_eq!(sound.0, sound.1);
        sound.0
    };
    let usual = render(&[]);
    assert!(usual.iter().any(|sample| sample.abs() > 0.1));
    for (id, value) in [
        (HIT, 100.0),
        (LENGTH, 0.2),
        (DRIVE, 100.0),
        (TONE, 0.0),
        (LEVEL, -12.0),
    ] {
        assert_ne!(render(&[(id, value)]), usual, "{id:?}");
    }
}

#[test]
fn a_cut_and_a_release_end_without_a_click_and_then_it_is_silent() {
    for event in [
        off(9_600, 1),
        TimedEvent {
            frame: 9_600,
            event: DeviceEvent::Cut,
        },
    ] {
        let mut device = bass(&[(DRIVE, 0.0)], RATE);
        let sound = play(&mut device, 48_000, &[on(0, 1, 36), event], &[256]).0;
        assert!(largest_step(&sound[9_000..]) < 0.02);
        assert!(sound[24_000..].iter().all(|sample| *sample == 0.0));
    }
}

/// An in-place fast Fourier transform, of a length that is a power of 2.
fn fourier(real: &mut [f64], imaginary: &mut [f64]) {
    let length = real.len();
    let mut j = 0;
    for i in 1..length {
        let mut bit = length >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            real.swap(i, j);
            imaginary.swap(i, j);
        }
    }
    let mut half = 1;
    while half < length {
        for start in (0..length).step_by(2 * half) {
            for k in 0..half {
                let (sin, cos) = (-TAU * k as f64 / (2 * half) as f64).sin_cos();
                let (a, b) = (start + k, start + k + half);
                let (x, y) = (
                    real[b] * cos - imaginary[b] * sin,
                    real[b] * sin + imaginary[b] * cos,
                );
                (real[b], imaginary[b]) = (real[a] - x, imaginary[a] - y);
                (real[a], imaginary[a]) = (real[a] + x, imaginary[a] + y);
            }
        }
        half *= 2;
    }
}

/// How far everything from 20 Hz to 20 kHz that is not a multiple of the note is below the
/// note, all added together, in dB.
fn false_tones(pitch: u8, drive: f32, rate: f64) -> f64 {
    const FRAMES: usize = 1 << 16;
    let values = [(HIT, 0.0), (DRIVE, drive), (LENGTH, 10.0), (TONE, 100.0)];
    let start = rate as usize / 4;
    let sound = play(
        &mut bass(&values, rate),
        start + FRAMES,
        &[on(0, 1, pitch)],
        &[512],
    )
    .0;
    let mut real: Vec<f64> = sound[start..]
        .iter()
        .enumerate()
        .map(|(i, sample)| {
            // A four-term Blackman-Harris window, whose leaks are 92 dB down.
            let x = TAU * i as f64 / FRAMES as f64;
            let window =
                0.35875 - 0.48829 * x.cos() + 0.14128 * (2.0 * x).cos() - 0.01168 * (3.0 * x).cos();
            f64::from(*sample) * window
        })
        .collect();
    let mut imaginary = vec![0.0; FRAMES];
    fourier(&mut real, &mut imaginary);
    let bin = rate / FRAMES as f64;
    let note = of_pitch(pitch);
    let (mut wanted, mut other) = (0.0, 0.0);
    for place in (20.0 / bin) as usize..(20_000.0 / bin) as usize {
        let power = real[place].powi(2) + imaginary[place].powi(2);
        let hertz = place as f64 * bin;
        let times = (hertz / note).round();
        if (hertz - times * note).abs() <= 8.0 * bin && times >= 1.0 {
            if times == 1.0 {
                wanted += power;
            }
        } else {
            other += power;
        }
    }
    10.0 * (wanted / other).log10()
}

/// 60 dB is the limit that Drive, the effect, also meets.
#[test]
fn false_tones_of_drive_are_at_least_60_db_down() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        let mut worst = f64::INFINITY;
        for pitch in [24, 36, 48, 60, 72, 84, 96, 111] {
            for drive in [0.0, 25.0, 50.0, 75.0, 100.0] {
                let down = false_tones(pitch, drive, rate);
                assert!(down >= 60.0, "note {pitch}, drive {drive}, {rate}: {down}");
                worst = worst.min(down);
            }
        }
        println!("false tones at {rate}: {worst:.1} dB down");
    }
}

#[test]
fn it_never_uses_the_heap_and_stays_finite_whatever_it_is_sent() {
    for rate in RATES {
        let mut device = bass(&[], rate);
        assert_eq!(device.descriptor().id, ID);
        let parameters = device.descriptor().parameters.clone();
        let mut random = Random(5);
        let mut events = Vec::new();
        for frame in (0..100_000).step_by(97) {
            let key = random.below(6) as u32;
            events.push(match random.below(8) {
                0 | 1 => on(frame, key, random.below(128) as u8),
                2 => off(frame, key),
                3 => {
                    let parameter = &parameters[random.below(parameters.len())];
                    let value = [f32::NAN, f32::MAX, f32::MIN, 0.0, 1.0, 50.0][random.below(6)];
                    set(frame, parameter.id, value)
                }
                4 => TimedEvent {
                    frame,
                    event: DeviceEvent::Bend {
                        amount: random.part() * 4.0 - 2.0,
                    },
                },
                5 if random.below(10) == 0 => TimedEvent {
                    frame,
                    event: DeviceEvent::Cut,
                },
                _ => on(frame, key, 30 + key as u8),
            });
        }
        let mut out = (Vec::new(), Vec::new());
        let calls = heap_calls(|| out = play(&mut device, 100_000, &events, &[512, 1, 33]));
        // Only the test's own: its two blocks, and a list and a buffer made and freed.
        assert_eq!(calls, 6);
        let bad = out.0.iter().position(|s| !s.is_finite() || s.abs() >= 4.0);
        assert!(bad.is_none(), "{rate} {bad:?} {:?}", bad.map(|i| out.0[i]));
    }
}

#[test]
fn turning_drive_while_a_note_sounds_never_makes_a_burst() {
    for (from, to) in [(100.0, 0.0), (0.0, 100.0)] {
        let loudest = |sound: &[f32]| sound.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
        let steady = |drive| {
            let mut device = bass(&[(DRIVE, drive), (TONE, 100.0)], RATE);
            loudest(&play(&mut device, 24_000, &[on(0, 1, 45)], &[256]).0)
        };
        let mut device = bass(&[(DRIVE, from), (TONE, 100.0)], RATE);
        let events = [on(0, 1, 45), set(4_800, DRIVE, to)];
        let turned = loudest(&play(&mut device, 24_000, &events, &[256]).0);
        let most = 1.1 * steady(from).max(steady(to));
        assert!(turned <= most, "{from} to {to}: {turned} over {most}");
    }
}

#[test]
fn a_note_that_overlaps_one_that_has_died_away_hits_again() {
    let values = [(DRIVE, 0.0), (LENGTH, 0.1)];
    // The first key is still down, long after its sound has ended.
    let events = [on(0, 1, 33), on(24_000, 2, 45)];
    let sound = play(&mut bass(&values, RATE), 30_000, &events, &[256]).0;
    assert!(sound[20_000..24_000].iter().all(|sample| *sample == 0.0));
    assert!(
        sound[24_000..27_000]
            .iter()
            .any(|sample| sample.abs() > 0.1)
    );
}

#[test]
fn a_bend_at_the_start_of_an_overlapping_note_does_not_jump_the_slide() {
    let values = [(HIT, 0.0), (DRIVE, 0.0), (TONE, 100.0), (SLIDE, 200.0)];
    let bend = TimedEvent {
        frame: 24_000,
        event: DeviceEvent::MoveNote {
            key: NoteKey(2),
            control: NoteControl::Pitch,
            from: 12.0,
            to: 12.0,
            samples: 0.0,
        },
    };
    let events = [on(0, 1, 33), on(24_000, 2, 45), bend];
    let sound = play(&mut bass(&values, RATE), 72_000, &events, &[256]).0;
    // The slide starts from the note before, and ends an octave above the new one.
    let start = hertz(&sound[24_000..26_000], RATE);
    assert!((55.0..90.0).contains(&start), "{start}");
    assert!(cents(hertz(&sound[48_000..], RATE), of_pitch(57)).abs() < 2.0);
}

#[test]
fn a_note_that_has_ended_leaves_no_numbers_too_small_to_work_with_quickly() {
    // WebAssembly cannot flush them to zero, and arithmetic on them is slow.
    let events = [on(0, 1, 33), off(100, 1)];
    let sound = play(&mut bass(&[(LENGTH, 0.1)], RATE), 24_000, &events, &[256]).0;
    assert!(
        sound
            .iter()
            .all(|sample| *sample == 0.0 || sample.is_normal())
    );
}
