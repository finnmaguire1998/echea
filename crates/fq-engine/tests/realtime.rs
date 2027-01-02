//! Renders a song's worth of blocks for RealtimeSanitizer to watch. It reports
//! calls that could make an audio thread wait, on the callback thread and on the
//! workers, though not every one: see `scripts/rtsan.sh`. Without the sanitizer this only shows that the engine renders:
//! run `scripts/rtsan.sh`, which turns it on.
//!
//! The engine's own tests are not used for this, because their stand-in nodes
//! allocate and panic on purpose.

#![cfg(feature = "rtsan")]

use std::hint::black_box;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use fq_engine::engine::{Controller, Engine};
use fq_engine::nodes::{Mix, Sine, Synth};
use fq_engine::plan::{GraphSpec, Node, NodeId, Stereo, StereoMut, compile};
use fq_engine::workers::{Alone, Returned, WorkerHandle};

const MAX_FRAMES: usize = 128;
const SOURCES: u32 = 24;
const OUTPUT: NodeId = NodeId(0);
const SYNTH: NodeId = NodeId(1);

/// Asks for memory while rendering, to show that the check can fail.
struct Fault;

impl Node for Fault {
    fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
        black_box(Vec::<u8>::with_capacity(64));
        output.left.fill(0.0);
        output.right.fill(0.0);
    }
}

/// A mix of one synth and `sines` steady tones.
fn submit(controller: &mut Controller, sines: u32, added: Vec<(NodeId, Box<dyn Node>)>) {
    let sources: Vec<NodeId> = (1..=sines + 1).map(NodeId).collect();
    let mut nodes: Vec<(NodeId, Vec<NodeId>)> =
        sources.iter().map(|&id| (id, Vec::new())).collect();
    nodes.push((OUTPUT, sources));
    let spec = GraphSpec {
        nodes,
        output: OUTPUT,
    };
    let plan = compile(&spec, MAX_FRAMES).expect("the graph compiles");
    assert!(controller.submit(plan, added).is_ok(), "the plan is taken");
}

fn sine(id: u32) -> (NodeId, Box<dyn Node>) {
    let node = Sine::new(48_000.0, 100.0 + f64::from(id) * 20.0, 0.02);
    (NodeId(id), Box::new(node))
}

#[test]
fn rendering_never_makes_an_audio_thread_wait() {
    render_many(None);
}

#[test]
fn nor_when_each_block_starts_alone() {
    thread_local!(static START: Instant = Instant::now());
    render_many(Some(Alone {
        clock: || START.with(|start| start.elapsed().as_nanos() as u64),
        // So little that help comes partway through most blocks.
        nanos_per_frame: 20.0,
    }));
}

fn render_many(alone: Option<Alone>) {
    let (handles_in, handles) = mpsc::channel();
    let workers: Vec<_> = (0..3)
        .map(|_| {
            let handles_in = handles_in.clone();
            thread::spawn(move || {
                let (handle, mut worker) = WorkerHandle::for_this_thread();
                handles_in.send(handle).expect("the test is waiting");
                while worker.run() != Returned::EngineDropped {}
            })
        })
        .collect();
    let handles = handles.iter().take(workers.len()).collect();
    let (mut engine, mut controller): (Engine, Controller) =
        Engine::with_workers(MAX_FRAMES, handles);
    if let Some(alone) = alone {
        engine.set_alone(alone);
    }

    let (synth, mut keys) = Synth::new(48_000.0);
    let mut added: Vec<(NodeId, Box<dyn Node>)> = (2..=SOURCES + 1).map(sine).collect();
    added.push((SYNTH, Box::new(synth)));
    added.push((OUTPUT, Box::new(Mix::new(1.0))));
    if std::env::var_os("FQ_RTSAN_FAULT").is_some() {
        added.retain(|(id, _)| *id != SYNTH);
        added.push((SYNTH, Box::new(Fault)));
    }
    submit(&mut controller, SOURCES, added);

    // Longer than `max_frames`, so that one call renders several blocks.
    let (mut left, mut right) = ([0.0; 3 * MAX_FRAMES], [0.0; 3 * MAX_FRAMES]);
    let mut heard = false;
    for call in 0..600 {
        let note = 48 + (call / 10 % 24) as u8;
        if call % 10 == 0 {
            keys.note_on(note, 100).expect("the queue has room");
        } else if call % 10 == 5 {
            keys.note_off(note).expect("the queue has room");
        }
        // Take tracks away and put them back while it plays.
        if call % 100 == 50 {
            submit(&mut controller, SOURCES / 2, Vec::new());
        } else if call % 100 == 0 && call > 0 {
            let back = (SOURCES / 2 + 2..=SOURCES + 1).map(sine).collect();
            submit(&mut controller, SOURCES, back);
        }
        // All sound ends, and the next notes start again.
        if call % 150 == 75 {
            controller.silence(480);
        }
        // A pause now and then, so that workers fall asleep and must be woken.
        if call % 20 == 0 {
            thread::sleep(Duration::from_millis(5));
        }
        let frames = 1 + call * 7 % left.len();
        engine.render(&mut left[..frames], &mut right[..frames]);
        heard |= left[..frames].iter().any(|&sample| sample != 0.0);
        controller.collect_garbage();
    }

    assert!(heard, "nothing was rendered");
    assert_eq!(controller.failed_node(), None);
    drop(engine);
    for worker in workers {
        worker.join().expect("the worker stops");
    }
}
