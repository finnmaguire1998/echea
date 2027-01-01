//! Checks that Limiter never lets a peak past its ceiling, lets go at the right speed, says
//! what it did, never clicks, and cannot harm the audio thread.
//!
//! To see the measurements:
//!
//! ```bash
//! cargo test -p fq-devices --test limiter -- --nocapture
//! ```

mod common;

use std::collections::VecDeque;
use std::f64::consts::PI;
use std::sync::OnceLock;
use std::thread;

use common::{
    RATE, RATES, Random, Sound, check_safety, db, noise, prepare, run, set, sine, size_of,
};
use fq_devices::limiter::{AUTO_RECOVER, CEILING, ID, LOUDER, Limiter, RECOVER};
use fq_devices::{drum_kit, synth};
use fq_dsp::loudness::PeakFinder;
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceEvent, DeviceKind, NoteKey, ParameterId, ParameterKind, Tail, TimedEvent,
};
use fq_engine::meter::Reading;

fn from_db(db: f64) -> f64 {
    10_f64.powf(db / 20.0)
}

fn times(sound: &[f32], by: f32) -> Vec<f32> {
    sound.iter().map(|sample| sample * by).collect()
}

fn both(side: Vec<f32>) -> Sound {
    (side.clone(), side)
}

/// What comes out, with the delay and what was still on its way taken off.
fn limited(values: &[(ParameterId, f32)], sound: &Sound, rate: f64) -> Sound {
    let mut device = Limiter::with_values(values);
    prepare(&mut device, rate, 256);
    let late = device.latency_samples() as usize;
    let longer = |side: &[f32]| [side, &vec![0.0; late]].concat();
    let out = run(
        &mut device,
        &(longer(&sound.0), longer(&sound.1)),
        &[],
        &[256],
    );
    (out.0[late..].to_vec(), out.1[late..].to_vec())
}

fn highest((left, right): &Sound) -> f64 {
    let samples = left.iter().chain(right);
    f64::from(samples.fold(0.0_f32, |most, sample| most.max(sample.abs())))
}

/// The highest peak between samples too, as the app itself measures it.
fn highest_between((left, right): &Sound) -> f64 {
    let mut finder = PeakFinder::new();
    let peaks = left.iter().zip(right).map(|(l, r)| finder.next(*l, *r));
    f64::from(peaks.fold(0.0, f32::max))
}

/// Falls softly from 1 at 0 to next to nothing at 1. The bigger `sharp` is, the less is left.
fn window(away: f64, sharp: f64) -> f64 {
    let bessel = |x: f64| {
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-12 * sum {
            term *= (x / 2.0 / k).powi(2);
            sum += term;
            k += 1.0;
        }
        sum
    };
    if away.abs() < 1.0 {
        bessel(sharp * (1.0 - away * away).sqrt()) / bessel(sharp)
    } else {
        0.0
    }
}

fn sinc(x: f64) -> f64 {
    if x == 0.0 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// The highest peak as an independent and far finer finder sees it, which adds up 128 samples
/// for each of 16 positions. It leaves out places where no sample near is half as high as the
/// highest sample, because no peak there can be the highest.
fn judged((left, right): &Sound) -> f64 {
    const TAPS: usize = 128;
    static WEIGHTS: OnceLock<Vec<[f64; TAPS]>> = OnceLock::new();
    let weights = WEIGHTS.get_or_init(|| {
        let position = |position| {
            let weights: [f64; TAPS] = std::array::from_fn(|i| {
                let away = i as f64 - 63.0 - f64::from(position) / 16.0;
                sinc(away) * window(away / 64.0, 10.0)
            });
            let sum: f64 = weights.iter().sum();
            weights.map(|weight| weight / sum)
        };
        (0..16).map(position).collect()
    });
    let most = highest(&(left.clone(), right.clone()));
    let mut found = most;
    for side in [left, right] {
        // Silence around it, so that its first and last samples are looked at too.
        let silence = [0.0; TAPS];
        let side = [&silence[..], side, &silence].concat();
        for near in side.windows(TAPS) {
            let close = near[50..78].iter();
            if close.fold(0.0_f32, |m, s| m.max(s.abs())) < 0.5 * most as f32 {
                continue;
            }
            for weights in weights {
                let pairs = weights.iter().zip(near);
                let sum: f64 = pairs.map(|(w, s)| w * f64::from(*s)).sum();
                found = found.max(sum.abs());
            }
        }
    }
    found
}

/// Takes away everything above 20 kHz, at 48 kHz.
fn below_20k(sound: &[f32]) -> Vec<f32> {
    let weights: Vec<f64> = (-256..=256)
        .map(|i| {
            let away = f64::from(i);
            // It is halfway down at 19 kHz, and all the way by 20 kHz.
            let part = 2.0 * 19_000.0 / RATE;
            part * sinc(away * part) * window(away / 257.0, 9.0)
        })
        .collect();
    let silence = vec![0.0; weights.len() - 1];
    let longer = [&silence[..], sound].concat();
    let sum = |near: &[f32]| -> f64 {
        let pairs = near.iter().zip(&weights);
        pairs.map(|(s, w)| f64::from(*s) * w).sum()
    };
    let sums = longer.windows(weights.len()).map(sum);
    sums.map(|sum| sum as f32).collect()
}

/// Plays notes of (start and length in seconds, pitch, velocity).
fn play(device: &mut dyn Device, seconds: f64, notes: &[(f64, f64, u8, u8)]) -> Sound {
    let mut events = Vec::new();
    for (i, (start, length, pitch, velocity)) in notes.iter().enumerate() {
        let (key, frame) = (NoteKey(i as u32 + 1), (start * RATE) as usize);
        events.push(TimedEvent {
            frame,
            event: DeviceEvent::NoteOn {
                key,
                pitch: *pitch,
                velocity: *velocity,
            },
        });
        events.push(TimedEvent {
            frame: frame + (length * RATE) as usize,
            event: DeviceEvent::NoteOff { key },
        });
    }
    events.sort_by_key(|event| event.frame);
    prepare(device, RATE, 256);
    let silence = vec![0.0; (seconds * RATE) as usize];
    run(device, &both(silence), &events, &[256])
}

/// A bar at 120 beats per minute: kick, snare and closed hats.
fn beat() -> Sound {
    let mut notes = Vec::new();
    for eighth in 0..8 {
        let start = f64::from(eighth) * 0.25;
        notes.push((start, 0.1, 42, 100));
        match eighth {
            0 | 3 | 4 => notes.push((start, 0.1, 36, 127)),
            2 | 6 => notes.push((start, 0.1, 38, 120)),
            _ => {}
        }
    }
    at_full_level(&play(&mut drum_kit::DrumKit::new(), 2.0, &notes))
}

/// The same bar with a bass and chords.
fn song() -> Sound {
    let mut parts = vec![beat()];
    let bass: Vec<_> = (0..8)
        .map(|i| (f64::from(i) * 0.25, 0.2, if i < 4 { 33 } else { 29 }, 110))
        .collect();
    let chords: Vec<_> = [(0.0, [57, 60, 64]), (1.0, [53, 57, 60])]
        .into_iter()
        .flat_map(|(start, pitches)| pitches.map(|pitch| (start, 0.9, pitch, 90)))
        .collect();
    for notes in [bass, chords] {
        parts.push(play(&mut synth::Synth::new(), 2.0, &notes));
    }
    let mix = |side: fn(&Sound) -> &Vec<f32>| {
        let sum = |i: usize| parts.iter().map(|part| side(part)[i]).sum();
        (0..side(&parts[0]).len()).map(sum).collect()
    };
    let mix: Sound = (mix(|part| &part.0), mix(|part| &part.1));
    at_full_level(&mix)
}

fn at_full_level(sound: &Sound) -> Sound {
    let by = (1.0 / highest(sound)) as f32;
    (times(&sound.0, by), times(&sound.1, by))
}

fn signs(frames: usize, seed: u32) -> Vec<f32> {
    let mut random = Random(seed);
    let sign = |_| if random.part() < 0.5 { -1.0 } else { 1.0 };
    (0..frames).map(sign).collect()
}

fn clicks(frames: usize) -> Vec<f32> {
    let click = |i: usize| if i % 997 == 500 { 1.0 } else { 0.0 };
    (0..frames).map(click).collect()
}

fn bursts(frames: usize, rate: f64) -> Vec<f32> {
    let wave = |i: usize| (2.0 * PI * 16_000.0 * i as f64 / rate + 0.5).sin() as f32;
    let burst = |i: usize| if i / 3_000 % 2 == 0 { wave(i) } else { 0.0 };
    (0..frames).map(burst).collect()
}

#[test]
fn no_peak_passes_the_ceiling() {
    const FRAMES: usize = 24_000;
    let noise = (noise(FRAMES, 1), noise(FRAMES, 2));
    let signs = (signs(FRAMES, 3), signs(FRAMES, 4));
    let low = |sound: &Sound| (below_20k(&sound.0), below_20k(&sound.1));
    // How far over the independent finder may find each, in dB. Without a limit, the sound has
    // something above 20 kHz, where finders disagree. That is only printed.
    let sounds = [
        ("noise below 20 kHz", low(&noise), Some(0.2)),
        ("signs below 20 kHz", low(&signs), Some(0.2)),
        ("noise", noise, None),
        ("signs", signs, None),
        ("clicks", both(clicks(FRAMES)), None),
        ("bursts", both(bursts(FRAMES, RATE)), None),
        ("a beat", beat(), Some(0.0)),
        ("a song", song(), Some(0.0)),
    ];
    thread::scope(|scope| {
        for (name, sound, room) in &sounds {
            for louder in [6.0, 12.0, 24.0] {
                for recover in [None, Some(10.0)] {
                    scope.spawn(move || {
                        let mut values = vec![(LOUDER, louder)];
                        if let Some(recover) = recover {
                            values.extend([(AUTO_RECOVER, 0.0), (RECOVER, recover)]);
                        }
                        let out = limited(&values, sound, RATE);
                        let over = |peak: f64| db(peak) + 1.0;
                        let [samples, own, judge] =
                            [highest(&out), highest_between(&out), judged(&out)].map(over);
                        let what = format!(
                            "{name}, {louder} dB louder, recover {recover:?}: samples \
                             {samples:+.3}, between {own:+.3}, independent {judge:+.3} dB"
                        );
                        println!("{what}");
                        assert!(samples <= 0.0 && own <= 0.0, "{what}");
                        assert!(room.is_none_or(|room| judge <= room), "{what}");
                        // It is really made louder.
                        assert!(own > -0.5, "{what}");
                    });
                }
            }
        }
    });
}

#[test]
fn no_sample_passes_at_any_rate_or_ceiling() {
    thread::scope(|scope| {
        for rate in RATES {
            scope.spawn(move || {
                let sounds = [
                    (noise(20_000, 5), signs(20_000, 6)),
                    (clicks(20_000), bursts(20_000, rate)),
                    // Far beyond full level, and all there is.
                    (times(&noise(20_000, 7), 1e9), vec![0.0; 20_000]),
                    (vec![f32::MAX; 20_000], times(&signs(20_000, 8), f32::MAX)),
                ];
                for sound in &sounds {
                    for ceiling in [-12.0_f32, -3.3, 0.0] {
                        for (auto, recover) in [(1.0, 80.0), (0.0, 10.0), (0.0, 1_000.0)] {
                            let values = [
                                (LOUDER, 24.0),
                                (CEILING, ceiling),
                                (AUTO_RECOVER, auto),
                                (RECOVER, recover),
                            ];
                            let out = limited(&values, sound, rate);
                            let limit = from_db(ceiling.into());
                            let peaks = [highest(&out), highest_between(&out)];
                            let what = format!("{rate}, {ceiling} dB: {peaks:?}, {limit}");
                            assert!(peaks.iter().all(|peak| *peak <= limit), "{what}");
                            // It is really made louder.
                            assert!(peaks[1] > limit * 0.9, "{what}");
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn a_sound_below_the_ceiling_only_comes_later() {
    let wave = noise(20_000, 1);
    for rate in RATES {
        for ceiling in [-12.0_f32, -1.0, 0.0] {
            // Just under 0.1 dB below the ceiling, between the samples too.
            let high = highest_between(&(wave.clone(), vec![0.0; 20_000]));
            let by = from_db(f64::from(ceiling) - 0.1001) / high;
            let mut sound = (times(&wave, by as f32), times(&wave, -0.3 * by as f32));
            // Sums would lose the sign of this zero.
            (sound.0[5], sound.1[5]) = (-0.0, -0.0);
            let out = limited(&[(CEILING, ceiling)], &sound, rate);
            for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
                let mut pairs = out.iter().zip(sound);
                assert!(pairs.all(|(a, b)| a.to_bits() == b.to_bits()), "{rate}");
            }
        }
    }
}

#[test]
fn the_delay_is_short_reported_and_never_changes() {
    for rate in RATES {
        let mut device = Limiter::new();
        prepare(&mut device, rate, 256);
        let late = device.latency_samples();
        println!(
            "{rate}: {late} samples, {:.2} ms",
            f64::from(late) / rate * 1e3
        );
        assert!(f64::from(late) / rate < 0.005, "{late} at {rate}");
        assert!(rate != RATE || late == 87);
        assert_eq!(device.tail(), Tail::Samples(late.into()));
        let descriptor = device.descriptor();
        for parameter in &descriptor.parameters {
            for end in [f32::MIN, f32::MAX] {
                let value = parameter.limit(end).unwrap();
                let mut click = vec![0.0; 4_000 + late as usize + 1];
                click[3_999] = 0.5;
                // Early enough for the glide to be over at every rate.
                let out = run(
                    &mut device,
                    &both(click),
                    &[set(0, parameter.id, value)],
                    &[256],
                );
                assert_eq!(device.latency_samples(), late);
                let heard = out.0.iter().position(|sample| *sample != 0.0);
                assert_eq!(
                    heard,
                    Some(3_999 + late as usize),
                    "{} {end}",
                    parameter.id.0
                );
            }
        }
    }
}

#[test]
fn the_left_and_the_right_keep_their_balance() {
    let left = noise(48_000, 1);
    let right = times(&left, 0.1);
    for sound in [(left.clone(), right.clone()), (right.clone(), left.clone())] {
        let out = limited(&[(LOUDER, 12.0)], &sound, RATE);
        let mut turned = 0;
        for i in 0..48_000 {
            if sound.0[i] == 0.0 {
                continue;
            }
            let [l, r] = [(out.0[i], sound.0[i]), (out.1[i], sound.1[i])]
                .map(|(out, sound)| f64::from(out) / f64::from(sound));
            assert!((l / r - 1.0).abs() < 1e-6, "{i}: {l} and {r}");
            turned += usize::from(l < 0.9 * from_db(12.0));
        }
        assert!(turned > 40_000, "{turned}");
    }
}

/// A steady loud level for this long, and then a quiet one far below the ceiling. Every
/// sample has the same size, so that the turn can be read from each.
fn jump(loud: usize, quiet: usize) -> Vec<f32> {
    let size = |i: usize| if i < loud { 1.0 } else { 0.001 };
    (0..loud + quiet).map(size).collect()
}

/// How far each sample is turned down, in dB, with `louder` dB of Louder.
fn turns(values: &[(ParameterId, f32)], sound: &[f32], louder: f32, rate: f64) -> Vec<f64> {
    let values = [values, &[(LOUDER, louder)]].concat();
    let out = limited(&values, &both(sound.to_vec()), rate).0;
    let pairs = out.iter().zip(sound);
    pairs
        .map(|(out, sound)| f64::from(louder) - db(f64::from(*out) / f64::from(*sound)))
        .collect()
}

#[test]
fn recover_takes_its_time() {
    for rate in RATES {
        for recover in [10.0_f32, 80.0, 1_000.0] {
            let samples = f64::from(recover) / 1_000.0 * rate;
            // A short peak, of 1 ms.
            let loud = (0.001 * rate) as usize;
            let sound = jump(loud, (samples * 1.3) as usize + 2_000);
            let turns = turns(
                &[(AUTO_RECOVER, 0.0), (RECOVER, recover)],
                &sound,
                12.0,
                rate,
            );
            let whole = turns.iter().copied().fold(0.0, f64::max);
            let down = &turns[loud..];
            let gone = down
                .iter()
                .position(|turn| *turn <= whole * (-1.0_f64).exp());
            let off = gone.unwrap() as f64 / samples - 1.0;
            println!("{recover} ms at {rate}: {:+.2}% off", off * 100.0);
            assert!(off.abs() < 0.02, "{recover} ms at {rate}: {off}");
        }
    }
}

#[test]
fn auto_recover_is_quick_after_a_peak_and_slow_after_a_long_loud_part() {
    for (loud, [soonest, latest]) in [(0.02, [0.0, 0.1]), (2.0, [1.0, 1.5])] {
        let loud = (loud * RATE) as usize;
        let turns = turns(&[], &jump(loud, (12.0 * RATE) as usize), 12.0, RATE);
        let whole = turns[loud - 1];
        assert!(whole > 12.0);
        let down = &turns[loud..];
        let half = down.iter().position(|turn| *turn <= whole / 2.0).unwrap();
        let seconds = half as f64 / RATE;
        println!("half is gone after {seconds:.3} s");
        assert!(seconds > soonest && seconds < latest, "{seconds}");
        let last = down.last().unwrap();
        assert!(*last < 0.1, "{last} dB is left");
    }
}

#[test]
fn a_steady_low_note_stays_clean_with_auto_recover() {
    // It reaches 0.5, which Louder brings to 5 dB over the ceiling of -1 dB.
    let louder = (4.0 - db(0.5)) as f32;
    let second = RATE as usize;
    let out = limited(
        &[(LOUDER, louder)],
        &both(sine(5 * second, 60.0, RATE)),
        RATE,
    );
    let settled = &out.0[4 * second..];
    let note = size_of(settled, 60.0, RATE);
    let all: f64 = settled.iter().map(|s| f64::from(*s).powi(2)).sum();
    let all = all * 2.0 / second as f64;
    let rest = (all - note * note).max(0.0).sqrt() / note;
    println!("distortion {:.3}%", rest * 100.0);
    assert!(rest < 0.005, "{rest}");
}

/// Random changes to every control, each up to 600 samples after the last, and how long the
/// sound must be.
fn changes(how_many: usize, seed: u32) -> (Vec<TimedEvent>, usize) {
    let descriptor = Limiter::new().descriptor();
    let (mut random, mut events, mut frame) = (Random(seed), Vec::new(), 4_800);
    for _ in 0..how_many {
        let parameter = &descriptor.parameters[random.below(descriptor.parameters.len())];
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        // Often all the way to an end, which is the hardest.
        let value = match random.below(4) {
            0 => low,
            1 => high,
            _ => low + (high - low) * random.part(),
        };
        events.push(set(frame, parameter.id, value));
        frame += random.below(600);
    }
    (events, frame + 4_800)
}

#[test]
fn nothing_clicks() {
    // At 48 kHz, and with every control at any value.
    //
    // What comes out is (the sine * Louder) * the turn. From one sample to the next:
    // - The turn is a mean of 72 values, so it moves by at most a 72nd of how far apart two of
    //   them can be: the 24 dB of Louder, and the 12.1 dB that the lowest ceiling with its
    //   margin is under full level, less the 6 dB that the sine is under it. The sound is never
    //   above the highest ceiling, which is 1.
    // - Louder glides over 960 samples, so it moves by at most 1 / 960 of its range. The sine
    //   reaches 0.5.
    // - The sine moves by at most 2 * sin(pi * hertz / rate) of the size that it has then. That
    //   is 0.5 * 15.8 at most. If half a turn of it fits in the 72 samples that the turn covers,
    //   the turn has always seen a peak of it, so the size is also at most the ceiling. Louder
    //   can add 72 steps of its glide to that, before the turn has followed.
    let most = from_db(24.0);
    let glide = (most - 1.0) / 960.0;
    let turn = 1.0 - from_db(-(24.0 + 12.1 + db(0.5)) / 72.0);
    thread::scope(|scope| {
        for (seed, hertz) in [(9, 60.0), (10, 440.0), (11, 5_000.0)] {
            scope.spawn(move || {
                let (events, frames) = changes(2_000, seed);
                let mut device = Limiter::new();
                prepare(&mut device, RATE, 256);
                let wave = sine(frames, hertz, RATE);
                let out = run(&mut device, &both(wave), &events, &[256]).0;
                let steps = out.windows(2).map(|pair| (pair[1] - pair[0]).abs());
                let largest = f64::from(steps.fold(0.0, f32::max));

                let size = if RATE / hertz / 2.0 <= 72.0 {
                    1.0 + 0.5 * glide * 72.0
                } else {
                    0.5 * most
                };
                let limit = size * 2.0 * (PI * hertz / RATE).sin() + turn + 0.5 * glide;
                println!("{hertz} Hz: largest step {largest:.4}, limit {limit:.4}");
                assert!(largest <= limit, "{hertz}: {largest} is over {limit}");
            });
        }
    });
}

#[test]
fn no_sample_passes_a_ceiling_on_the_move() {
    for (seed, rate) in [(1, 44_100.0), (2, RATE), (3, 192_000.0)] {
        let (events, frames) = changes(1_000, seed);
        let sound = (noise(frames, 4), signs(frames, 5));
        let mut device = Limiter::with_values(&[(LOUDER, 12.0)]);
        prepare(&mut device, rate, 256);
        let out = run(&mut device, &sound, &events, &[256]);

        // It goes in a straight line for 20 ms.
        let mut ceiling = Smoother::new(rate as f32, 0.02, from_db(-1.0) as f32);
        let recent = (0.005 * rate) as usize;
        // The last 5 ms of it, highest first.
        let mut last: VecDeque<(usize, f32)> = VecDeque::new();
        let (mut events, mut moved) = (events.iter().peekable(), 0);
        for i in 0..frames {
            while let Some(change) = events.next_if(|event| event.frame == i) {
                if let DeviceEvent::SetParameter { id: CEILING, value } = change.event {
                    ceiling.set_target(from_db(value.into()) as f32);
                }
            }
            moved += usize::from(ceiling.is_moving());
            let now = ceiling.next_sample();
            while last.back().is_some_and(|(_, old)| *old <= now) {
                last.pop_back();
            }
            last.push_back((i, now));
            if last.front().is_some_and(|(at, _)| at + recent <= i) {
                last.pop_front();
            }
            let most = last.front().unwrap().1;
            for sample in [out.0[i], out.1[i]] {
                assert!(sample.abs() <= most, "{i} at {rate}: {sample}, {most}");
            }
        }
        assert!(moved > frames / 5, "{moved} of {frames}");
    }
}

#[test]
fn the_readings_are_what_it_really_did() {
    // Loud at first, then quiet.
    let side = |seed| {
        let sound = noise(48_000, seed).into_iter().enumerate();
        let sound = sound.map(|(i, sample)| if i < 9_000 { sample } else { sample * 0.05 });
        sound.collect::<Vec<_>>()
    };
    let sound = (side(1), side(2));
    let mut device = Limiter::with_values(&[(LOUDER, 9.0)]);
    prepare(&mut device, RATE, 256);
    let late = device.latency_samples() as usize;
    let readings = device.readings().unwrap();

    // With nobody watching, they stay 0.
    run(&mut device, &sound, &[], &[256]);
    assert_eq!(readings.take(), Reading::default());

    readings.watch(true);
    device.reset();
    // A block may hold changes to controls, which must not lose or repeat anything.
    let same: Vec<_> = (0..100).map(|i| set(i * 77, LOUDER, 9.0)).collect();
    let out = run(&mut device, &sound, &same, &[256]);
    let reading = readings.take();
    assert_eq!(readings.take(), Reading::default());

    let louder = from_db(9.0);
    let level = highest_between(&(
        times(&sound.0, louder as f32),
        times(&sound.1, louder as f32),
    ));
    let off = db(f64::from(reading.level) / level);
    assert!(off.abs() < 1e-4, "{} and {level}", reading.level);

    let pairs = (sound.0.iter().zip(&out.0[late..])).chain(sound.1.iter().zip(&out.1[late..]));
    let furthest = pairs
        // Tiny samples are too coarse to tell.
        .filter(|(sample, _)| sample.abs() > 0.01)
        .map(|(sample, out)| -db(f64::from(*out) / f64::from(*sample) / louder))
        .fold(0.0, f64::max);
    let down = f64::from(reading.down_db);
    assert!(
        down > 5.0 && (down - furthest).abs() < 0.001,
        "{down} and {furthest}"
    );

    // Watching does not change the sound.
    readings.watch(false);
    device.reset();
    assert!(run(&mut device, &sound, &same, &[256]) == out);
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Limiter::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.limiter", ID));
    assert_eq!(&*descriptor.name, "Limiter");
    assert_eq!(descriptor.kind, DeviceKind::Effect);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.group == "Limiter");
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            let kind = match &p.kind {
                ParameterKind::Number { unit, curve, .. } => Some((unit.to_string(), *curve)),
                ParameterKind::Switch { .. } => None,
                ParameterKind::Choice { .. } => panic!("there is no choice"),
            };
            let help = p.help.as_deref().unwrap();
            (p.id.0, &*p.name, limits, p.default_value(), kind, help)
        })
        .collect();
    let number = |unit: &str, curve| Some((unit.to_string(), curve));
    let expected = [
        (
            1,
            "Louder",
            [0.0, 24.0],
            0.0,
            number("dB", Curve::Linear),
            "How far the sound is turned up into the ceiling.",
        ),
        (
            2,
            "Ceiling",
            [-12.0, 0.0],
            -1.0,
            number("dB", Curve::Linear),
            "No peak goes above this.",
        ),
        (
            3,
            "Recover",
            [10.0, 1_000.0],
            80.0,
            number("ms", Curve::Exponential),
            "How soon it lets go after a peak.",
        ),
        (
            4,
            "Auto recover",
            [0.0, 1.0],
            1.0,
            None,
            "Lets go quickly after a short peak and slowly after a long loud part.",
        ),
    ];
    assert_eq!(found, expected);
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Limiter::new()), 0.1);
    // The same while someone watches.
    check_safety(
        || {
            let device = Limiter::new();
            device.readings().unwrap().watch(true);
            Box::new(device)
        },
        0.1,
    );
}
