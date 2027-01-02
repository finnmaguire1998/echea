//! The organ: what its sliders, dials and speaker do to the sound.

#[allow(dead_code)]
mod common;

use common::{RATE, Sound, db, prepare, run, set, size_of};
use fq_devices::organ::*;
use fq_engine::device::{Device, DeviceEvent, NoteKey, ParameterId, TimedEvent};

const SECOND: usize = 48_000;

fn on(frame: usize, key: u32, pitch: u8, velocity: u8) -> TimedEvent {
    let event = DeviceEvent::NoteOn {
        key: NoteKey(key),
        pitch,
        velocity,
    };
    TimedEvent { frame, event }
}

fn off(frame: usize, key: u32) -> TimedEvent {
    let event = DeviceEvent::NoteOff { key: NoteKey(key) };
    TimedEvent { frame, event }
}

fn wheel(frame: usize, amount: f32) -> TimedEvent {
    let event = DeviceEvent::Wheel { amount };
    TimedEvent { frame, event }
}

/// Only these sliders up, with no click, knock or speaker.
fn plain(up: &[(usize, f32)]) -> Vec<(ParameterId, f32)> {
    let mut values: Vec<_> = SLIDERS.iter().map(|id| (*id, 0.0)).collect();
    for (tone, value) in up {
        values[*tone].1 = *value;
    }
    values.extend([(CLICK, 0.0), (KNOCK, 0.0), (SPEAKER, SPEAKER_OFF)]);
    values
}

fn render(values: &[(ParameterId, f32)], events: &[TimedEvent], frames: usize) -> Sound {
    let mut organ = Organ::with_values(values);
    prepare(&mut organ, RATE, 256);
    let silence = (vec![0.0; frames], vec![0.0; frames]);
    run(&mut organ, &silence, events, &[256])
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
}

fn power(sound: &[f32]) -> f64 {
    let sum: f64 = sound.iter().map(|s| f64::from(*s).powi(2)).sum();
    (sum / sound.len() as f64).sqrt()
}

#[test]
fn each_slider_adds_its_own_tone() {
    // A at 440 Hz.
    let semitones = [-12, 0, 7, 12, 19, 24, 28, 31, 36];
    for (tone, semitones) in semitones.into_iter().enumerate() {
        let hertz = 440.0 * 2_f64.powf(f64::from(semitones) / 12.0);
        let sound = render(&plain(&[(tone, 100.0)]), &[on(0, 1, 69, 100)], 2 * SECOND);
        let steady = &sound.0[SECOND..];
        let size = size_of(steady, hertz, RATE);
        assert!((size - 0.032).abs() < 0.002, "{tone}: {size}");
        // It is a plain tone, so there is nothing else.
        assert!(
            (power(steady) * 2_f64.sqrt() - size).abs() < 0.001,
            "{tone}"
        );
    }
    assert_eq!(TONE_NAMES.map(|(_, semitones)| semitones), semitones);
}

#[test]
fn how_hard_a_key_is_hit_changes_nothing() {
    let all = plain(&[(1, 100.0), (3, 50.0)]);
    let soft = render(&all, &[on(0, 1, 60, 1)], 4_000);
    assert!(soft == render(&all, &[on(0, 1, 60, 127)], 4_000));
    assert!(peak(&soft.0) > 0.0);
    assert_eq!(peak(&render(&all, &[on(0, 1, 60, 0)], 4_000).0), 0.0);
}

#[test]
fn a_slider_moves_smoothly_while_a_chord_is_held() {
    let chord = [on(0, 1, 48, 100), on(0, 2, 52, 100), on(0, 3, 55, 100)];
    let mut events = chord.to_vec();
    events.push(set(20_000, SLIDERS[3], 100.0));
    events.push(set(30_000, SLIDERS[1], 0.0));
    let sound = render(&plain(&[(1, 100.0)]), &events, 40_000).0;
    // How far a sample can be from the line through its neighbours. A step or a click
    // would stand out far above what the tones themselves do.
    let bend = |sound: &[f32]| {
        let bends = sound.windows(3).map(|s| (s[2] - 2.0 * s[1] + s[0]).abs());
        bends.fold(0.0_f32, f32::max)
    };
    let held = bend(&sound[10_000..20_000]).max(bend(&sound[32_000..]));
    let moving = bend(&sound[19_000..32_000]);
    assert!(moving < 1.5 * held, "{moving} against {held}");
    // And it did move.
    assert!(power(&sound[25_000..30_000]) > 1.2 * power(&sound[10_000..20_000]));
}

#[test]
fn a_full_organ_with_16_keys_does_not_clip() {
    for speaker in [SPEAKER_OFF, SPEAKER_SLOW, SPEAKER_FAST] {
        let mut values: Vec<_> = SLIDERS.iter().map(|id| (*id, 100.0)).collect();
        values.extend([
            (CLICK, 100.0),
            (KNOCK, 100.0),
            (SPEAKER, speaker),
            (LEVEL, 0.0),
        ]);
        // Close together, octaves apart and spread out.
        for (low, apart) in [(48, 1), (36, 12), (36, 3), (24, 7)] {
            let keys = (0..16).map(|i| on(0, i, (low + apart * (i % 8) + i / 8) as u8, 127));
            let keys: Vec<_> = keys.collect();
            let sound = render(&values, &keys, SECOND);
            let most = peak(&sound.0).max(peak(&sound.1));
            assert!(most > 0.3 && most <= 1.0, "{speaker} {low} {apart}: {most}");
        }
    }
}

#[test]
fn a_17th_key_lets_the_oldest_go() {
    let values = plain(&[(1, 100.0)]);
    let events: Vec<_> = (0..17).map(|i| on(0, i, 48 + i as u8, 100)).collect();
    let sound = render(&values, &events, 2 * SECOND).0;
    let hertz = |pitch: f64| 440.0 * 2_f64.powf((pitch - 69.0) / 12.0);
    let steady = &sound[SECOND..];
    assert!(size_of(steady, hertz(48.0), RATE) < 0.002);
    assert!(size_of(steady, hertz(64.0), RATE) > 0.02);
}

#[test]
fn click_and_knock_change_only_the_start_of_a_note() {
    let base = plain(&[(1, 100.0)]);
    let start = [on(0, 1, 60, 100)];
    let plain = render(&base, &start, SECOND).0;
    for (dial, most_after) in [(CLICK, 2_000), (KNOCK, 20_000)] {
        let mut values = base.clone();
        values.push((dial, 100.0));
        let sound = render(&values, &start, SECOND).0;
        let added: Vec<_> = sound.iter().zip(&plain).map(|(a, b)| a - b).collect();
        assert!(peak(&added[..2_000]) > 0.02, "{dial:?}");
        assert!(peak(&added[most_after..]) < 1e-4, "{dial:?}");
        if dial == CLICK {
            // A tick of noise, and not only a quicker start: it changes far faster than the
            // tone does.
            let fast = added[..300].windows(2).map(|s| (s[1] - s[0]).abs());
            assert!(fast.fold(0.0, f32::max) > 0.03);
        }
    }
}

#[test]
fn a_released_key_stops_at_once_and_the_tail_is_true() {
    let values = plain(&[(1, 100.0)]);
    let events = [on(0, 1, 60, 100), off(4_800, 1)];
    let sound = render(&values, &events, 9_600).0;
    assert!(peak(&sound[..4_800]) > 0.02);
    assert_eq!(peak(&sound[4_800 + 240..]), 0.0);
}

/// How many times the left side of a high tone swells: the loudness of each 10 ms goes well
/// above its average, after having been well below it.
fn swells(sound: &[f32]) -> usize {
    let levels: Vec<_> = sound
        .as_chunks::<480>()
        .0
        .iter()
        .map(|c| power(c))
        .collect();
    let average = levels.iter().sum::<f64>() / levels.len() as f64;
    let (mut count, mut is_low) = (0, false);
    for level in levels {
        if level < 0.93 * average {
            is_low = true;
        } else if is_low && level > 1.07 * average {
            is_low = false;
            count += 1;
        }
    }
    count
}

fn speaker(speed: f32, events: &[TimedEvent], seconds: usize) -> Sound {
    let mut values = plain(&[(8, 100.0)]);
    values.push((SPEAKER, speed));
    let mut all = vec![on(0, 1, 69, 100)];
    all.extend_from_slice(events);
    render(&values, &all, seconds * SECOND)
}

#[test]
fn the_speaker_turns_slowly_or_fast_and_sounds_in_stereo() {
    let off = speaker(SPEAKER_OFF, &[], 11);
    assert!(off.0 == off.1);
    assert_eq!(swells(&off.0[SECOND..]), 0);
    // 0.8 and 6.7 turns a second, over 10 seconds.
    for (speed, turns) in [(SPEAKER_SLOW, 8), (SPEAKER_FAST, 67)] {
        let sound = speaker(speed, &[], 11);
        assert!(sound.0 != sound.1);
        let heard = swells(&sound.0[SECOND..]);
        assert!(heard.abs_diff(turns) <= 1, "{speed}: {heard}");
    }
}

#[test]
fn the_speaker_takes_a_while_to_speed_up_and_slow_down() {
    for (from, to, then) in [
        (SPEAKER_SLOW, SPEAKER_FAST, 33),
        (SPEAKER_FAST, SPEAKER_SLOW, 4),
    ] {
        let sound = speaker(from, &[set(SECOND, SPEAKER, to)], 8).0;
        // Well after the change, it turns at the new speed.
        let heard = swells(&sound[3 * SECOND..]);
        assert!(heard.abs_diff(then) <= 1, "{from} to {to}: {heard}");
        // Just after it, it is somewhere in between.
        let between = swells(&sound[SECOND..2 * SECOND]);
        assert!((2..=5).contains(&between), "{from} to {to}: {between}");
    }
}

#[test]
fn the_modulation_wheel_switches_the_speaker_unless_it_is_off() {
    let up = [wheel(0, 0.0), wheel(1_000, 1.0)];
    let slow = speaker(SPEAKER_SLOW, &up, 8).0;
    assert!(swells(&slow[3 * SECOND..]).abs_diff(33) <= 1);
    let back = [wheel(1_000, 1.0), wheel(2_000, 0.0)];
    let fast = speaker(SPEAKER_FAST, &back, 8).0;
    assert!(swells(&fast[3 * SECOND..]).abs_diff(4) <= 1);
    // A wheel at rest leaves the card's choice.
    let rest = speaker(SPEAKER_FAST, &[wheel(1_000, 0.0)], 2);
    assert!(rest == speaker(SPEAKER_FAST, &[], 2));
    let off = speaker(SPEAKER_OFF, &up, 2);
    assert!(off == speaker(SPEAKER_OFF, &[], 2));
}

#[test]
fn it_sounds_the_same_at_any_block_size_and_after_a_reset() {
    let events = [
        on(0, 1, 48, 100),
        on(100, 2, 55, 100),
        set(1_003, SPEAKER, SPEAKER_FAST),
        set(2_001, SLIDERS[4], 70.0),
        off(3_333, 1),
        wheel(4_000, 1.0),
        on(5_000, 3, 60, 100),
    ];
    let silence = (vec![0.0; 20_000], vec![0.0; 20_000]);
    let mut organ = Organ::new();
    prepare(&mut organ, RATE, 1_000);
    let first = run(&mut organ, &silence, &events, &[1_000]);
    for blocks in [&[1][..], &[64], &[0, 1, 7, 640, 33]] {
        let mut organ = Organ::new();
        prepare(&mut organ, RATE, 1_000);
        assert!(
            run(&mut organ, &silence, &events, blocks) == first,
            "{blocks:?}"
        );
    }
    organ.reset();
    // The change of speaker is what it was set to last, so set it back first.
    let mut again = vec![set(0, SPEAKER, SPEAKER_SLOW), set(0, SLIDERS[4], 0.0)];
    again.extend(events);
    assert!(run(&mut organ, &silence, &again, &[1_000]) == first);
}

#[test]
fn turning_controls_never_uses_the_heap() {
    // Playing is checked with every other instrument, in `safety.rs`.
    let mut organ = Organ::new();
    let ids: Vec<_> = organ.descriptor().parameters.iter().map(|p| p.id).collect();
    common::never_uses_the_heap(&mut organ, &ids);
}

#[test]
fn every_note_at_every_rate_stays_finite() {
    for rate in common::RATES {
        let mut organ = Organ::new();
        prepare(&mut organ, rate, 256);
        let silence = (vec![0.0; 4_096], vec![0.0; 4_096]);
        let events = [on(0, 1, 0, 100), on(0, 2, 127, 100)];
        let sound = run(&mut organ, &silence, &events, &[256]);
        assert!(peak(&sound.0) > 0.0 && peak(&sound.0) <= 1.0, "{rate}");
        assert!(db(f64::from(peak(&sound.0))).is_finite());
    }
}
