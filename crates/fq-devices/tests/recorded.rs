//! Checks how an instrument made of many recordings plays.

use std::f64::consts::TAU;

use fq_devices::recorded::{self, Recorded};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteControl, NoteKey, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::{Recording, Recordings, SmallSound};

const VOLUME: u32 = 1;
const ATTACK: u32 = 2;
const RELEASE: u32 = 3;
const TONE: u32 = 4;
/// Samples in 5 and 10 ms.
const MS_5: usize = 240;
const MS_10: usize = 480;

#[derive(Clone)]
enum Do {
    On(u32, u8, u8),
    Off(u32),
    Set(u32, f32),
    Bend(f32),
    Wheel(f32),
    Pressure(f32),
    /// Moves one note along a line of this many samples.
    Slide(u32, NoteControl, (f32, f32), f32),
    Cut,
    Use(Option<Recordings>),
}
use Do::{Bend, Cut, Off, On, Pressure, Set, Slide, Use, Wheel};

type Sides = (Vec<f32>, Vec<f32>);

fn ready(rate: f64) -> Recorded {
    let mut device = Recorded::new();
    device.prepare(&ProcessConfig {
        sample_rate: rate,
        max_frames: 1_024,
    });
    device
}

/// Renders in blocks. The recordings change between two blocks, as a `Player` does it.
fn run(device: &mut Recorded, block: usize, events: &[(usize, Do)], frames: usize) -> Sides {
    let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
    let mut sent = EventBuffer::new(1);
    let mut events = events.iter().peekable();
    let mut start = 0;
    while start < frames {
        let next = events.clone().find(|(_, event)| matches!(event, Use(_)));
        let next = next.map_or(usize::MAX, |(at, _)| *at);
        let end = (start + block).min(frames).min(next);
        let mut list = Vec::new();
        // Those on the same sample as the recordings, but before them, belong here too.
        while let Some((at, event)) = events.next_if(|(at, event)| {
            !matches!(event, Use(_)) && (*at < end || (*at == end && end == next))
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
                Pressure(amount) => DeviceEvent::Pressure { amount },
                Slide(key, control, (from, to), samples) => DeviceEvent::MoveNote {
                    key: NoteKey(key),
                    control,
                    from,
                    to,
                    samples,
                },
                Cut => DeviceEvent::Cut,
                Use(_) => unreachable!(),
            };
            let frame = at - start;
            list.push(TimedEvent { frame, event });
        }
        device.process(ProcessContext {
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
        while let Some((_, Use(all))) =
            events.next_if(|(at, event)| *at == end && matches!(event, Use(_)))
        {
            device.set_recordings(all.clone());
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

/// A loud recording for every key, which is not changed in any way.
fn recording(sound: SmallSound, key: u8) -> Recording {
    Recording {
        sound,
        key,
        keys: (0, 127),
        soft: false,
        cents: 0.0,
        gain: 1.0,
        plays_on: false,
    }
}

fn all(list: impl IntoIterator<Item = Recording>) -> Do {
    Use(Some(Recordings::new(list.into_iter().collect())))
}

fn mono(side: Vec<f32>) -> SmallSound {
    recorded::prepare(48_000, side, None, None).unwrap()
}

/// A sound that stays at this level, and never ends.
fn flat(value: f32) -> SmallSound {
    recorded::prepare(48_000, vec![value; 4_000], None, Some((1_000, 3_000))).unwrap()
}

/// `share` is its pitch, in waves for each sample.
fn sine(share: f64, level: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| (level * (TAU * share * i as f64).sin()) as f32)
        .collect()
}

fn hertz(key: f64) -> f64 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

/// Numbers that look random, but are the same each time.
struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        self.next() as usize % end
    }
}

fn noise(seed: u32, frames: usize) -> Vec<f32> {
    let mut random = Random(seed);
    (0..frames)
        .map(|_| random.below(20_001) as f32 / 20_000.0 - 0.5)
        .collect()
}

fn is_silent(sound: &[f32]) -> bool {
    sound.iter().all(|sample| *sample == 0.0)
}

fn peak(sound: &[f32]) -> f32 {
    sound
        .iter()
        .fold(0.0, |peak, sample| peak.max(sample.abs()))
}

/// The pitch in hertz, from the first and the last time that it rises past 0.
fn pitch_of(sound: &[f32], rate: f64) -> f64 {
    let rises: Vec<f64> = (sound.windows(2).enumerate())
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(i, pair)| i as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    let time = rises[rises.len() - 1] - rises[0];
    (rises.len() - 1) as f64 / time * rate
}

fn cents(hertz: f64, from: f64) -> f64 {
    1_200.0 * (hertz / from).log2()
}

#[test]
fn every_key_is_in_tune() {
    for (own_rate, rate) in [(44_100_u32, 48_000.0), (48_000, 44_100.0)] {
        // As far apart as in the real instruments, each a little out of tune, as they are.
        let list = (24..=108).step_by(7).map(|key| {
            let off = [0.0, 30.0, -45.0, 104.0][usize::from(key) % 4];
            let share = hertz(f64::from(key) + off / 100.0) / f64::from(own_rate);
            let frames = 30_000;
            // The loop holds a whole number of waves, as closely as it can.
            let waves = (15_000.0 * share).floor();
            let start = frames - (waves / share).round() as usize;
            let sound = sine(share, 0.5, frames);
            Recording {
                cents: off as f32,
                ..recording(
                    recorded::prepare(own_rate, sound, None, Some((start, frames))).unwrap(),
                    key,
                )
            }
        });
        let Use(list) = all(list) else { unreachable!() };
        let mut worst = 0.0_f64;
        for key in 21..=108 {
            let events = [(0, Use(list.clone())), (0, On(1, key, 127))];
            let heard = run(&mut ready(rate), 256, &events, 72_000).0;
            let off = cents(pitch_of(&heard[500..], rate), hertz(f64::from(key)));
            worst = worst.max(off.abs());
        }
        println!("at most {worst:.3} cents out of tune at {rate} Hz");
        assert!(worst < 3.0, "{worst}");
    }
}

/// The rest of a sound after a steady sine is taken away.
fn without_sine(sound: &[f32], share: f64) -> Vec<f64> {
    let angle = |i: usize| TAU * share * i as f64;
    let sum = |wave: fn(f64) -> f64| {
        let all = sound.iter().enumerate();
        let sum: f64 = all.map(|(i, s)| f64::from(*s) * wave(angle(i))).sum();
        2.0 * sum / sound.len() as f64
    };
    let (sines, cosines) = (sum(f64::sin), sum(f64::cos));
    let wave = |i| sines * angle(i).sin() + cosines * angle(i).cos();
    let all = sound.iter().enumerate();
    all.map(|(i, s)| f64::from(*s) - wave(i)).collect()
}

#[test]
fn a_long_note_held_for_30_seconds_never_jumps() {
    // Loops of even and odd lengths, and keys that read the whole sound and its smaller copy.
    for length in [24_000, 24_001, 12_345] {
        // It goes round a whole number of times.
        let share = (length / 110) as f64 / length as f64;
        let sound = sine(share, 1.0, 40_000);
        let sound = recorded::prepare(48_000, sound, None, Some((9_001, 9_001 + length)));
        let list = all([recording(sound.unwrap(), 48)]);
        for key in [41, 48, 53, 62] {
            let heard = hear(&[(0, list.clone()), (0, On(1, key, 127))], 30 * 48_000);
            let share = share * ((f64::from(key) - 48.0) / 12.0).exp2();
            let rest = without_sine(&heard[1_000..], share);
            let most = rest.iter().fold(0.0_f64, |most, s| most.max(s.abs()));
            let most = 20.0 * most.log10();
            println!("loop of {length}, key {key}: {most:.1} dB");
            assert!(most < -60.0, "{length}, key {key}: {most}");
        }
    }
}

#[test]
fn a_loop_whose_ends_differ_does_not_click() {
    // Half a wave too many, so without the blend it would jump to the other side.
    let share = 0.005;
    let length = 10_100;
    let sound = sine(share, 0.5, 20_000);
    let sound = recorded::prepare(48_000, sound, None, Some((5_000, 5_000 + length))).unwrap();
    for key in [41, 48, 60] {
        let speed = (f64::from(key - 48) / 12.0).exp2();
        let list = all([recording(sound.clone(), 48)]);
        let heard = hear(&[(0, list), (0, On(1, key as u8, 127))], 60_000);
        let sine = TAU * share * 0.5 * speed;
        let blend = 2.0 * 0.5 * speed / MS_10 as f64;
        let steps = heard.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        let step = f64::from(steps.fold(0.0, f32::max));
        assert!(step < 1.05 * (sine + blend), "{key}: {step}");
    }
}

#[test]
fn it_plays_the_recording_as_it_is() {
    let (left, right) = (noise(1, 5_000), noise(2, 5_000));
    for rate in [44_100, 48_000] {
        let sound = recorded::prepare(rate, left.clone(), Some(right.clone()), None).unwrap();
        let quiet = Recording {
            gain: 0.5,
            ..recording(sound, 60)
        };
        let events = [(0, all([quiet])), (37, On(1, 60, 127))];
        let heard = run(&mut ready(f64::from(rate)), 100, &events, 6_000);
        for (heard, sound) in [(heard.0, &left), (heard.1, &right)] {
            assert!(is_silent(&heard[..37]) && is_silent(&heard[5_200..]));
            for (heard, sample) in heard[37..].iter().zip(sound) {
                // 16 bits are this exact.
                assert!((heard - sample * 0.5).abs() < 2e-5, "{heard} {sample}");
            }
        }
    }
}

/// Which of these sounds a key plays. Each has its own level.
fn level_of(list: &Do, pitch: u8, velocity: u8) -> f32 {
    let heard = hear(&[(0, list.clone()), (0, On(1, pitch, velocity))], 2_000);
    heard[1_000] / hear_touch(velocity)
}

/// How loud a velocity is, next to the strongest.
fn hear_touch(velocity: u8) -> f32 {
    let list = all([recording(flat(0.5), 60)]);
    hear(&[(0, list), (0, On(1, 60, velocity))], 1_000)[500] / 0.5
}

#[test]
fn a_key_plays_the_nearest_recording() {
    let list =
        all([(40, 0.1), (44, 0.2), (49, 0.3)].map(|(key, level)| recording(flat(level), key)));
    for (key, level) in [
        (0, 0.1),
        (41, 0.1),
        // Equally near, so the higher one.
        (42, 0.2),
        (46, 0.2),
        (47, 0.3),
        (127, 0.3),
    ] {
        let found = level_of(&list, key, 127);
        assert!((found - level).abs() < 1e-3, "key {key}: {found}");
    }
}

#[test]
fn a_recording_only_plays_its_own_keys() {
    let part = |level, key, keys| Recording {
        keys,
        ..recording(flat(level), key)
    };
    // The nearest one may belong to another instrument.
    let list = all([part(0.1, 59, (30, 55)), part(0.2, 90, (56, 70))]);
    for (key, level) in [
        (29, 0.0),
        (30, 0.1),
        (55, 0.1),
        (56, 0.2),
        (70, 0.2),
        (71, 0.0),
    ] {
        let found = level_of(&list, key, 127);
        assert!((found - level).abs() < 1e-3, "key {key}: {found}");
    }
}

#[test]
fn a_soft_note_plays_a_soft_recording() {
    let soft = |level, key| Recording {
        soft: true,
        ..recording(flat(level), key)
    };
    // Soft ones are kept 8 dB quieter.
    let eight = 10_f32.powf(-8.0 / 20.0);
    let list = all([recording(flat(0.2), 60), soft(-0.2 * eight, 64)]);
    for (velocity, level) in [(1, -0.2), (78, -0.2), (79, 0.2), (127, 0.2)] {
        let found = level_of(&list, 60, velocity);
        assert!((found - level).abs() < 1e-3, "{velocity}: {found}");
    }
    // An instrument with one strength always uses that.
    for (list, level) in [
        (all([recording(flat(0.2), 60)]), 0.2),
        (all([soft(0.1 * eight, 60)]), 0.1),
    ] {
        for velocity in [1, 78, 79, 127] {
            let found = level_of(&list, 60, velocity);
            assert!((found - level).abs() < 1e-3, "{velocity}: {found}");
        }
    }
}

#[test]
fn the_volume_goes_up_smoothly_with_the_velocity() {
    let eight = 10_f32.powf(-8.0 / 20.0);
    // Real recordings are never exactly as loud as they should be.
    for off in [0.2, 1.0, 5.0] {
        let soft = Recording {
            soft: true,
            gain: off,
            ..recording(flat(0.5 * eight), 60)
        };
        goes_up_smoothly(&all([recording(flat(0.5), 60), soft]));
    }
    // With a silent one, there is nothing to go by.
    let soft = Recording {
        soft: true,
        ..recording(flat(0.0), 60)
    };
    let list = all([recording(flat(0.5), 60), soft]);
    assert!(is_silent(&hear(&[(0, list), (0, On(1, 60, 50))], 600)));
}

#[test]
fn a_soft_recording_far_away_is_not_stretched_to_the_key() {
    let soft = Recording {
        soft: true,
        ..recording(flat(-0.2), 41)
    };
    let list = all([recording(flat(0.2), 41), recording(flat(0.2), 60), soft]);
    for (key, is_soft) in [
        (41, true),
        (50, true),
        (53, true),
        (54, false),
        (100, false),
    ] {
        let heard = hear(&[(0, list.clone()), (0, On(1, key, 50))], 600)[500];
        assert_eq!(heard < 0.0, is_soft, "{key}: {heard}");
        assert!(heard.abs() > 0.01);
    }
}

fn goes_up_smoothly(list: &Do) {
    let levels: Vec<f32> = (1..=127)
        .map(|velocity| hear(&[(0, list.clone()), (0, On(1, 60, velocity))], 600)[500])
        .collect();
    for (i, pair) in levels.windows(2).enumerate() {
        let step = 20.0 * (pair[1] / pair[0]).log10();
        // The ticket allows 3 dB between 78 and 79.
        assert!(
            step > 0.0 && step < 0.3,
            "{} to {}: {step} dB",
            i + 1,
            i + 2
        );
    }
    assert!((levels[126] - 0.5).abs() < 1e-3);
    let silent = hear(&[(0, list.clone()), (0, On(1, 60, 0))], 600);
    assert!(is_silent(&silent));
}

#[test]
fn a_released_note_fades_and_then_ends() {
    let list = all([recording(flat(0.5), 60)]);
    for (release, samples) in [(5.0, 240), (350.0, 16_800), (1_000.0, 48_000)] {
        let events = [
            (0, list.clone()),
            (0, Set(RELEASE, release)),
            (0, On(1, 60, 127)),
            (5_000, Off(1)),
        ];
        let heard = hear(&events, 5_000 + samples + 1_000);
        assert!((heard[4_999] - 0.5).abs() < 1e-3);
        assert!(
            heard[4_990..]
                .windows(2)
                .all(|pair| pair[1] <= pair[0] + 1e-4)
        );
        assert!(heard[5_000 + samples - 5] > 0.0);
        assert!(is_silent(&heard[5_000 + samples..]), "{release} ms");
    }
}

#[test]
fn a_short_sound_plays_to_its_end_after_the_key_comes_up() {
    let bell = Recording {
        plays_on: true,
        ..recording(mono(vec![0.5; 20_000]), 60)
    };
    let events = [(0, all([bell])), (0, On(1, 60, 127)), (100, Off(1))];
    let heard = hear(&events, 21_000);
    assert!(heard[50..19_900].iter().all(|s| (s - 0.5).abs() < 1e-3));
    assert!(is_silent(&heard[20_100..]));
}

#[test]
fn a_sound_that_plays_on_ends_after_10_seconds() {
    // At the lowest key, a bell of half a minute would go on for minutes.
    let bell = Recording {
        plays_on: true,
        ..recording(mono(vec![0.5; 800_000]), 60)
    };
    let events = [(0, all([bell])), (0, On(1, 60, 127)), (100, Off(1))];
    let heard = hear(&events, 500_000);
    assert!((heard[100 + 9 * 48_000 - 10] - 0.5).abs() < 1e-3);
    assert!((heard[100 + 19 * 24_000] - 0.25).abs() < 1e-2);
    assert!(is_silent(&heard[100 + 480_000..]));
}

#[test]
fn a_held_piano_note_rings_out_by_itself() {
    let list = all([recording(mono(vec![0.5; 20_000]), 60)]);
    let heard = hear(&[(0, list), (0, On(1, 60, 127))], 30_000);
    assert!((heard[19_900] - 0.5).abs() < 1e-3 && is_silent(&heard[20_100..]));
}

#[test]
fn the_controls_do_what_they_say() {
    let list = all([recording(flat(0.5), 60)]);
    let hear = |id, value| {
        let events = [(0, list.clone()), (0, Set(id, value)), (0, On(1, 60, 127))];
        hear(&events, 60_000)
    };
    assert!(is_silent(&hear(VOLUME, -60.0)));
    assert!((hear(VOLUME, 6.0)[1_000] - 0.5 * 10_f32.powf(0.3)).abs() < 1e-3);
    let attack = hear(ATTACK, 1_000.0);
    for (at, share) in [(0, 0.0), (12_000, 0.25), (24_000, 0.5), (50_000, 1.0)] {
        assert!((attack[at] - 0.5 * share).abs() < 1e-3, "{at}");
    }
    // A gentle low-pass: a tone at its own setting loses 3 dB, and a low one loses nothing.
    let level = |share: f64, tone| {
        let list = all([recording(mono(sine(share, 0.5, 20_000)), 60)]);
        let events = [(0, list), (0, Set(TONE, tone)), (0, On(1, 60, 127))];
        peak(&self::hear(&events, 20_000)[5_000..15_000]) / 0.5
    };
    assert!((level(1_000.0 / 48_000.0, 20_000.0) - 1.0).abs() < 1e-3);
    assert!((level(1_000.0 / 48_000.0, 1_000.0) - 0.707).abs() < 0.05);
    assert!(level(100.0 / 48_000.0, 1_000.0) > 0.99);
    assert!(level(8_000.0 / 48_000.0, 1_000.0) < 0.2);
}

#[test]
fn turning_a_control_does_not_click() {
    let list = all([recording(flat(0.5), 60)]);
    let mut events = vec![(0, list), (0, On(1, 60, 127))];
    for i in 0..40 {
        let (id, value) = match i % 4 {
            0 => (VOLUME, -60.0),
            1 => (TONE, 200.0),
            2 => (VOLUME, 0.0),
            _ => (TONE, 20_000.0),
        };
        events.push((2_000 + i * 300, Set(id, value)));
    }
    let heard = hear(&events, 20_000);
    let steps = heard[100..].windows(2).map(|p| (p[1] - p[0]).abs());
    let step = steps.fold(0.0, f32::max);
    assert!(step < 0.02, "{step}");
}

#[test]
fn the_wheel_bends_by_two_semitones() {
    let share = 440.0 / 48_000.0;
    let list = all([recording(mono(sine(share, 0.5, 200_000)), 69)]);
    for (amount, semitones) in [(1.0, 2.0), (-1.0, -2.0), (0.5, 1.0), (0.0, 0.0)] {
        // Before the note, and while it plays.
        for at in [0, 3_000] {
            let mut events = vec![(0, list.clone()), (0, Bend(amount)), (0, On(1, 69, 127))];
            events[1].0 = at;
            events.sort_by_key(|(at, _)| *at);
            let heard = hear(&events, 60_000);
            let found = cents(pitch_of(&heard[20_000..], 48_000.0), 440.0);
            assert!((found - semitones * 100.0).abs() < 0.1, "{amount}: {found}");
        }
    }
}

#[test]
fn a_bend_that_needs_another_copy_does_not_click() {
    let list = all([recording(mono(sine(0.003, 0.5, 400_000)), 60)]);
    for key in [71, 72, 73] {
        let mut events = vec![(0, list.clone()), (0, On(1, key, 127))];
        for i in 0..40 {
            events.push((2_000 + i * 700, Bend([1.0, -1.0, 0.0][i % 3])));
        }
        let heard = hear(&events, 40_000);
        assert!(peak(&heard[1_000..]) < 0.501);
        // How sharply a sine curves goes with the square of its speed. A click is far sharper.
        let fastest = TAU * 0.003 * (f64::from(key - 60 + 2) / 12.0).exp2();
        let bends = heard[1_000..].windows(3);
        let bends = bends.map(|w| f64::from(w[0] - 2.0 * w[1] + w[2]).abs());
        let sharpest = bends.fold(0.0, f64::max);
        assert!(
            sharpest < 1.5 * 0.5 * fastest * fastest,
            "{key}: {sharpest}"
        );
    }
}

#[test]
fn a_note_moves_by_itself() {
    let share = 440.0 / 48_000.0;
    let list = all([recording(mono(sine(share, 0.25, 200_000)), 69)]);
    let heard = |control, to| {
        let events = [
            (0, list.clone()),
            (0, On(1, 69, 127)),
            (1_000, Slide(1, control, (0.0, to), 4_801.0)),
        ];
        hear(&events, 60_000)[10_000..].to_vec()
    };
    let found = cents(pitch_of(&heard(NoteControl::Pitch, 7.0), 48_000.0), 440.0);
    assert!((found - 700.0).abs() < 0.1, "{found}");
    assert!((peak(&heard(NoteControl::Loudness, 1.0)) - 0.5).abs() < 1e-3);
    assert!(is_silent(&heard(NoteControl::Loudness, -1.0)));
}

/// A steady tone of 1,000 Hz at its own key, and the same without a loop.
fn tone(loops: bool) -> Do {
    let sound = sine(1.0 / 48.0, 0.5, 48_000);
    let repeat = loops.then_some((24_000, 48_000));
    all([recording(
        recorded::prepare(48_000, sound, None, repeat).unwrap(),
        60,
    )])
}

/// How hard the whole keyboard is pressed, and how hard only key 1.
const PRESSES: [fn(f32) -> Do; 2] = [Pressure, |amount| {
    Slide(1, NoteControl::Pressure, (amount, amount), 0.0)
}];

#[test]
fn pressing_harder_gives_a_sound_that_goes_on_a_vibrato() {
    let note = [(0, tone(true)), (0, On(1, 60, 127))];
    let still = hear(&note, 40_000);
    for press in PRESSES {
        for (amount, most) in [(1.0, 50.0), (0.5, 25.0)] {
            let heard = hear(&[&note[..], &[(0, press(amount))]].concat(), 40_000);
            // It goes round once in 9,600 samples.
            for (middle, sign) in [(21_600, 1.0), (26_400, -1.0)] {
                let part = &heard[middle - 500..middle + 500];
                let found = cents(pitch_of(part, 48_000.0), 1_000.0);
                assert!((found - sign * most).abs() < 2.0, "{amount}: {found}");
            }
        }
        // Without any, it is exactly as it was.
        let none = [&note[..], &[(0, press(0.0)), (9_000, press(0.0))]].concat();
        assert!(hear(&none, 40_000) == still);
    }
}

#[test]
fn pressing_harder_leaves_a_struck_sound_alone() {
    let note = [(0, tone(false)), (0, On(1, 60, 127))];
    let still = hear(&note, 40_000);
    for press in PRESSES {
        let pressed = [&note[..], &[(500, press(1.0))]].concat();
        assert!(hear(&pressed, 40_000) == still);
    }
}

#[test]
fn a_pressed_key_leaves_the_other_notes_alone() {
    let others = [(0, tone(true)), (0, On(2, 64, 100))];
    let alone = hear(&others, 20_000);
    // The pressed note is silent, so that only the other is heard.
    let pressed = [
        (0, On(1, 60, 100)),
        (0, Slide(1, NoteControl::Loudness, (-1.0, -1.0), 0.0)),
        (0, PRESSES[1](1.0)),
    ];
    assert!(hear(&[&others[..], &pressed].concat(), 20_000) == alone);
}

#[test]
fn pressure_does_not_click_and_stays_while_a_note_fades() {
    // At the key of the recording itself, samples are copied until it is pressed. An octave
    // above, those of its smaller copy are.
    for key in [60, 62, 72, 84] {
        let note = [(0, tone(true)), (0, On(1, key, 127))];
        // Without a jump, the line through three samples bends no more than that of a pure tone.
        let sharpest = |heard: &[f32]| {
            let bends = heard[1_000..].windows(3);
            let bends = bends.map(|w| f64::from(w[0] - 2.0 * w[1] + w[2]).abs());
            bends.fold(0.0, f64::max)
        };
        let usual = sharpest(&hear(&note, 20_000));
        for press in PRESSES {
            let places = (2_000..20_000).step_by(701).enumerate();
            let presses = places.map(|(i, at)| (at, press([1.0, 0.0][i % 2])));
            let events: Vec<_> = note.iter().cloned().chain(presses).collect();
            let most = sharpest(&hear(&events, 20_000));
            assert!(most < usual * 1.15, "{most} {usual}");

            let fades = [(100, press(1.0)), (9_000, Off(1))];
            let fades = [&note[..], &[(0, Set(RELEASE, 2_000.0))], &fades].concat();
            let kept = hear(&fades, 20_000);
            let let_go = [&fades[..], &[(9_000, press(0.0))]].concat();
            assert!(hear(&let_go, 20_000) == kept);
        }
    }
}

/// What is removed above a recording's highest pitch goes up with the key, in steps of 1.5
/// semitones. A vibrato must not cross one, or each time the level would jump by about 1%.
#[test]
fn pressure_is_smooth_at_every_key() {
    let sound = recorded::prepare(
        48_000,
        sine(1.0 / 24.0, 0.5, 48_000),
        None,
        Some((24_000, 48_000)),
    );
    let sound = all([recording(sound.unwrap(), 60)]);
    // That of a tone this low is small, so that it shows even a small jump.
    let sharpest = |heard: &[f32]| {
        let bends = heard[1_000..].windows(5).map(|w| {
            let [a, b, c, d, e] = [w[0], w[1], w[2], w[3], w[4]].map(f64::from);
            (a - 4.0 * b + 6.0 * c - 4.0 * d + e).abs()
        });
        bends.fold(0.0, f64::max)
    };
    for key in 55..=76 {
        let note = [(0, sound.clone()), (0, On(1, key, 127))];
        let usual = sharpest(&hear(&note, 15_000));
        for press in PRESSES {
            let heard = hear(&[&note[..], &[(2_000, press(1.0))]].concat(), 15_000);
            let most = sharpest(&heard);
            assert!(most < usual * 1.25, "{key}: {most} {usual}");
        }
    }
}

#[test]
fn sixteen_notes_sound_at_once_and_an_old_one_fades_in_5_ms() {
    let list = all([recording(flat(0.01), 60)]);
    let mut events = vec![(0, list)];
    events.extend((0..20).map(|i| (100 * i as usize, On(i, 40 + i as u8, 127))));
    let heard = hear(&events, 6_000);
    assert!((heard[5_000] - 0.16).abs() < 1e-3, "{}", heard[5_000]);

    let old = all([recording(flat(0.5), 60)]);
    for to in [Cut, Use(None), all([recording(flat(0.2), 60)])] {
        let events = [(0, old.clone()), (0, On(1, 60, 127)), (1_000, to)];
        let heard = hear(&events, 3_000);
        for (i, sample) in heard.iter().enumerate().skip(900) {
            let share = match i {
                0..1_000 => 1.0,
                _ => (1.0 - (i - 1_000) as f32 / MS_5 as f32).max(0.0),
            };
            assert!((sample - 0.5 * share).abs() < 3e-3, "{i}: {sample}");
        }
    }
}

#[test]
fn notes_go_on_when_their_recordings_are_sent_again() {
    // This happens when another file of the instrument was found.
    let (one, two) = (recording(flat(0.5), 60), recording(flat(0.2), 90));
    let events = [
        (0, all([one.clone()])),
        (0, On(1, 60, 127)),
        (1_000, all([two, one])),
    ];
    let heard = hear(&events, 9_000);
    assert!(heard[500..].iter().all(|s| (s - 0.5).abs() < 1e-3));
}

#[test]
fn the_size_of_a_block_does_not_matter() {
    let prepare = |rate, seed, stereo: bool, repeat| {
        let other = stereo.then(|| noise(seed + 1, 9_000));
        recorded::prepare(rate, noise(seed, 9_000), other, repeat).unwrap()
    };
    let sounds = [
        prepare(44_100, 1, true, Some((700, 3_001))),
        prepare(48_000, 3, false, Some((8_000, 8_064))),
        prepare(48_000, 5, true, None),
    ];
    let lists: Vec<Do> = (0..3)
        .map(|first| {
            all((first..3).map(|i| Recording {
                soft: i == 1,
                plays_on: i == 2,
                cents: 12.5,
                ..recording(sounds[i].clone(), 40 + 9 * i as u8)
            }))
        })
        .collect();
    let mut random = Random(9);
    let mut events = vec![(0, lists[0].clone())];
    let mut at = 0;
    for i in 0..600 {
        at += random.below(120);
        let event = match random.below(16) {
            0..4 => On(i, 20 + random.below(80) as u8, random.below(128) as u8),
            4..6 => Off(i.saturating_sub(random.below(12) as u32)),
            6 => Set(VOLUME, random.below(12) as f32 - 6.0),
            7 => Set(TONE, 200.0 + 400.0 * random.below(50) as f32),
            8 => Set(RELEASE, 5.0 + random.below(100) as f32),
            9 => Set(ATTACK, random.below(20) as f32),
            10 => lists[random.below(3)].clone(),
            11 => Wheel(random.below(100) as f32 / 99.0),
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
    let expected = play(1_024);
    assert!(!is_silent(&expected.0));
    for block in [1, 7, 64] {
        assert!(play(block) == expected, "blocks of {block}");
    }
}

#[test]
fn it_is_silent_after_its_tail_and_after_a_reset() {
    let list = all([recording(flat(0.5), 60)]);
    let note = [(0, On(1, 60, 127)), (99, Off(1))];
    let start = [
        &[(0, list), (0, Set(RELEASE, 100.0)), (0, Set(TONE, 1_000.0))],
        &note[..],
    ]
    .concat();
    let mut device = ready(48_000.0);
    run(&mut device, 64, &start, 100);
    let Tail::Samples(tail) = device.tail() else {
        panic!("it must end")
    };
    assert!((4_700..9_000).contains(&tail), "{tail}");
    let after = run(&mut device, 64, &[], tail as usize + 100).0;
    assert!(after[1_000] > 0.05 && is_silent(&after[tail as usize..]));

    run(&mut device, 64, &note, 100);
    device.reset();
    assert!(is_silent(&run(&mut device, 64, &[], 1_000).0));
    // The recordings and the controls are still there.
    assert!(run(&mut device, 64, &note, 100).0[90] > 0.1);
}

#[test]
fn a_damaged_recording_is_refused_or_made_harmless() {
    let prepare = recorded::prepare;
    assert!(prepare(0, vec![0.5; 10], None, None).is_none());
    assert!(prepare(48_000, Vec::new(), None, None).is_none());
    assert!(prepare(48_000, vec![0.5; 10], Some(vec![0.5; 9]), None).is_none());
    // Loops that are empty, back to front, too short or outside count as none.
    for repeat in [
        (5, 5),
        (9_000, 100),
        (100, 120),
        (20_000, 30_000),
        (9_990, 20_000),
    ] {
        let sound = prepare(48_000, vec![0.5; 10_000], None, Some(repeat)).unwrap();
        let list = all([recording(sound, 60)]);
        let heard = hear(&[(0, list), (0, On(1, 60, 127))], 12_000);
        assert!(
            heard[9_900] > 0.4 && is_silent(&heard[10_100..]),
            "{repeat:?}"
        );
    }
    let mut odd = vec![0.5; 10_000];
    (odd[10], odd[20], odd[30]) = (f32::NAN, f32::INFINITY, -1e38);
    let list = all([recording(mono(odd), 60)]);
    let heard = hear(&[(0, list), (0, On(1, 60, 127))], 12_000);
    assert!(peak(&heard) < 1.0 && (heard[5_000] - 0.5).abs() < 1e-3);
}

#[test]
fn the_controls_are_permanent() {
    let descriptor = Recorded::new().descriptor();
    assert_eq!(descriptor.id, "freequency.recorded");
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|parameter| {
            let ParameterKind::Number { min, max, .. } = parameter.kind else {
                panic!("{} is not a number", parameter.name)
            };
            let name = parameter.name.as_ref();
            (parameter.id.0, name, min, parameter.default_value(), max)
        })
        .collect();
    let expected = [
        (1, "Volume", -60.0, 0.0, 6.0),
        (2, "Attack", 0.0, 0.0, 2_000.0),
        (3, "Release", 5.0, 350.0, 5_000.0),
        (4, "Tone", 200.0, 20_000.0, 20_000.0),
    ];
    assert_eq!(found, expected);
}

#[test]
fn an_instrument_takes_little_more_than_its_16_bit_samples() {
    let frames = 100_000;
    let sound = recorded::prepare(48_000, noise(1, frames), Some(noise(2, frames)), None);
    let bytes = sound.unwrap().bytes();
    assert!(bytes <= frames * 4 * 3 / 2 + 100, "{bytes}");
}
