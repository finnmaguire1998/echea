//! Measures how long the synth takes to make one second of 16 notes.
//!
//! ```bash
//! cargo bench -p fq-devices
//! ```
//!
//! The limit is 25 ms for the fastest run, on this one thread. Everything moves: the
//! spread, the LFO and both envelopes. Then it does so again while both wheels move too,
//! and both again with the filter on one wave and the vibrato on the other. Last, it does all that
//! with four waves, where the filter has three of them and the vibrato has one, with 7 copies
//! of two waves and of four, with thin squares, and with noise.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::controls::*;
use fq_devices::synth::Synth;
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent, Transport,
};
use fq_engine::plan::StereoMut;

const RATE: usize = 48_000;
const BLOCK: usize = 128;
const NOTES: u8 = 16;
const RUNS: usize = 21;
const LIMIT_MS: f64 = 25.0;

fn process(synth: &mut Synth, sent: &mut EventBuffer, events: &[TimedEvent]) {
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    synth.process(ProcessContext {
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
    let notes: Vec<TimedEvent> = (0..NOTES)
        .map(|i| TimedEvent {
            frame: 0,
            event: DeviceEvent::NoteOn {
                key: NoteKey(u32::from(i)),
                pitch: 40 + 3 * i,
                velocity: 100,
            },
        })
        .collect();
    for (name, wheels) in [("wheels at rest", false), ("both wheels moving", true)] {
        measure(name, &notes, wheels, [EVERY_WAVE; 2], &[]);
        let one = format!("{name}, one wave each");
        measure(&one, &notes, wheels, [ONLY_WAVE_1, ONLY_WAVE_2], &[]);
        let four = format!("{name}, four waves");
        // The filter has Waves 2, 3 and 4.
        let added = [(WAVE_3_STATE, WAVE_ON), (WAVE_4_STATE, WAVE_ON)];
        measure(&four, &notes, wheels, [14.0, ONLY_WAVE_1], &added);
        let copies = format!("{name}, 7 copies of both waves");
        measure(
            &copies,
            &notes,
            wheels,
            [EVERY_WAVE; 2],
            &[(COPIES, 3.0), (APART, 60.0)],
        );
        let most = format!("{name}, 7 copies of four waves");
        let all = [
            (WAVE_3_STATE, WAVE_ON),
            (WAVE_4_STATE, WAVE_ON),
            (COPIES, 3.0),
            (APART, 60.0),
        ];
        measure(&most, &notes, wheels, [15.0; 2], &all);
        let thin = format!("{name}, thin squares that move, late vibrato and variation");
        let values = [
            (WAVE_1, SQUARE),
            (WAVE_2, SQUARE),
            (PULSE_WIDTH_1, 20.0),
            (PULSE_SWEEP, 60.0),
            (VIBRATO_AFTER, 500.0),
            (VARIATION, 100.0),
        ];
        measure(&thin, &notes, wheels, [EVERY_WAVE; 2], &values);
        let noise = format!("{name}, noise");
        measure(
            &noise,
            &notes,
            wheels,
            [EVERY_WAVE; 2],
            &[(WAVE_1, NOISE), (WAVE_2, NOISE)],
        );
    }
}

/// `waves` are those of the filter and of Movement.
fn measure(
    name: &str,
    notes: &[TimedEvent],
    wheels: bool,
    waves: [f32; 2],
    added: &[(ParameterId, f32)],
) {
    let mut sent = EventBuffer::new(16);
    let mut times: Vec<f64> = (0..RUNS)
        .map(|_| {
            let values = [
                (SPREAD, 50.0),
                (VIBRATO, 20.0),
                (WOBBLE, 1.0),
                (FILTER_WAVES, waves[0]),
                (MOVEMENT_WAVES, waves[1]),
                // Longer than the measurement, so that both keep moving.
                (FILTER_DECAY, 5_000.0),
                (VOLUME_DECAY, 5_000.0),
            ];
            let mut synth = Synth::with_values(&[&values, added].concat());
            synth.prepare(&ProcessConfig {
                sample_rate: RATE as f64,
                max_frames: BLOCK,
            });
            let start = Instant::now();
            for block in 0..RATE / BLOCK {
                // The spread glides for the whole second.
                let spread = DeviceEvent::SetParameter {
                    id: SPREAD,
                    value: (block % 100) as f32,
                };
                let amount = (block % 100) as f32 / 100.0;
                let bend = DeviceEvent::Bend { amount };
                let wheel = DeviceEvent::Wheel { amount };
                let moves = [spread, bend, wheel].map(|event| TimedEvent { frame: 0, event });
                let events = match (block, wheels) {
                    (0, _) => notes,
                    (_, false) => &moves[..1],
                    (_, true) => &moves,
                };
                process(&mut synth, &mut sent, events);
            }
            start.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "{NOTES} notes for one second, {name}: best {:.1} ms, median {:.1} ms, worst {:.1} ms (limit {LIMIT_MS} ms for the best)",
        times[0],
        times[RUNS / 2],
        times[RUNS - 1]
    );
}
