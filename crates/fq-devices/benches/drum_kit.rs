//! Measures how long the drum kit takes to make one second of all six drums.
//!
//! ```bash
//! cargo bench -p fq-devices --bench drum_kit
//! ```
//!
//! The limit is 25 ms for the fastest run, on this one thread. Every drum is hit on
//! every sixteenth at 120 bpm. It also measures the longest Length, where every drum
//! rings until its next hit. Each is measured as the drums are, and with Attack, Tone,
//! Dirt and each drum's own control at 100 %.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::drum_kit::{DrumKit, PLACES};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: usize = 48_000;
const BLOCK: usize = 128;
/// At 120 bpm.
const SIXTEENTH: usize = RATE / 8;
const RUNS: usize = 21;
const LIMIT_MS: f64 = 25.0;

fn process(kit: &mut DrumKit, sent: &mut EventBuffer, events: &[TimedEvent]) {
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    kit.process(ProcessContext {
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
    // For each block, the hits that fall in it. The closed hat comes before the open
    // one, so that the open one rings.
    let blocks: Vec<Vec<TimedEvent>> = (0..RATE / BLOCK)
        .map(|block| {
            let start = block * BLOCK;
            let hit = start.next_multiple_of(SIXTEENTH) - start;
            let all = PLACES.iter().map(|place| TimedEvent {
                frame: hit,
                event: DeviceEvent::NoteOn {
                    key: NoteKey(u32::from(place.pitch)),
                    pitch: place.pitch,
                    velocity: 127,
                },
            });
            all.filter(|event| event.frame < BLOCK).collect()
        })
        .collect();
    assert_eq!(blocks.iter().flatten().count(), 8 * PLACES.len());

    let mut sent = EventBuffer::new(16);
    for (percent, shape) in [(100.0, 0.0), (400.0, 0.0), (100.0, 100.0), (400.0, 100.0)] {
        let values: Vec<_> = [10, 20, 30, 40, 50, 60]
            .into_iter()
            .flat_map(|drum| {
                let shapes = [3, 4, 5, 6].map(|control| (ParameterId(drum + control), shape));
                shapes.into_iter().chain([(ParameterId(drum + 2), percent)])
            })
            .collect();
        let mut times: Vec<f64> = (0..RUNS)
            .map(|_| {
                let mut kit = DrumKit::with_values(&values);
                kit.prepare(&ProcessConfig {
                    sample_rate: RATE as f64,
                    max_frames: BLOCK,
                });
                let start = Instant::now();
                for events in &blocks {
                    process(&mut kit, &mut sent, events);
                }
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "Six drums for one second, Length {percent} %, shape {shape} %: best {:.1} ms, median {:.1} ms, worst {:.1} ms (limit {LIMIT_MS} ms for the best)",
            times[0],
            times[RUNS / 2],
            times[RUNS - 1]
        );
    }
}
