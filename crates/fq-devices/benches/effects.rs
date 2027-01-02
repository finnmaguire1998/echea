//! Measures how long Filter, Utility, Tone, Equaliser, Reverb, Crush, Drive, Compressor, Limiter,
//! Soften S, Cloud, Halo, Smear, Punch, Chop and Shift take for a block of 256 samples at 48 kHz.
//!
//! ```bash
//! cargo bench -p fq-devices --bench effects
//! ```
//!
//! The median must be under 53 µs, even when every control always moves. That is 1% of the
//! 5,333 µs available for such a block.

use std::hint::black_box;
use std::time::Instant;

use fq_devices::{
    chop, cloud, compressor, crush, drive, equaliser, filter, halo, limiter, punch, reverb, shift,
    smear, soften_s, tone, utility,
};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, ParameterId, ProcessConfig, ProcessContext, TimedEvent,
    Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

const BLOCK: usize = 256;
const BLOCKS: usize = 20_000;

fn main() {
    let filter_values = [
        (filter::TYPE, [0.0, 1.0]),
        (filter::CUTOFF, [20.0, 20_000.0]),
        (filter::RESONANCE, [0.0, 24.0]),
    ];
    let utility_values = [
        (utility::LEVEL, [-60.0, 24.0]),
        (utility::WIDTH, [0.0, 200.0]),
        (utility::BASS_IN_MIDDLE, [0.0, 1.0]),
    ];
    let tone_values = [
        (tone::LOW, [-15.0, 15.0]),
        (tone::MID, [-12.0, 12.0]),
        (tone::MID_AT, [120.0, 7_500.0]),
        (tone::HIGH, [-15.0, 15.0]),
        (tone::RUMBLE, [0.0, 1.0]),
        (tone::LEVEL, [-24.0, 24.0]),
    ];
    // All eight points. Each stays there, because one that is away costs nothing.
    let equaliser_values: [_; 4 * equaliser::POINTS] = std::array::from_fn(|i| {
        let place = i / 4;
        match i % 4 {
            // A bell and a notch, or it would fade out and need no width.
            0 => (equaliser::shape(place), [0.0, 5.0]),
            1 => (equaliser::frequency(place), [20.0, 20_000.0]),
            2 => (equaliser::gain(place), [-18.0, 18.0]),
            _ => (equaliser::width(place), [0.2, 4.0]),
        }
    });
    let reverb_values = [
        (reverb::SIZE, [0.0, 100.0]),
        (reverb::LENGTH, [0.2, 12.0]),
        (reverb::TONE, [500.0, 18_000.0]),
        (reverb::WAIT, [0.0, 200.0]),
        (reverb::WAIT_AS, [0.0, 4.0]),
        (reverb::WIDTH, [0.0, 100.0]),
        (reverb::BASS_IN_MIDDLE, [0.0, 1.0]),
        (reverb::AMOUNT, [10.0, 100.0]),
    ];
    let crush_values = [
        // The fastest, so that it rounds as often as it can.
        (crush::RATE, [47_000.0, 48_000.0]),
        (crush::BITS, [4.0, 15.0]),
        (crush::JITTER, [0.0, 100.0]),
        (crush::SMOOTH, [0.0, 1.0]),
        (crush::MIX, [0.0, 100.0]),
    ];
    let drive_values = [
        (drive::SHAPE, [0.0, 2.0]),
        (drive::DRIVE, [0.0, 100.0]),
        (drive::TONE, [-100.0, 100.0]),
        (drive::CLEAN_BASS, [0.0, 1.0]),
        (drive::MIX, [0.0, 100.0]),
        (drive::LEVEL, [-24.0, 24.0]),
    ];
    let compressor_values = [
        (compressor::STARTS_AT, [-60.0, 0.0]),
        (compressor::STRENGTH, [20.0, 1.0]),
        (compressor::ATTACK, [0.1, 100.0]),
        (compressor::RELEASE, [10.0, 1_000.0]),
        (compressor::AUTO_RELEASE, [0.0, 1.0]),
        (compressor::KEEP_BASS_OUT, [500.0, 20.0]),
        (compressor::BLEND, [0.0, 100.0]),
        (compressor::LEVEL, [-24.0, 24.0]),
        (compressor::LISTEN, [0.0, 1.0]),
    ];
    let soften_s_values = [
        (soften_s::AMOUNT, [0.0, 12.0]),
        (soften_s::WHERE, [3_000.0, 10_000.0]),
        (soften_s::SENSITIVE, [0.0, 100.0]),
        (soften_s::HEAR_WHAT_GOES, [0.0, 1.0]),
    ];
    let cloud_values = [
        // As many pieces as can play at once, most of them at the speed that costs the most.
        (cloud::SIZE, [399.0, 400.0]),
        (cloud::REACH, [0.05, 2.0]),
        (cloud::AMOUNT, [59.0, 60.0]),
        (cloud::OCTAVES, [99.0, 100.0]),
        (cloud::BACKWARDS, [0.0, 100.0]),
        (cloud::WIDTH, [0.0, 100.0]),
        (cloud::MIX, [10.0, 100.0]),
    ];
    let halo_values = [
        (halo::LENGTH, [1.0, 12.0]),
        (halo::CLIMB, [0.0, 100.0]),
        (halo::DIRECTION, [0.0, 2.0]),
        (halo::TONE, [500.0, 18_000.0]),
        (halo::LEAVE_BASS, [20.0, 500.0]),
        (halo::MIX, [10.0, 100.0]),
    ];
    let smear_values = [
        (smear::SPREAD, [20.0, 1_500.0]),
        (smear::MOVEMENT, [0.0, 100.0]),
        (smear::TONE, [500.0, 20_000.0]),
        (smear::WIDTH, [0.0, 100.0]),
        (smear::MIX, [10.0, 100.0]),
    ];
    let limiter_values = [
        (limiter::LOUDER, [6.0, 24.0]),
        (limiter::CEILING, [-12.0, 0.0]),
        (limiter::RECOVER, [10.0, 1_000.0]),
        (limiter::AUTO_RECOVER, [0.0, 1.0]),
    ];
    let mut eight = Vec::new();
    for place in 0..equaliser::POINTS {
        eight.extend([(equaliser::on(place), 1.0), (equaliser::gain(place), 6.0)]);
    }
    for (name, moving) in [("steady", false), ("every control always moving", true)] {
        let mut device = filter::Filter::new();
        measure(
            &format!("Filter, {name}"),
            &mut device,
            filter_values,
            moving,
        );
        // Not its defaults, which leave the sums out.
        let mut device = utility::Utility::with_values(&[(utility::WIDTH, 150.0)]);
        measure(
            &format!("Utility, {name}"),
            &mut device,
            utility_values,
            moving,
        );
        let mut device = tone::Tone::with_values(&[(tone::LOW, 6.0)]);
        measure(&format!("Tone, {name}"), &mut device, tone_values, moving);
        // Listening costs a little more.
        eight.push((equaliser::LISTEN, f32::from(moving)));
        let mut device = equaliser::Equaliser::with_values(&eight);
        measure(
            &format!("Equaliser, {name}"),
            &mut device,
            equaliser_values,
            moving,
        );
        let mut device = reverb::Reverb::new();
        measure(
            &format!("Reverb, {name}"),
            &mut device,
            reverb_values,
            moving,
        );
        let mut device = reverb::Reverb::with_values(&[(reverb::MAKE_WAY, 24.0)]);
        let [size, length, tone, wait, wait_as, width, bass, amount] = reverb_values;
        let make_way = (reverb::MAKE_WAY, [6.0, 24.0]);
        let rise = (reverb::RETURN, [50.0, 1_000.0]);
        measure(
            &format!("Reverb that makes way, {name}"),
            &mut device,
            [
                size, length, tone, wait, wait_as, width, bass, amount, make_way, rise,
            ],
            moving,
        );
        let mut device = crush::Crush::with_values(&[
            (crush::RATE, 48_000.0),
            (crush::JITTER, 100.0),
            (crush::SMOOTH, 1.0),
            (crush::MIX, 50.0),
        ]);
        measure(&format!("Crush, {name}"), &mut device, crush_values, moving);
        let mut device = drive::Drive::with_values(&[(drive::SHAPE, 2.0), (drive::DRIVE, 100.0)]);
        measure(&format!("Drive, {name}"), &mut device, drive_values, moving);
        let mut device = cloud::Cloud::with_values(&[
            (cloud::SIZE, 400.0),
            (cloud::AMOUNT, 60.0),
            (cloud::OCTAVES, 100.0),
        ]);
        measure(&format!("Cloud, {name}"), &mut device, cloud_values, moving);
        // The way up costs more than the way down.
        let mut device = halo::Halo::new();
        measure(&format!("Halo, {name}"), &mut device, halo_values, moving);
        let mut device = smear::Smear::new();
        measure(&format!("Smear, {name}"), &mut device, smear_values, moving);
        // Every shape costs the same.
        let mut device = drive::Drive::with_values(&[
            (drive::SHAPE, 2.0),
            (drive::DRIVE, 100.0),
            (drive::GROWL, 100.0),
        ]);
        let [shape, drive, tone, clean_bass, mix, level] = drive_values;
        let growl = (drive::GROWL, [50.0, 100.0]);
        let values = [shape, drive, tone, clean_bass, mix, level, growl];
        measure(
            &format!("Drive with Growl, {name}"),
            &mut device,
            values,
            moving,
        );
        let mut device = punch::Punch::with_values(&[
            (punch::DRIVE, 60.0),
            (punch::CRUNCH, 50.0),
            (punch::GLUE, 1.0),
        ]);
        let punch_values = [
            (punch::DRIVE, [10.0, 100.0]),
            (punch::SHAPE, [0.0, 2.0]),
            (punch::CRUNCH, [10.0, 100.0]),
            (punch::SNAP, [-100.0, 100.0]),
            (punch::TAIL, [-100.0, 100.0]),
            (punch::SOFTEN, [0.0, 100.0]),
            (punch::THUMP, [10.0, 100.0]),
            (punch::NOTE, [24.0, 55.0]),
            (punch::RING, [50.0, 1_500.0]),
            (punch::MIX, [50.0, 100.0]),
        ];
        measure(&format!("Punch, {name}"), &mut device, punch_values, moving);
        // Every step does something, and the pattern keeps changing while it moves.
        let steps: Vec<_> = (0..chop::STEPS)
            .map(|place| (chop::step_id(place), (place % 5 + 1) as f32))
            .collect();
        let mut device = chop::Chop::with_values(&steps);
        let chop_values = [(chop::step_id(0), [1.0, 2.0]), (chop::MIX, [50.0, 100.0])];
        measure(&format!("Chop, {name}"), &mut device, chop_values, moving);
        let mut device = shift::Shift::with_values(&[(shift::SPREAD, 50.0), (shift::TONE, 50.0)]);
        let shift_values = [
            (shift::SEMITONES, [-24.0, 24.0]),
            (shift::SPREAD, [10.0, 100.0]),
            (shift::MIX, [50.0, 100.0]),
        ];
        measure(&format!("Shift, {name}"), &mut device, shift_values, moving);
        // The two ends of its range jump the most often.
        let mut device = shift::Shift::with_values(&[(shift::SEMITONES, 24.0)]);
        measure(
            &format!("Shift two octaves up, {name}"),
            &mut device,
            [(shift::MIX, [50.0, 100.0])],
            moving,
        );
        for watched in [false, true] {
            let mut device = compressor::Compressor::with_values(&[(compressor::STARTS_AT, -30.0)]);
            if let Some(readings) = device.readings() {
                readings.watch(watched);
            }
            let words = if watched { "watched" } else { "not watched" };
            measure(
                &format!("Compressor, {name}, {words}"),
                &mut device,
                compressor_values,
                moving,
            );
            // The sound here is not sharp, but at its most sensitive it acts all the time.
            let mut device = soften_s::SoftenS::with_values(&[(soften_s::SENSITIVE, 100.0)]);
            if let Some(readings) = device.readings() {
                readings.watch(watched);
            }
            measure(
                &format!("Soften S, {name}, {words}"),
                &mut device,
                soften_s_values,
                moving,
            );
            let mut device = limiter::Limiter::with_values(&[(limiter::LOUDER, 12.0)]);
            if let Some(readings) = device.readings() {
                readings.watch(watched);
            }
            measure(
                &format!("Limiter, {name}, {words}"),
                &mut device,
                limiter_values,
                moving,
            );
        }
    }
}

/// With `moving`, each control goes to its two values in turn.
fn measure<const N: usize>(
    name: &str,
    device: &mut dyn Device,
    values: [(ParameterId, [f32; 2]); N],
    moving: bool,
) {
    device.prepare(&ProcessConfig {
        sample_rate: 48_000.0,
        max_frames: BLOCK,
    });
    let input: [f32; BLOCK] = std::array::from_fn(|i| (i as f32 * 0.1).sin() * 0.5);
    let other = input.map(|sample| sample * -0.3);
    let mut sent = EventBuffer::new(1);
    let mut times: Vec<f64> = (0..BLOCKS)
        .map(|block| {
            let events = values.map(|(id, values)| TimedEvent {
                frame: 0,
                event: DeviceEvent::SetParameter {
                    id,
                    value: values[block % 2],
                },
            });
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let start = Instant::now();
            device.process(ProcessContext {
                inputs: &[Stereo {
                    left: black_box(&input),
                    right: black_box(&other),
                }],
                output: StereoMut {
                    left: &mut left,
                    right: &mut right,
                },
                events: if moving { &events } else { &[] },
                sent: &mut sent,
                transport: Transport {
                    playing: true,
                    bpm: 120.0,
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
        "{name}: best {:.2} µs, median {:.2} µs, worst {:.2} µs",
        times[0],
        times[BLOCKS / 2],
        times[BLOCKS - 1]
    );
}
