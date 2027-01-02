//! What runs on the audio threads: the engine, and measurements of it.
//!
//! Nothing here allocates, locks or waits. Results go to the main thread through
//! atomic counters and a queue.

use std::hint;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fq_engine::engine::Engine;
use fq_engine::plan::{Node, Stereo, StereoMut};
use fq_engine::spsc::{Consumer, Producer, channel};

use crate::report::LONGEST_GAP;
use crate::sys;

/// How long the deliberate stall lasts.
const STALL: Duration = Duration::from_millis(5);
/// How many slow blocks can wait for the main thread to read them.
const SLOW_BLOCKS: usize = 1024;
/// Block times up to this many microseconds are counted separately.
const LONGEST_COUNTED: usize = 4_000;

/// A fault made on purpose, to prove that the tool notices it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Keeps one callback busy for 5 ms.
    Stall,
    /// Allocates memory once, which RealtimeSanitizer should report.
    Allocate,
}

/// Collects how long the nodes of one block took. Every value stands alone or is
/// read after the block has ended, which synchronises the threads. So all accesses
/// are `Relaxed`.
#[derive(Default)]
pub struct Probe {
    callback_thread: AtomicUsize,
    /// Time the callback's own thread spent inside nodes.
    own_nanos: AtomicU64,
    /// The same for all the workers together.
    worker_nanos: AtomicU64,
    /// The node that took longest, as [`Longest::pack`] writes it.
    longest: AtomicU64,
}

/// The node that took longest in a block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Longest {
    pub nanos: u32,
    pub node: u32,
    pub on_worker: bool,
}

impl Longest {
    /// Puts the time first, so that the larger number is the longer time.
    fn pack(self) -> u64 {
        u64::from(self.nanos) << 32 | u64::from(self.node << 1) | u64::from(self.on_worker)
    }

    fn unpack(packed: u64) -> Self {
        Self {
            nanos: (packed >> 32) as u32,
            node: packed as u32 >> 1,
            on_worker: packed & 1 == 1,
        }
    }
}

/// Measures another node.
pub struct Timed<N> {
    pub node: N,
    pub id: u32,
    pub probe: Arc<Probe>,
}

impl<N: Node> Node for Timed<N> {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        let start = Instant::now();
        self.node.process(inputs, output);
        let nanos = nanos(start.elapsed());
        let probe = &*self.probe;
        let on_worker = sys::thread_id() != probe.callback_thread.load(Ordering::Relaxed);
        let total = if on_worker {
            &probe.worker_nanos
        } else {
            &probe.own_nanos
        };
        total.fetch_add(nanos, Ordering::Relaxed);
        let longest = Longest {
            nanos: u32::try_from(nanos).unwrap_or(u32::MAX),
            node: self.id,
            on_worker,
        };
        probe.longest.fetch_max(longest.pack(), Ordering::Relaxed);
    }

    fn silence(&mut self) {
        self.node.silence();
    }
}

fn nanos(time: Duration) -> u64 {
    u64::try_from(time.as_nanos()).unwrap_or(u64::MAX)
}

/// One block that took long, or came long after the one before. Times are in
/// nanoseconds.
#[derive(Clone, Copy, Debug, Default)]
pub struct Block {
    /// When it started, since the tool did.
    pub at: u64,
    /// From the start of the block before.
    pub since_last: u64,
    pub elapsed: u64,
    /// Processor time the callback's thread used. Much less than `elapsed` means
    /// that the system paused it.
    pub cpu: u64,
    /// Time spent outside nodes, which is mostly waiting for workers.
    pub waiting: u64,
    pub longest: Longest,
}

/// Totals that the callback adds to and the main thread reads. Each value stands
/// alone, so all accesses are `Relaxed`.
pub struct Totals {
    pub blocks: AtomicU64,
    /// Samples asked for before the latest block, to compare with `last_at`.
    pub samples: AtomicU64,
    pub waiting_nanos: AtomicU64,
    pub worker_nanos: AtomicU64,
    /// When the first and the latest block started, in nanoseconds since `epoch`.
    pub first_at: AtomicU64,
    pub last_at: AtomicU64,
    /// See [`LONGEST_GAP`].
    pub long_gaps: AtomicU64,
    /// Slow blocks that did not fit in the queue.
    pub unrecorded: AtomicU64,
    /// The loudest sample before the volume is applied, as the bits of an `f32`.
    /// For positive numbers, larger bits mean a larger number.
    pub peak: AtomicU32,
    /// See [`sys::priority`].
    pub port: AtomicU32,
    /// How many blocks took each number of microseconds. The last also counts
    /// everything longer.
    times: Box<[AtomicU32]>,
    epoch: Instant,
}

impl Totals {
    pub fn new() -> Self {
        Self {
            blocks: AtomicU64::new(0),
            samples: AtomicU64::new(0),
            waiting_nanos: AtomicU64::new(0),
            worker_nanos: AtomicU64::new(0),
            first_at: AtomicU64::new(0),
            last_at: AtomicU64::new(0),
            long_gaps: AtomicU64::new(0),
            unrecorded: AtomicU64::new(0),
            peak: AtomicU32::new(0),
            port: AtomicU32::new(0),
            times: (0..=LONGEST_COUNTED).map(|_| AtomicU32::new(0)).collect(),
            epoch: Instant::now(),
        }
    }

    /// Nanoseconds since these totals were made. Real-time safe.
    pub fn now(&self) -> u64 {
        nanos(self.epoch.elapsed())
    }

    /// The time in microseconds that this share of blocks, from 0 to 1, stayed
    /// within.
    pub fn percentile(&self, share: f64) -> usize {
        let counts = || self.times.iter().map(|n| n.load(Ordering::Relaxed).into());
        let all: u64 = counts().sum();
        let needed = (all as f64 * share).ceil() as u64;
        let mut seen = 0;
        let within = counts().position(|count: u64| {
            seen += count;
            seen >= needed
        });
        within.unwrap_or(LONGEST_COUNTED)
    }
}

/// Fills each block that the device asks for.
pub struct Callback {
    engine: Engine,
    probe: Arc<Probe>,
    totals: Arc<Totals>,
    slow: Producer<Block>,
    volume: f32,
    block_nanos: u64,
    fault: Fault,
    /// Blocks to wait before the fault.
    fault_after: u64,
    /// When the last block started.
    last: Option<u64>,
    /// How many samples have been asked for.
    samples: u64,
}

impl Callback {
    /// `block_nanos` is how long one block lasts. The fault comes after a second.
    pub fn new(
        engine: Engine,
        probe: Arc<Probe>,
        totals: Arc<Totals>,
        volume: f32,
        block_nanos: u64,
        fault: Fault,
    ) -> (Self, Consumer<Block>) {
        let (slow, slow_blocks) = channel(SLOW_BLOCKS);
        let callback = Self {
            engine,
            probe,
            totals,
            slow,
            volume,
            block_nanos,
            fault,
            fault_after: 1_000_000_000 / block_nanos.max(1),
            last: None,
            samples: 0,
        };
        (callback, slow_blocks)
    }

    /// Real-time safe, except for the deliberate faults.
    #[cfg_attr(feature = "rtsan", rtsan_standalone::nonblocking)]
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let start = Instant::now();
        let cpu = sys::thread_cpu_nanos();
        let totals = &*self.totals;
        let at = totals.now();
        let done = totals.blocks.fetch_add(1, Ordering::Relaxed);
        if done == 0 {
            totals.first_at.store(at, Ordering::Relaxed);
            totals.port.store(sys::thread_port(), Ordering::Relaxed);
        } else {
            // The samples in this block belong to the time after `at`.
            totals.samples.store(self.samples, Ordering::Relaxed);
        }
        totals.last_at.store(at, Ordering::Relaxed);
        self.samples += left.len() as u64;

        let probe = &*self.probe;
        probe
            .callback_thread
            .store(sys::thread_id(), Ordering::Relaxed);
        probe.own_nanos.store(0, Ordering::Relaxed);
        probe.worker_nanos.store(0, Ordering::Relaxed);
        probe.longest.store(0, Ordering::Relaxed);

        self.engine.render(left, right);
        if done == self.fault_after {
            match self.fault {
                Fault::None => {}
                Fault::Stall => {
                    let from = Instant::now();
                    while from.elapsed() < STALL {
                        hint::spin_loop();
                    }
                }
                Fault::Allocate => drop(hint::black_box(Vec::<u8>::with_capacity(64))),
            }
        }

        let mut peak = 0.0_f32;
        for sample in left.iter_mut().chain(right) {
            peak = peak.max(sample.abs());
            *sample = sample.clamp(-1.0, 1.0) * self.volume;
        }
        totals.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);

        let elapsed = nanos(start.elapsed());
        let own = probe.own_nanos.load(Ordering::Relaxed);
        let block = Block {
            at,
            since_last: self.last.map_or(0, |last| at.saturating_sub(last)),
            elapsed,
            cpu: sys::thread_cpu_nanos().saturating_sub(cpu),
            waiting: elapsed.saturating_sub(own),
            longest: Longest::unpack(probe.longest.load(Ordering::Relaxed)),
        };
        self.last = Some(at);
        totals
            .waiting_nanos
            .fetch_add(block.waiting, Ordering::Relaxed);
        totals.worker_nanos.fetch_add(
            probe.worker_nanos.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        let micros = usize::try_from(elapsed.div_ceil(1000)).unwrap_or(LONGEST_COUNTED);
        if let Some(count) = totals.times.get(micros.min(LONGEST_COUNTED)) {
            count.fetch_add(1, Ordering::Relaxed);
        }
        if block.since_last > self.block_nanos.saturating_mul(LONGEST_GAP) {
            totals.long_gaps.fetch_add(1, Ordering::Relaxed);
        }
        let slow =
            elapsed > self.block_nanos / 2 || block.since_last > self.block_nanos.saturating_mul(2);
        // A `Block` owns no memory, so dropping it when there is no room is safe.
        if slow && self.slow.push(block).is_err() {
            totals.unrecorded.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::{Edit, Song};
    use fq_engine::plan::compile;
    use fq_platform::audio::StreamConfig;

    const BLOCK_NANOS: u64 = 1_333_333;

    fn play(fault: Fault, volume: f32) -> (Vec<Block>, Arc<Totals>, Vec<f32>) {
        let (engine, mut control) = Engine::new(64);
        let probe = Arc::default();
        let config = StreamConfig {
            sample_rate: 48_000,
            buffer_frames: 64,
        };
        let (_song, Edit { graph, added }) = Song::new(config, false, Arc::clone(&probe));
        control.submit(compile(&graph, 64).unwrap(), added).unwrap();
        let totals = Arc::new(Totals::new());
        let (mut callback, mut slow) = Callback::new(
            engine,
            probe,
            Arc::clone(&totals),
            volume,
            BLOCK_NANOS,
            fault,
        );
        let mut sound = vec![0.0; 64 * 800];
        let mut right = [0.0; 64];
        for left in sound.chunks_mut(64) {
            callback.render(left, &mut right);
            assert_eq!(left, right);
        }
        (std::iter::from_fn(|| slow.pop()).collect(), totals, sound)
    }

    #[test]
    fn counts_blocks_and_measures_the_sound_before_the_volume() {
        let (_, totals, sound) = play(Fault::None, 0.0);
        assert!(sound.iter().all(|sample| *sample == 0.0));
        assert_eq!(totals.blocks.load(Ordering::Relaxed), 800);
        assert_eq!(totals.samples.load(Ordering::Relaxed), 799 * 64);
        assert!(f32::from_bits(totals.peak.load(Ordering::Relaxed)) > 0.01);
        let (median, most) = (totals.percentile(0.5), totals.percentile(1.0));
        assert!(0 < median && median <= most);
        assert!(totals.last_at.load(Ordering::Relaxed) > totals.first_at.load(Ordering::Relaxed));
        let (_, _, sound) = play(Fault::None, 0.1);
        assert!(sound.iter().any(|sample| *sample != 0.0));
        assert!(sound.iter().all(|sample| sample.abs() <= 0.1));
    }

    #[test]
    fn describes_the_deliberate_stall() {
        let (slow, totals, _) = play(Fault::Stall, 0.0);
        // A busy machine may pause another block for longer, but in a node.
        let worst = slow.iter().max_by_key(|block| block.waiting).unwrap();
        assert!(worst.elapsed >= 5_000_000);
        // The stall is outside the nodes, so it looks like waiting.
        assert!(worst.waiting >= 5_000_000 && worst.waiting <= worst.elapsed);
        assert!(!worst.longest.on_worker);
        // The next block began too late.
        assert!(totals.long_gaps.load(Ordering::Relaxed) >= 1);
        assert!(u64::from(worst.longest.nanos) < worst.elapsed);
    }

    #[test]
    fn the_longest_node_survives_packing() {
        let short = Longest {
            nanos: 9,
            node: u32::MAX >> 1,
            on_worker: true,
        };
        let long = Longest {
            nanos: 10,
            node: 3,
            on_worker: false,
        };
        assert_eq!(Longest::unpack(short.pack()), short);
        assert_eq!(Longest::unpack(long.pack()), long);
        assert!(long.pack() > short.pack());
    }
}
