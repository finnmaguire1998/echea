//! Plays a quiet sine tone and reports how punctual the audio thread was.
//!
//! ```text
//! cargo run --release -p fq-platform --example tone -- \
//!     [--seconds 60] [--volume 0.05] [--frequency 440] [--rate 48000] [--frames 64] \
//!     [--output 1,2] [--list]
//! ```
//!
//! `--volume 0` does the same work without making a sound. `--list` only prints the
//! outputs, with their numbers. `--output 2` plays on the second one, and
//! `--output 1,2` shares the time between them, in that order.

use std::error::Error;
use std::f64::consts::TAU;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::thread;
use std::time::{Duration, Instant};

use fq_platform::audio::{
    AudioError, AudioEvent, AudioOutput, RenderFn, StreamConfig, SystemOutput,
};
use fq_platform::clock::now_nanos;
use fq_platform::outputs::{OutputDevice, OutputList, watch_outputs};

/// Full scale is 1. Anything near it is painful on headphones.
const LOUDEST: f64 = 0.25;
const LONGEST_SECONDS: f64 = 86_400.0;
/// Fading in and out avoids a click at each end.
const FADE_SECONDS: f64 = 0.05;

struct Options {
    seconds: f64,
    volume: f64,
    frequency: f64,
    config: StreamConfig,
    /// Samples the device has asked for, which shows its real speed.
    delivered: Arc<AtomicU64>,
    gap: Arc<Gap>,
    list: bool,
    /// The numbers of the outputs to play on, counted from 1.
    outputs: Vec<usize>,
}

/// The longest wait between two blocks. While the stream moves, nothing asks for any,
/// so the block after that wait is the first on the new device.
///
/// The audio thread writes and the main thread reads. Each value is only used once the
/// move is long over, so all accesses are `Relaxed`.
#[derive(Default)]
struct Gap {
    last_block: AtomicU64,
    longest: AtomicU64,
    /// When the longest one ended, in nanoseconds.
    ended: AtomicU64,
}

impl Gap {
    /// Real-time safe.
    fn block(&self, now: u64) {
        let last = self.last_block.swap(now, Ordering::Relaxed);
        let gap = now.saturating_sub(last);
        if last > 0 && gap > self.longest.load(Ordering::Relaxed) {
            self.longest.store(gap, Ordering::Relaxed);
            self.ended.store(now, Ordering::Relaxed);
        }
    }
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    if !options.list && options.outputs.is_empty() {
        return Ok(play(options, &[])?);
    }
    let (sender, lists) = channel();
    // Stops watching as soon as the first list is here.
    let list = {
        let _watch = watch_outputs(move |list| _ = sender.send(list))?;
        lists.recv()?
    };
    if options.list {
        print_list(&list);
        return Ok(());
    }
    let find = |number: &usize| {
        let device = number.checked_sub(1).and_then(|i| list.devices.get(i));
        device.ok_or_else(|| format!("there is no output {number}, see --list"))
    };
    let outputs: Vec<_> = options.outputs.iter().map(find).collect::<Result<_, _>>()?;
    Ok(play(options, &outputs)?)
}

fn print_list(list: &OutputList) {
    for (number, device) in (1..).zip(&list.devices) {
        let is_default = list.default.as_ref() == Some(&device.id);
        let mark = if is_default {
            " (the Mac's default)"
        } else {
            ""
        };
        println!("{number}. {}{mark}", device.name);
    }
    if list.devices.is_empty() {
        println!("There are no outputs.");
    }
}

fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        seconds: 60.0,
        volume: 0.05,
        frequency: 440.0,
        config: StreamConfig {
            sample_rate: 48_000,
            buffer_frames: 64,
        },
        delivered: Arc::default(),
        gap: Arc::default(),
        list: false,
        outputs: Vec::new(),
    };
    while let Some(name) = arguments.next() {
        if name == "--list" {
            options.list = true;
            continue;
        }
        let value = arguments.next();
        if name == "--output" {
            let numbers = value.iter().flat_map(|value| value.split(','));
            options.outputs = numbers
                .map(|number| number.trim().parse().ok())
                .collect::<Option<Vec<_>>>()
                .filter(|numbers| !numbers.is_empty())
                .ok_or("--output needs numbers from --list, such as 1 or 1,2")?;
            continue;
        }
        let value = value
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .ok_or_else(|| format!("{name} needs a number"))?;
        match name.as_str() {
            "--seconds" => options.seconds = value.min(LONGEST_SECONDS),
            "--volume" => options.volume = value.min(LOUDEST),
            "--frequency" => options.frequency = value,
            "--rate" => options.config.sample_rate = value as u32,
            "--frames" => options.config.buffer_frames = value as u32,
            _ => return Err(format!("unknown option {name}")),
        }
    }
    Ok(options)
}

/// Shares the time between `outputs`, or plays on the Mac's default if there are none.
fn play(options: &Options, outputs: &[&OutputDevice]) -> Result<(), AudioError> {
    let mut output = SystemOutput::new();
    let mut next = outputs.iter();
    if let Some(first) = next.next() {
        println!("Playing on {}", first.name);
        output.choose(Some(first.id.clone()));
    }
    let accepted = start_tone(&mut output, options, options.config, options.seconds)?;
    println!(
        "Playing {} Hz at volume {} for {} s: {} Hz, {} samples per block",
        options.frequency,
        options.volume,
        options.seconds,
        accepted.sample_rate,
        accepted.buffer_frames
    );

    let mut started = Instant::now();
    let end = started + Duration::from_secs_f64(options.seconds);
    let share = Duration::from_secs_f64(options.seconds / outputs.len().max(1) as f64);
    let mut next_move = started + share;
    let mut chosen_at = None;
    while Instant::now() < end {
        thread::sleep(Duration::from_millis(50).min(end.saturating_duration_since(Instant::now())));
        if Instant::now() >= next_move
            && let Some(device) = next.next()
        {
            next_move += share;
            println!("Moving to {}", device.name);
            options.gap.longest.store(0, Ordering::Relaxed);
            chosen_at = Some(now_nanos());
            output.choose(Some(device.id.clone()));
        }
        while let Some(event) = output.next_event() {
            println!("{event:?}");
            if let AudioEvent::DeviceChanged { .. } = event
                && let Some(chosen_at) = chosen_at.take()
            {
                let ended = options.gap.ended.load(Ordering::Relaxed);
                println!(
                    "first block {:.1} ms after choosing, {:.1} ms without blocks",
                    ended.saturating_sub(chosen_at) as f64 / 1e6,
                    options.gap.longest.load(Ordering::Relaxed) as f64 / 1e6
                );
            }
            if let AudioEvent::SampleRateChanged(sample_rate) = event {
                chosen_at = None;
                print_stats(&output, options, started);
                let config = StreamConfig {
                    sample_rate,
                    ..options.config
                };
                let left = end.saturating_duration_since(Instant::now()).as_secs_f64();
                let accepted = start_tone(&mut output, options, config, left)?;
                started = Instant::now();
                println!("Started again: {accepted:?}. Counts start from zero.");
            }
        }
    }
    output.stop();
    print_stats(&output, options, started);
    Ok(())
}

/// The tone depends on the rate, so make it again if the device chose another.
fn start_tone(
    output: &mut SystemOutput,
    options: &Options,
    mut config: StreamConfig,
    seconds: f64,
) -> Result<StreamConfig, AudioError> {
    loop {
        options.delivered.store(0, Ordering::Relaxed);
        let accepted = output.start(config, tone(options, config, seconds))?;
        if accepted.sample_rate == config.sample_rate {
            return Ok(accepted);
        }
        config.sample_rate = accepted.sample_rate;
    }
}

fn print_stats(output: &SystemOutput, options: &Options, started: Instant) {
    let stats = output.stats();
    let delivered = options.delivered.load(Ordering::Relaxed) as f64;
    println!(
        "measured: {:.1} samples per callback, about {:.0} per second",
        delivered / stats.callbacks.max(1) as f64,
        delivered / started.elapsed().as_secs_f64()
    );
    println!(
        "callbacks {}, overloads {}, late callbacks {}, skipped samples {}, worst time {} µs",
        stats.callbacks,
        stats.overloads,
        stats.late_callbacks,
        stats.skipped_samples,
        stats.worst_us
    );
}

/// A sine wave that fades in, lasts `seconds` and fades out.
fn tone(options: &Options, config: StreamConfig, seconds: f64) -> RenderFn {
    let rate = f64::from(config.sample_rate.max(1));
    let step = options.frequency / rate;
    let volume = options.volume;
    let delivered = Arc::clone(&options.delivered);
    let gap = Arc::clone(&options.gap);
    let fade = FADE_SECONDS * rate;
    // End a little early, so the fade is over before the stream stops.
    let length = (seconds - 0.1) * rate;
    let (mut phase, mut position) = (0.0_f64, 0.0_f64);
    Box::new(move |left, right, _| {
        gap.block(now_nanos());
        // Relaxed: a counter that stands alone.
        delivered.fetch_add(left.len() as u64, Ordering::Relaxed);
        for (left, right) in left.iter_mut().zip(right) {
            let gain = (position.min(length - position) / fade).clamp(0.0, 1.0);
            *left = ((phase * TAU).sin() * gain * volume) as f32;
            *right = *left;
            phase = (phase + step).fract();
            position += 1.0;
        }
    })
}
