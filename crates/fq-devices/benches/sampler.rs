//! Measures how long the sampler takes to make one second of 16 stereo notes.
//!
//! ```bash
//! cargo bench -p fq-devices --bench sampler
//! ```
//!
//! There is no limit yet. Compare it with the `synth` benchmark, which also makes one
//! second of 16 notes. The most expensive key is just below an octave above the sound's
//! own pitch, because there the filter looks at the most samples.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::sampler::{self, Sampler};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::Sample;

const RATE: usize = 48_000;
const BLOCK: usize = 256;
const NOTES: u32 = 16;
const RUNS: usize = 21;
const OWN: u8 = 48;

fn process(sampler: &mut Sampler, sent: &mut EventBuffer, events: &[TimedEvent]) {
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    sampler.process(ProcessContext {
        inputs: &[],
        output: StereoMut {
            left: &mut left,
            right: &mut right,
        },
        events,
        sent,
        transport: Transport {
            playing: true,
            bpm: 120.0,
            position: 0.0,
        },
    });
    black_box((left, right));
}

fn main() {
    let side = |speed: f32| (0..4 * RATE).map(|i| (i as f32 * speed).sin()).collect();
    let data = sampler::prepare(RATE as u32, side(0.03), Some(side(0.05))).unwrap();
    let part = |loop_start, loop_end| Sample {
        data: data.clone(),
        start: 0,
        end: data.frames(),
        loop_start,
        loop_end,
    };
    // The shortest loop that blends for 10 ms, so it blends half of the time.
    let (long, short) = (part(0, 4 * RATE), part(9_000, 9_960));
    let moved = part(9_010, 9_970);
    let mut sent = EventBuffer::new(16);
    for (name, pitch, first, second, wheel) in [
        ("own pitch", OWN, &long, &long, false),
        ("own pitch, with the wheel moving", OWN, &long, &long, true),
        ("most expensive key", OWN + 11, &long, &long, false),
        // It goes to another copy of the sound and back.
        ("and the wheel moving", OWN + 11, &long, &long, true),
        ("and a loop of 20 ms", OWN + 11, &short, &short, false),
        (
            "and its loop dragged all the time",
            OWN + 11,
            &short,
            &moved,
            false,
        ),
    ] {
        let events: Vec<TimedEvent> = [(7, 1.0), (8, 1.0)]
            .map(|(id, value)| DeviceEvent::SetParameter {
                id: ParameterId(id),
                value,
            })
            .into_iter()
            .chain((0..NOTES).map(|key| DeviceEvent::NoteOn {
                key: NoteKey(key),
                pitch,
                velocity: 30,
            }))
            .map(|event| TimedEvent { frame: 0, event })
            .collect();
        let mut times: Vec<f64> = (0..RUNS)
            .map(|_| {
                let mut sampler = Sampler::new();
                sampler.prepare(&ProcessConfig {
                    sample_rate: RATE as f64,
                    max_frames: BLOCK,
                });
                let start = Instant::now();
                for block in 0..RATE / BLOCK {
                    let sample = if block % 2 == 0 { first } else { second };
                    sampler.set_sample(Some(sample.clone()));
                    let amount = (block % 21) as f32 / 10.0 - 1.0;
                    let bend = DeviceEvent::Bend { amount };
                    let bend = [TimedEvent {
                        frame: 0,
                        event: bend,
                    }];
                    let events = match block {
                        0 => &events[..],
                        _ if wheel => &bend,
                        _ => &[],
                    };
                    process(&mut sampler, &mut sent, events);
                }
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "{NOTES} stereo notes for one second, {name}: best {:.1} ms, median {:.1} ms, worst {:.1} ms",
            times[0],
            times[RUNS / 2],
            times[RUNS - 1]
        );
    }
    let start = Instant::now();
    let minutes: Vec<f32> = (0..5 * 60 * RATE)
        .map(|i| (i as f32 * 0.03).sin())
        .collect();
    let copy = minutes.clone();
    let made = start.elapsed();
    let data = sampler::prepare(RATE as u32, minutes, Some(copy));
    println!(
        "Preparing 5 minutes in stereo: {:.0} ms",
        (start.elapsed() - made).as_secs_f64() * 1e3
    );
    black_box(data.is_some());
}
