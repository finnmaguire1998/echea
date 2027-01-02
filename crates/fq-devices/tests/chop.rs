//! Checks Chop: every step starts on its exact sample, nothing clicks, all Play passes the
//! sound through, starting mid-song gives the same, and the audio thread is safe.
//!
//! ```bash
//! cargo test --release -p fq-devices --test chop -- --nocapture
//! ```

#[allow(dead_code)]
mod common;

use common::{RATE, RATES, Random, never_uses_the_heap, noise, prepare, set, sine};
use fq_devices::chop::{BARS, Chop, MIX, STEPS, Step, step_id};
use fq_engine::device::{Device, EventBuffer, ParameterId, ProcessContext, TimedEvent, Transport};
use fq_engine::plan::{Stereo, StereoMut};

/// How a stretch of the song is played: at this tempo, from this sample of the song, in
/// blocks of these sizes.
struct Play<'a> {
    bpm: f64,
    rate: f64,
    from: usize,
    blocks: &'a [usize],
    events: &'a [TimedEvent],
}

impl Default for Play<'_> {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            rate: RATE,
            from: 0,
            blocks: &[256],
            events: &[],
        }
    }
}

/// Plays `sound` from `play.from`, with its first sample there. Events count from there too.
fn run(device: &mut dyn Device, sound: &[f32], play: &Play<'_>) -> Vec<f32> {
    let mut out = vec![9.0; sound.len()];
    let mut right = vec![9.0; sound.len()];
    let mut sent = EventBuffer::new(1);
    let (mut start, mut sizes) = (0, play.blocks.iter().cycle());
    let mut waiting = play.events;
    while start < sound.len() {
        let end = (start + sizes.next().unwrap()).min(sound.len());
        let now = waiting
            .iter()
            .take_while(|event| event.frame <= end)
            .count();
        let (now, later) = waiting.split_at(now);
        waiting = later;
        let events: Vec<_> = (now.iter())
            .map(|event| TimedEvent {
                frame: event.frame - start,
                ..*event
            })
            .collect();
        let input = Stereo {
            left: &sound[start..end],
            right: &sound[start..end],
        };
        device.process(ProcessContext {
            inputs: &[input],
            output: StereoMut {
                left: &mut out[start..end],
                right: &mut right[start..end],
            },
            events: &events,
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm: play.bpm,
                position: (play.from + start) as f64 * play.bpm / 60.0 / play.rate,
            },
        });
        start = end;
    }
    assert!(out == right);
    out
}

/// A Chop with these steps, by their places from 0.
fn chop(bars: f32, steps: &[(usize, Step)]) -> Chop {
    let mut values = vec![(BARS, bars)];
    values.extend(
        steps
            .iter()
            .map(|(place, step)| (step_id(*place), *step as u8 as f32)),
    );
    Chop::with_values(&values)
}

fn played(bars: f32, steps: &[(usize, Step)], sound: &[f32], play: &Play<'_>) -> Vec<f32> {
    let mut device = chop(bars, steps);
    prepare(&mut device, play.rate, 4_096);
    run(&mut device, sound, play)
}

/// Each kind of step on every other place of two bars.
fn mixed() -> Vec<(usize, Step)> {
    let kinds = [
        Step::Repeat,
        Step::Backwards,
        Step::Half,
        Step::Stop,
        Step::Silence,
    ];
    (0..32)
        .filter(|place| place % 3 != 0)
        .map(|place| (place, kinds[(place / 3) % kinds.len()]))
        .collect()
}

#[test]
fn all_steps_set_to_play_pass_the_sound_through_unchanged() {
    let sound = noise(200_000, 1);
    for bars in [0.0, 1.0, 2.0] {
        assert!(played(bars, &[], &sound, &Play::default()) == sound);
    }
}

#[test]
fn every_step_starts_on_its_exact_sample_at_every_tempo_and_block_size() {
    for rate in [44_100.0, 48_000.0] {
        for bpm in [20.0, 97.3, 120.0, 174.0, 300.0] {
            let step = rate * 60.0 / bpm / 4.0;
            let sound = vec![0.5; (step * 18.0) as usize];
            // Silence on step 5, so where it starts and ends shows.
            for blocks in [&[1][..], &[64], &[441], &[1, 4_096, 7]] {
                let play = Play {
                    bpm,
                    rate,
                    blocks,
                    ..Play::default()
                };
                let out = played(0.0, &[(5, Step::Silence)], &sound, &play);
                let first = (5.0 * step - 1e-6).ceil() as usize;
                let after = (6.0 * step - 1e-6).ceil() as usize;
                assert_eq!(out[first], 0.0, "{bpm} {blocks:?}");
                assert!(out[first..after].iter().all(|s| *s == 0.0));
                // The sound fades down to it, and up after it.
                assert!(out[first - 1] < 0.01 && out[after] < 0.01 && out[after + 1] > 0.0);
                assert_eq!(out[first - 1_000], 0.5);
            }
        }
    }
}

#[test]
fn the_steps_play_what_they_say() {
    // Each sample says where it is.
    let sound: Vec<f32> = (0..96_000).map(|i| i as f32 / 100_000.0).collect();
    // A step is 6,000 samples at 120.
    let at = |kind: Step, place: usize| {
        let steps = [(4, kind), (5, kind)];
        played(0.0, &steps, &sound, &Play::default())[place] * 100_000.0
    };
    let near = |got: f32, wanted: f32| assert!((got - wanted).abs() < 1.5, "{got} {wanted}");
    // The step before, over and over.
    near(at(Step::Repeat, 25_000), 19_000.0);
    near(at(Step::Repeat, 31_000), 19_000.0);
    // From the start of the run, backwards.
    near(at(Step::Backwards, 27_000), 21_000.0);
    // At half speed from its first sample.
    near(at(Step::Half, 30_000), 27_000.0);
    // Slowing to a stop over the run: half way, it has gone three eighths of it.
    near(at(Step::Stop, 30_000), 28_500.0);
    near(at(Step::Silence, 30_000), 0.0);
}

#[test]
fn a_run_is_cut_at_each_half_bar() {
    let sound: Vec<f32> = (0..96_000).map(|i| i as f32 / 100_000.0).collect();
    let steps: Vec<_> = (6..10).map(|place| (place, Step::Backwards)).collect();
    let out = played(0.0, &steps, &sound, &Play::default());
    // The second half bar starts again from its own first sample.
    assert!((out[49_000] * 100_000.0 - 47_000.0).abs() < 1.5);
}

#[test]
fn starting_mid_song_gives_the_same_after_one_pattern_length() {
    let sound = noise(96_000 * 6, 7);
    let steps = mixed();
    for (bars, length) in [(0.0, 96_000), (1.0, 192_000)] {
        let whole = played(bars, &steps, &sound, &Play::default());
        for from in [12_345, 100_000, 191_999] {
            let play = Play {
                from,
                blocks: &[333],
                ..Play::default()
            };
            let later = played(bars, &steps, &sound[from..], &play);
            for (i, (a, b)) in whole[from..].iter().zip(&later).enumerate().skip(length) {
                assert!((a - b).abs() < 1e-4, "{bars} {from} {i}: {a} {b}");
            }
        }
    }
}

#[test]
fn no_step_clicks_also_when_the_pattern_changes_while_playing() {
    let sound = sine(96_000 * 4, 110.0, RATE);
    let mut random = Random(11);
    let mut events: Vec<_> = (1..400)
        .map(|i| {
            let place = random.below(32);
            let kind = random.below(6) as f32;
            set(i * 911, step_id(place), kind)
        })
        .collect();
    events.insert(200, set(200 * 911, BARS, 1.0));
    events.insert(300, set(300 * 911, MIX, 40.0));
    let play = Play {
        events: &events,
        ..Play::default()
    };
    let out = played(0.0, &mixed(), &sound, &play);
    let step = out
        .windows(2)
        .fold(0.0_f32, |most, pair| most.max((pair[1] - pair[0]).abs()));
    println!("the biggest step from one sample to the next is {step:.4}");
    // The tone itself moves by 0.0072, and backwards and half speed no faster. A fade adds
    // at most its size over its length.
    assert!(step < 0.02, "{step}");
}

#[test]
fn it_sounds_the_same_at_every_block_size_and_after_a_reset() {
    let sound = noise(100_000, 3);
    let events = [
        set(30_000, step_id(1), 2.0),
        set(50_000, MIX, 30.0),
        set(70_000, BARS, 2.0),
    ];
    let render = |blocks: &[usize]| {
        let play = Play {
            events: &events,
            blocks,
            ..Play::default()
        };
        played(0.0, &mixed(), &sound, &play)
    };
    let expected = render(&[1_000]);
    for blocks in [&[1][..], &[64], &[0, 1, 7, 0, 640, 33]] {
        let out = render(blocks);
        let off = out.iter().zip(&expected).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f32::max) < 1e-4, "{blocks:?}");
    }
    let mut used = chop(0.0, &mixed());
    prepare(&mut used, RATE, 256);
    let first = run(&mut used, &sound, &Play::default());
    used.reset();
    assert!(run(&mut used, &sound, &Play::default()) == first);
}

#[test]
fn every_step_of_every_bar_has_a_control() {
    let device = Chop::new().descriptor();
    let ids: Vec<ParameterId> = device.parameters.iter().map(|p| p.id).collect();
    assert_eq!(STEPS, 64);
    assert_eq!(ids.len(), STEPS + 2);
    assert!((0..STEPS).all(|place| ids.contains(&step_id(place))));
}

#[test]
fn it_cannot_harm_the_audio_thread() {
    let ids: Vec<ParameterId> = (Chop::new().descriptor().parameters.iter())
        .map(|p| p.id)
        .collect();
    never_uses_the_heap(&mut chop(2.0, &mixed()), &ids);
    for rate in RATES {
        let mut device = chop(2.0, &mixed());
        prepare(&mut device, rate, 256);
        let sound = noise(20_000, 5);
        let play = Play {
            rate,
            bpm: 20.0,
            ..Play::default()
        };
        run(&mut device, &sound, &play);
        for bad in [f32::NAN, f32::INFINITY, f32::MAX, f32::MIN] {
            let mut sound = sound.clone();
            sound[100] = bad;
            assert!(
                run(&mut device, &sound, &play)
                    .iter()
                    .all(|s| s.is_finite())
            );
        }
    }
}
