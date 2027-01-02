//! Checks that Drive makes few false tones, stays about as loud, never clicks, and cannot harm
//! the audio thread.

mod common;

use common::{
    RATE, RATES, Random, Sound, check_safety, db, noise, prepare, run, set, sine, size_of,
};
use fq_devices::drive::{CLEAN_BASS, DRIVE, Drive, GROWL, ID, LEVEL, MIX, SHAPE, TONE};
use fq_devices::{drum_kit, synth};
use fq_dsp::eq::{Band, BandShape};
use fq_engine::device::{
    Curve, Device, DeviceEvent, DeviceKind, EventBuffer, NoteKey, ParameterId, ParameterKind,
    ProcessContext, Tail, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const SHAPES: [&str; 3] = ["Warm", "Strong", "Fuzz"];
const DRIVES: [f32; 11] = [
    0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0,
];

fn prepared(values: &[(ParameterId, f32)], rate: f64) -> Drive {
    let mut device = Drive::with_values(values);
    prepare(&mut device, rate, 256);
    device
}

/// What comes out once it has settled, and holds a tenth of a second.
fn settled(values: &[(ParameterId, f32)], wave: &dyn Fn(usize) -> f32, rate: f64) -> Vec<f32> {
    let start = rate as usize / 2;
    let wave: Vec<f32> = (0..start + rate as usize / 10).map(wave).collect();
    let out = run(
        &mut prepared(values, rate),
        &(wave.clone(), wave),
        &[],
        &[256],
    );
    assert_eq!(out.0, out.1);
    out.0[start..].to_vec()
}

/// How far everything that is not a whole multiple of this frequency is below it, all added
/// together, in dB. No single false tone can be louder than that.
fn false_tones(values: &[(ParameterId, f32)], hertz: f64, peak: f64, rate: f64) -> f64 {
    let turn = hertz / rate * std::f64::consts::TAU;
    let out = settled(values, &|i| (peak * (i as f64 * turn).sin()) as f32, rate);
    let mut left: Vec<f64> = out.iter().map(|s| f64::from(*s)).collect();
    let middle = left.iter().sum::<f64>() / left.len() as f64;
    left.iter_mut().for_each(|sample| *sample -= middle);
    let mut times = 1.0;
    while times * hertz < rate / 2.0 {
        let turn = turn * times;
        let (mut sin, mut cos) = (0.0, 0.0);
        for (i, sample) in left.iter().enumerate() {
            let (s, c) = (i as f64 * turn).sin_cos();
            sin += sample * s;
            cos += sample * c;
        }
        let half = left.len() as f64 / 2.0;
        for (i, sample) in left.iter_mut().enumerate() {
            let (s, c) = (i as f64 * turn).sin_cos();
            *sample -= (sin * s + cos * c) / half;
        }
        times += 1.0;
    }
    let power = left.iter().map(|sample| sample * sample).sum::<f64>() / left.len() as f64;
    db(size_of(&out, hertz, rate)) - db((2.0 * power).sqrt())
}

/// −12 dBFS.
const PEAK: f64 = 0.251_188_643;

fn check_false_tones(hertz: f64, rate: f64, drives: &[f32]) {
    for (shape, name) in SHAPES.iter().enumerate() {
        let all = drives.iter().map(|drive| {
            let values = [(SHAPE, shape as f32), (DRIVE, *drive)];
            false_tones(&values, hertz, PEAK, rate)
        });
        let worst = all.fold(f64::INFINITY, f64::min);
        println!("{hertz} Hz at {rate}, {name}: false tones {worst:.1} dB down");
        assert!(worst >= 60.0, "{hertz} Hz at {rate}, {name}: {worst}");
    }
}

/// At 48 kHz, the false tones of 1 kHz are multiples of 1 kHz too, so this says little. The
/// tests after the next one have other numbers, where they have nowhere to hide.
#[test]
fn false_tones_of_1_khz_are_at_least_60_db_down() {
    check_false_tones(1_000.0, 48_000.0, &DRIVES);
}

#[test]
fn false_tones_of_5_khz_are_at_least_60_db_down() {
    check_false_tones(5_000.0, 48_000.0, &DRIVES);
}

#[test]
fn false_tones_that_cannot_hide_are_at_least_60_db_down() {
    check_false_tones(1_010.0, 48_000.0, &DRIVES);
}

/// The hardest Drive makes the most.
#[test]
fn false_tones_are_at_least_60_db_down_at_other_rates() {
    for rate in [44_100.0, 96_000.0, 192_000.0] {
        check_false_tones(4_990.0, rate, &[50.0, 100.0]);
    }
}

fn play(device: &mut dyn Device, frames: usize, events: &[TimedEvent]) -> Sound {
    prepare(device, RATE, frames);
    let mut out = (vec![0.0; frames], vec![0.0; frames]);
    device.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut out.0,
            right: &mut out.1,
        },
        events,
        sent: &mut EventBuffer::new(events.len()),
        transport: Transport {
            playing: true,
            bpm: 120.0,
            position: 0.0,
        },
    });
    out
}

fn on(frame: usize, pitch: u8, velocity: u8) -> TimedEvent {
    let key = NoteKey(frame as u32 * 128 + u32::from(pitch));
    TimedEvent {
        frame,
        event: DeviceEvent::NoteOn {
            key,
            pitch,
            velocity,
        },
    }
}

/// Two bars of kick, snare and hats at 120 beats a minute, from the app's own drum kit.
fn drum_loop() -> Sound {
    let eighth = RATE as usize / 4;
    let mut events = Vec::new();
    for step in 0..16 {
        let frame = step * eighth;
        match step % 8 {
            0 | 3 | 5 => events.push(on(frame, 36, 110)),
            2 | 6 => events.push(on(frame, 38, 105)),
            _ => {}
        }
        events.push(on(frame, 42, if step % 2 == 0 { 90 } else { 65 }));
    }
    play(&mut drum_kit::DrumKit::new(), 16 * eighth, &events)
}

/// Four notes held for four seconds, on the app's own synth.
fn held_chord() -> Sound {
    let events = [48, 55, 60, 64].map(|pitch| on(0, pitch, 90));
    play(&mut synth::Synth::new(), 4 * RATE as usize, &events)
}

/// How loud it is to the ear, in dB, as broadcasters measure it but without leaving out the
/// quiet parts.
fn loudness(sound: &Sound) -> f64 {
    let mut shelf = Band::new(RATE as f32, BandShape::HighShelf);
    shelf.set(1_500.0, 0.707, 4.0);
    let mut cut = Band::new(RATE as f32, BandShape::LowCut);
    cut.set(38.0, 0.5, 0.0);
    let mut power = 0.0;
    for (left, right) in sound.0.iter().zip(&sound.1) {
        let out = cut.process(shelf.process([f64::from(*left), f64::from(*right)]));
        power += out[0] * out[0] + out[1] * out[1];
    }
    10.0 * (power / sound.0.len() as f64).log10() - 0.7
}

/// How much louder each Drive makes it.
fn louder(sound: &Sound, shape: usize, clean_bass: f32) -> [f64; 11] {
    let before = loudness(sound);
    DRIVES.map(|drive| {
        let values = [
            (SHAPE, shape as f32),
            (DRIVE, drive),
            (CLEAN_BASS, clean_bass),
        ];
        loudness(&run(&mut prepared(&values, RATE), sound, &[], &[256])) - before
    })
}

/// Otherwise the loudest Drive would always sound the best.
#[test]
fn drive_hardly_changes_the_loudness() {
    for (what, sound) in [("drums", drum_loop()), ("chord", held_chord())] {
        for (shape, name) in SHAPES.iter().enumerate() {
            for clean_bass in [0.0, 1.0] {
                let all = louder(&sound, shape, clean_bass);
                let least = all.into_iter().fold(f64::INFINITY, f64::min);
                let most = all.into_iter().fold(f64::NEG_INFINITY, f64::max);
                let change = most - least;
                println!("{what}, {name}, clean bass {clean_bass}: {change:.2} dB {all:.1?}");
                assert!(change < 3.0, "{what}, {name}: {all:.1?}");
            }
        }
    }
}

#[test]
#[ignore = "prints what `evens_out` should change by"]
fn work_out_what_evens_out_the_loudness() {
    let (drums, chord) = (drum_loop(), held_chord());
    for sound in [&drums, &chord] {
        let peak = sound.0.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
        println!(
            "loudness {:.1}, peak {:.1} dB",
            loudness(sound),
            db(peak.into())
        );
    }
    for (shape, name) in SHAPES.iter().enumerate() {
        let (drums, chord) = (louder(&drums, shape, 0.0), louder(&chord, shape, 0.0));
        println!("{name}: drums {drums:.1?}\n  chord {chord:.1?}");
        let change: Vec<f64> = (drums.iter().zip(chord))
            .map(|(a, b)| -(a + b) / 2.0)
            .collect();
        println!("  add {change:.1?}");
    }
}

#[test]
fn without_any_mix_the_sound_is_unchanged_and_in_time() {
    let sound = (noise(20_000, 1), noise(20_000, 2));
    for rate in RATES {
        let values = [(SHAPE, 2.0), (DRIVE, 100.0), (CLEAN_BASS, 1.0), (MIX, 0.0)];
        let mut device = prepared(&values, rate);
        let late = device.latency_samples() as usize;
        let out = run(&mut device, &sound, &[], &[256]);
        for (out, sound) in [(&out.0, &sound.0), (&out.1, &sound.1)] {
            assert!(out[..late].iter().all(|sample| *sample == 0.0));
            assert_eq!(out[late..], sound[..sound.len() - late], "at {rate}");
        }
    }
}

/// So that Mix and Keep bass clean do not make the sound hollow.
#[test]
fn the_driven_sound_is_as_late_as_it_says() {
    for (rate, expected) in RATES.into_iter().zip([137, 143, 215, 357]) {
        for hertz in [1_000.0, 10_000.0] {
            // So quiet that no shape bends it.
            let wave: Vec<f32> = sine(40_000, hertz, rate)
                .iter()
                .map(|s| s / 5_000.0)
                .collect();
            let mut device = prepared(&[(SHAPE, 1.0), (DRIVE, 0.0)], rate);
            let late = device.latency_samples() as usize;
            assert_eq!(late, expected, "at {rate}");
            assert_eq!(device.tail(), Tail::Samples((rate / 4.0) as u64));
            let out = run(&mut device, &(wave.clone(), wave.clone()), &[], &[256]).0;
            let (out, wave) = (&out[30_000..], &wave[30_000 - late..40_000 - late]);
            let sum = |a: &[f32], b: &[f32]| -> f64 {
                a.iter().zip(b).map(|(a, b)| f64::from(a * b)).sum()
            };
            let louder = sum(out, wave) / sum(wave, wave);
            let rest: Vec<_> = (out.iter().zip(wave))
                .map(|(out, wave)| out - wave * louder as f32)
                .collect();
            let rest = db((sum(&rest, &rest) / sum(out, out)).sqrt());
            // A tenth of a sample would leave -18 dB at 10 kHz.
            assert!(rest < -40.0, "{hertz} Hz at {rate}: {rest}");
        }
    }
}

#[test]
fn blocks_of_any_size_sound_the_same() {
    let sound = (noise(20_000, 1), noise(20_000, 2));
    for shape in 0..3 {
        let values = [(SHAPE, shape as f32), (DRIVE, 80.0), (CLEAN_BASS, 1.0)];
        let render = |block| {
            let mut device = Drive::with_values(&values);
            prepare(&mut device, RATE, block);
            run(&mut device, &sound, &[set(5_000, DRIVE, 20.0)], &[block])
        };
        let expected = render(1_000);
        for block in [1, 7, 64] {
            assert!(render(block) == expected, "{block}");
        }
    }
}

/// How loud this multiple of a steady sine is, compared with the sine, in dB.
fn harmonic(values: &[(ParameterId, f32)], hertz: f64, times: f64) -> f64 {
    let turn = hertz / RATE * std::f64::consts::TAU;
    let out = settled(values, &|i| (0.25 * (i as f64 * turn).sin()) as f32, RATE);
    db(size_of(&out, times * hertz, RATE) / size_of(&out, hertz, RATE))
}

#[test]
fn each_shape_has_its_own_character() {
    // Warm adds the octave above, and Strong only odd multiples.
    let at = |shape, drive, times| harmonic(&[(SHAPE, shape), (DRIVE, drive)], 400.0, times);
    for drive in [30.0, 60.0, 100.0] {
        assert!(at(0.0, drive, 2.0) > -30.0, "{}", at(0.0, drive, 2.0));
        assert!(at(1.0, drive, 2.0) < -100.0, "{}", at(1.0, drive, 2.0));
        assert!(at(1.0, drive, 3.0) > -40.0, "{}", at(1.0, drive, 3.0));
    }
    // Fuzz reaches the highest.
    let [warm, strong, fuzz] = [0.0, 1.0, 2.0].map(|shape| at(shape, 50.0, 11.0));
    assert!(
        fuzz > strong + 6.0 && strong > warm + 6.0,
        "{warm} {strong} {fuzz}"
    );
    // More Drive adds more.
    for (shape, times) in [(0.0, 5.0), (1.0, 5.0), (2.0, 9.0)] {
        let all = [0.0, 30.0, 60.0, 100.0].map(|drive| at(shape, drive, times));
        assert!(all.is_sorted(), "{shape}: {all:?}");
    }
}

#[test]
fn only_clean_bass_goes_round_the_drive() {
    for (shape, name) in SHAPES.iter().enumerate().skip(1) {
        for drive in [30.0, 60.0, 100.0] {
            // How loud the first tone is that the drive adds.
            let [off, on] = [0.0, 1.0].map(|clean_bass| {
                let values = [
                    (SHAPE, shape as f32),
                    (DRIVE, drive),
                    (CLEAN_BASS, clean_bass),
                ];
                [50.0, 300.0, 500.0, 1_000.0].map(|hertz| harmonic(&values, hertz, 3.0))
            });
            println!(
                "{name} at {drive}%, from 50, 300, 500 and 1,000 Hz: {off:.1?}, with clean bass {on:.1?}"
            );
            assert!(on[0] < off[0] - 20.0, "{name} at {drive}%: {off:?} {on:?}");
            // An octave above the limit, most of it is still driven.
            for (i, most) in [(1, 10.0), (2, 3.0), (3, 1.5)] {
                assert!(
                    (off[i] - on[i]).abs() < most,
                    "{name} at {drive}%: {off:?} {on:?}"
                );
            }
        }
    }
}

/// A quiet sine, which every shape leaves as it is.
fn level_at(values: &[(ParameterId, f32)], hertz: f64) -> f64 {
    let turn = hertz / RATE * std::f64::consts::TAU;
    let out = settled(
        values,
        &|i| (0.000_1 * (i as f64 * turn).sin()) as f32,
        RATE,
    );
    db(size_of(&out, hertz, RATE) / 0.000_1)
}

#[test]
fn tone_and_level_do_what_they_say() {
    for (tone, high) in [(-100.0, -15.0), (100.0, 15.0)] {
        let change = |hertz| level_at(&[(TONE, tone)], hertz) - level_at(&[], hertz);
        assert!(
            (change(16_000.0) - high).abs() < 1.5,
            "{}",
            change(16_000.0)
        );
        assert!(change(100.0).abs() < 1.0, "{}", change(100.0));
        // Only the driven sound.
        let none = level_at(&[(TONE, tone), (MIX, 0.0)], 16_000.0);
        assert!(none.abs() < 0.001, "{none}");
    }
    let quieter = level_at(&[(LEVEL, -9.0)], 1_000.0) - level_at(&[], 1_000.0);
    assert!((quieter + 9.0).abs() < 0.01, "{quieter}");
}

/// Songs store these, so they can never change.
#[test]
fn the_controls_are_permanent() {
    let descriptor = Drive::new().descriptor();
    assert_eq!((&*descriptor.id, ID), ("freequency.drive", ID));
    assert_eq!(
        (&*descriptor.name, descriptor.kind),
        ("Drive", DeviceKind::Effect)
    );
    let found: Vec<_> = (descriptor.parameters.iter())
        .map(|p| {
            assert!(p.group == "Drive" && p.help.is_some());
            let limits = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
            let unit = match &p.kind {
                ParameterKind::Number { unit, curve, .. } => {
                    assert_eq!(*curve, Curve::Linear);
                    unit.to_string()
                }
                ParameterKind::Choice { names, .. } => names.join(" "),
                ParameterKind::Switch { .. } => "switch".into(),
            };
            (p.id.0, p.name.to_string(), unit, limits, p.default_value())
        })
        .collect();
    let expected = [
        (1, "Shape", "Warm Strong Fuzz", [0.0, 2.0], 0.0),
        (2, "Drive", "%", [0.0, 100.0], 30.0),
        (3, "Tone", "%", [-100.0, 100.0], 0.0),
        (7, "Growl", "%", [0.0, 100.0], 0.0),
        (4, "Keep bass clean", "switch", [0.0, 1.0], 0.0),
        (5, "Mix", "%", [0.0, 100.0], 100.0),
        (6, "Level", "dB", [-24.0, 24.0], 0.0),
    ]
    .map(|(id, name, unit, limits, start)| (id, name.into(), unit.into(), limits, start));
    assert_eq!(found, expected);
}

/// A click is a sudden step, which holds far higher tones than this low note and everything
/// that the drive adds to it.
#[test]
fn nothing_clicks() {
    let rate = RATE as usize;
    let change = rate / 2;
    // The change comes at the top of the wave, where a jump is biggest.
    let wave: Vec<f32> = sine(rate, 60.0, RATE);
    let wave: Vec<f32> = wave.iter().skip(200).copied().collect();
    let sound = (wave.clone(), wave);
    // The highest that is left above 8 kHz.
    let sharpest = |part: &[f32]| {
        let mut cuts = [0; 4].map(|_| {
            let mut cut = Band::new(RATE as f32, BandShape::LowCut);
            cut.set(8_000.0, 0.707, 0.0);
            cut
        });
        let mut most = 0.0_f64;
        for (i, sample) in part.iter().enumerate() {
            let mut sides = [f64::from(*sample); 2];
            for cut in &mut cuts {
                sides = cut.process(sides);
            }
            // The start is a step of its own.
            if i > 2_000 {
                most = most.max(sides[0].abs());
            }
        }
        most
    };
    for (shape, name) in SHAPES.iter().enumerate() {
        for (id, low, high) in [
            (SHAPE, 0.0, 2.0),
            (SHAPE, 1.0, 2.0),
            (DRIVE, 0.0, 100.0),
            (TONE, -100.0, 100.0),
            (CLEAN_BASS, 0.0, 1.0),
            (MIX, 0.0, 100.0),
            (LEVEL, -24.0, 24.0),
            (GROWL, 0.0, 100.0),
        ] {
            for (from, to) in [(low, high), (high, low)] {
                let values = [(SHAPE, shape as f32), (DRIVE, 60.0), (id, from)];
                let mut device = prepared(&values, RATE);
                let out = run(&mut device, &sound, &[set(change, id, to)], &[256]).0;
                let before = sharpest(&out[change - 8_000..change]);
                let after = sharpest(&out[change + 4_000..change + 12_000]);
                let moving = sharpest(&out[change - 4_000..change + 4_000]);
                // 60 dB below full level, or a little more than the drive itself adds.
                let limit = (1.5 * before.max(after)).max(0.001);
                assert!(
                    moving <= limit,
                    "{name}, {id:?} from {from} to {to}: {moving} is over {limit}"
                );
            }
        }
    }
}

#[test]
fn it_is_safe() {
    check_safety(|| Box::new(Drive::new()), 0.25);
    check_safety(
        || {
            Box::new(Drive::with_values(&[
                (SHAPE, 2.0),
                (DRIVE, 100.0),
                (CLEAN_BASS, 1.0),
            ]))
        },
        0.25,
    );
    check_safety(|| Box::new(Drive::with_values(&[(GROWL, 100.0)])), 0.5);
}

/// What these came out as before Drive had Growl. Songs from then must still sound the same.
#[test]
fn without_growl_it_sounds_as_it_did_before() {
    let before = [
        [
            0.364_942_52,
            -0.453_629_52,
            0.184_094_44,
            -0.251_899_72,
            -0.651_854_4,
        ],
        [
            0.191_414_48,
            -0.165_219_81,
            0.095_041_54,
            -0.174_810_16,
            -0.287_094_18,
        ],
        [
            0.039_281_24,
            -0.075_591_885,
            0.028_442_62,
            -0.070_642_73,
            -0.101_927_936,
        ],
    ];
    let sound = (noise(6_000, 3), noise(6_000, 4));
    for (shape, before) in before.into_iter().enumerate() {
        let values = [(SHAPE, shape as f32), (DRIVE, 70.0), (TONE, 40.0)];
        let out = run(&mut prepared(&values, RATE), &sound, &[], &[256]).0;
        for (i, before) in before.into_iter().enumerate() {
            let now: f32 = out[1_000 + 999 * i];
            // Other processors may round the last digits of the settings otherwise.
            assert!(
                (now - before).abs() < 1e-6,
                "{}: {now} {before}",
                SHAPES[shape]
            );
        }
    }
}

/// The frequency that is loudest between these, to about a tenth of a
/// percent.
fn loudest_from(sound: &[f32], from: f64, to: f64, rate: f64) -> f64 {
    let size = |hertz| size_of(sound, hertz, rate);
    let (mut best, mut step) = (from, 1.01);
    let mut hertz = from;
    while hertz < to {
        if size(hertz) > size(best) {
            best = hertz;
        }
        hertz *= step;
    }
    while step > 1.0005 {
        step = 1.0 + (step - 1.0) / 2.0;
        for hertz in [best / step, best * step] {
            if size(hertz) > size(best) {
                best = hertz;
            }
        }
    }
    best
}

/// What is left of the growl just after a short burst of noise stops.
fn ringing(values: &[(ParameterId, f32)], rate: f64) -> Vec<f32> {
    let burst = rate as usize / 10;
    let mut wave: Vec<f32> = (0..rate as usize / 2)
        // The same wave at every rate.
        .map(|i| {
            let at = i as f64 / rate * std::f64::consts::TAU;
            (0.3 * (at * 110.0).sin() + 0.2 * (at * 1_730.0).sin()) as f32
        })
        .collect();
    wave[burst..].fill(0.0);
    let mut device = prepared(values, rate);
    let start = burst + device.latency_samples() as usize + rate as usize / 100;
    let out = run(&mut device, &(wave.clone(), wave), &[], &[256]).0;
    out[start..start + rate as usize / 20].to_vec()
}

#[test]
fn growl_rings_at_the_same_pitch_at_every_rate() {
    for (shape, name) in SHAPES.iter().enumerate() {
        for (tone, hertz) in [(-100.0, 295.0), (0.0, 700.0), (100.0, 1_660.0)] {
            let values = [(SHAPE, shape as f32), (GROWL, 100.0), (TONE, tone)];
            let found =
                RATES.map(|rate| loudest_from(&ringing(&values, rate), 150.0, 3_000.0, rate));
            println!("{}, Tone {tone}: {found:.1?} Hz, {hertz} wanted", name);
            let (least, most) = (
                found.into_iter().fold(f64::INFINITY, f64::min),
                found.into_iter().fold(0.0, f64::max),
            );
            assert!(most / least < 1.02, "{found:?}");
            assert!((least / hertz).ln().abs() < 0.15, "{found:?}");
        }
    }
}

/// A low saw, as a bass plays it.
fn bass_note(size: f32, frames: usize) -> Sound {
    let wave: Vec<f32> = (0..frames)
        .map(|i| size * ((i as f64 * 55.0 / RATE).fract() * 2.0 - 1.0) as f32)
        .collect();
    (wave.clone(), wave)
}

/// How loud the sound around where it rings is, next to all of it, in dB.
fn growling(values: &[(ParameterId, f32)], sound: &Sound) -> f64 {
    let out = run(&mut prepared(values, RATE), sound, &[], &[256]).0;
    let start = out.len() - RATE as usize;
    let all = out[start..]
        .iter()
        .map(|s| f64::from(*s).powi(2))
        .sum::<f64>()
        / RATE;
    let near = |hertz: f64| size_of(&out[start..], hertz, RATE).powi(2) / 2.0;
    let near = (11..=15)
        .map(|times| near(55.0 * f64::from(times)))
        .sum::<f64>();
    10.0 * (near / all).log10()
}

#[test]
fn more_growl_growls_more_at_any_loudness_and_drive() {
    for (shape, name) in SHAPES.iter().enumerate() {
        for drive in [30.0, 80.0] {
            for size in [0.05, 0.4] {
                let sound = bass_note(size, 2 * RATE as usize);
                let all = [0.0, 25.0, 50.0, 100.0].map(|growl| {
                    let values = [(SHAPE, shape as f32), (DRIVE, drive), (GROWL, growl)];
                    growling(&values, &sound)
                });
                println!("{name} at {drive}%, sound of {size}: {all:.1?} dB");
                assert!(all[1] > all[0] + 1.0, "{name} at {drive}%, {size}: {all:?}");
                assert!(all[3] > all[0] + 5.0, "{name} at {drive}%, {size}: {all:?}");
            }
        }
    }
}

/// How much of a growling sound is well above where it rings, in dB. Tone moves the pitch, which
/// the test of the pitch checks.
#[test]
fn more_drive_makes_the_growl_harsher() {
    let sound = bass_note(0.4, 2 * RATE as usize);
    for (shape, name) in SHAPES.iter().enumerate() {
        let all = [0.0, 30.0, 100.0].map(|drive| {
            let values = [(SHAPE, shape as f32), (DRIVE, drive), (GROWL, 100.0)];
            let out = run(&mut prepared(&values, RATE), &sound, &[], &[256]).0;
            let mut above = Band::new(RATE as f32, BandShape::LowCut);
            above.set(2_500.0, 0.707, 0.0);
            let (mut high, mut all) = (0.0, 0.0);
            for sample in &out[RATE as usize..] {
                let sample = f64::from(*sample);
                high += above.process([sample; 2])[0].powi(2);
                all += sample * sample;
            }
            10.0 * (high / all).log10()
        });
        println!("{name}: {all:.1?} dB");
        assert!(all[2] > all[0] + 2.0, "{name}: {all:?}");
    }
}

/// The tail says so too, so the song is not cut off before.
#[test]
fn the_growl_dies_within_half_a_second() {
    let stop = RATE as usize / 2;
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        for (shape, name) in SHAPES.iter().enumerate() {
            for (drive, tone, size) in [
                (0.0, -100.0, 1.0),
                (30.0, 0.0, 0.5),
                (100.0, 100.0, 1.0),
                (100.0, 0.0, 30.0),
            ] {
                let mut sound = bass_note(size, stop + rate as usize);
                sound.0[stop..].fill(0.0);
                sound.1[stop..].fill(0.0);
                let values = [
                    (SHAPE, shape as f32),
                    (DRIVE, drive),
                    (TONE, tone),
                    (GROWL, 100.0),
                ];
                let mut device = prepared(&values, rate);
                assert_eq!(device.tail(), Tail::Samples((rate / 2.0) as u64));
                let out = run(&mut device, &sound, &[], &[256]).0;
                let peak = |part: &[f32]| part.iter().fold(0.0_f32, |most, s| most.max(s.abs()));
                let end = stop + (rate / 2.0) as usize;
                let left = db((peak(&out[end..]) / peak(&out[..stop])).into());
                println!("{name} at {rate}, {drive}% {tone}% {size}: {left:.1} dB");
                assert!(
                    left < -60.0,
                    "{name} at {rate}, {drive}% {tone}% {size}: {left}"
                );
            }
        }
    }
}

/// What sounds as loud as can be: every sample is at the top or the bottom.
fn loudest(random: &mut Random, frames: usize) -> Sound {
    let mut side = || {
        let half = [1, 7, 40, 55, 300, 2_000][random.below(6)];
        let mut now = 1.0;
        (0..frames)
            .map(|i| {
                if half == 1 {
                    now = if random.below(2) == 0 { 1.0 } else { -1.0 };
                } else if i % half == 0 {
                    now = -now;
                }
                now
            })
            .collect()
    };
    (side(), side())
}

#[test]
fn ten_thousand_growls_never_reach_full_level() {
    const THREADS: u32 = 4;
    let most = std::thread::scope(|scope| {
        let all = [0, 1, 2, 3].map(|thread: u32| {
            scope.spawn(move || {
                let mut random = Random(71 + thread);
                let parameters = Drive::new().descriptor().parameters.clone();
                let rate = RATES[thread as usize];
                let mut most = 0.0_f32;
                for n in 0..10_000 / THREADS {
                    let values: Vec<_> = (parameters.iter())
                        .map(|p| {
                            let [low, high] =
                                [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
                            // Often at an end, where it is the fiercest.
                            let place = match random.below(4) {
                                0 => 1.0,
                                1 if p.id != GROWL => 0.0,
                                _ => random.part(),
                            };
                            (p.id, low + (high - low) * place)
                        })
                        .map(|(id, value)| (id, if id == GROWL { value.max(0.01) } else { value }))
                        .collect();
                    let sound = loudest(&mut random, 1_500);
                    let out = run(&mut prepared(&values, rate), &sound, &[], &[256]);
                    for sample in out.0.iter().chain(&out.1) {
                        assert!(sample.is_finite() && sample.abs() < 1.0, "{n}: {values:?}");
                        most = most.max(sample.abs());
                    }
                }
                most
            })
        });
        all.map(|thread| thread.join().unwrap())
    });
    println!("the loudest sample of each thread: {most:?}");
}

/// Changes while it plays must be as safe as settings that stay.
#[test]
fn a_moving_growl_stays_below_full_level() {
    let mut random = Random(81);
    let parameters = Drive::new().descriptor().parameters.clone();
    let frames = 20 * RATE as usize;
    let sound = loudest(&mut random, frames);
    let (mut events, mut frame) = (Vec::new(), 1);
    while frame < frames {
        let p = &parameters[random.below(parameters.len())];
        let [low, high] = [f32::MIN, f32::MAX].map(|value| p.limit(value).unwrap());
        let low = if p.id == GROWL { 1.0 } else { low };
        events.push(set(frame, p.id, low + (high - low) * random.part()));
        frame += random.below(1_000);
    }
    let out = run(
        &mut prepared(&[(GROWL, 50.0)], RATE),
        &sound,
        &events,
        &[256],
    );
    assert!(out.0.iter().chain(&out.1).all(|sample| sample.abs() < 1.0));
}

/// Some speakers run this slowly, where the growl rings close to the highest tone there is.
#[test]
fn growl_stays_safe_at_low_rates() {
    for rate in [8_000.0, 11_025.0, 16_000.0, 22_050.0] {
        for shape in 0..3 {
            let values = [(SHAPE, shape as f32), (DRIVE, 100.0), (GROWL, 100.0)];
            let sound = bass_note(1.0, 60_000);
            let events: Vec<_> = (0..=50)
                .map(|i| set(1_000 * i, TONE, 4.0 * i as f32 - 100.0))
                .collect();
            let mut device = prepared(&values, rate);
            let out = run(&mut device, &sound, &events, &[256]);
            assert!(
                out.0.iter().all(|sample| sample.abs() < 1.0),
                "shape {shape} at {rate}"
            );
            let silence = (vec![0.0; rate as usize], vec![0.0; rate as usize]);
            let out = run(&mut device, &silence, &[], &[256]).0;
            let end = &out[rate as usize * 9 / 10..];
            assert!(
                end.iter().all(|sample| sample.abs() < 0.001),
                "shape {shape} at {rate} never ends"
            );
        }
    }
}
