//! Checks how the sampler plays a sound.

use std::f64::consts::TAU;

use fq_devices::sampler::{self, Sampler};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteControl, NoteKey, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::{Sample, SoundData};

const VOLUME: u32 = 1;
const TUNE: u32 = 2;
const FADE_IN: u32 = 3;
const FADE_OUT: u32 = 4;
const FINE_TUNE: u32 = 5;
const OWN_PITCH: u32 = 6;
const PLAY: u32 = 7;
const LOOP: u32 = 8;
const BEND_RANGE: u32 = 9;
const HOLD: f32 = 1.0;
const HIT: f32 = 0.0;
/// The key that plays a sound as it is.
const OWN: u8 = 48;
/// Samples in 2, 5 and 10 ms.
const MS_2: usize = 96;
const MS_5: usize = 240;
const MS_10: usize = 480;

#[derive(Clone)]
enum Do {
    On(u32, u8, u8),
    Off(u32),
    Set(u32, f32),
    Bend(f32),
    Wheel(f32),
    /// Moves one note along a line of this many samples.
    Slide(u32, NoteControl, (f32, f32), f32),
    Sound(Option<Sample>),
}
use Do::{Bend, Off, On, Set, Slide, Sound, Wheel};

type Sides = (Vec<f32>, Vec<f32>);

fn ready(rate: f64) -> Sampler {
    let mut sampler = Sampler::new();
    sampler.prepare(&ProcessConfig {
        sample_rate: rate,
        max_frames: 1_000,
    });
    sampler
}

/// Renders in blocks. A sound changes between two blocks, as a `Player` does it.
fn run(sampler: &mut Sampler, block: usize, events: &[(usize, Do)], frames: usize) -> Sides {
    let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
    let mut sent = EventBuffer::new(1);
    let mut events = events.iter().peekable();
    let mut start = 0;
    while start < frames {
        let next = events.clone().find(|(_, event)| matches!(event, Sound(_)));
        let next = next.map_or(usize::MAX, |(at, _)| *at);
        let end = (start + block).min(frames).min(next);
        let mut list = Vec::new();
        // Those on the same sample as the sound, but before it, belong here too.
        while let Some((at, event)) = events.next_if(|(at, event)| {
            !matches!(event, Sound(_)) && (*at < end || (*at == end && end == next))
        }) {
            let event = match *event {
                On(key, pitch, velocity) => DeviceEvent::NoteOn {
                    key: NoteKey(key),
                    pitch,
                    velocity,
                },
                Off(key) => DeviceEvent::NoteOff { key: NoteKey(key) },
                Set(id, value) => DeviceEvent::SetParameter {
                    id: ParameterId(id),
                    value,
                },
                Bend(amount) => DeviceEvent::Bend { amount },
                Wheel(amount) => DeviceEvent::Wheel { amount },
                Slide(key, control, (from, to), samples) => DeviceEvent::MoveNote {
                    key: NoteKey(key),
                    control,
                    from,
                    to,
                    samples,
                },
                Sound(_) => unreachable!(),
            };
            let frame = at - start;
            list.push(TimedEvent { frame, event });
        }
        sampler.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut left[start..end],
                right: &mut right[start..end],
            },
            events: &list,
            sent: &mut sent,
            transport: Transport {
                playing: false,
                bpm: 120.0,
                position: 0.0,
            },
        });
        while let Some((_, Sound(sample))) =
            events.next_if(|(at, event)| *at == end && matches!(event, Sound(_)))
        {
            sampler.set_sample(sample.clone());
        }
        start = end;
    }
    assert!(events.peek().is_none(), "an event came after the end");
    (left, right)
}

/// Plays at 48 kHz from the start, and gives the left side.
fn hear(events: &[(usize, Do)], frames: usize) -> Vec<f32> {
    run(&mut ready(48_000.0), 256, events, frames).0
}

fn whole(data: &SoundData) -> Sample {
    part(data, 0, data.frames())
}

fn part(data: &SoundData, start: usize, end: usize) -> Sample {
    Sample {
        data: data.clone(),
        start,
        end,
        loop_start: start,
        loop_end: end,
    }
}

fn looped(data: &SoundData, loop_start: usize, loop_end: usize) -> Sample {
    Sample {
        loop_start,
        loop_end,
        ..whole(data)
    }
}

struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }
}

fn noise(seed: u32, frames: usize) -> Vec<f32> {
    let mut random = Random(seed);
    (0..frames)
        .map(|_| random.next() as f32 / u32::MAX as f32 * 2.0 - 1.0)
        .collect()
}

fn sine(share: f64, level: f64, frames: usize) -> Vec<f32> {
    let wave = |i: usize| level * (TAU * (share * i as f64).fract()).sin();
    (0..frames).map(|i| wave(i) as f32).collect()
}

fn mono(sound: &[f32]) -> SoundData {
    sampler::prepare(48_000, sound.to_vec(), None).unwrap()
}

/// Checks that each sample is as expected, almost exactly.
fn assert_close(found: &[f32], expected: impl Fn(usize) -> f64) {
    for (i, found) in found.iter().enumerate() {
        let expected = expected(i);
        let error = (f64::from(*found) - expected).abs();
        assert!(error < 2e-6, "sample {i} is {found}, not {expected}");
    }
}

fn is_silent(sound: &[f32]) -> bool {
    sound.iter().all(|sample| *sample == 0.0)
}

#[test]
fn a_sound_at_its_own_pitch_comes_out_unchanged() {
    let (left, right) = (noise(1, 10_000), noise(2, 10_000));
    for rate in [44_100, 48_000] {
        let data = sampler::prepare(rate, left.clone(), Some(right.clone())).unwrap();
        for block in [1, 64, 256, 1_000] {
            // One note at full loudness from sample 0, without touching a control.
            let events = [(0, Sound(Some(whole(&data)))), (0, On(1, OWN, 127))];
            let (l, r) = run(&mut ready(f64::from(rate)), block, &events, 10_100);
            assert!(l[..10_000] == left && r[..10_000] == right, "{block}");
            assert!(is_silent(&l[10_000..]) && is_silent(&r[10_000..]));
        }
    }
}

#[test]
fn a_mono_sound_goes_to_both_sides() {
    let sound = noise(1, 1_000);
    let events = [(0, Sound(Some(whole(&mono(&sound))))), (0, On(1, OWN, 127))];
    let (left, right) = run(&mut ready(48_000.0), 64, &events, 1_000);
    assert!(left == sound && right == sound);
}

#[test]
fn prepare_makes_smaller_copies() {
    let lengths = |frames| {
        let data = sampler::prepare(48_000, vec![0.5; frames], None).unwrap();
        let lengths = data.levels().iter().map(|level| level.left.len());
        lengths.collect::<Vec<_>>()
    };
    assert_eq!(lengths(1_000), [1_000, 500, 250, 125, 63, 32, 16]);
    assert_eq!(lengths(5), [5, 3, 2, 1]);
    assert_eq!(lengths(1), [1]);
    assert!(sampler::prepare(48_000, vec![], None).is_none());
    assert!(sampler::prepare(0, vec![0.0], None).is_none());
    assert!(sampler::prepare(48_000, vec![0.0], Some(vec![])).is_none());
    // What is not a number would spoil everything after it.
    let data = sampler::prepare(48_000, vec![f32::NAN, 0.5, f32::INFINITY], None).unwrap();
    assert_eq!(*data.levels()[0].left, [0.0, 0.5, 0.0]);
}

/// Saved songs depend on all of this.
#[test]
fn the_controls_are_as_agreed() {
    let descriptor = Sampler::new().descriptor();
    assert_eq!(descriptor.id, "freequency.sampler");
    let found: Vec<String> = (descriptor.parameters.iter())
        .map(|p| {
            let values = match &p.kind {
                ParameterKind::Number {
                    unit,
                    min,
                    max,
                    default,
                    ..
                } => format!("{min} to {max} {unit}, {default}"),
                ParameterKind::Switch { default } => format!("switch, {default}"),
                ParameterKind::Choice { names, default } => {
                    format!("{}, {default}", names.join(" "))
                }
            };
            assert!(p.help.is_some());
            format!("{} {} {}: {values}", p.id.0, p.name, p.main)
        })
        .collect();
    assert_eq!(
        found,
        [
            "1 Volume true: -60 to 12 dB, 0",
            "2 Tune true: -24 to 24 semitones, 0",
            "3 Fade in true: 0 to 2000 ms, 0",
            "4 Fade out true: 2 to 5000 ms, 5",
            "5 Fine tune false: -100 to 100 cents, 0",
            "6 Own pitch false: 0 to 127 , 48",
            "7 Play false: Hit Hold, 0",
            "8 Loop false: switch, false",
            "9 Bend range false: 0 to 24 semitones, 2",
        ]
    );
}

#[test]
fn loudness_follows_the_key_and_the_volume() {
    let sound = noise(3, 500);
    let data = mono(&sound);
    for (velocity, decibels, gain) in [
        (127, 0.0, 1.0),
        (64, 0.0, (64.0_f64 / 127.0).powi(2)),
        (0, 0.0, 0.0),
        (127, 6.0, 10_f64.powf(0.3)),
        (127, -20.0, 0.1),
        (127, -60.0, 0.0),
    ] {
        let heard = hear(
            &[
                (0, Sound(Some(whole(&data)))),
                (0, Set(VOLUME, decibels)),
                (0, On(1, OWN, velocity)),
            ],
            500,
        );
        assert_close(&heard, |i| f64::from(sound[i]) * gain);
    }
}

#[test]
fn volume_glides_over_5_ms() {
    let events = [
        (0, Sound(Some(whole(&mono(&[1.0; 2_000]))))),
        (0, On(1, OWN, 127)),
        (500, Set(VOLUME, -60.0)),
    ];
    assert_close(&hear(&events, 2_000), |i| {
        let done = (i + 1).saturating_sub(500) as f64 / MS_5 as f64;
        1.0 - done.min(1.0)
    });
}

#[test]
fn pitch_comes_from_the_key_and_three_controls() {
    let data = mono(&sine(0.01, 0.5, 20_000));
    let play = |key, tune, fine, own| {
        hear(
            &[
                (0, Sound(Some(whole(&data)))),
                (0, Set(TUNE, tune)),
                (0, Set(FINE_TUNE, fine)),
                (0, Set(OWN_PITCH, own)),
                (0, On(1, key, 127)),
            ],
            5_000,
        )
    };
    let octave = play(60, 0.0, 0.0, 48.0);
    // Away from the start, it is the same sine at twice the speed.
    for (i, found) in octave.iter().enumerate().skip(100) {
        let expected = 0.5 * (TAU * 0.02 * i as f64).sin();
        assert!((f64::from(*found) - expected).abs() < 0.02, "{i}");
    }
    for same in [
        play(48, 12.0, 0.0, 48.0),
        play(49, 10.0, 100.0, 48.0),
        play(60, 0.0, 0.0, 47.6),
        play(48, 0.0, 0.0, 36.0),
    ] {
        assert!(same == octave);
    }
}

#[test]
fn a_sound_with_another_rate_keeps_its_pitch() {
    let data = sampler::prepare(96_000, sine(0.01, 0.5, 20_000), None).unwrap();
    let events = [(0, Sound(Some(whole(&data)))), (0, On(1, OWN, 127))];
    let heard = hear(&events, 5_000);
    for (i, found) in heard.iter().enumerate().skip(100) {
        let expected = 0.5 * (TAU * 0.02 * i as f64).sin();
        assert!((f64::from(*found) - expected).abs() < 0.02, "{i}");
    }
}

#[test]
fn a_hit_plays_to_the_end_however_short_the_note_is() {
    let sound = noise(4, 5_000);
    let events = [
        (0, Sound(Some(looped(&mono(&sound), 100, 1_000)))),
        // Neither of these matters to a hit.
        (0, Set(FADE_OUT, 2.0)),
        (0, Set(LOOP, 1.0)),
        (0, On(1, OWN, 127)),
        (10, Off(1)),
    ];
    let heard = hear(&events, 6_000);
    assert!(heard[..5_000] == sound && is_silent(&heard[5_000..]));
}

#[test]
fn a_long_hit_stops_10_seconds_after_the_key_comes_up() {
    // A low rate keeps this quick.
    let data = sampler::prepare(8_000, vec![1.0; 200_000], None).unwrap();
    let events = [
        (0, Sound(Some(whole(&data)))),
        (0, On(1, OWN, 127)),
        (16_000, Off(1)),
    ];
    let mut sampler = ready(8_000.0);
    let heard = run(&mut sampler, 256, &events, 100_000).0;
    assert_close(&heard, |i| {
        let left = 96_000_usize.saturating_sub(i) as f64;
        (left / 8_000.0).min(1.0)
    });
}

#[test]
fn a_hit_on_the_same_key_fades_the_old_one() {
    let sound = noise(5, 4_000);
    let data = mono(&sound);
    let events = |pitch| {
        [
            (0, Sound(Some(whole(&data)))),
            (0, Set(OWN_PITCH, 60.0)),
            (0, On(1, 60, 127)),
            (1_000, Set(OWN_PITCH, f32::from(pitch))),
            (1_000, On(2, pitch, 127)),
        ]
    };
    let at = |i: usize| sound.get(i).copied().map_or(0.0, f64::from);
    assert_close(&hear(&events(60), 5_000), |i| {
        let Some(since) = i.checked_sub(1_000) else {
            return at(i);
        };
        at(since) + at(i) * (1.0 - since as f64 / MS_5 as f64).max(0.0)
    });
    // Another key leaves it alone.
    assert_close(&hear(&events(61), 5_000), |i| {
        at(i) + i.checked_sub(1_000).map_or(0.0, at)
    });
}

#[test]
fn hold_plays_while_the_key_is_down() {
    let events = [
        (0, Sound(Some(whole(&mono(&[1.0; 5_000]))))),
        (0, Set(PLAY, HOLD)),
        (0, Set(FADE_IN, 10.0)),
        (0, Set(FADE_OUT, 20.0)),
        (0, On(1, OWN, 127)),
        (1_000, Off(1)),
    ];
    assert_close(&hear(&events, 3_000), |i| {
        let fade_in = (i as f64 / 480.0).min(1.0);
        let fade_out = 1.0 - i.saturating_sub(1_000) as f64 / 960.0;
        fade_in * fade_out.max(0.0)
    });
    // It cannot go on beyond the end of the sound.
    let heard = hear(&events[..5], 6_000);
    assert!(heard[4_999] == 1.0 && is_silent(&heard[5_000..]));
}

#[test]
fn edges_inside_the_file_fade_over_2_ms() {
    let sound = noise(6, 3_000);
    let data = mono(&sound);
    for (start, end) in [
        (0, 3_000),
        (500, 3_000),
        (0, 2_000),
        (500, 2_000),
        (500, 560),
    ] {
        let events = [
            (0, Sound(Some(part(&data, start, end)))),
            (0, On(1, OWN, 127)),
        ];
        assert_close(&hear(&events, 3_100), |i| {
            let place = start + i;
            if place >= end {
                return 0.0;
            }
            let mut gain = 1.0;
            if start > 0 {
                gain *= (i as f64 / MS_2 as f64).min(1.0);
            }
            if end < 3_000 {
                gain *= ((end - place) as f64 / MS_2 as f64).min(1.0);
            }
            f64::from(sound[place]) * gain
        });
    }
}

/// What a loop gives at each sample after the note starts, worked out in the most obvious
/// way.
fn loop_at(sound: &[f32], start: usize, end: usize, i: usize) -> f64 {
    let length = end - start;
    let blend = MS_10.min(length / 2);
    let place = if i < end {
        i
    } else {
        start + (i - start) % length
    };
    let at = |place: Option<usize>| place.map_or(0.0, |place| f64::from(sound[place]));
    let share = (place + blend).saturating_sub(end) as f64 / blend as f64;
    at(Some(place)) * (1.0 - share) + at(place.checked_sub(length)) * share
}

#[test]
fn a_loop_has_its_exact_length_and_blends_at_the_end() {
    let sound = noise(7, 4_000);
    let data = mono(&sound);
    for (start, end) in [
        (1_000, 3_000),
        (1_000, 1_064),
        (0, 700),
        (100, 4_000),
        (0, 4_000),
    ] {
        let events = [
            (0, Sound(Some(looped(&data, start, end)))),
            (0, Set(PLAY, HOLD)),
            (0, Set(LOOP, 1.0)),
            (0, On(1, OWN, 127)),
        ];
        let heard = hear(&events, 20_000);
        assert_close(&heard, |i| loop_at(&sound, start, end, i));
    }
}

#[test]
fn a_very_short_loop_counts_as_off() {
    let sound = noise(7, 4_000);
    let data = mono(&sound);
    let events = [
        (0, Sound(Some(looped(&data, 1_000, 1_063)))),
        (0, Set(PLAY, HOLD)),
        (0, Set(LOOP, 1.0)),
        (0, On(1, OWN, 127)),
    ];
    let heard = hear(&events, 5_000);
    assert!(heard[..4_000] == sound && is_silent(&heard[4_000..]));
}

#[test]
fn some_controls_wait_for_the_next_note() {
    let sound = noise(8, 4_000);
    let data = mono(&sound);
    let events = [
        (0, Sound(Some(whole(&data)))),
        (0, On(1, OWN, 127)),
        (100, Set(TUNE, 7.0)),
        (100, Set(FINE_TUNE, 7.0)),
        (100, Set(OWN_PITCH, 7.0)),
        (100, Set(PLAY, HOLD)),
        (200, Sound(Some(part(&data, 2_000, 4_000)))),
        (300, Off(1)),
    ];
    assert!(hear(&events, 4_000) == sound);
}

#[test]
fn no_value_is_lost_when_another_changes() {
    let data = mono(&noise(9, 4_000));
    let events = |there_and_back: bool| {
        let mut events = vec![
            (0, Sound(Some(looped(&data, 500, 2_000)))),
            (0, Set(PLAY, HOLD)),
            (0, Set(LOOP, 1.0)),
            (0, Set(FADE_OUT, 50.0)),
        ];
        if there_and_back {
            events.push((0, Set(PLAY, HIT)));
            events.push((0, Set(PLAY, HOLD)));
        }
        events.push((0, On(1, OWN, 127)));
        events.push((5_000, Off(1)));
        events
    };
    assert!(hear(&events(true), 9_000) == hear(&events(false), 9_000));
}

#[test]
fn a_new_loop_applies_to_notes_that_sound() {
    let sound = noise(10, 8_000);
    let data = mono(&sound);
    let hold = |change: Sample| {
        hear(
            &[
                (0, Sound(Some(looped(&data, 1_000, 7_000)))),
                (0, Set(PLAY, HOLD)),
                (0, Set(LOOP, 1.0)),
                (0, On(1, OWN, 127)),
                (4_000, Sound(Some(change))),
            ],
            20_000,
        )
    };
    let after = |i: usize| (i - 4_000) as f64 / MS_5 as f64;
    // Not there yet, so nothing changes until the new end.
    let heard = hold(looped(&data, 1_000, 5_000));
    assert_close(&heard, |i| loop_at(&sound, 1_000, 5_000, i));
    // Already past it: 4,000 is 500 into a loop from 2,000 to 3,500.
    let heard = hold(looped(&data, 2_000, 3_500));
    assert_close(&heard, |i| {
        if i < 4_000 {
            return f64::from(sound[i]);
        }
        let new = loop_at(&sound, 2_000, 3_500, i);
        let share = after(i).min(1.0);
        let old = if share < 1.0 {
            f64::from(sound[i])
        } else {
            0.0
        };
        new * share + old * (1.0 - share)
    });
    // Past the new end of the sound, where it does not loop.
    let mut short = part(&data, 0, 3_000);
    short.loop_end = 0;
    let heard = hold(short);
    assert_close(&heard, |i| match i {
        0..4_000 => f64::from(sound[i]),
        4_000..4_240 => f64::from(sound[i]) * (1.0 - after(i)),
        _ => 0.0,
    });
}

#[test]
fn another_sound_or_none_fades_out_the_old_one() {
    let sound = noise(11, 8_000);
    let data = mono(&sound);
    let other = mono(&[0.25; 8_000]);
    for change in [None, Some(whole(&other))] {
        let mut events = vec![
            (0, Sound(Some(whole(&data)))),
            (0, On(1, OWN, 127)),
            (1_000, Sound(change.clone())),
        ];
        let old = |i: usize| match i {
            0..1_000 => f64::from(sound[i]),
            1_000..1_240 => f64::from(sound[i]) * (1.0 - (i - 1_000) as f64 / 240.0),
            _ => 0.0,
        };
        assert_close(&hear(&events, 3_000), old);
        // The next note plays the new one.
        events.push((1_100, On(2, OWN + 1, 127)));
        events.insert(0, (0, Set(OWN_PITCH, f32::from(OWN))));
        let heard = hear(&events, 3_000);
        let level = if change.is_some() { 0.25 } else { 0.0 };
        assert!((heard[2_500] - level).abs() < 1e-3, "{}", heard[2_500]);
    }
}

#[test]
fn sixteen_notes_sound_at_once() {
    let data = mono(&[0.01; 40_000]);
    let mut events = vec![(0, Sound(Some(whole(&data)))), (0, Set(PLAY, HOLD))];
    // Far below the pitch of the sound, so that none of them ends.
    events.push((0, Set(OWN_PITCH, 60.0)));
    events.extend((0..20).map(|i| (100 * i as usize, On(i, 40 + i as u8, 127))));
    let heard = hear(&events, 6_000);
    assert!((heard[5_000] - 0.16).abs() < 1e-3, "{}", heard[5_000]);
}

#[test]
fn a_hit_that_has_ended_does_not_take_up_a_voice() {
    // The keys of 15 short hits stay down, and one long hit rings with its key up.
    let data = mono(&[0.01; 30_000]);
    let mut events = vec![
        (0, Sound(Some(whole(&data)))),
        (0, On(100, OWN, 127)),
        (10, Off(100)),
    ];
    events.extend((0..15).map(|i| (30, On(i, 100 + i as u8, 127))));
    // By now, those have ended: they play more than 16 times as fast.
    events.push((5_000, On(200, 20, 127)));
    let heard = hear(&events, 6_000);
    assert!((heard[5_900] - 0.02).abs() < 1e-3, "{}", heard[5_900]);
}

#[test]
fn the_size_of_a_block_does_not_matter() {
    let data = sampler::prepare(44_100, noise(12, 6_000), Some(noise(13, 6_000))).unwrap();
    let mut random = Random(5);
    let mut events = vec![(0, Sound(Some(looped(&data, 700, 3_000))))];
    for i in 0..60_u32 {
        let at = 150 * i as usize + random.below(100);
        events.push(match i % 6 {
            0 => (at, On(i, 30 + random.below(60) as u8, 100)),
            1 => (at, Set(1 + random.below(8) as u32, random.below(8) as f32)),
            2 => (at, On(i, 48, 127)),
            3 => (at, Set(PLAY, random.below(2) as f32)),
            4 => (at, Off(i - 4)),
            _ => {
                let start = random.below(3_000);
                let change = looped(&data, start, start + random.below(3_000));
                (at, Sound(Some(change)))
            }
        });
    }
    let play = |block| run(&mut ready(48_000.0), block, &events, 12_000);
    let whole = play(1_000);
    assert!(whole.0.iter().any(|sample| sample.abs() > 0.1));
    for block in [1, 64, 256] {
        assert!(play(block) == whole, "blocks of {block}");
    }
}

#[test]
fn it_is_silent_after_its_tail_and_after_a_reset() {
    let data = mono(&[0.5; 100_000]);
    let start = [
        (0, Sound(Some(looped(&data, 1_000, 50_000)))),
        (0, Set(PLAY, HOLD)),
        (0, Set(LOOP, 1.0)),
        (0, Set(FADE_OUT, 100.0)),
        (0, On(1, OWN, 127)),
        (99, Off(1)),
    ];
    let mut sampler = ready(48_000.0);
    run(&mut sampler, 64, &start, 100);
    let Tail::Samples(tail) = sampler.tail() else {
        panic!("it must end")
    };
    assert!((4_700..5_000).contains(&tail), "{tail}");
    let after = run(&mut sampler, 64, &[], tail as usize + 100).0;
    assert!(after[1_000] > 0.1 && is_silent(&after[tail as usize..]));

    run(&mut sampler, 64, &start[4..5], 100);
    sampler.reset();
    assert!(is_silent(&run(&mut sampler, 64, &[], 1_000).0));
    // The sound and the controls are still there.
    let heard = run(&mut sampler, 64, &start[4..5], 100).0;
    assert!(heard == [0.5; 100]);
}

/// The largest step from one sample to the next.
fn largest_step(sound: &[f32]) -> f64 {
    let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    f64::from(steps.fold(0.0, f32::max))
}

/// A sine of this level, which takes 200 samples to repeat.
const LEVEL: f64 = 0.5;
const SHARE: f64 = 0.005;

/// The most that one voice may move in one sample. `speed` is 1 at its own pitch, and
/// `blend` is how many samples of the sound the ends of a loop share.
///
/// Every sound read here lies between -LEVEL and LEVEL and moves by at most
/// TAU * SHARE * LEVEL for each of its samples. Everything else is a fade. A fade between
/// two sounds adds at most their distance, 2 * LEVEL, divided by its length. A fade to
/// or from silence adds at most LEVEL divided by its length.
fn most(speed: f64, blend: f64) -> f64 {
    let sine = TAU * SHARE * LEVEL * speed;
    let around_the_loop = 2.0 * LEVEL * speed / blend;
    let to_new_places = 2.0 * LEVEL / MS_5 as f64;
    // At each edge, and for a sound that goes away.
    let edges = 2.0 * LEVEL / MS_2 as f64;
    let away = LEVEL / MS_5 as f64;
    // The filter may make a sound 4% louder.
    1.04 * (sine + around_the_loop + to_new_places + edges + away)
}

#[test]
fn no_loop_clicks_whatever_its_length() {
    let data = mono(&sine(SHARE, LEVEL, 8_000));
    let mut random = Random(9);
    for length in (64..1_500).chain((1_500..6_000).step_by(97)) {
        let start = random.below(8_000 - length);
        // Most at the sound's own pitch, which is much quicker to test.
        let key = match length % 8 {
            0 => OWN - 5,
            4 => OWN + 7,
            _ => OWN,
        };
        let speed = f64::from(i32::from(key) - i32::from(OWN)) / 12.0;
        let events = [
            (0, Set(PLAY, HOLD)),
            (0, Set(LOOP, 1.0)),
            // From the loop itself, so that it comes round soon.
            (
                0,
                Sound(Some(Sample {
                    start,
                    ..looped(&data, start, start + length)
                })),
            ),
            (0, On(1, key, 127)),
        ];
        let heard = hear(&events, length + MS_10 + 100);
        let blend = MS_10.min(length / 2) as f64;
        let (step, most) = (largest_step(&heard), most(speed.exp2(), blend));
        assert!(step <= most, "{length} from {start}: {step} > {most}");
    }
}

/// Changes the sound at random while one note plays, 10,000 times.
fn change_at_random(shortest_loop: usize, seed: u32) {
    let sounds = [
        mono(&sine(SHARE, LEVEL, 6_000)),
        mono(&sine(SHARE, -LEVEL, 5_000)),
    ];
    let mut random = Random(seed);
    let mut sampler = ready(48_000.0);
    let mut sample = whole(&sounds[0]);
    let start = [
        (0, Sound(Some(sample.clone()))),
        (0, Set(PLAY, HOLD)),
        (0, Set(LOOP, 1.0)),
    ];
    run(&mut sampler, 64, &start, 1);
    let blend = MS_10.min(shortest_loop / 2) as f64;
    let most = most((3.0_f64 / 12.0).exp2(), blend);
    let mut last = 0.0;
    let (mut notes, mut heard_any) = (1, 0);
    let mut quiet = true;
    for change in 0..10_000_u32 {
        let end = sample.data.frames();
        let mut change_sound = true;
        let mut events = Vec::new();
        match random.below(12) {
            0..=2 => sample.start = random.below(end),
            3..=5 => sample.end = random.below(end + 500),
            6..=8 => {
                sample.loop_start = random.below(end);
                sample.loop_end = sample.loop_start + shortest_loop + random.below(2_000);
            }
            9 => sample = whole(&sounds[random.below(2)]),
            _ => {
                events.push((0, Set(LOOP, f32::from(!random.next().is_multiple_of(4)))));
                change_sound = false;
            }
        }
        // The device brings the loop inside, which can make it shorter.
        let inside = |place: usize| place.clamp(sample.start.min(sample.end), sample.end.min(end));
        if inside(sample.loop_end) - inside(sample.loop_start) < shortest_loop {
            (sample.loop_start, sample.loop_end) = (0, 0);
        }
        if change_sound {
            let sound = (random.below(40) > 0).then(|| sample.clone());
            events.push((0, Sound(sound)));
        }
        if quiet {
            // Only one voice sounds at a time, so that the limit is for one.
            let key = OWN - 3 + random.below(7) as u8;
            events.push((0, Off(notes - 1)));
            events.push((0, On(notes, key, 127)));
            notes += 1;
        }
        let frames = 1 + random.below(200);
        let mut heard = vec![last];
        heard.extend(run(&mut sampler, 64, &events, frames).0);
        let step = largest_step(&heard);
        assert!(step <= most, "change {change}: {step} > {most}");
        last = heard[frames];
        let silent = is_silent(&heard);
        heard_any += u32::from(!silent);
        // A sine is never silent for this long.
        quiet = silent && frames > 100;
    }
    assert!(notes > 100 && heard_any > 3_000, "{notes} {heard_any}");
}

#[test]
fn changing_the_sound_while_it_plays_never_clicks() {
    change_at_random(2 * MS_10, 1);
}

#[test]
fn changing_to_very_short_loops_never_clicks() {
    change_at_random(64, 2);
}

/// How many samples a step takes.
const STEP: usize = 16;

/// The pitch in hertz, from the first and the last time that it rises past 0.
fn pitch_of(sound: &[f32]) -> f64 {
    let rises: Vec<f64> = (sound.windows(2).enumerate())
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(i, pair)| i as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    let time = rises[rises.len() - 1] - rises[0];
    (rises.len() - 1) as f64 / time * 48_000.0
}

fn cents(hertz: f64, from: f64) -> f64 {
    1_200.0 * (hertz / from).log2()
}

#[test]
fn the_wheel_bends_by_the_chosen_range() {
    // 480 Hz.
    let data = mono(&sine(0.01, 0.5, 400_000));
    for (range, most) in [
        (None, 2.0),
        (Some(24.0), 24.0),
        (Some(6.6), 7.0),
        (Some(0.0), 0.0),
    ] {
        for amount in [-1.0, 1.0] {
            let mut events = vec![(0, Sound(Some(whole(&data))))];
            events.extend(range.map(|range| (0, Set(BEND_RANGE, range))));
            events.extend([
                (0, On(1, OWN, 127)),
                (1_000, Bend(amount)),
                (30_000, Bend(0.0)),
            ]);
            let heard = hear(&events, 60_000);
            let bent = cents(pitch_of(&heard[2_000..30_000]), 480.0);
            assert!(
                (bent - f64::from(amount) * most * 100.0).abs() < 0.1,
                "{range:?} {bent}"
            );
            let back = cents(pitch_of(&heard[31_000..]), 480.0);
            assert!(back.abs() < 0.1, "{range:?} {back}");
        }
    }
}

#[test]
fn a_bend_set_in_silence_is_there_at_once() {
    let data = mono(&sine(0.01, 0.5, 40_000));
    let sound = (0, Sound(Some(whole(&data))));
    let higher = hear(&[sound.clone(), (0, On(1, OWN + 2, 127))], 5_000);
    let early = [sound.clone(), (0, Bend(1.0)), (0, On(1, OWN, 127))];
    assert_close(&hear(&early, 5_000), |i| f64::from(higher[i]));
    // Nor does it slide on from where an old note stopped.
    let events = [
        sound,
        (0, Set(PLAY, HOLD)),
        (0, On(1, OWN, 127)),
        (900, Off(1)),
        (1_000, Bend(-1.0)),
        (2_000, Bend(1.0)),
        (3_000, On(2, OWN, 127)),
    ];
    let heard = hear(&events, 8_000);
    assert_close(&heard[3_000..], |i| f64::from(higher[i]));
}

/// How far each step of 16 samples is bent, in cents. With a sine on the left and a cosine on
/// the right, each sample shows exactly how far the sound has come.
fn bends(events: &[(usize, Do)], frames: usize) -> Vec<f64> {
    const TURN: f64 = 0.02;
    let side = |ahead: f64| -> Vec<f32> {
        let wave = |i: usize| (TAU * (TURN * i as f64 + ahead).fract()).sin();
        (0..200_000).map(|i| wave(i) as f32).collect()
    };
    let data = sampler::prepare(48_000, side(0.0), Some(side(0.25))).unwrap();
    let mut all = vec![(0, Sound(Some(whole(&data)))), (0, On(1, OWN, 127))];
    all.extend_from_slice(events);
    let (left, right) = run(&mut ready(48_000.0), 256, &all, frames);
    let turns: Vec<_> = (left.iter().zip(&right).step_by(STEP))
        .map(|(left, right)| f64::from(*left).atan2(f64::from(*right)) / TAU)
        .collect();
    let steps = turns.windows(2);
    steps
        .map(|pair| cents((pair[1] - pair[0]).rem_euclid(1.0), TURN * STEP as f64))
        .collect()
}

#[test]
fn a_bend_glides_in_a_straight_line_over_10_ms() {
    for (i, found) in bends(&[(1_600, Bend(1.0))], 4_000).iter().enumerate() {
        let expected = (i as f64 - 99.0).clamp(0.0, 30.0) / 30.0 * 200.0;
        // The measurement is this exact.
        assert!((found - expected).abs() < 0.1, "{i} {found} {expected}");
    }
}

#[test]
fn a_sweep_of_the_wheel_is_smooth() {
    // From end to end in 1 second.
    let place = |i: usize| (-8_192.0 + 16_383.0 * i as f64 / 100.0).round();
    let amount = |place: f64| place / if place < 0.0 { 8_192.0 } else { 8_191.0 };
    let sweep: Vec<_> = (0..=100)
        .map(|i| (4_800 + i * MS_10, Bend(amount(place(i)) as f32)))
        .collect();
    let found = bends(&sweep, 58_000);
    // The wheel jumps to its end first, and then sweeps.
    let steps = found[340..]
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs());
    let most = steps.fold(0.0, f64::max);
    println!("the most between two steps: {most:.3} cents");
    assert!(most < 0.3, "{most}");
    assert!((found[found.len() - 1] - 200.0).abs() < 0.05);
}

#[test]
fn a_bend_that_needs_another_copy_does_not_click() {
    // Just below the pitch from which the smaller copy is used, and far below it.
    let data = mono(&sine(0.003, 0.5, 400_000));
    for (key, range) in [(OWN + 11, 2.0), (OWN + 14, 4.0), (OWN, 24.0)] {
        let mut events = vec![
            (0, Sound(Some(whole(&data)))),
            (0, Set(BEND_RANGE, range)),
            (0, On(1, key, 127)),
        ];
        for i in 0..40 {
            events.push((2_000 + i * 700, Bend([1.0, -1.0, 0.0][i % 3])));
        }
        let heard = hear(&events, 40_000);
        assert!(
            heard[1_000..]
                .iter()
                .fold(0.0_f32, |most, s| most.max(s.abs()))
                < 0.501
        );
        // How sharply a sine curves goes with the square of its speed. A click is far sharper.
        let fastest = TAU
            * 0.003
            * f64::from(f32::from(key - OWN) + range)
                .div_euclid(12.0)
                .exp2()
            * 2.0;
        let sharpest = heard[1_000..]
            .windows(3)
            .map(|w| f64::from(w[0] - 2.0 * w[1] + w[2]).abs())
            .fold(0.0, f64::max);
        assert!(sharpest < 0.5 * fastest * fastest, "{key}: {sharpest}");
    }
}

/// Everything at once, with loops, ends, routes, and copies that change while it bends.
#[test]
fn a_bent_sound_is_the_same_at_any_block_size() {
    let sounds = [
        sampler::prepare(44_100, noise(1, 9_000), Some(noise(2, 9_000))).unwrap(),
        mono(&noise(3, 5_000)),
    ];
    let mut random = Random(9);
    let mut events = vec![(0, Sound(Some(whole(&sounds[0])))), (0, Set(PLAY, HOLD))];
    let mut at = 0;
    for i in 0..600 {
        at += random.below(120);
        let event = match random.below(15) {
            0..3 => On(i, 30 + random.below(50) as u8, 100),
            3 | 4 => Off(i.saturating_sub(random.below(12) as u32)),
            5 => Set(BEND_RANGE, random.below(25) as f32),
            6 => Set(LOOP, random.below(2) as f32),
            7 => {
                let data = &sounds[random.below(5) / 4];
                let (a, b) = (random.below(2_000), 2_000 + random.below(3_000));
                Sound(Some(Sample {
                    end: b + random.below(4) * 500,
                    ..looped(data, a, b)
                }))
            }
            8 => Wheel(random.below(100) as f32 / 99.0),
            12..15 => {
                let control = NoteControl::ALL[random.below(3)];
                let end = *control.values().end() / 2.0;
                let mut value = || end * (random.below(201) as f32 / 100.0 - 1.0);
                let line = (value(), value());
                let key = i.saturating_sub(random.below(12) as u32);
                Slide(key, control, line, random.below(9_000) as f32 / 10.0)
            }
            _ => Bend(random.below(201) as f32 / 100.0 - 1.0),
        };
        events.push((at, event));
    }
    let play = |block| run(&mut ready(48_000.0), block, &events, at + 3_000);
    let expected = play(1_000);
    assert!(!is_silent(&expected.0));
    for block in [1, 7, 16, 64, 256] {
        assert!(play(block) == expected, "blocks of {block}");
    }
}

#[test]
fn a_reset_keeps_the_bend_and_starts_the_steps_again() {
    let data = mono(&noise(4, 40_000));
    let mut used = ready(48_000.0);
    run(
        &mut used,
        256,
        &[
            (0, Sound(Some(whole(&data)))),
            (0, On(1, OWN, 127)),
            (5, Bend(0.5)),
        ],
        777,
    );
    used.reset();
    let events = [(0, On(2, OWN, 127)), (101, Bend(1.0))];
    let mut new = ready(48_000.0);
    run(
        &mut new,
        256,
        &[(0, Sound(Some(whole(&data)))), (0, Bend(0.5))],
        16,
    );
    assert!(run(&mut used, 256, &events, 3_000) == run(&mut new, 256, &events, 3_000));
}

#[test]
fn the_modulation_wheel_changes_nothing_here() {
    let data = mono(&noise(5, 9_000));
    let sound = [(0, Sound(Some(whole(&data)))), (0, On(1, OWN, 127))];
    let moved = [&sound[..], &[(300, Wheel(1.0))]].concat();
    assert!(hear(&moved, 9_000) == hear(&sound, 9_000));
}

const PITCH: NoteControl = NoteControl::Pitch;
const LOUDNESS: NoteControl = NoteControl::Loudness;

#[test]
fn a_note_slides_in_a_straight_line_by_itself() {
    let line = Slide(1, PITCH, (0.0, 2.0), 1_600.0);
    let found = bends(&[(1_600, line)], 6_000);
    let mut worst = 0.0_f64;
    for (i, found) in found.iter().enumerate() {
        // The average of samples 0 to 15 of each step.
        let expected = (i as f64 + 7.5 / 16.0 - 100.0).clamp(0.0, 100.0) * 2.0;
        worst = worst.max((found - expected).abs());
    }
    println!("at most {worst:.3} cents from the line");
    // The measurement is this exact.
    assert!(worst < 0.1, "{worst}");
}

#[test]
fn other_notes_are_exactly_as_they_are_alone() {
    let data = mono(&noise(5, 40_000));
    let others = [
        (0, Sound(Some(whole(&data)))),
        (0, Set(PLAY, HOLD)),
        (0, On(1, OWN, 100)),
        (3, On(2, OWN + 7, 90)),
    ];
    let alone = hear(&others, 20_000);
    let mut events = others.to_vec();
    events.extend([
        (4, On(3, OWN + 4, 100)),
        (4, Slide(3, LOUDNESS, (-1.0, -1.0), 0.0)),
        (4, Slide(3, PITCH, (0.0, 2.0), 9_000.0)),
        (4, Slide(3, NoteControl::Brightness, (0.0, 1.0), 9_000.0)),
    ]);
    assert!(hear(&events, 20_000) == alone);
}

#[test]
fn it_has_no_brightness_and_goes_from_silent_to_twice_as_loud() {
    let data = mono(&sine(0.01, 0.25, 40_000));
    let peak = |control, value| {
        let events = [
            (0, Sound(Some(whole(&data)))),
            (0, On(1, OWN, 127)),
            (100, Slide(1, control, (0.0, value), 1_000.0)),
        ];
        let heard = hear(&events, 9_600);
        heard[2_000..].iter().fold(0.0_f32, |l, s| l.max(s.abs()))
    };
    let usual = peak(LOUDNESS, 0.0);
    assert_eq!(peak(NoteControl::Brightness, 1.0), usual);
    assert_eq!(peak(LOUDNESS, -1.0), 0.0);
    assert!((peak(LOUDNESS, 1.0) / usual - 2.0).abs() < 0.001);
    assert!((peak(LOUDNESS, 0.5) / usual - 1.5).abs() < 0.001);
}

#[test]
fn a_note_that_starts_bent_is_there_at_once() {
    let data = mono(&noise(6, 40_000));
    let start = [(0, Sound(Some(whole(&data))))];
    let higher = [&start[..], &[(37, On(1, OWN + 14, 100))]].concat();
    let bent = [
        (37, On(1, OWN, 100)),
        (37, Slide(1, PITCH, (14.0, 14.0), 0.0)),
    ];
    let bent = [&start[..], &bent].concat();
    let (higher, bent) = (hear(&higher, 9_600), hear(&bent, 9_600));
    assert!(!is_silent(&bent));
    let most = (higher.iter().zip(&bent)).fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(most < 1e-3, "{most}");
}

#[test]
fn a_released_note_stays_where_it_was() {
    let events = [
        (0, Set(PLAY, HIT)),
        (0, Slide(1, PITCH, (0.0, 4.0), 3_200.0)),
        (1_600, Off(1)),
        (2_000, Slide(1, PITCH, (9.0, 9.0), 0.0)),
    ];
    let found = bends(&events, 6_000);
    assert!(found[101..].iter().all(|f| (f - 200.0).abs() < 0.1));
}

#[test]
fn a_note_that_moves_by_itself_does_not_click() {
    let data = mono(&sine(0.003, 0.25, 400_000));
    for samples in [0.0, 0.4, 30.0, 700.0] {
        for (control, end) in [(PITCH, 12.0), (LOUDNESS, 1.0)] {
            let mut events = vec![(0, Sound(Some(whole(&data)))), (0, On(1, OWN, 127))];
            for i in 0..40 {
                let line = [(0.0, end), (end, -end), (-end, 0.0)][i % 3];
                events.push((2_000 + i * 707, Slide(1, control, line, samples)));
            }
            let heard = hear(&events, 40_000);
            // How far apart two samples of the fastest and loudest sine can be.
            let fastest = 0.5 * TAU * 0.006;
            let step = largest_step(&heard[1_000..]);
            assert!(step < fastest * 1.05, "{control:?} {samples}: {step}");
        }
    }
}
