//! Runs the test: starts the threads, watches the stream and prints the result.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use fq_engine::engine::{Controller, Engine};
use fq_engine::plan::compile;
use fq_engine::workers::{Alone, Returned, WorkerHandle};
use fq_platform::audio::{AudioEvent, AudioOutput, StreamConfig, StreamStats, SystemOutput};
use fq_platform::clock::now_nanos;
use fq_platform::macos::thread::{Workgroup, enter_realtime};

use crate::Options;
use crate::probe::{Block, Callback, Totals};
use crate::report::Run;
use crate::song::{EDITS_PER_SECOND, Edit, Song};
use crate::sys;

/// How often the main thread looks at the counts, and so how exactly it knows
/// when something happened.
const WATCH_INTERVAL: Duration = Duration::from_millis(10);
/// How long without a callback counts as a stall.
const STALL: Duration = Duration::from_millis(100);
/// How long a device may take to ask for the first block.
const START_TIME: Duration = Duration::from_secs(10);
const MEMORY_INTERVAL: Duration = Duration::from_secs(10);
/// How many incidents and slow blocks to keep. The space is reserved at the
/// start, so that keeping them does not look like growing memory.
const KEPT: usize = 2_000;
const PRINTED: usize = 20;

pub fn run(options: Options) -> ExitCode {
    match play(options) {
        Ok(failures) if failures.is_empty() => {
            println!("PASSED");
            ExitCode::SUCCESS
        }
        Ok(failures) => {
            failures.iter().for_each(|f| println!("FAILED: {f}"));
            ExitCode::FAILURE
        }
        Err(error) => {
            println!("FAILED: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What a worker thread needs once the device is playing.
struct Setup {
    group: Option<Workgroup>,
    config: StreamConfig,
}

/// What workers report.
#[derive(Default)]
struct WorkerNews {
    failures: AtomicU32,
    /// For [`sys::priority`], in no particular order.
    ports: Mutex<Vec<u32>>,
}

struct Worker {
    setup: Sender<Setup>,
    thread: JoinHandle<()>,
}

fn start_worker(news: Arc<WorkerNews>) -> (WorkerHandle, Worker) {
    let (setup, setups) = channel::<Setup>();
    let (handle_in, handle) = channel();
    let thread = thread::spawn(move || {
        let (handle, mut worker) = WorkerHandle::for_this_thread();
        let _ = handle_in.send(handle);
        // It must not run before it has the callback's priority, because the
        // callback may wait for it. The engine manages without it until then.
        let Ok(Setup { group, config }) = setups.recv() else {
            return;
        };
        let _realtime = match enter_realtime(group.as_ref(), config) {
            Ok(realtime) => realtime,
            Err(error) => {
                println!("a worker could not start: {error}");
                news.failures.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        if let Ok(mut ports) = news.ports.lock() {
            ports.push(sys::thread_port());
        }
        loop {
            match catch_unwind(AssertUnwindSafe(|| worker.run())) {
                Ok(Returned::EngineDropped) => return,
                // Nobody asks for this, because a device change ends the test.
                Ok(Returned::Recalled) => {}
                Err(_) => {
                    news.failures.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    });
    let handle = handle.recv().expect("the thread sends its handle first");
    (handle, Worker { setup, thread })
}

#[derive(Default)]
struct Edits {
    made: u32,
    refused: u32,
    retired: usize,
}

/// Edits the song at a steady rate until told to stop.
fn keep_editing(
    mut song: Song,
    mut control: Controller,
    frames: usize,
    stop: Arc<AtomicBool>,
) -> (Edits, Controller) {
    let mut edits = Edits::default();
    let start = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let due = start + Duration::from_secs(1) * (edits.made + 1) / EDITS_PER_SECOND;
        thread::sleep(due.saturating_duration_since(Instant::now()));
        edits.retired += control.collect_garbage();
        let Edit { graph, added } = song.edit();
        let plan = compile(&graph, frames).expect("the song has a valid graph");
        edits.made += 1;
        if let Err(error) = control.submit(plan, added) {
            println!("edit {} was refused: {}", edits.made, error.reason);
            edits.refused += 1;
            // Later edits need the nodes of this one, so there is no point.
            break;
        }
    }
    (edits, control)
}

/// Finds out what the device accepts, by playing silence for a moment.
fn accepted_config(
    output: &mut SystemOutput,
    wanted: StreamConfig,
) -> Result<StreamConfig, String> {
    let silence = Box::new(|left: &mut [f32], right: &mut [f32], _| {
        left.fill(0.0);
        right.fill(0.0);
    });
    let accepted = output.start(wanted, silence).map_err(|e| e.to_string())?;
    output.stop();
    Ok(accepted)
}

fn play(options: Options) -> Result<Vec<String>, String> {
    let mut output = SystemOutput::new();
    let config = accepted_config(&mut output, options.config)?;
    let frames = config.buffer_frames as usize;

    let news = Arc::new(WorkerNews::default());
    let (handles, workers): (Vec<_>, Vec<_>) = (0..options.workers)
        .map(|_| start_worker(Arc::clone(&news)))
        .unzip();
    let (mut engine, mut control) = Engine::with_workers(frames, handles);
    if options.alone > 0.0 {
        engine.set_alone(Alone {
            clock: now_nanos,
            nanos_per_frame: options.alone * 1e9 / f64::from(config.sample_rate),
        });
    }
    let probe = Arc::default();
    let (song, Edit { graph, added }) = Song::new(config, options.full, Arc::clone(&probe));
    let plan = compile(&graph, frames).map_err(|e| e.to_string())?;
    control
        .submit(plan, added)
        .map_err(|e| e.reason.to_string())?;
    let totals = Arc::new(Totals::new());
    let (mut callback, slow_blocks) = Callback::new(
        engine,
        probe,
        Arc::clone(&totals),
        options.volume,
        config.block_nanos(),
        options.fault,
    );

    let render = Box::new(move |left: &mut [f32], right: &mut [f32], _| {
        callback.render(left, right);
    });
    let started = output.start(config, render).map_err(|e| e.to_string())?;
    if started != config {
        return Err(format!("the device changed from {config:?} to {started:?}"));
    }
    let group = output.workgroup();
    println!(
        "{} s at {} Hz, {} samples per block, {} workers, {} of a block alone, {} song, volume {}, {}, {:?}{}",
        options.seconds,
        config.sample_rate,
        config.buffer_frames,
        options.workers,
        options.alone,
        if options.full { "full" } else { "plain" },
        options.volume,
        if group.is_some() {
            "workgroup"
        } else {
            "no workgroup"
        },
        options.fault,
        if cfg!(feature = "rtsan") {
            ", RealtimeSanitizer"
        } else {
            ""
        },
    );
    for worker in &workers {
        let group = group.clone();
        // This fails only if the thread has ended, which it has then reported.
        let _ = worker.setup.send(Setup { group, config });
    }
    let wanted = Duration::from_secs_f64(options.seconds);
    // Some devices, such as Bluetooth ones, need a moment to begin.
    while totals.blocks.load(Ordering::Relaxed) == 0 {
        if Duration::from_nanos(totals.now()) > START_TIME {
            return Err("the device never asked for samples".into());
        }
        thread::sleep(WATCH_INTERVAL);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let editor = {
        let stop = Arc::clone(&stop);
        thread::spawn(move || keep_editing(song, control, frames, stop))
    };
    let mut watch = Watch::new(slow_blocks, &totals, wanted);
    let end = Duration::from_nanos(totals.now()) + wanted;
    while Duration::from_nanos(totals.now()) < end && !watch.gave_up {
        thread::sleep(WATCH_INTERVAL);
        watch.look(&mut output, &totals);
    }
    let priorities = news.ports.lock().map(|ports| ports.clone());
    let mut worker_priorities: Vec<_> = priorities
        .unwrap_or_default()
        .into_iter()
        .map(sys::priority)
        .collect();
    worker_priorities.resize(options.workers, None);
    let callback_priority = sys::priority(totals.port.load(Ordering::Relaxed));

    stop.store(true, Ordering::Relaxed);
    let (edits, mut control) = editor.join().map_err(|_| "the editing thread panicked")?;
    // Read these before stopping, which could itself look like a gap.
    let quiet_end = totals
        .now()
        .saturating_sub(totals.last_at.load(Ordering::Relaxed));
    let quiet_end = Duration::from_nanos(quiet_end);
    watch.look(&mut output, &totals);
    watch.measure_memory(Duration::from_nanos(totals.now()));
    let run = Run {
        config,
        stats: watch.stats,
        samples: totals.samples.load(Ordering::Relaxed),
        played: Duration::from_nanos(
            totals.last_at.load(Ordering::Relaxed) - totals.first_at.load(Ordering::Relaxed),
        ),
        wanted,
        long_gaps: totals.long_gaps.load(Ordering::Relaxed),
        quiet_end,
        events: std::mem::take(&mut watch.events),
        edits: edits.made,
        failed_edits: edits.refused,
        edits_per_second: EDITS_PER_SECOND,
        worker_failures: news.failures.load(Ordering::Relaxed),
        callback_priority,
        worker_priorities,
        peak: f32::from_bits(totals.peak.load(Ordering::Relaxed)),
        memory: std::mem::take(&mut watch.memory),
    };
    output.stop();
    for worker in workers {
        worker
            .thread
            .join()
            .map_err(|_| "a worker thread panicked")?;
    }
    let retired = edits.retired + control.collect_garbage();
    print_report(&run, retired, &totals, &watch);
    Ok(run.failures())
}

/// Follows the stream while it plays.
struct Watch {
    slow_blocks: fq_engine::spsc::Consumer<Block>,
    stats: StreamStats,
    /// What was counted, and when it was noticed.
    incidents: Vec<(Duration, String)>,
    slow: Vec<Block>,
    /// Slow blocks and incidents there was no room for.
    left_out: usize,
    events: Vec<String>,
    memory: Vec<(Duration, u64)>,
    /// When the number of callbacks last changed.
    progress: Duration,
    stalled: bool,
    /// The device changed, so the rest of the run would prove nothing.
    gave_up: bool,
}

impl Watch {
    fn new(
        slow_blocks: fq_engine::spsc::Consumer<Block>,
        totals: &Totals,
        wanted: Duration,
    ) -> Self {
        // Two more than there should be, for the first and the last.
        let readings = (wanted.as_secs() / MEMORY_INTERVAL.as_secs()) as usize + 2;
        Self {
            slow_blocks,
            stats: StreamStats::default(),
            incidents: Vec::with_capacity(KEPT),
            slow: Vec::with_capacity(KEPT),
            left_out: 0,
            events: Vec::new(),
            memory: Vec::with_capacity(readings),
            progress: Duration::from_nanos(totals.now()),
            stalled: false,
            gave_up: false,
        }
    }

    fn look(&mut self, output: &mut SystemOutput, totals: &Totals) {
        let now = Duration::from_nanos(totals.now());
        let stats = output.stats();
        for (before, after, what) in [
            (self.stats.overloads, stats.overloads, "overload"),
            (
                self.stats.late_callbacks,
                stats.late_callbacks,
                "late callback",
            ),
            (
                self.stats.skipped_samples,
                stats.skipped_samples,
                "skipped sample",
            ),
        ] {
            if after > before {
                if self.incidents.len() < KEPT {
                    self.incidents
                        .push((now, format!("{} {what}(s)", after - before)));
                } else {
                    self.left_out += 1;
                }
            }
        }
        if stats.callbacks != self.stats.callbacks {
            self.progress = now;
            self.stalled = false;
        } else if now - self.progress > STALL && !self.stalled {
            self.stalled = true;
            self.events.push(format!(
                "no callbacks since {:.3} s",
                seconds(self.progress)
            ));
        }
        self.stats = stats;
        while let Some(block) = self.slow_blocks.pop() {
            if self.slow.len() < KEPT {
                self.slow.push(block);
            } else {
                self.left_out += 1;
            }
        }
        while let Some(event) = output.next_event() {
            if let AudioEvent::DeviceRateSet(change) = event {
                // This is part of starting a device that ran at another rate.
                println!("the device's sample rate was changed: {change:?}");
                continue;
            }
            self.events
                .push(format!("{event:?} at {:.3} s", seconds(now)));
            self.gave_up = true;
        }
        if now >= MEMORY_INTERVAL * self.memory.len() as u32 {
            self.measure_memory(now);
        }
    }

    fn measure_memory(&mut self, now: Duration) {
        self.memory.extend(sys::memory().map(|bytes| (now, bytes)));
    }
}

fn seconds(time: Duration) -> f64 {
    time.as_secs_f64()
}

fn print_report(run: &Run, retired: usize, totals: &Totals, watch: &Watch) {
    let stats = run.stats;
    println!(
        "callbacks {}, overloads {}, late callbacks {}, skipped samples {}, worst time {} µs",
        stats.callbacks,
        stats.overloads,
        stats.late_callbacks,
        stats.skipped_samples,
        stats.worst_us
    );
    println!(
        "played {:.3} s, {} samples, {:.2} per second, loudest {:.3}",
        seconds(run.played),
        run.samples,
        run.samples as f64 / seconds(run.played),
        run.peak
    );
    println!(
        "edits {}, refused {}, retired items {retired}, worker failures {}",
        run.edits, run.failed_edits, run.worker_failures
    );
    println!(
        "priorities: callback {:?}, workers {:?}",
        run.callback_priority, run.worker_priorities
    );
    let blocks = totals.blocks.load(Ordering::Relaxed).max(1);
    let mean = |total: u64| total as f64 / blocks as f64 / 1000.0;
    println!(
        "block time in µs: median {}, 99% {}, 99.9% {}, 99.99% {}, of {}",
        totals.percentile(0.5),
        totals.percentile(0.99),
        totals.percentile(0.999),
        totals.percentile(0.9999),
        run.config.block_nanos() / 1000
    );
    println!(
        "mean per block in µs: waiting or sharing out {:.1}, work done by workers {:.1}",
        mean(totals.waiting_nanos.load(Ordering::Relaxed)),
        mean(totals.worker_nanos.load(Ordering::Relaxed))
    );
    let megabytes = |(at, bytes): &(Duration, u64)| {
        format!("{:.0} s: {:.2}", seconds(*at), *bytes as f64 / 1048576.0)
    };
    // One for each minute.
    let memory: Vec<_> = run.memory.iter().step_by(6).map(megabytes).collect();
    println!("memory in MiB: {}", memory.join(", "));

    for (at, what) in watch.incidents.iter().take(PRINTED) {
        println!("{:.3} s: {what}", seconds(*at));
    }
    let mut slow: Vec<_> = watch.slow.iter().collect();
    println!(
        "slow or delayed blocks {}, long gaps {}, not kept {}",
        slow.len(),
        run.long_gaps,
        watch.left_out as u64 + totals.unrecorded.load(Ordering::Relaxed)
    );
    slow.sort_by_key(|block| std::cmp::Reverse(block.elapsed.max(block.since_last)));
    slow.truncate(PRINTED);
    slow.sort_by_key(|block| block.at);
    for block in slow {
        let micros = |nanos: u64| nanos as f64 / 1000.0;
        println!(
            "  {:.3} s: {:.0} µs after the last, took {:.0} µs, processor {:.0} µs, \
             waiting {:.0} µs, longest node {} at {:.0} µs on {}",
            block.at as f64 / 1e9,
            micros(block.since_last),
            micros(block.elapsed),
            micros(block.cpu),
            micros(block.waiting),
            block.longest.node,
            micros(block.longest.nanos.into()),
            if block.longest.on_worker {
                "a worker"
            } else {
                "the callback"
            }
        );
    }
}
