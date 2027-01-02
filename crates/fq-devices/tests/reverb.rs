//! Checks that the reverb sounds as a room does, for as long as it says, and cannot harm the
//! audio thread.

mod common;

use std::f64::consts::{PI, TAU};
use std::thread;

use common::{
    RATE, RATES, Random, Sound, check_safety, db, noise, prepare, run, set, sine, size_of,
};
use fq_devices::reverb::{
    AMOUNT, BASS_IN_MIDDLE, HOLD, ID, LENGTH, MAKE_WAY, RETURN, Reverb, SIZE, TONE, WAIT, WAIT_AS,
    WIDTH,
};
use fq_dsp::filter::{Filter, FilterMode};
use fq_engine::device::{
    Curve, Device, DeviceKind, EventBuffer, ParameterId, ParameterKind, ProcessContext, Tail,
    TimedEvent, Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

/// The room alone, without the sound that made it.
const ONLY_ROOM: (ParameterId, f32) = (AMOUNT, 100.0);

/// Plays this with these values.
fn played(values: &[(ParameterId, f32)], sound: &Sound, rate: f64) -> Sound {
    let mut device = Reverb::with_values(values);
    prepare(&mut device, rate, 256);
    run(&mut device, sound, &[], &[256])
}

/// A click on the left, at this frame.
fn click(frames: usize, at: usize) -> Sound {
    let mut left = vec![0.0; frames];
    left[at] = 1.0;
    (left, vec![0.0; frames])
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

/// How many seconds this frequency takes to fall by 60 dB, from how it falls between -5 and
/// -35 dB.
fn seconds_to_fall(sound: &[f32], hertz: f32, rate: f64) -> f64 {
    let mut part = sound.to_vec();
    for _ in 0..2 {
        let mut filter = Filter::new(rate as f32);
        filter.set_mode(FilterMode::BandPass);
        filter.set(hertz, 2.0);
        for sample in &mut part {
            *sample = filter.process(*sample);
        }
    }
    // What is still to come at each moment.
    let mut left = energy(&part);
    let all = left;
    let (mut from, mut to) = (None, None);
    for (i, sample) in part.iter().enumerate() {
        left -= f64::from(*sample).powi(2);
        let level = 10.0 * (left.max(0.0) / all).log10();
        if level < -5.0 {
            from.get_or_insert(i);
        }
        if level < -35.0 {
            to.get_or_insert(i);
            break;
        }
    }
    2.0 * (to.expect("it falls") - from.expect("it falls")) as f64 / rate
}

#[test]
fn without_any_amount_nothing_changes() {
    let mut sound = (noise(10_000, 1), noise(10_000, 2));
    // Sums would lose the sign of this zero.
    (sound.0[5], sound.1[5]) = (-0.0, -0.0);
    for block in [1, 64, 256, 1_000] {
        let mut device = Reverb::with_values(&[(AMOUNT, 0.0)]);
        prepare(&mut device, RATE, block);
        let out = run(&mut device, &sound, &[], &[block]);
        assert!(same_bits(&out.0, &sound.0) && same_bits(&out.1, &sound.1));
        assert_eq!(
            (device.latency_samples(), device.tail()),
            (0, Tail::Samples(0))
        );
    }
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Reverb::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.reverb", ID));
    assert_eq!(
        (&*descriptor.name, descriptor.kind),
        ("Reverb", DeviceKind::Effect)
    );
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            let unit = match &p.kind {
                ParameterKind::Number { unit, curve, .. } => Some((unit.to_string(), *curve)),
                _ => None,
            };
            (p.id, p.name.to_string(), limits, p.default_value(), unit)
        })
        .collect();
    let (even, by_ratio) = (Curve::Linear, Curve::Exponential);
    let unit = |unit: &str, curve| Some((unit.to_string(), curve));
    let percent = || unit("%", even);
    let expected = [
        (SIZE, "Size", [0.0, 100.0], 35.0, percent()),
        (LENGTH, "Length", [0.2, 12.0], 1.2, unit("s", by_ratio)),
        (
            TONE,
            "Tone",
            [500.0, 18_000.0],
            5_000.0,
            unit("Hz", by_ratio),
        ),
        (WAIT, "Wait", [0.0, 200.0], 10.0, unit("ms", even)),
        (WAIT_AS, "Wait as", [0.0, 4.0], 0.0, None),
        (WIDTH, "Width", [0.0, 100.0], 100.0, percent()),
        (BASS_IN_MIDDLE, "Bass in middle", [0.0, 1.0], 1.0, None),
        (HOLD, "Hold the tail", [0.0, 1.0], 0.0, None),
        (AMOUNT, "Amount", [0.0, 100.0], 20.0, percent()),
        (MAKE_WAY, "Make way", [0.0, 24.0], 0.0, unit("dB", even)),
        (
            RETURN,
            "Return",
            [50.0, 1_000.0],
            300.0,
            unit("ms", by_ratio),
        ),
    ];
    let ids = [1, 2, 3, 4, 5, 6, 7, 11, 8, 9, 10];
    assert_eq!(expected.each_ref().map(|c| c.0.0), ids);
    let expected =
        expected.map(|(id, name, ends, first, unit)| (id, name.into(), ends, first, unit));
    assert_eq!(found, expected);
    let ParameterKind::Choice { names, .. } = &descriptor.parameters[4].kind else {
        panic!("it is a choice")
    };
    assert_eq!(names, &["Milliseconds", "1/64", "1/32", "1/16", "1/8"]);
}

#[test]
fn it_lasts_as_long_as_it_says() {
    let check = |rate: f64, size: f32, length: f32| {
        let frames = ((f64::from(length) * 0.9 + 0.2) * rate) as usize;
        let values = [
            (SIZE, size),
            (LENGTH, length),
            (TONE, 18_000.0),
            (WAIT, 0.0),
            ONLY_ROOM,
        ];
        let out = played(&values, &click(frames, 0), rate).0;
        for hertz in [500.0, 1_000.0] {
            let seconds = seconds_to_fall(&out, hertz, rate);
            let ratio = seconds / f64::from(length);
            println!("{rate} {size}% {length} s at {hertz}: {ratio:.2}");
            assert!(
                (0.8..=1.2).contains(&ratio),
                "{rate}, {size}%, {length} s at {hertz}: {seconds}"
            );
        }
    };
    thread::scope(|scope| {
        for rate in RATES {
            for size in [0.0, 50.0, 100.0] {
                scope.spawn(move || {
                    for length in [0.5, 2.0, 12.0] {
                        check(rate, size, length);
                    }
                });
            }
        }
    });
}

#[test]
fn tone_is_where_it_falls_twice_as_fast() {
    for tone in [2_000.0, 5_000.0] {
        for size in [0.0, 100.0] {
            let values = [(SIZE, size), (LENGTH, 2.0), (TONE, tone), ONLY_ROOM];
            let out = played(&values, &click(130_000, 0), RATE).0;
            let part = seconds_to_fall(&out, tone, RATE) / 2.0;
            println!("{tone} at {size}%: {part:.2}");
            assert!((0.4..=0.6).contains(&part), "{tone} at {size}%: {part}");
        }
    }
}

/// How much the loudest tone stands out above the average around it, in dB. `fall` is how many
/// seconds the sound takes to fall by 60 dB.
fn loudest_tone(sound: &[f32], fall: f64) -> f64 {
    const N: usize = 1 << 16;
    let mut wave: Vec<[f64; 2]> = (0..N)
        .map(|i| {
            let window = 0.5 - 0.5 * (TAU * i as f64 / N as f64).cos();
            let level = (6.91 * i as f64 / (fall * RATE)).exp();
            [f64::from(sound[i]) * window * level, 0.0]
        })
        .collect();
    transform(&mut wave);
    let power = |hertz: f64| {
        let place = (hertz / RATE * N as f64) as usize;
        let part = |[a, b]: &[f64; 2]| a * a + b * b;
        let to = (hertz * 1.25 / 0.8 / RATE * N as f64) as usize;
        let all: Vec<_> = wave[place..to].iter().map(part).collect();
        let average = all.iter().sum::<f64>() / all.len() as f64;
        10.0 * (all.iter().copied().fold(0.0, f64::max) / average).log10()
    };
    [200.0, 400.0, 800.0, 1_600.0]
        .map(power)
        .into_iter()
        .fold(0.0, f64::max)
}

/// A Fourier transform, for a length that is a power of 2.
fn transform(wave: &mut [[f64; 2]]) {
    let count = wave.len();
    for i in 0..count {
        let other = i.reverse_bits() >> (usize::BITS - count.trailing_zeros());
        if i < other {
            wave.swap(i, other);
        }
    }
    let mut half = 1;
    while half < count {
        let turns: Vec<_> = (0..half)
            .map(|i| (-PI * i as f64 / half as f64).sin_cos())
            .collect();
        for part in wave.chunks_mut(2 * half) {
            let (low, high) = part.split_at_mut(half);
            for ((a, b), (sin, cos)) in low.iter_mut().zip(high).zip(&turns) {
                let turned = [b[0] * cos - b[1] * sin, b[0] * sin + b[1] * cos];
                *b = [a[0] - turned[0], a[1] - turned[1]];
                *a = [a[0] + turned[0], a[1] + turned[1]];
            }
        }
        half *= 2;
    }
}

/// Noise has tones that stand out by chance, so this compares with noise that fades alike.
#[test]
fn it_does_not_ring() {
    let average = |tones: Vec<f64>| tones.iter().sum::<f64>() / tones.len() as f64;
    for (length, size) in [
        (2.0, 0.0),
        (2.0, 50.0),
        (2.0, 100.0),
        (12.0, 0.0),
        (12.0, 100.0),
    ] {
        let start = (0.35 * length * RATE) as usize;
        let frames = start + (1 << 16);
        let of_room = |at: usize| {
            let values = [
                (SIZE, size),
                (LENGTH, length as f32),
                (WAIT, 0.0),
                (TONE, 18_000.0),
                ONLY_ROOM,
            ];
            let out = played(&values, &click(frames + at, at), RATE);
            [out.0, out.1].map(|side| loudest_tone(&side[start + at..], length))
        };
        let of_noise = |seed: u32| {
            let mut wave = noise(1 << 16, seed);
            for (i, sample) in wave.iter_mut().enumerate() {
                *sample *= (-6.91 * i as f64 / (length * RATE)).exp() as f32;
            }
            loudest_tone(&wave, length)
        };
        // The room moves slowly, so it is not the same at each moment.
        let room = average([0, 9_000, 30_000].into_iter().flat_map(of_room).collect());
        let noise = average((1..=6).map(of_noise).collect());
        println!("{length} s at {size}%: {room:.1} dB, and noise {noise:.1} dB");
        assert!(room < noise + 6.0, "{length} s at {size}%: {room}, {noise}");
    }
}

/// In noise, about a third of the samples are further out than usual. While there are only a
/// few echoes, far fewer are.
#[test]
fn it_is_soon_dense() {
    for size in [0.0, 35.0, 70.0, 100.0] {
        let values = [
            (SIZE, size),
            (LENGTH, 2.0),
            (WAIT, 0.0),
            (TONE, 18_000.0),
            ONLY_ROOM,
        ];
        let out = played(&values, &click(24_000, 0), RATE).0;
        let is_dense = |start: usize| {
            let part = &out[start..start + 960];
            let usual = (energy(part) / part.len() as f64).sqrt();
            let far = part.iter().filter(|s| f64::from(s.abs()) > usual).count();
            far as f64 / part.len() as f64 / 0.3173 > 0.9
        };
        let start = (0..20_000).step_by(240).find(|start| is_dense(*start));
        let ms = start.expect("it gets dense") as f64 / 48.0;
        println!("{size}%: {ms} ms");
        assert!(ms <= 150.0, "{size}%: {ms} ms");
    }
}

#[test]
fn size_and_length_keep_the_loudness() {
    let sound = (noise(300_000, 1), noise(300_000, 2));
    let mut levels = Vec::new();
    for size in [0.0, 50.0, 100.0] {
        for length in [0.2, 0.5, 2.0, 12.0] {
            let values = [(SIZE, size), (LENGTH, length), ONLY_ROOM];
            let out = played(&values, &sound, RATE).0;
            let level = 10.0 * (energy(&out[150_000..]) / energy(&sound.0[150_000..])).log10();
            println!("{size}% {length} s: {level:.1} dB");
            levels.push(level);
        }
    }
    let (low, high) = (levels.iter()).fold((f64::MAX, f64::MIN), |(low, high), level| {
        (low.min(*level), high.max(*level))
    });
    assert!(high - low < 3.0, "{levels:?}");
}

#[test]
fn width_and_bass_in_middle_are_about_the_sides() {
    let wave = noise(200_000, 5);
    // The same on both sides.
    let sound = (wave.clone(), wave);
    let difference = |values: &[(ParameterId, f32)]| {
        let mut all = vec![ONLY_ROOM, (LENGTH, 2.0)];
        all.extend(values);
        let out = played(&all, &sound, RATE);
        let apart = out.0.iter().zip(&out.1).map(|(left, right)| left - right);
        (apart.collect::<Vec<_>>(), out)
    };
    let (apart, _) = difference(&[(WIDTH, 0.0)]);
    assert!(apart.iter().all(|sample| *sample == 0.0));
    let (apart, out) = difference(&[]);
    assert!(energy(&apart) > 0.5 * energy(&out.0));

    // Around 40 Hz only.
    let low = |part: &[f32]| {
        let mut part = part.to_vec();
        for _ in 0..3 {
            let mut filter = Filter::new(RATE as f32);
            filter.set_mode(FilterMode::BandPass);
            filter.set(40.0, 3.0);
            part.iter_mut().for_each(|s| *s = filter.process(*s));
        }
        energy(&part)
    };
    let without = low(&difference(&[(BASS_IN_MIDDLE, 0.0)]).0);
    let with = low(&apart);
    let less = 10.0 * (without / with).log10();
    assert!(less > 9.0, "{less} dB less");
}

#[test]
fn it_never_grows_and_falls_silent() {
    let seconds = 30;
    let mut sound = (
        noise(seconds * RATE as usize, 1),
        noise(seconds * RATE as usize, 2),
    );
    for side in [&mut sound.0, &mut sound.1] {
        side.resize((seconds + 40) * RATE as usize, 0.0);
    }
    let values = [
        (SIZE, 0.0),
        (LENGTH, 12.0),
        (TONE, 18_000.0),
        (WAIT, 0.0),
        ONLY_ROOM,
    ];
    let out = played(&values, &sound, RATE).0;
    let second = |i: usize| energy(&out[i * RATE as usize..][..RATE as usize]).sqrt();
    assert!(
        second(29) < 1.3 * second(14),
        "{} {}",
        second(29),
        second(14)
    );
    assert!(second(69) < 1e-7 * second(29), "{}", second(69));
}

/// Plays a click with this tempo, and says when the room is first heard, in samples.
fn answers_after(device: &mut Reverb, bpm: f64) -> usize {
    let mut sent = EventBuffer::new(1);
    let mut click = [0.0; 256];
    click[0] = 1.0;
    for block in 0..2_000 {
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        let input = if block == 0 { click } else { [0.0; 256] };
        device.process(ProcessContext {
            inputs: &[Stereo {
                left: &input,
                right: &input,
            }],
            output: StereoMut {
                left: &mut left,
                right: &mut right,
            },
            events: &[],
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm,
                position: 0.0,
            },
        });
        if let Some(i) = left.iter().position(|sample| sample.abs() > 1e-6) {
            return block * 256 + i;
        }
    }
    panic!("it never answers");
}

#[test]
fn it_waits_as_long_as_it_says() {
    let after = |values: &[(ParameterId, f32)], tempos: &[f64]| {
        let mut all = vec![ONLY_ROOM, (LENGTH, 0.2)];
        all.extend(values);
        let mut device = Reverb::with_values(&all);
        prepare(&mut device, RATE, 256);
        let mut after = 0;
        for bpm in tempos {
            // Until the last click is gone, and the new tempo has arrived.
            run(&mut device, &click(96_000, 0), &[], &[256]);
            answers_after(&mut device, *bpm);
            device.reset();
            after = answers_after(&mut device, *bpm);
        }
        after as f64
    };
    let nothing = after(&[(WAIT, 0.0)], &[120.0]);
    // The slow movement of the room is 0.35 ms at most.
    let fits = |found: f64, expected: f64| (found - nothing - expected).abs() <= 17.0;
    for ms in [1.0, 50.0, 200.0] {
        let found = after(&[(WAIT, ms)], &[120.0]);
        assert!(fits(found, f64::from(ms) * 48.0), "{ms} ms: {found}");
    }
    for (choice, beats) in [(1.0, 0.0625), (2.0, 0.125), (3.0, 0.25), (4.0, 0.5)] {
        for tempos in [&[20.0][..], &[120.0], &[300.0], &[90.0, 150.0]] {
            // The dial counts for nothing now.
            let found = after(&[(WAIT, 123.0), (WAIT_AS, choice)], tempos);
            let expected = beats * 60.0 / tempos[tempos.len() - 1] * RATE;
            assert!(fits(found, expected), "{choice} at {tempos:?}: {found}");
        }
    }
}

/// The largest difference between two samples in a row.
fn step(part: &[f32]) -> f32 {
    let steps = part.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn nothing_clicks() {
    let parameters = Reverb::new().descriptor().parameters.clone();
    let change = 60_000;
    for hertz in [60.0, 440.0, 5_000.0] {
        let wave = sine(change + 30_000, hertz, RATE);
        let sound = (wave.clone(), wave);
        for parameter in &parameters {
            let ends = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
            for (from, to) in [(ends[0], ends[1]), (ends[1], ends[0])] {
                let mut device = Reverb::with_values(&[(AMOUNT, 50.0), (parameter.id, from)]);
                prepare(&mut device, RATE, 256);
                let out = run(
                    &mut device,
                    &sound,
                    &[set(change, parameter.id, to)],
                    &[256],
                )
                .0;
                // No step may be bigger than a sine of this frequency takes at the loudest
                // that is heard, with room for a change that takes 20 ms, or 960 samples, and
                // can add as much as the loudest sound. A jump would be as big as that sound.
                let part = &out[change - 4_800..];
                let loudest = part.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
                let turn = PI * hertz / RATE;
                let limit = loudest * (2.2 * turn.sin() as f32 + 2.0 / 960.0);
                let moving = step(&out[change - 1..]);
                assert!(
                    moving <= limit,
                    "{} from {from} to {to} at {hertz}: {moving} is over {limit}",
                    parameter.name
                );
            }
        }
    }
}

/// A pitch that bends would spread a steady tone over others.
#[test]
fn a_new_size_or_wait_does_not_bend_the_pitch() {
    for id in [SIZE, WAIT] {
        let wave = sine(144_000, 1_000.0, RATE);
        let mut device = Reverb::with_values(&[ONLY_ROOM, (id, 0.0), (LENGTH, 0.5)]);
        prepare(&mut device, RATE, 256);
        let events = [set(48_000, id, 100.0)];
        let out = run(&mut device, &(wave.clone(), wave), &events, &[256]).0;
        // The fade takes 30 ms, and the room is over after another half second.
        let part = &out[48_000..52_800];
        let own = size_of(part, 1_000.0, RATE);
        for hertz in [900.0, 950.0, 1_050.0, 1_100.0] {
            let other = db(size_of(part, hertz, RATE) / own);
            assert!(other < -20.0, "{id:?}: {hertz} Hz is at {other} dB");
        }
    }
}

#[test]
fn the_size_of_a_block_changes_nothing() {
    let parameters = Reverb::new().descriptor().parameters.clone();
    let (mut random, mut events) = (Random(3), Vec::new());
    for change in 0..300 {
        let parameter = &parameters[random.below(parameters.len())];
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        events.push(set(
            change * 61,
            parameter.id,
            low + (high - low) * random.part(),
        ));
    }
    let sound = (noise(30_000, 1), noise(30_000, 2));
    let play = |blocks: &[usize]| {
        let mut device = Reverb::new();
        prepare(&mut device, RATE, 1_000);
        run(&mut device, &sound, &events, blocks)
    };
    let expected = play(&[1_000]);
    for blocks in [&[1][..], &[64], &[256], &[0, 1, 7, 0, 0, 640, 33]] {
        let out = play(blocks);
        assert!(same_bits(&out.0, &expected.0), "{blocks:?}");
        assert!(same_bits(&out.1, &expected.1), "{blocks:?}");
    }
}

/// By the end of the tail, no more than a thousandth of the loudness is still to come.
#[test]
fn the_tail_is_honest() {
    for (size, length, wait) in [(0.0, 0.2, 0.0), (100.0, 0.2, 200.0), (50.0, 3.0, 50.0)] {
        let values = [
            (SIZE, size),
            (LENGTH, length),
            (WAIT, wait),
            (TONE, 18_000.0),
            ONLY_ROOM,
        ];
        let mut device = Reverb::with_values(&values);
        prepare(&mut device, RATE, 256);
        let Tail::Samples(tail) = device.tail() else {
            panic!("it ends")
        };
        let tail = tail as usize;
        let out = run(&mut device, &click(3 * tail, 0), &[], &[256]).0;
        let left = 10.0 * (energy(&out[tail..]) / energy(&out)).log10();
        assert!(left < -60.0, "{size}% {length} s: {left} dB is left");
        let heard = f64::from(length + wait / 1_000.0);
        assert!(tail as f64 / RATE < heard + 0.5, "{tail}");
    }
}

#[test]
fn it_is_safe() {
    // It falls by 200 dB in 40 seconds, even at the longest.
    check_safety(|| Box::new(Reverb::new()), 4.0);
}

/// A second of noise, and then silence. The tail is held half a second after the noise, and let
/// go `seconds` later.
fn held_for(seconds: usize, more: &[TimedEvent]) -> Sound {
    let rate = RATE as usize;
    let mut sound = (noise(rate, 1), noise(rate, 2));
    for side in [&mut sound.0, &mut sound.1] {
        side.resize((seconds + 6) * rate, 0.0);
    }
    let mut device = Reverb::with_values(&[ONLY_ROOM]);
    prepare(&mut device, RATE, 256);
    let on = rate * 3 / 2;
    let mut events = vec![set(on, HOLD, 1.0), set(on + seconds * rate, HOLD, 0.0)];
    events.extend(more);
    events.sort_by_key(|event| event.frame);
    run(&mut device, &sound, &events, &[256])
}

fn second_of(sound: &[f32], from: f64) -> &[f32] {
    &sound[(from * RATE) as usize..][..RATE as usize]
}

#[test]
fn a_held_tail_neither_fades_nor_grows_and_then_fades_as_before() {
    let out = held_for(60, &[]).0;
    let first = energy(second_of(&out, 1.7));
    assert!(first > 1e-4, "there is something to hold: {first}");
    for from in [5.0, 20.0, 40.0, 60.0] {
        let change = 10.0 * (energy(second_of(&out, from)) / first).log10();
        assert!(change.abs() < 1.0, "{change} dB after {from} s");
    }
    let treble = |from| {
        let mut filter = Filter::new(RATE as f32);
        filter.set_mode(FilterMode::HighPass);
        filter.set(4_000.0, 0.707);
        let part: Vec<f32> = second_of(&out, from)
            .iter()
            .map(|s| filter.process(*s))
            .collect();
        energy(&part)
    };
    let change = 10.0 * (treble(60.0) / treble(3.0)).log10();
    assert!(change.abs() < 1.0, "the treble changes by {change} dB");
    // Its length is 1.2 seconds, so this is long after.
    let left = 10.0 * (energy(second_of(&out, 64.5)) / first).log10();
    assert!(left < -60.0, "{left} dB is left");
}

#[test]
fn a_held_tail_takes_in_nothing_new_and_other_controls_leave_it_alone() {
    let rate = RATE as usize;
    let out = |new: f32| {
        let mut left = noise(6 * rate, 1);
        left[2 * rate..]
            .iter_mut()
            .for_each(|sample| *sample *= new);
        let mut device = Reverb::with_values(&[ONLY_ROOM, (HOLD, 0.0), (WAIT, 0.0)]);
        prepare(&mut device, RATE, 256);
        let events = [set(rate, HOLD, 1.0)];
        run(&mut device, &(left.clone(), left), &events, &[256]).0
    };
    assert!(same_bits(&out(0.0)[2 * rate..], &out(1.0)[2 * rate..]));

    let plain = held_for(8, &[]).0;
    let changes = [(SIZE, 100.0), (LENGTH, 12.0), (TONE, 500.0)];
    let changes = changes.map(|(id, value)| set(4 * rate, id, value));
    let changed = held_for(8, &changes).0;
    let change = 10.0 * (energy(second_of(&changed, 7.0)) / energy(second_of(&plain, 7.0))).log10();
    assert!(change.abs() < 0.5, "{change} dB");
}

#[test]
fn a_held_tail_has_no_end() {
    let mut device = Reverb::with_values(&[ONLY_ROOM, (HOLD, 1.0)]);
    prepare(&mut device, RATE, 256);
    assert_eq!(device.tail(), Tail::Infinite);
    run(&mut device, &click(500, 0), &[set(100, HOLD, 0.0)], &[256]);
    assert!(matches!(device.tail(), Tail::Samples(_)));
}
