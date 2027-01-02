//! Prints MIDI keyboards as they come and go, and the notes they send.
//!
//! ```text
//! cargo run --release -p fq-platform --example midi -- [--seconds 60]
//! ```
//!
//! Without `--seconds` it runs until you press Control-C.

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use fq_platform::midi::{
    MidiError, MidiEvent, MidiInput, MidiMessage, MidiNews, MidiSourceId, SystemMidi,
};

fn main() -> ExitCode {
    let seconds = match parse(std::env::args().skip(1)) {
        Ok(seconds) => seconds,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match print_everything(seconds) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// How long to run, or `None` to run until interrupted.
fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Option<Duration>, String> {
    let mut seconds = None;
    while let Some(name) = arguments.next() {
        if name != "--seconds" {
            return Err(format!("unknown option {name}"));
        }
        let value = arguments
            .next()
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| format!("{name} needs a whole number"))?;
        seconds = Some(Duration::from_secs(value));
    }
    Ok(seconds)
}

fn print_everything(limit: Option<Duration>) -> Result<(), MidiError> {
    let ring = Arc::new(Ring::new());
    let mut input = SystemMidi::new();
    let writer = Arc::clone(&ring);
    // This runs on the MIDI thread, which must not print.
    input.start(Box::new(move |event| writer.push(event)))?;
    println!("Listening. Connect a keyboard and play.");

    let started = Instant::now();
    let mut names = HashMap::new();
    let mut first_time = None;
    while limit.is_none_or(|limit| started.elapsed() < limit) {
        while let Some(news) = input.next_news() {
            match news {
                MidiNews::Connected(source) => {
                    println!("+ {} connected", source.name);
                    names.insert(source.id, source.name);
                }
                MidiNews::Disconnected(id) => println!("- {} disconnected", name(&names, id)),
            }
        }
        while let Some(event) = ring.pop() {
            let first = *first_time.get_or_insert(event.time_nanos);
            let since = event.time_nanos.saturating_sub(first);
            let seconds = since as f64 / 1e9;
            let name = name(&names, event.source);
            println!("{seconds:10.4} s  {name}: {:?}", event.message);
        }
        thread::sleep(Duration::from_millis(5));
    }
    // This drops the receiver, so nothing more is written.
    input.stop();
    let lost = ring.lost.load(Ordering::Relaxed);
    if lost > 0 {
        println!("{lost} messages came too fast to print");
    }
    Ok(())
}

fn name(names: &HashMap<MidiSourceId, String>, id: MidiSourceId) -> &str {
    names.get(&id).map_or("Unknown", String::as_str)
}

/// Events on their way from the MIDI thread to the main thread. It has a fixed
/// size, and neither thread waits for the other.
struct Ring {
    slots: [[AtomicU64; 2]; Ring::SIZE],
    /// How many events were ever written and read. Only the MIDI thread changes
    /// the first, and only the main thread the second.
    written: AtomicUsize,
    read: AtomicUsize,
    lost: AtomicUsize,
}

impl Ring {
    const SIZE: usize = 1024;

    fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| [AtomicU64::new(0), AtomicU64::new(0)]),
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            lost: AtomicUsize::new(0),
        }
    }

    /// Real-time safe. An event that does not fit is counted and left out.
    fn push(&self, event: MidiEvent) {
        let written = self.written.load(Ordering::Relaxed);
        // Acquire: the main thread has finished with the slots it has read.
        let waiting = written.wrapping_sub(self.read.load(Ordering::Acquire));
        // The remainder is always a valid index.
        let slot = self.slots.get(written % Self::SIZE);
        let (true, Some([time, rest])) = (waiting < Self::SIZE, slot) else {
            self.lost.fetch_add(1, Ordering::Relaxed);
            return;
        };
        time.store(event.time_nanos, Ordering::Relaxed);
        rest.store(pack(event.source, event.message), Ordering::Relaxed);
        // Release publishes the two values above.
        self.written
            .store(written.wrapping_add(1), Ordering::Release);
    }

    fn pop(&self) -> Option<MidiEvent> {
        let read = self.read.load(Ordering::Relaxed);
        // Acquire pairs with the Release in `push`.
        if read == self.written.load(Ordering::Acquire) {
            return None;
        }
        let [time, rest] = &self.slots[read % Self::SIZE];
        let (source, message) = unpack(rest.load(Ordering::Relaxed));
        let event = MidiEvent {
            source,
            time_nanos: time.load(Ordering::Relaxed),
            message,
        };
        // Release: this slot may be written again.
        self.read.store(read.wrapping_add(1), Ordering::Release);
        Some(event)
    }
}

/// Puts a source and a message into one number. Real-time safe.
fn pack(source: MidiSourceId, message: MidiMessage) -> u64 {
    let (kind, channel, [first, second]) = match message {
        MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        } => (0, channel, [note, velocity]),
        MidiMessage::NoteOff { channel, note } => (1, channel, [note, 0]),
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } => (2, channel, [controller, value]),
        MidiMessage::PitchBend { channel, value } => (3, channel, value.to_be_bytes()),
        MidiMessage::ChannelPressure { channel, value } => (4, channel, [value, 0]),
        MidiMessage::KeyPressure {
            channel,
            note,
            value,
        } => (5, channel, [note, value]),
    };
    let [a, b, c, d] = source.0.to_be_bytes();
    u64::from_be_bytes([a, b, c, d, kind, channel, first, second])
}

fn unpack(packed: u64) -> (MidiSourceId, MidiMessage) {
    let [a, b, c, d, kind, channel, first, second] = packed.to_be_bytes();
    let message = match kind {
        0 => MidiMessage::NoteOn {
            channel,
            note: first,
            velocity: second,
        },
        1 => MidiMessage::NoteOff {
            channel,
            note: first,
        },
        2 => MidiMessage::ControlChange {
            channel,
            controller: first,
            value: second,
        },
        4 => MidiMessage::ChannelPressure {
            channel,
            value: first,
        },
        5 => MidiMessage::KeyPressure {
            channel,
            note: first,
            value: second,
        },
        _ => MidiMessage::PitchBend {
            channel,
            value: i16::from_be_bytes([first, second]),
        },
    };
    (MidiSourceId(i32::from_be_bytes([a, b, c, d])), message)
}
