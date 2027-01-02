//! The electric piano: pitch, touch, the six dials, many held notes and the audio thread.

// Only some of what the effects share.
#[allow(dead_code)]
mod common;

use std::f64::consts::TAU;

use fq_devices::electric_piano::{
    BELL, ElectricPiano, GROWL, ID, LENGTH, LEVEL, NOTES, RELEASE, TREMBLE,
};
use fq_devices::presets;
use fq_engine::device::{
    Device, DeviceEvent, DeviceKind, EventBuffer, NoteControl, NoteKey, ParameterId, ParameterKind,
    ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

use common::{RATES, Random, Sound, db, prepare, set, size_of};

const RATE: f64 = 48_000.0;

fn ready(rate: f64) -> ElectricPiano {
    let mut piano = ElectricPiano::new();
    prepare(&mut piano, rate, 2_048);
    piano
}

fn event(frame: usize, event: DeviceEvent) -> TimedEvent {
    TimedEvent { frame, event }
}

fn on(frame: usize, key: u32, pitch: u8, velocity: u8) -> TimedEvent {
    let key = NoteKey(key);
    event(
        frame,
        DeviceEvent::NoteOn {
            key,
            pitch,
            velocity,
        },
    )
}

fn off(frame: usize, key: u32) -> TimedEvent {
    event(frame, DeviceEvent::NoteOff { key: NoteKey(key) })
}

/// Renders `frames`, in blocks of these sizes over and over. Events are in the order of their
/// frames.
fn render(
    piano: &mut ElectricPiano,
    events: &[TimedEvent],
    frames: usize,
    blocks: &[usize],
) -> Sound {
    let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
    let mut sent = EventBuffer::new(1);
    let (mut start, mut sizes, mut waiting) = (0, blocks.iter().cycle(), events);
    while start < frames {
        let end = (start + sizes.next().unwrap()).min(frames);
        let now = waiting.iter().take_while(|event| event.frame < end).count();
        let (now, later) = waiting.split_at(now);
        waiting = later;
        let now: Vec<_> = now
            .iter()
            .map(|e| TimedEvent {
                frame: e.frame - start,
                ..*e
            })
            .collect();
        piano.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut left[start..end],
                right: &mut right[start..end],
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
    (left, right)
}

/// The left side of one held note.
fn note(settings: &[(ParameterId, f32)], pitch: u8, velocity: u8, frames: usize) -> Vec<f32> {
    let mut events: Vec<_> = settings.iter().map(|(id, v)| set(0, *id, *v)).collect();
    events.push(on(0, 1, pitch, velocity));
    render(&mut ready(RATE), &events, frames, &[256]).0
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |most, s| most.max(s.abs()))
}

fn rms(sound: &[f32]) -> f64 {
    let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
    (sum / sound.len() as f64).sqrt()
}

fn hertz(pitch: u8) -> f64 {
    440.0 * ((f64::from(pitch) - 69.0) / 12.0).exp2()
}

/// The phase of this frequency, in the window that starts at `start`.
fn phase(sound: &[f32], frequency: f64, start: usize, length: usize) -> (f64, f64) {
    let turn = frequency / RATE * TAU;
    let (mut sin, mut cos) = (0.0, 0.0);
    for (i, sample) in sound.iter().enumerate().skip(start).take(length) {
        // A smooth window keeps other tones out.
        let share = (i - start) as f64 / length as f64;
        let window = 0.5 - 0.5 * (TAU * share).cos();
        let value = f64::from(*sample) * window;
        sin += value * (i as f64 * turn).sin();
        cos += value * (i as f64 * turn).cos();
    }
    (cos.atan2(sin), sin.hypot(cos) * 4.0 / length as f64)
}

/// How far the fundamental is from where it belongs, in cents.
fn cents_out(sound: &[f32], frequency: f64) -> f64 {
    let (first, second, length) = (4_800, 28_800, 19_200);
    let (before, size) = phase(sound, frequency, first, length);
    let (after, _) = phase(sound, frequency, second, length);
    assert!(size > 0.01, "nothing at {frequency} Hz: {size}");
    let turned =
        (after - before + 3.0 * std::f64::consts::PI).rem_euclid(TAU) - std::f64::consts::PI;
    let found = frequency + turned / TAU / ((second - first) as f64 / RATE);
    1_200.0 * (found / frequency).log2()
}

#[test]
fn every_key_of_a_piano_is_in_tune() {
    let mut worst: f64 = 0.0;
    for pitch in 21..=108 {
        let sound = note(&[], pitch, 100, 48_000);
        let cents = cents_out(&sound, hertz(pitch));
        worst = worst.max(cents.abs());
        assert!(cents.abs() < 2.0, "note {pitch}: {cents} cents");
    }
    println!("furthest from its pitch: {worst:.4} cents");
}

/// The frequency where the sound's energy sits, as a number of times the note's own. It is the
/// frequency of the sine that moves as fast, for its size, as the sound does.
fn brightness(sound: &[f32], frequency: f64) -> f64 {
    let moves: Vec<f32> = sound.windows(2).map(|w| w[1] - w[0]).collect();
    let share = rms(&moves) / rms(sound) / 2.0;
    share.min(1.0).asin() * RATE / std::f64::consts::PI / frequency
}

#[test]
fn a_hard_note_is_brighter_than_a_soft_one_and_not_only_louder() {
    for preset in presets::PIANOS {
        for pitch in [36, 48, 60, 72] {
            let frames = 14_400;
            let soft = note(preset.values, pitch, 30, frames);
            let hard = note(preset.values, pitch, 120, frames);
            let [low, high] = [&soft, &hard].map(|s| brightness(s, hertz(pitch)));
            println!(
                "{} note {pitch}: soft {low:.2}, hard {high:.2}, {:.1} dB louder",
                preset.name,
                db(rms(&hard) / rms(&soft))
            );
            assert!(high > 1.25 * low, "{} {pitch}: {low} {high}", preset.name);
        }
    }
}

#[test]
fn harder_notes_are_louder_and_a_velocity_of_0_is_silent() {
    let levels = [1, 40, 80, 127].map(|v| rms(&note(&[], 60, v, 9_600)));
    assert!(levels.windows(2).all(|w| w[0] < w[1]), "{levels:?}");
    assert_eq!(peak(&note(&[], 60, 0, 4_800)), 0.0);
}

#[test]
fn the_controls_are_the_six_dials() {
    let descriptor = ElectricPiano::new().descriptor();
    assert_eq!(descriptor.id, ID);
    assert_eq!(ID, "freequency.electric-piano");
    assert_eq!(descriptor.name, "Electric piano");
    assert_eq!(descriptor.kind, DeviceKind::Instrument);
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            let (unit, min, max, default) = match &p.kind {
                ParameterKind::Number {
                    unit,
                    min,
                    max,
                    default,
                    ..
                } => (unit.to_string(), *min, *max, *default),
                other => panic!("{other:?}"),
            };
            assert!(p.main && p.help.is_some(), "{}", p.name);
            (p.id.0, p.name.to_string(), unit, min, max, default)
        })
        .collect();
    let row = |id, name: &str, unit: &str, min, max, default| {
        (id, name.to_string(), unit.to_string(), min, max, default)
    };
    // Saved songs depend on all of this.
    assert_eq!(
        found,
        [
            row(1, "Bell", "%", 0.0, 100.0, 50.0),
            row(2, "Growl", "%", 0.0, 100.0, 30.0),
            row(3, "Length", "s", 0.3, 20.0, 7.0),
            row(4, "Release", "ms", 20.0, 3_000.0, 250.0),
            row(5, "Tremble", "%", 0.0, 100.0, 0.0),
            row(6, "Level", "dB", -36.0, 12.0, 0.0),
        ]
    );
}

#[test]
fn bell_brightens_the_start_and_growl_the_hard_notes() {
    let bright =
        |id, value, velocity| brightness(&note(&[(id, value)], 48, velocity, 4_800), hertz(48));
    assert!(bright(BELL, 100.0, 40) > 1.3 * bright(BELL, 0.0, 40));
    assert!(bright(GROWL, 100.0, 120) > 1.3 * bright(GROWL, 0.0, 120));
    // A soft note barely growls.
    assert!(bright(GROWL, 100.0, 20) < 1.15 * bright(GROWL, 0.0, 20));
}

#[test]
fn the_bell_dies_long_before_the_note() {
    let sound = note(&[(BELL, 100.0), (GROWL, 0.0)], 60, 60, 96_000);
    let bell = |from: usize| {
        let part = &sound[from..from + 4_800];
        size_of(part, 6.3 * hertz(60), RATE) / size_of(part, hertz(60), RATE)
    };
    assert!(bell(0) > 5.0 * bell(86_400), "{} {}", bell(0), bell(86_400));
}

#[test]
fn length_sets_how_long_a_held_note_rings() {
    let left = |seconds| {
        let sound = note(&[(LENGTH, seconds)], 60, 100, 96_000);
        db(rms(&sound[91_200..]) / rms(&sound[..4_800]))
    };
    let [short, long] = [1.0, 15.0].map(left);
    println!("after 2 s: {short:.1} dB and {long:.1} dB");
    assert!(short < -60.0 && long > -20.0, "{short} {long}");
}

#[test]
fn release_sets_how_quickly_a_note_stops() {
    let left = |ms| {
        let events = [set(0, RELEASE, ms), on(0, 1, 60, 100), off(9_600, 1)];
        let sound = render(&mut ready(RATE), &events, 48_000, &[256]).0;
        db(rms(&sound[19_200..24_000]) / rms(&sound[4_800..9_600]))
    };
    let [quick, slow] = [20.0, 2_000.0].map(left);
    assert!(quick < -80.0 && slow > -20.0, "{quick} {slow}");
}

#[test]
fn tremble_moves_the_sound_from_side_to_side() {
    let sides = |amount| {
        let events = [set(0, TREMBLE, amount), on(0, 1, 60, 100)];
        render(&mut ready(RATE), &events, 48_000, &[256])
    };
    let still = sides(0.0);
    assert_eq!(still.0, still.1);
    let (left, right) = sides(100.0);
    let (mut most, mut least): (f64, f64) = (0.0, f64::MAX);
    for (l, r) in left.chunks(1_200).zip(right.chunks(1_200)).take(20) {
        let ratio = rms(l) / rms(r);
        (most, least) = (most.max(ratio), least.min(ratio));
    }
    assert!(most > 2.0 && least < 0.5, "{most} {least}");
}

#[test]
fn level_sets_how_loud_it_is() {
    let level = |value| rms(&note(&[(LEVEL, value)], 60, 100, 9_600));
    assert!((db(level(6.0) / level(0.0)) - 6.0).abs() < 0.1);
    assert!((db(level(-12.0) / level(0.0)) + 12.0).abs() < 0.1);
}

#[test]
fn the_ready_made_sounds_are_four_and_differ() {
    let pianos: Vec<_> = presets::PIANOS.iter().map(|p| (p.id.0, p.name)).collect();
    assert_eq!(
        pianos,
        [
            (301, "Quiet Lantern"),
            (302, "Silver Spoon"),
            (303, "Rusty Hinge"),
            (304, "Wind-up Duck"),
        ]
    );
    assert!(presets::PIANOS[0].values.is_empty());
    assert_eq!(presets::of(ID).len(), 4);
    let descriptor = ElectricPiano::new().descriptor();
    let mut sounds = Vec::new();
    for preset in presets::PIANOS {
        assert!(preset.category == presets::Category::Keys);
        for (id, value) in preset.values {
            let mut all = descriptor.parameters.iter();
            let control = all.find(|p| p.id == *id).unwrap();
            assert_eq!(control.limit(*value), Some(*value), "{}", preset.name);
            assert_ne!(control.default_value(), *value, "{}", preset.name);
        }
        let sound = note(preset.values, 60, 100, 9_600);
        assert!(!sounds.contains(&sound), "{}", preset.name);
        sounds.push(sound);
    }
}

/// Keys that are struck and let go at once, as the pedal holds them: no note off.
fn chord(notes: usize) -> Vec<TimedEvent> {
    (0..notes)
        .map(|i| on(0, i as u32, 36 + i as u8, 100))
        .collect()
}

#[test]
fn thirty_two_notes_sound_at_once() {
    assert_eq!(NOTES, 32);
    let settings = [set(0, BELL, 0.0), set(0, GROWL, 0.0)];
    let mut events = settings.to_vec();
    events.extend((0..32).map(|i| on(0, i, 36 + 2 * i as u8, 100)));
    let full = render(&mut ready(RATE), &events, 24_000, &[256]).0;
    // Every one is there.
    for i in 0..32 {
        let size = size_of(&full[4_800..], hertz(36 + 2 * i), RATE);
        assert!(size > 0.01, "note {i}: {size}");
    }
}

#[test]
fn a_note_that_makes_way_fades_and_does_not_click() {
    let settings = [set(0, BELL, 0.0), set(0, GROWL, 0.0)];
    // The first is the lowest and the softest of 32, so it is the one that makes way.
    let mut events = settings.to_vec();
    events.push(on(0, 0, 36, 100));
    events.extend((1..32).map(|i| on(0, i, 36 + i as u8, 127)));
    // It goes where its own wave is furthest from the middle, which a sudden stop would show.
    let mut alone = settings.to_vec();
    alone.push(on(0, 0, 36, 100));
    let alone = render(&mut ready(RATE), &alone, 14_400, &[256]).0;
    let at = (12_000..13_000)
        .max_by(|a, b| alone[*a].abs().total_cmp(&alone[*b].abs()))
        .unwrap();
    assert!(alone[at].abs() > 0.05, "{}", alone[at]);

    let full = render(&mut ready(RATE), &events, 14_400, &[256]).0;
    // The 33rd is too soft to hear, so that all that changes is the note that goes.
    events.push(on(at, 32, 84, 1));
    let more = render(&mut ready(RATE), &events, 14_400, &[256]).0;
    assert_eq!(more[..at], full[..at]);
    let change: Vec<f32> = more.iter().zip(&full).map(|(a, b)| a - b).collect();
    assert!(peak(&change) > 0.05, "no note made way");
    let jumps = change.windows(2).map(|w| (w[1] - w[0]).abs());
    let most = jumps.fold(0.0, f32::max);
    assert!(most < 0.005, "a jump of {most}");
}

#[test]
fn two_renders_are_identical_at_any_block_size() {
    let mut random = Random(7);
    let mut events = Vec::new();
    let mut frame = 0;
    for key in 0..200 {
        let pitch = 21 + random.below(88) as u8;
        events.push(on(frame, key, pitch, 1 + random.below(127) as u8));
        let id = ParameterId(1 + random.below(6) as u32);
        events.push(set(frame, id, random.part() * 100.0));
        let bend = random.part() * 2.0 - 1.0;
        events.push(event(frame, DeviceEvent::Bend { amount: bend }));
        if random.below(2) == 0 {
            events.push(off(frame, key.saturating_sub(random.below(40) as u32)));
        }
        frame += random.below(700);
    }
    let play = |blocks: &[usize]| render(&mut ready(RATE), &events, frame + 4_800, blocks);
    let first = play(&[256]);
    assert!(first == play(&[256]));
    for blocks in [&[1][..], &[7, 64, 2_048], &[1_000]] {
        assert!(first == play(blocks), "{blocks:?}");
    }
}

#[test]
fn the_pitch_wheel_and_a_note_of_its_own_bend_it() {
    let events = [
        event(0, DeviceEvent::Bend { amount: 1.0 }),
        on(0, 1, 69, 100),
    ];
    let sound = render(&mut ready(RATE), &events, 48_000, &[256]).0;
    assert!(cents_out(&sound, hertz(71)).abs() < 2.0);

    let slide = DeviceEvent::MoveNote {
        key: NoteKey(1),
        control: NoteControl::Pitch,
        from: -3.0,
        to: -3.0,
        samples: 0.0,
    };
    let events = [on(0, 1, 69, 100), event(0, slide)];
    let sound = render(&mut ready(RATE), &events, 48_000, &[256]).0;
    assert!(cents_out(&sound, hertz(66)).abs() < 2.0);
}

#[test]
fn a_cut_ends_every_note_within_5_ms() {
    let mut events = chord(20);
    events.push(event(4_800, DeviceEvent::Cut));
    let sound = render(&mut ready(RATE), &events, 24_000, &[256]).0;
    assert!(peak(&sound[..4_800]) > 0.1);
    assert!(peak(&sound[4_800 + 4_800..]) < 1e-4);
}

#[test]
fn it_is_silent_after_its_tail_and_after_a_reset() {
    let mut piano = ready(RATE);
    let events = [on(0, 1, 60, 127), off(4_800, 1)];
    render(&mut piano, &events, 4_801, &[256]);
    let Tail::Samples(tail) = piano.tail() else {
        panic!("the tail ends");
    };
    assert!(tail > 0 && tail < 96_000, "{tail}");
    render(&mut piano, &[], tail as usize, &[256]);
    assert_eq!(peak(&render(&mut piano, &[], 4_800, &[256]).0), 0.0);

    render(&mut piano, &[on(0, 2, 60, 127)], 4_800, &[256]);
    piano.reset();
    assert_eq!(peak(&render(&mut piano, &[], 4_800, &[256]).0), 0.0);
}

#[test]
fn it_does_not_use_the_heap_and_stays_within_bounds() {
    for rate in RATES {
        let mut piano = ready(rate);
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        let mut sent = EventBuffer::new(1);
        let mut random = Random(11);
        let mut events = Vec::with_capacity(16);
        let calls = common::heap_calls(|| {
            for block in 0..400 {
                events.clear();
                for i in 0..3 {
                    let key = block * 3 + i;
                    let pitch = random.below(128) as u8;
                    events.push(on(0, key, pitch, 127));
                }
                let id = ParameterId(1 + random.below(6) as u32);
                let value = [f32::NAN, -1e30, 1e30, 100.0, 0.0][random.below(5)];
                events.push(set(5, id, value));
                let amount = [f32::NAN, -9.0, 9.0][random.below(3)];
                events.push(event(9, DeviceEvent::Bend { amount }));
                piano.process(ProcessContext {
                    inputs: &[],
                    output: StereoMut {
                        left: &mut left,
                        right: &mut right,
                    },
                    events: &events,
                    sent: &mut sent,
                    transport: Transport {
                        playing: true,
                        bpm: 120.0,
                        position: 0.0,
                    },
                });
                // 32 notes, each at most about a fifth of full, and Level can add 12 dB.
                assert!(left.iter().all(|s| s.is_finite() && s.abs() < 64.0));
            }
        });
        assert_eq!(calls, 0, "{rate}");
    }
}

#[test]
fn a_note_that_slides_far_past_hearing_stays_within_bounds() {
    for (pitch, semitones) in [(103, 47.23), (108, 48.0), (127, 48.0)] {
        let slide = DeviceEvent::MoveNote {
            key: NoteKey(1),
            control: NoteControl::Pitch,
            from: 0.0,
            to: semitones,
            samples: 4_800.0,
        };
        let events = [on(0, 1, pitch, 127), event(0, slide)];
        let sound = render(&mut ready(RATE), &events, 9_600, &[256]).0;
        assert!(peak(&sound) < 2.0, "{pitch}: {}", peak(&sound));
    }
}
