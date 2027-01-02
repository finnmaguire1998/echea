//! Measures how long the electric piano takes to make one second of 32 notes that are held,
//! as by the pedal.
//!
//! ```bash
//! cargo bench -p fq-devices --bench electric_piano
//! ```
//!
//! The limit is 25 ms for the fastest run, on one thread. Every note has its longest Length,
//! so that none dies away, and Growl, Bell and Tremble are at their most.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::electric_piano::{BELL, ElectricPiano, GROWL, LENGTH, NOTES, TREMBLE};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: usize = 48_000;
const BLOCK: usize = 128;
const RUNS: usize = 21;
const LIMIT_MS: f64 = 25.0;

fn process(piano: &mut ElectricPiano, sent: &mut EventBuffer, events: &[TimedEvent]) {
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    piano.process(ProcessContext {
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

fn event(event: DeviceEvent) -> TimedEvent {
    TimedEvent { frame: 0, event }
}

fn set(id: ParameterId, value: f32) -> TimedEvent {
    event(DeviceEvent::SetParameter { id, value })
}

fn main() {
    let mut events = vec![
        set(LENGTH, 20.0),
        set(GROWL, 100.0),
        set(BELL, 100.0),
        set(TREMBLE, 100.0),
    ];
    events.extend((0..NOTES as u8).map(|i| {
        event(DeviceEvent::NoteOn {
            key: NoteKey(u32::from(i)),
            pitch: 28 + 2 * i,
            velocity: 127,
        })
    }));
    let mut sent = EventBuffer::new(16);
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let mut piano = ElectricPiano::new();
            piano.prepare(&ProcessConfig {
                sample_rate: RATE as f64,
                max_frames: BLOCK,
            });
            process(&mut piano, &mut sent, &events);
            let start = Instant::now();
            for _ in 0..RATE / BLOCK {
                process(&mut piano, &mut sent, &[]);
            }
            start.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let (fastest, median) = (times[0], times[RUNS / 2]);
    println!("32 held notes, one second: fastest {fastest:.2} ms, median {median:.2} ms");
    println!(
        "limit {LIMIT_MS} ms: {}",
        if fastest < LIMIT_MS { "pass" } else { "FAIL" }
    );
}
