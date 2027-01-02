//! Checks that the synth, the sampler and recorded instruments follow the song's tuning, that
//! it does nothing at 440 Hz, and that moving it while a note sounds does not click.

// Each test file uses some of what the tests share.
#[allow(dead_code)]
mod common;

use common::{RATE, Sound, prepare};
use fq_devices::controls::{VOLUME_SUSTAIN, WAVE_1, WAVE_2_ON};
use fq_devices::{recorded, sampler, synth};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessContext, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::{Level, Recording, Recordings, Sample, SoundData};

/// How far 442 Hz is above 440 Hz.
fn semitones(hertz: f64) -> f32 {
    (12.0 * (hertz / 440.0).log2()) as f32
}

/// A sine of 440 Hz, long enough for any test here.
fn a440() -> Vec<f32> {
    (0..192_000)
        .map(|i| (0.5 * (i as f64 * 440.0 / RATE * std::f64::consts::TAU).sin()) as f32)
        .collect()
}

fn instruments() -> Vec<(&'static str, Box<dyn Device>)> {
    // One plain wave that holds, so that its frequency can be measured.
    let values = [(WAVE_1, 0.0), (WAVE_2_ON, 0.0), (VOLUME_SUSTAIN, 100.0)];
    let mut synth = synth::Synth::with_values(&values);
    prepare(&mut synth, RATE, 512);
    let mut sampler = sampler::Sampler::new();
    prepare(&mut sampler, RATE, 512);
    // Its sound is the A that the test plays.
    set(&mut sampler, ParameterId(6), 69.0);
    let level = Level {
        left: a440().into_boxed_slice(),
        right: None,
    };
    let data = SoundData::new(RATE as u32, vec![level]).unwrap();
    let end = data.frames();
    sampler.set_sample(Some(Sample {
        data,
        start: 0,
        end,
        loop_start: 0,
        loop_end: end,
    }));
    let mut instrument = recorded::Recorded::new();
    prepare(&mut instrument, RATE, 512);
    let sound = recorded::prepare(RATE as u32, a440(), None, None).unwrap();
    let recording = Recording {
        sound,
        key: 69,
        keys: (0, 127),
        soft: false,
        cents: 0.0,
        gain: 1.0,
        plays_on: false,
    };
    instrument.set_recordings(Some(Recordings::new(vec![recording])));
    vec![
        (synth::ID, Box::new(synth)),
        (sampler::ID, Box::new(sampler)),
        (recorded::ID, Box::new(instrument)),
    ]
}

fn set(device: &mut dyn Device, id: ParameterId, value: f32) {
    let event = DeviceEvent::SetParameter { id, value };
    let mut sent = EventBuffer::new(1);
    device.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut [],
            right: &mut [],
        },
        events: &[TimedEvent { frame: 0, event }],
        sent: &mut sent,
        transport: Transport {
            playing: true,
            bpm: 120.0,
            position: 0.0,
        },
    });
}

/// A note on the A above middle C, with the tuning set before it, and then again at
/// `change`.
fn play(device: &mut dyn Device, first: f32, change: Option<(usize, f32)>) -> Sound {
    const FRAMES: usize = 96_000;
    let mut out = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
    let mut sent = EventBuffer::new(1);
    device.set_tuning(first);
    let on = TimedEvent {
        frame: 0,
        event: DeviceEvent::NoteOn {
            key: NoteKey(1),
            pitch: 69,
            velocity: 100,
        },
    };
    for start in (0..FRAMES).step_by(256) {
        if let Some((at, to)) = change
            && at == start
        {
            device.set_tuning(to);
        }
        let events: &[TimedEvent] = if start == 0 { &[on] } else { &[] };
        device.process(ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut out.0[start..start + 256],
                right: &mut out.1[start..start + 256],
            },
            events,
            sent: &mut sent,
            transport: Transport {
                playing: true,
                bpm: 120.0,
                position: 0.0,
            },
        });
    }
    out
}

fn hertz(sound: &[f32]) -> f64 {
    let crossings: Vec<f64> = sound
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] < 0.0 && pair[1] >= 0.0)
        .map(|(i, pair)| i as f64 + f64::from(pair[0] / (pair[0] - pair[1])))
        .collect();
    let whole = crossings[crossings.len() - 1] - crossings[0];
    (crossings.len() - 1) as f64 / whole * RATE
}

#[test]
fn at_442_hz_each_instrument_measures_442_hz_to_within_half_a_cent() {
    for ((name, mut usual), (_, mut tuned)) in instruments().into_iter().zip(instruments()) {
        let usual = play(&mut *usual, 0.0, None).0;
        let tuned = play(&mut *tuned, semitones(442.0), None).0;
        let off = 1_200.0 * (hertz(&tuned[24_000..]) / 442.0).log2();
        let usual = 1_200.0 * (hertz(&usual[24_000..]) / 440.0).log2();
        assert!(usual.abs() < 0.5, "{name}: {usual}");
        println!("{name}: {off:.3} cents");
        assert!(off.abs() < 0.5, "{name}: {off}");
    }
}

#[test]
fn at_440_hz_nothing_changes_by_a_single_bit() {
    for ((name, mut told), (_, mut left)) in instruments().into_iter().zip(instruments()) {
        let told = play(&mut *told, semitones(440.0), Some((24_064, 0.0)));
        let left_alone = play(&mut *left, 0.0, None);
        assert!(told == left_alone, "{name}");
    }
}

#[test]
fn moving_it_while_a_note_sounds_does_not_click_and_the_note_follows() {
    let step = |sound: &[f32]| {
        let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0, f32::max)
    };
    for ((name, mut moved), (_, mut still)) in instruments().into_iter().zip(instruments()) {
        let low = semitones(415.0);
        let moved = play(&mut *moved, 0.0, Some((48_128, low))).0;
        let still = play(&mut *still, 0.0, None).0;
        // The same sound up to the change, and then lower.
        assert_eq!(moved[..48_000], still[..48_000], "{name}");
        let ratio = hertz(&moved[60_000..]) / hertz(&still[60_000..]);
        assert!((ratio - 415.0 / 440.0).abs() < 0.001, "{name}: {ratio}");
        let most = 1.05 * step(&still[24_000..]);
        assert!(step(&moved[24_000..]) <= most, "{name}");
    }
}
