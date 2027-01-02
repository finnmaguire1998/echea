//! Measures how long one echo takes for a block of 256 samples at 48 kHz.
//!
//! ```bash
//! cargo bench -p fq-devices --bench echo
//! ```
//!
//! There is no limit yet. The time available for such a block is 5,333 µs.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::echo::{
    AMOUNT, Echo, HOLD, MAKE_WAY, NUDGE, REPEATS, RETURN, RIGHT_TIME, SIDE_TO_SIDE, TIME, TONE, WOW,
};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, ParameterId, ProcessConfig, ProcessContext, TimedEvent,
    Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

const BLOCK: usize = 256;
/// Enough to fill the memory and go round it again.
const BLOCKS: usize = 5_000;

fn main() {
    measure("steady", &[], false);
    measure("held", &[(HOLD, 1.0)], false);
    measure("making way", &[(MAKE_WAY, 24.0)], false);
    let apart = [(RIGHT_TIME, 1.0), (NUDGE, 30.0)];
    measure("the sides apart and nudged", &apart, false);
    let all = [
        (RIGHT_TIME, 1.0),
        (NUDGE, 30.0),
        (WOW, 100.0),
        (MAKE_WAY, 24.0),
    ];
    measure(
        "the sides apart, nudged, wavering and making way",
        &all,
        false,
    );
    measure("every control and the tempo always moving", &all, true);
}

fn measure(name: &str, more: &[(ParameterId, f32)], moving: bool) {
    let mut values = vec![(TIME, 5.0), (REPEATS, 80.0), (AMOUNT, 100.0)];
    values.extend(more);
    let mut echo = Echo::with_values(&values);
    echo.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: BLOCK,
    });
    let input: [f32; BLOCK] = std::array::from_fn(|i| (i as f32 * 0.1).sin() * 0.5);
    let mut sent = EventBuffer::new(1);
    let mut times: Vec<f64> = (0..BLOCKS)
        .map(|block| {
            let even = block % 2 == 0;
            let values = [
                (REPEATS, if even { 80.0 } else { 10.0 }),
                (AMOUNT, if even { 100.0 } else { 10.0 }),
                (TONE, if even { 18_000.0 } else { 500.0 }),
                (SIDE_TO_SIDE, f32::from(even)),
                (HOLD, f32::from(block % 4 < 2)),
                (RIGHT_TIME, if even { 1.0 } else { 6.0 }),
                (WOW, if even { 100.0 } else { 10.0 }),
                (NUDGE, if even { 30.0 } else { -30.0 }),
                (MAKE_WAY, if even { 24.0 } else { 6.0 }),
                (RETURN, if even { 50.0 } else { 1_000.0 }),
            ];
            let events = values.map(|(id, value)| TimedEvent {
                frame: 0,
                event: DeviceEvent::SetParameter { id, value },
            });
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let start = Instant::now();
            echo.process(ProcessContext {
                inputs: &[Stereo {
                    left: black_box(&input),
                    right: black_box(&input),
                }],
                output: StereoMut {
                    left: &mut left,
                    right: &mut right,
                },
                events: if moving { &events } else { &[] },
                sent: &mut sent,
                transport: Transport {
                    playing: true,
                    bpm: if moving && even { 25.0 } else { 20.0 },
                    position: 0.0,
                },
            });
            let time = start.elapsed().as_secs_f64() * 1e6;
            black_box((left, right));
            time
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "One echo, {name}: best {:.2} µs, median {:.2} µs, worst {:.2} µs",
        times[0],
        times[BLOCKS / 2],
        times[BLOCKS - 1]
    );
}
