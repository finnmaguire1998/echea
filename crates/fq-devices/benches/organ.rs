//! Measures how long the organ takes to make one second with 16 keys held, every slider up
//! and the speaker fast.
//!
//! ```bash
//! cargo bench -p fq-devices --bench organ
//! ```
//!
//! The limit is 20 ms for the fastest run, on this one thread, which is 2 % of one core. The
//! keys are spread out, so that they share as few tones as 16 keys can.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::organ::{CLICK, KNOCK, Organ, SLIDERS, SPEAKER, SPEAKER_FAST};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: usize = 48_000;
const BLOCK: usize = 128;
const RUNS: usize = 21;
const LIMIT_MS: f64 = 20.0;

fn process(organ: &mut Organ, sent: &mut EventBuffer, events: &[TimedEvent]) {
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    organ.process(ProcessContext {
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
    let mut values: Vec<_> = SLIDERS.iter().map(|id| (*id, 100.0)).collect();
    values.extend([(CLICK, 100.0), (KNOCK, 100.0), (SPEAKER, SPEAKER_FAST)]);
    // A tritone and an octave apart at most, so that few tones are shared.
    let keys: Vec<_> = (0..16)
        .map(|i| TimedEvent {
            frame: 0,
            event: DeviceEvent::NoteOn {
                key: NoteKey(i),
                pitch: 30 + 5 * i as u8,
                velocity: 100,
            },
        })
        .collect();

    let mut sent = EventBuffer::new(1);
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let mut organ = Organ::with_values(&values);
            organ.prepare(&ProcessConfig {
                sample_rate: RATE as f64,
                max_frames: BLOCK,
            });
            process(&mut organ, &mut sent, &keys);
            let start = Instant::now();
            for _ in 0..RATE / BLOCK {
                process(&mut organ, &mut sent, &[]);
            }
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "Organ with 16 keys for one second: best {:.1} ms, median {:.1} ms, worst {:.1} ms (limit {LIMIT_MS} ms for the best)",
        times[0],
        times[RUNS / 2],
        times[RUNS - 1]
    );
}
