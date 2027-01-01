//! Measures how much worker threads speed up a block of 64 tracks.
//!
//! ```bash
//! cargo bench -p fq-engine --bench parallel
//! ```
//!
//! Run it on an otherwise idle computer. It measures in two ways:
//!
//! - **Paced:** blocks start at the times a sound card would ask for them, so
//!   workers have to be woken each time, as they are in real use. Processors slow
//!   down while they wait, so these times also depend on the clock speed the
//!   system happens to choose.
//! - **Back to back:** the next block starts at once, which keeps the processor
//!   at a steady speed. Use this to compare numbers of workers.
//!
//! "Late" counts blocks that took longer than the deadline to render. "Missed"
//! also counts the time by which a paced block started late, because the system
//! woke this thread late, so it is what a listener would notice.
//!
//! These are ordinary threads, without real-time priority. Every sample is
//! checked against the result without workers.
//!
//! Options go after `--`: `--seconds 3` sets the time for each measurement.

use std::f64::consts::TAU;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use fq_engine::engine::Engine;
use fq_engine::nodes::{Mix, Synth};
use fq_engine::plan::{GraphSpec, Node, NodeId, Stereo, StereoMut, compile};
use fq_engine::workers::WorkerHandle;

const RATE: f64 = 48_000.0;
const TRACKS: u32 = 64;
const MOST_WORKERS: usize = 8;
/// Blocks at the start that do not count, while the sound and threads settle.
const WARM_UP: usize = 200;

/// Boosts or cuts around one frequency.
struct Band {
    /// How much the latest input, the two before it and the last two outputs count.
    b: [f64; 3],
    a: [f64; 2],
    memory: [f64; 2],
}

impl Band {
    /// The widely published "Audio EQ Cookbook" peaking filter.
    fn new(frequency: f64, decibels: f64) -> Self {
        let amount = 10_f64.powf(decibels / 40.0);
        let (sin, cos) = (TAU * frequency / RATE).sin_cos();
        let alpha = sin / 2.0;
        let scale = 1.0 / (1.0 + alpha / amount);
        Self {
            b: [1.0 + alpha * amount, -2.0 * cos, 1.0 - alpha * amount].map(|b| b * scale),
            a: [-2.0 * cos, 1.0 - alpha / amount].map(|a| a * scale),
            memory: [0.0; 2],
        }
    }

    fn next(&mut self, input: f64) -> f64 {
        let output = self.b[0] * input + self.memory[0];
        self.memory[0] = self.b[1] * input - self.a[0] * output + self.memory[1];
        self.memory[1] = self.b[2] * input - self.a[1] * output;
        output
    }
}

/// A four-band equaliser. Each side has its own bands, because they have memory.
struct Equaliser([[Band; 4]; 2]);

impl Node for Equaliser {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        let [left, right] = &mut self.0;
        equalise(left, inputs[0].left, output.left);
        equalise(right, inputs[0].right, output.right);
    }
}

fn equalise(bands: &mut [Band; 4], input: &[f32], output: &mut [f32]) {
    for (sample, input) in output.iter_mut().zip(input) {
        let wet = bands.iter_mut().fold(f64::from(*input), |x, b| b.next(x));
        *sample = wet as f32;
    }
}

struct Times {
    median: Duration,
    p99: Duration,
    worst: Duration,
    /// Took longer than the deadline to render.
    late: usize,
    /// Finished more than the deadline after it was due to start.
    missed: usize,
    blocks: usize,
    /// Depends on the exact bits of every sample.
    fingerprint: u64,
}

fn measure(frames: usize, workers: usize, seconds: f64, paced: bool) -> Times {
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
    let handles = handles.iter().take(workers).collect();
    let (mut engine, mut control) = Engine::with_workers(frames, handles);

    let output = NodeId(TRACKS * 3);
    let mut nodes = vec![(output, (0..TRACKS).map(|t| NodeId(t * 3 + 2)).collect())];
    let mut added: Vec<(NodeId, Box<dyn Node>)> =
        vec![(output, Box::new(Mix::new(1.0 / TRACKS as f32)))];
    for track in 0..TRACKS {
        let [source, filter, gain] = [0, 1, 2].map(|i| NodeId(track * 3 + i));
        let (synth, mut keys) = Synth::new(RATE);
        // Every track holds a four-note chord throughout.
        for note in [0, 4, 7, 12] {
            keys.note_on(36 + (track % 24) as u8 + note, 100).unwrap();
        }
        let bands = [(100.0, 3.0), (400.0, -4.0), (2_000.0, 2.0), (8_000.0, 5.0)];
        let bands =
            [bands; 2].map(|side| side.map(|(frequency, decibels)| Band::new(frequency, decibels)));
        nodes.extend([
            (source, vec![]),
            (filter, vec![source]),
            (gain, vec![filter]),
        ]);
        added.push((source, Box::new(synth)));
        added.push((filter, Box::new(Equaliser(bands))));
        added.push((gain, Box::new(Mix::new(0.8))));
    }
    let plan = compile(&GraphSpec { nodes, output }, frames).unwrap();
    control.submit(plan, added).unwrap();

    let deadline = Duration::from_secs_f64(frames as f64 / RATE);
    let blocks = ((seconds / deadline.as_secs_f64()) as usize).max(1);
    let mut fingerprint = 0_u64;
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    let mut times = Vec::with_capacity(blocks);
    let mut next = Instant::now();
    let mut missed = 0;
    for block in 0..WARM_UP + blocks {
        if paced {
            thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        let start = Instant::now();
        engine.render(&mut left, &mut right);
        let time = start.elapsed();
        for sample in left.iter().chain(&right) {
            fingerprint = fingerprint.rotate_left(5) ^ u64::from(sample.to_bits());
            fingerprint = fingerprint.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        if block >= WARM_UP {
            times.push(time);
            let due = if paced { next } else { start };
            missed += usize::from(due + deadline < start + time);
        }
        // After a delay, carry on from now instead of rushing to catch up.
        next = (next + deadline).max(start);
    }
    assert!(left.iter().any(|sample| *sample != 0.0));
    drop(engine);
    threads.into_iter().for_each(|t| t.join().unwrap());

    times.sort();
    Times {
        median: times[blocks / 2],
        p99: times[blocks * 99 / 100],
        worst: times[blocks - 1],
        late: times.iter().filter(|time| **time > deadline).count(),
        missed,
        blocks,
        fingerprint,
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let seconds = args.iter().position(|arg| arg == "--seconds");
    let seconds = seconds.map_or(3.0, |i| args[i + 1].parse().unwrap());

    println!("{TRACKS} tracks of synth, 4-band equaliser and gain, {seconds} s each\n");
    for (paced, name) in [(false, "back to back"), (true, "paced")] {
        for frames in [64, 128] {
            compare(frames, seconds, paced, name);
        }
    }
}

fn compare(frames: usize, seconds: f64, paced: bool, name: &str) {
    let deadline = frames as f64 / RATE * 1e6;
    println!("{frames} samples, {name}, deadline {deadline:.0} µs\n");
    println!("| Workers | Median | Of deadline | Speed-up | 99% within | Worst | Late | Missed |");
    println!("|---|---|---|---|---|---|---|---|");
    let mut alone = None;
    for workers in 0..=MOST_WORKERS {
        let times = measure(frames, workers, seconds, paced);
        let micros = |time: Duration| time.as_secs_f64() * 1e6;
        let median = micros(times.median);
        let (alone, fingerprint) = *alone.get_or_insert((median, times.fingerprint));
        assert_eq!(times.fingerprint, fingerprint, "the sound changed");
        println!(
            "| {workers} | {median:.0} µs | {:.0}% | {:.1}x | {:.0} µs | {:.0} µs | {} | {} of {} |",
            median / deadline * 100.0,
            alone / median,
            micros(times.p99),
            micros(times.worst),
            times.late,
            times.missed,
            times.blocks,
        );
    }
    println!();
}
