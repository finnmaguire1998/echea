//! Measures the budget for a full song: 64 tracks, each with the synth, the equaliser and the
//! compressor, in blocks of 128 samples at 48 kHz. The median must be under 50% of the
//! 2,667 µs that such a block lasts, with the workers that the app has.
//!
//! ```bash
//! cargo bench -p fq-devices --bench full_song
//! ```
//!
//! Run it on an otherwise idle computer. Blocks start at the times a sound card would ask for
//! them. Every track holds a chord of four notes throughout. All eight points of each
//! equaliser are in use, and every compressor works all the time. These are ordinary threads, without the priority
//! that the app's have, so more blocks may be late here than in the app.
//!
//! The last line starts each block on one thread, as the app does.

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use fq_devices::{compressor, equaliser, synth};
use fq_engine::channel::{Channel, MainOutput};
use fq_engine::effect::{EffectNode, EffectState};
use fq_engine::engine::Engine;
use fq_engine::plan::{GraphSpec, Node, NodeId, compile};
use fq_engine::player::{Pattern, PatternNote, Player, Sounding};
use fq_engine::workers::{Alone, WorkerHandle};

const RATE: u32 = 48_000;
const FRAMES: usize = 128;
const TRACKS: u32 = 64;
const SECONDS: usize = 8;
/// Blocks at the start that do not count, while the sound and threads settle.
const WARM_UP: usize = 200;
/// As in the app.
const ALONE: f64 = 0.2;

fn nanos() -> u64 {
    thread_local!(static START: Instant = Instant::now());
    START.with(|start| start.elapsed().as_nanos() as u64)
}

fn measure(workers: usize, alone: bool) {
    let (sender, handles) = mpsc::channel();
    let threads: Vec<_> = (0..workers)
        .map(|_| {
            let sender = sender.clone();
            thread::spawn(move || {
                let (handle, mut worker) = WorkerHandle::for_this_thread();
                sender.send(handle).unwrap();
                worker.run();
            })
        })
        .collect();
    let (mut engine, mut control) =
        Engine::with_workers(FRAMES, handles.iter().take(workers).collect());
    if alone {
        engine.set_alone(Alone {
            clock: nanos,
            nanos_per_frame: ALONE * 1e9 / f64::from(RATE),
        });
    }
    let rate = f64::from(RATE);
    let output = NodeId(TRACKS * 4);
    let (main, _main) = MainOutput::new(rate, 1.0 / TRACKS as f32);
    let mut nodes = vec![(output, (0..TRACKS).map(|t| NodeId(t * 4 + 3)).collect())];
    let mut added: Vec<(NodeId, Box<dyn Node>)> = vec![(output, Box::new(main))];
    let mut controls = Vec::new();
    for track in 0..TRACKS {
        let ids = [0, 1, 2, 3].map(|i| NodeId(track * 4 + i));
        let (player, mut keys) = Player::new(rate, FRAMES, Box::new(synth::Synth::new()));
        let notes = [0, 4, 7, 12].map(|pitch| PatternNote {
            pitch: 36 + (track % 24) as u8 + pitch,
            velocity: 100,
            start: 0,
            length: 1_000_000,
        });
        keys.set_pattern(Pattern::new(&notes, 1_000_000, None, 25.0, 960).unwrap())
            .unwrap();
        keys.play_from(0, Sounding::default()).unwrap();
        let mut points = Vec::new();
        for place in 0..equaliser::POINTS {
            points.extend([(equaliser::on(place), 1.0), (equaliser::gain(place), 6.0)]);
        }
        let shaping = equaliser::Equaliser::with_values(&points);
        let evening = compressor::Compressor::with_values(&[(compressor::STARTS_AT, -50.0)]);
        let effect =
            |device| EffectNode::new(rate, FRAMES, device, player.song_time(), EffectState::On);
        let (shaping, evening) = (effect(Box::new(shaping)), effect(Box::new(evening)));
        let (channel, level) = Channel::new(rate, 0.8, 0.0);
        nodes.push((ids[0], vec![]));
        nodes.extend(ids.windows(2).map(|pair| (pair[1], vec![pair[0]])));
        added.extend([
            (ids[1], Box::new(shaping.0) as Box<dyn Node>),
            (ids[2], Box::new(evening.0)),
            (ids[3], Box::new(channel)),
            (ids[0], Box::new(player)),
        ]);
        controls.push((keys, shaping.1, evening.1, level));
    }
    let plan = compile(&GraphSpec { nodes, output }, FRAMES).unwrap();
    control.submit(plan, added).unwrap();

    let deadline = Duration::from_secs_f64(FRAMES as f64 / rate);
    let blocks = SECONDS * RATE as usize / FRAMES;
    let (mut left, mut right) = ([0.0; FRAMES], [0.0; FRAMES]);
    let mut times = Vec::with_capacity(blocks);
    let mut next = Instant::now();
    for block in 0..WARM_UP + blocks {
        thread::sleep(next.saturating_duration_since(Instant::now()));
        let start = Instant::now();
        engine.render(&mut left, &mut right);
        if block >= WARM_UP {
            times.push(start.elapsed());
        }
        // After a delay, carry on from now instead of rushing to catch up.
        next = (next + deadline).max(start);
    }
    assert!(left.iter().any(|sample| *sample != 0.0), "it is silent");
    assert_eq!(control.failed_node(), None);
    drop(engine);
    threads
        .into_iter()
        .for_each(|thread| thread.join().unwrap());
    times.sort();
    let share = |time: Duration| time.as_secs_f64() / deadline.as_secs_f64() * 100.0;
    let late = times.iter().filter(|time| **time > deadline).count();
    println!(
        "{workers} workers{}: median {:.0} µs ({:.0}%), 99% within {:.0}%, worst {:.0}%, late {late} of {blocks}",
        if alone { ", called when needed" } else { "" },
        times[blocks / 2].as_secs_f64() * 1e6,
        share(times[blocks / 2]),
        share(times[blocks * 99 / 100]),
        share(times[blocks - 1]),
    );
}

fn main() {
    println!("{TRACKS} tracks of synth, equaliser and compressor. The limit is 50%.");
    for workers in 0..=3 {
        measure(workers, false);
    }
    measure(3, true);
}
