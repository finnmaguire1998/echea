//! Measures how long the recorded instrument takes to make one second of 16 stereo notes.
//!
//! ```bash
//! cargo bench -p fq-devices --bench recorded
//! ```
//!
//! The median must be at most 25 ms on the Mac. The most expensive key is just below an octave
//! above a recording, because there the filter looks at the most samples. Real instruments
//! have recordings that are much closer together.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::recorded::{self, Recorded};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;
use fq_engine::sample::{Recording, Recordings};

const RATE: usize = 48_000;
const BLOCK: usize = 256;
const NOTES: u8 = 16;
const RUNS: usize = 21;

fn process(device: &mut Recorded, sent: &mut EventBuffer, events: &[TimedEvent]) {
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    device.process(ProcessContext {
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
    let side = |speed: f32| (0..3 * RATE).map(|i| (i as f32 * speed).sin()).collect();
    // As many recordings as the largest instruments have, soft and loud.
    let all = |repeat| {
        let list = (0..26_u8).flat_map(|i| {
            let speed = 0.02 + f32::from(i) * 0.001;
            let sound = recorded::prepare(44_100, side(speed), Some(side(speed * 1.5)), repeat);
            [false, true].map(|soft| Recording {
                sound: sound.clone().unwrap(),
                key: 24 + 3 * i,
                keys: (0, 127),
                soft,
                cents: 3.0,
                gain: 1.0,
                plays_on: false,
            })
        });
        Recordings::new(list.collect())
    };
    let (long, short) = (all(None), all(Some((9_000, 9_960))));
    let mut sent = EventBuffer::new(16);
    for (name, list, first, apart, wheel) in [
        ("a wide chord", &long, 36, 4, false),
        ("with the wheel moving", &long, 36, 4, true),
        ("with loops of 20 ms", &short, 36, 4, true),
        ("most expensive key", &long, 110, 0, false),
        (
            "most expensive key, with the wheel moving",
            &long,
            110,
            0,
            true,
        ),
    ] {
        let events: Vec<TimedEvent> = (0..NOTES)
            .map(|i| DeviceEvent::NoteOn {
                key: NoteKey(i.into()),
                pitch: first + i * apart,
                velocity: 100,
            })
            .map(|event| TimedEvent { frame: 0, event })
            .collect();
        let mut times: Vec<f64> = (0..RUNS)
            .map(|_| {
                let mut device = Recorded::new();
                device.prepare(&ProcessConfig {
                    sample_rate: RATE as f64,
                    max_frames: BLOCK,
                });
                device.set_recordings(Some(list.clone()));
                let start = Instant::now();
                for block in 0..RATE / BLOCK {
                    let amount = (block % 21) as f32 / 10.0 - 1.0;
                    let bend = [TimedEvent {
                        frame: 0,
                        event: DeviceEvent::Bend { amount },
                    }];
                    let events = match block {
                        0 => &events[..],
                        _ if wheel => &bend,
                        _ => &[],
                    };
                    process(&mut device, &mut sent, events);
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
}
