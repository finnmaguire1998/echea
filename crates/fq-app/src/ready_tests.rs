//! Listens to sounds that are worked out here, of known pitch and start.

use std::f64::consts::{PI, TAU};

use fq_devices::one_drum;
use fq_engine::{
    device::{
        Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ParameterKind, ProcessConfig,
        ProcessContext, TimedEvent, Transport,
    },
    plan::StereoMut,
};

use super::*;

const RATE: u32 = 48_000;

fn audio(samples: Vec<f32>) -> Audio {
    Audio {
        sample_rate: RATE,
        left: samples,
        right: None,
    }
}

/// Numbers from -1 to 1, the same every time.
fn noise(seed: u32) -> impl FnMut() -> f64 {
    let mut x = seed.max(1);
    move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        f64::from(x) / f64::from(u32::MAX) * 2.0 - 1.0
    }
}

fn hertz(key: f64) -> f64 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

/// A second of harmonics, from their sizes at a frequency and a time.
fn additive(key: f64, size: impl Fn(usize, f64, f64) -> f64, wobble: f64) -> Vec<f32> {
    let pitch = hertz(key);
    let count = ((12_000.0 / pitch) as usize).min(30);
    let mut turns = 0.0;
    (0..RATE)
        .map(|i| {
            let time = f64::from(i) / f64::from(RATE);
            let bend = (wobble * (TAU * 5.5 * time).sin() / 12.0).exp2();
            turns += pitch * bend / f64::from(RATE);
            let attack = (time / 0.01).min(1.0);
            let harmonics = (1..=count)
                .map(|n| size(n, n as f64 * pitch, time) * (TAU * n as f64 * turns).sin());
            (0.15 * attack * harmonics.sum::<f64>()) as f32
        })
        .collect()
}

/// A string that is plucked, by the method of Karplus and Strong.
fn plucked(key: f64) -> Vec<f32> {
    let period = f64::from(RATE) / hertz(key);
    // The average of two neighbours delays by half a sample, and the rest is taken between two.
    let delay = period - 0.5;
    let whole = delay as usize;
    let part = delay - delay.floor();
    let mut random = noise(7);
    let mut out: Vec<f64> = (0..=whole + 1).map(|_| random() * 0.4).collect();
    while out.len() < RATE as usize {
        let n = out.len();
        let at = |back: usize| out[n - back];
        let now = at(whole) * (1.0 - part) + at(whole + 1) * part;
        let last = at(whole + 1) * (1.0 - part) + at(whole + 2.min(n - whole)) * part;
        out.push(0.498 * (now + last));
    }
    out.into_iter().map(|s| s as f32).collect()
}

/// A voice that sings "ah", with vibrato.
fn sung(key: f64) -> Vec<f32> {
    let formant = |hertz: f64, centre: f64, width: f64| (-((hertz - centre) / width).powi(2)).exp();
    additive(
        key,
        move |n, hertz, _| {
            let mouth = formant(hertz, 700.0, 250.0) + 0.6 * formant(hertz, 1_200.0, 300.0);
            (0.25 + mouth) / n as f64
        },
        0.2,
    )
}

fn organ(key: f64) -> Vec<f32> {
    const BARS: [f64; 8] = [1.0, 0.7, 0.5, 0.4, 0.0, 0.3, 0.0, 0.2];
    additive(
        key,
        move |n, _, _| BARS.get(n - 1).copied().unwrap_or(0.0),
        0.0,
    )
}

fn bowed(key: f64) -> Vec<f32> {
    additive(key, |n, _, _| 1.0 / n as f64, 0.08)
}

/// An electric piano: a sine that another one bends, less and less.
fn electric_piano(key: f64) -> Vec<f32> {
    let pitch = hertz(key);
    (0..RATE)
        .map(|i| {
            let time = f64::from(i) / f64::from(RATE);
            let bend = 2.0 * (-3.0 * time).exp() * (TAU * pitch * time).sin();
            let fade = (time / 0.005).min(1.0) * (-1.5 * time).exp();
            (0.4 * fade * (TAU * pitch * time + bend).sin()) as f32
        })
        .collect()
}

fn flute(key: f64) -> Vec<f32> {
    let mut breath = noise(11);
    let tone = additive(
        key,
        |n, _, _| [1.0, 0.25, 0.08].get(n - 1).copied().unwrap_or(0.0),
        0.15,
    );
    tone.into_iter()
        .map(|sample| sample + (0.006 * breath()) as f32)
        .collect()
}

type Make = fn(f64) -> Vec<f32>;
const SOURCES: [(&str, Make); 6] = [
    ("plucked", plucked),
    ("sung", sung),
    ("organ", organ),
    ("bowed", bowed),
    ("electric piano", electric_piano),
    ("flute", flute),
];

#[test]
fn nearly_all_single_notes_get_their_key_and_no_note_a_wrong_one() {
    let keys = [36, 41, 45, 50, 55, 59, 64, 69, 76];
    let (mut right, mut left_alone, mut total) = (0, 0, 0);
    for (source, make) in SOURCES {
        for (place, key) in keys.into_iter().enumerate() {
            let off = [0.0, 0.22, -0.31][place % 3];
            let found = listen(&audio(make(f64::from(key) + off))).unwrap();
            total += 1;
            match found.note {
                Some((heard, cents)) => {
                    assert_eq!(heard, key, "{source} {key} {off} {cents}");
                    let out = f64::from(cents) - off * 100.0;
                    assert!(out.abs() < 12.0, "{source} {key} {off}: {cents}");
                    right += 1;
                }
                None => {
                    println!("left alone: {source} {key}");
                    left_alone += 1;
                }
            }
        }
    }
    println!("{right} right and {left_alone} left alone, of {total}");
    assert!(
        total >= 50 && right * 100 >= total * 95,
        "{right} of {total}"
    );
}

fn hit(device: &mut dyn Device, pitch: u8) -> Vec<f32> {
    hit_with(device, pitch, &[])
}

/// One hit of a drum of the app, for a second, with these dials turned.
fn hit_with(device: &mut dyn Device, pitch: u8, dials: &[(ParameterId, f32)]) -> Vec<f32> {
    let frames = RATE as usize;
    device.prepare(&ProcessConfig {
        sample_rate: f64::from(RATE),
        max_frames: frames,
    });
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    let on = DeviceEvent::NoteOn {
        key: NoteKey(1),
        pitch,
        velocity: 110,
    };
    let mut sent = EventBuffer::new(1);
    let turn = |&(id, value): &(ParameterId, f32)| TimedEvent {
        frame: 0,
        event: DeviceEvent::SetParameter { id, value },
    };
    let mut events: Vec<_> = dials.iter().map(turn).collect();
    events.push(TimedEvent {
        frame: 0,
        event: on,
    });
    device.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events: &[TimedEvent {
            frame: 0,
            event: on,
        }],
        sent: &mut sent,
        transport: Transport {
            playing: true,
            bpm: 120.0,
            position: 0.0,
        },
    });
    left
}

fn drum_hits() -> Vec<(String, Vec<f32>)> {
    let mut all = Vec::new();
    for (_, id) in one_drum::IDS {
        let mut drum = one_drum::OneDrum::with_id(id).unwrap();
        all.push((id.to_owned(), hit(&mut drum, 60)));
    }
    // Six more, each with all its dials three quarters of the way up. The drum kit's own
    // sounds would be the same six as above again.
    for (_, id) in one_drum::IDS.iter().take(6) {
        let mut drum = one_drum::OneDrum::with_id(id).unwrap();
        let dials = drum.descriptor().parameters.clone();
        let turned: Vec<_> = dials
            .iter()
            .filter_map(|dial| match dial.kind {
                ParameterKind::Number { min, max, .. } => Some((dial.id, min + 0.75 * (max - min))),
                _ => None,
            })
            .collect();
        all.push((format!("{id}, turned up"), hit_with(&mut drum, 60, &turned)));
    }
    // Two made from noise and a short thud, as many recorded hits sound.
    let mut random = noise(3);
    let shaped = |fall: f64, random: &mut dyn FnMut() -> f64| -> Vec<f32> {
        (0..RATE / 2)
            .map(|i| (0.5 * random() * (-fall * f64::from(i) / f64::from(RATE)).exp()) as f32)
            .collect()
    };
    all.push(("noise hit".into(), shaped(25.0, &mut random)));
    all.push(("long noise hit".into(), shaped(6.0, &mut random)));
    all
}

#[test]
fn no_drum_hit_is_given_a_pitch() {
    let hits = drum_hits();
    assert!(hits.len() >= 20, "{}", hits.len());
    let pitched: Vec<_> = hits
        .into_iter()
        .filter_map(|(name, samples)| {
            let note = listen(&audio(samples))?.note?;
            Some((name, note))
        })
        .collect();
    assert!(pitched.is_empty(), "{pitched:?}");
}

#[test]
fn a_chord_and_noise_are_given_no_pitch() {
    for chord in [[60, 64, 67], [57, 60, 64], [50, 57, 66]] {
        let notes = chord.map(|key| bowed(f64::from(key)));
        let samples = (0..RATE as usize)
            .map(|i| (notes[0][i] + notes[1][i] + notes[2][i]) / 3.0)
            .collect();
        let found = listen(&audio(samples)).unwrap();
        assert_eq!(found.note, None, "{chord:?}");
    }
    let mut random = noise(5);
    let samples = (0..RATE).map(|_| (0.3 * random()) as f32).collect();
    assert_eq!(listen(&audio(samples)).unwrap().note, None);
}

#[test]
fn the_start_is_within_5_ms_of_the_first_sound_and_never_after_it() {
    let five = RATE as usize / 200;
    let mut hiss = noise(9);
    for (name, make) in SOURCES {
        for lead in [0, 100, 4_800, 48_123] {
            for (level, rise, noisy) in [(1.0, 0.0, 0.0), (0.05, 0.08, 0.0), (1.0, 0.0, 0.0005)] {
                let sound = make(57.0);
                let first = sound.iter().position(|s| *s != 0.0).unwrap();
                let mut samples = vec![0.0; lead];
                samples.extend(sound.iter().enumerate().map(|(i, s)| {
                    // Some start softly.
                    let soft = if rise > 0.0 {
                        (PI / 2.0 * (i as f64 / (rise * f64::from(RATE))).min(1.0)).sin()
                    } else {
                        1.0
                    };
                    s * (level * soft) as f32
                }));
                samples.extend(vec![0.0; 24_000]);
                for sample in &mut samples {
                    *sample += (noisy * hiss()) as f32;
                }
                // The first sample that can be told from silence or hiss.
                let peak = highest(&samples);
                let heard = (lead + first..samples.len())
                    .find(|&i| samples[i].abs() > (peak * QUIET).max(noisy as f32 * 1.5))
                    .unwrap();
                let start = listen(&audio(samples)).unwrap().start as usize;
                let what = format!("{name}, {lead}, {level}, {rise}, {noisy}");
                assert!(start <= heard, "{what}: {start} after {heard}");
                assert!(heard - start <= five, "{what}: {start} long before {heard}");
            }
        }
    }
}

#[test]
fn silence_at_the_end_is_skipped_and_the_level_evened_out() {
    let mut samples = organ(60.0);
    samples.extend(vec![0.0; 96_000]);
    let found = listen(&audio(samples.clone())).unwrap();
    assert!((47_000..50_000).contains(&found.end), "{}", found.end);

    let loud: Vec<_> = samples.iter().map(|s| s * 2.0).collect();
    let quiet: Vec<_> = samples.iter().map(|s| s * 0.5).collect();
    let [middle, loud, quiet] =
        [samples.clone(), loud, quiet].map(|samples| listen(&audio(samples)).unwrap().volume_db);
    assert!((middle - loud - 6.0).abs() < 0.2, "{middle} {loud}");
    assert!((quiet - middle - 6.0).abs() < 0.2, "{middle} {quiet}");
    // Never by more than 12 dB, and never above full level.
    let faint = samples.iter().map(|s| s * 0.001).collect();
    assert_eq!(listen(&audio(faint)).unwrap().volume_db, 12.0);
    let mut spike = vec![0.0; 48_000];
    spike[100] = 1.0;
    spike[101..4_900].iter_mut().for_each(|s| *s = 0.01);
    assert_eq!(listen(&audio(spike)).unwrap().volume_db, 0.0);
}

#[test]
fn a_silent_file_is_left_as_it_is() {
    assert_eq!(listen(&audio(vec![0.0; 48_000])), None);
}
