//! Gives each pad of a drum rack its own notes.
//!
//! ```text
//!                  ┌→ pad
//! player + dealer ─┼→ pad
//!                  └→ pad
//! ```
//!
//! The rack has one player. Its device is a [`Dealer`], which makes no sound. It writes the
//! events of each pad in a list, with their samples. Each pad is a [`PadNode`] that reads its
//! own list and plays its own instrument. In the graph, a pad must run after the player, so
//! that the list is complete.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::device::{
    Device, DeviceDescriptor, DeviceEvent, DeviceKind, EventBuffer, NoteKey, ParameterId,
    ProcessConfig, ProcessContext, Tail, TimedEvent,
};
use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};
use crate::song_time::SongTime;
use crate::spsc::{Consumer, Producer, channel};
use crate::swell::Swell;

/// How many events of one pad fit in its list. It is read once for each block.
const EVENTS: usize = 1_024;
/// How many changes to controls can wait for the next block.
const MESSAGE_QUEUE: usize = 64;
/// How many notes an instrument can send on in one call. Nothing receives them yet.
const SENT: usize = 256;
/// How many changes to the pads can wait for the next block.
const TABLES: usize = 8;
/// How many notes can be down at once. A player holds up to 128 from the song, 32 live ones
/// and a preview.
const NOTES: usize = 256;
/// A time that never comes.
const NEVER: u64 = u64::MAX;

/// The events of one pad. The dealer writes them, and the pad reads them later in the same
/// block.
struct List {
    /// No other pad of this dealer has or had this one.
    id: u32,
    // Relaxed is enough for all of these: the graph makes sure that a node runs after the
    // ones it reads from, and that it sees what they wrote. The dealer is also sure to see
    // what the pad wrote in an earlier block. If it did not, it would only find less room.
    /// How many events were ever written, and how many of them the pad has read. The one
    /// with number `n` is at `n % EVENTS`.
    written: AtomicU64,
    read: AtomicU64,
    places: Box<[Place]>,
    /// Only the dealer uses these: when the pad was last hit, and when it was last cut.
    hit: AtomicU64,
    cut: AtomicU64,
    /// Too much came at once, so notes are left out until there is room.
    full: AtomicBool,
}

struct Place {
    /// In samples since the dealer began.
    time: AtomicU64,
    /// See [`Dealt::packed`].
    event: AtomicU64,
}

/// What a dealer tells a pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dealt {
    On {
        key: NoteKey,
        pitch: u8,
        velocity: u8,
    },
    Off {
        key: NoteKey,
    },
    /// A hit on the same sample comes after this, whichever was written first.
    Cut,
    /// Ends everything that was written before it.
    Stop,
}

impl Dealt {
    /// The kind is in the last 2 bits. Then come 8 for the velocity, 8 for the pitch and 32
    /// for the key.
    fn packed(self) -> u64 {
        match self {
            Self::On {
                key,
                pitch,
                velocity,
            } => u64::from(key.0) << 18 | u64::from(pitch) << 10 | u64::from(velocity) << 2,
            Self::Off { key } => u64::from(key.0) << 18 | 1,
            Self::Cut => 2,
            Self::Stop => 3,
        }
    }

    fn unpacked(bits: u64) -> Self {
        // These casts only keep the bits that belong to each part.
        let key = NoteKey((bits >> 18) as u32);
        match bits & 3 {
            0 => Self::On {
                key,
                pitch: (bits >> 10) as u8,
                velocity: (bits >> 2) as u8,
            },
            1 => Self::Off { key },
            2 => Self::Cut,
            _ => Self::Stop,
        }
    }

    fn event(self) -> DeviceEvent {
        match self {
            Self::On {
                key,
                pitch,
                velocity,
            } => DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            },
            Self::Off { key } => DeviceEvent::NoteOff { key },
            Self::Cut | Self::Stop => DeviceEvent::Cut,
        }
    }
}

impl List {
    fn new(id: u32) -> Self {
        let place = |_| Place {
            time: AtomicU64::new(0),
            event: AtomicU64::new(0),
        };
        Self {
            id,
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
            places: (0..EVENTS).map(place).collect(),
            hit: AtomicU64::new(NEVER),
            cut: AtomicU64::new(NEVER),
            full: AtomicBool::new(false),
        }
    }

    fn place(&self, number: u64) -> Option<&Place> {
        self.places.get((number % EVENTS as u64) as usize)
    }

    /// Writes an event, if there is room. The last place is only for a `Stop`, so that no
    /// note can sound for ever because its end did not fit. Real-time safe.
    fn write(&self, time: u64, event: Dealt) {
        // Relaxed: see `List`. This also applies to everything below.
        let written = self.written.load(Ordering::Relaxed);
        let waiting = written.wrapping_sub(self.read.load(Ordering::Relaxed));
        let room = (EVENTS as u64).saturating_sub(waiting);
        let event = if room > 1 {
            self.full.store(false, Ordering::Relaxed);
            event
        } else if room == 1 && !self.full.swap(true, Ordering::Relaxed) {
            Dealt::Stop
        } else {
            return;
        };
        match event {
            Dealt::On { .. } => self.hit.store(time, Ordering::Relaxed),
            Dealt::Cut => self.cut.store(time, Ordering::Relaxed),
            Dealt::Stop => self.hit.store(NEVER, Ordering::Relaxed),
            Dealt::Off { .. } => {}
        }
        if let Some(place) = self.place(written) {
            place.time.store(time, Ordering::Relaxed);
            place.event.store(event.packed(), Ordering::Relaxed);
            self.written
                .store(written.wrapping_add(1), Ordering::Relaxed);
        }
    }

    /// Cuts the pad, unless nothing can be sounding there. Then a busy pad cannot fill the
    /// lists of those that it cuts. Real-time safe.
    fn cut(&self, time: u64) {
        // Relaxed: see `List`.
        let hit = self.hit.load(Ordering::Relaxed);
        let cut = self.cut.load(Ordering::Relaxed);
        // A hit on the same sample as a cut comes after it, so it still sounds.
        let sounds = hit != NEVER && (cut == NEVER || hit >= cut);
        if sounds && cut != time {
            self.write(time, Dealt::Cut);
        }
    }

    /// The event with this number, and its time.
    fn get(&self, number: u64) -> Option<(u64, Dealt)> {
        let place = self.place(number)?;
        // Relaxed: see `List`.
        let event = Dealt::unpacked(place.event.load(Ordering::Relaxed));
        Some((place.time.load(Ordering::Relaxed), event))
    }
}

/// Which note plays which pad, and which pads it cuts.
struct Table {
    lines: Vec<Line>,
    /// For each pitch, the place of its line.
    hits: [Option<u16>; 128],
}

struct Line {
    list: Arc<List>,
    /// The places of the lines that a hit here cuts.
    cuts: Vec<u16>,
}

/// What a [`Dealer`] needs to know about one pad.
pub struct PadLine<'a> {
    pub pad: &'a PadControls,
    /// The note that plays it, if any does. If two have the same, the last one gets it.
    pub note: Option<u8>,
    /// A hit on any of these cuts this pad. They are places in the list that this is in.
    pub cut_by: Vec<usize>,
}

/// The dealer has not kept up, or is not running. Try again later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DealerBusy;

impl fmt::Display for DealerBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the drum rack is not keeping up")
    }
}

impl std::error::Error for DealerBusy {}

/// For the thread that edits. Says which note plays which pad, and which pads it cuts.
pub struct DealerControls {
    tables: Producer<Box<Table>>,
    old: Consumer<Box<Table>>,
    clock: Arc<AtomicU64>,
    next_id: u32,
}

impl DealerControls {
    /// Makes a pad for this dealer, with its instrument. It plays nothing before
    /// [`set_pads`](Self::set_pads) has a line for it. `time` is that of the dealer's player.
    ///
    /// Never ask the node for more than `max_frames` samples at once. In the graph, it must
    /// run after the player.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    pub fn new_pad(
        &mut self,
        sample_rate: f64,
        max_frames: usize,
        mut device: Box<dyn Device>,
        time: Arc<SongTime>,
    ) -> (PadNode, PadControls) {
        check_sample_rate(sample_rate);
        device.prepare(&ProcessConfig {
            sample_rate,
            max_frames,
        });
        let list = Arc::new(List::new(self.next_id));
        self.next_id = self.next_id.wrapping_add(1);
        let (messages_in, messages_out) = channel(MESSAGE_QUEUE);
        let controls = PadControls {
            list: Arc::clone(&list),
            messages: messages_in,
            descriptor: device.descriptor(),
            latency: device.latency_samples(),
        };
        let node = PadNode {
            device,
            list,
            read: 0,
            clock: Arc::clone(&self.clock),
            time,
            swell: Swell::new(sample_rate),
            messages: messages_out,
            events: EventBuffer::new(MESSAGE_QUEUE + EVENTS),
            due: EventBuffer::new(MESSAGE_QUEUE + EVENTS),
            sent: EventBuffer::new(SENT),
        };
        (node, controls)
    }

    /// Replaces every line. From the start of the next block, notes go to these pads. A note
    /// that is already down still ends on the pad where it started, if that has a line.
    pub fn set_pads(&mut self, pads: &[PadLine<'_>]) -> Result<(), DealerBusy> {
        self.collect_garbage();
        if !self.tables.has_room(1) {
            return Err(DealerBusy);
        }
        let mut hits = [None; 128];
        // There are never that many pads.
        let place = |i: usize| u16::try_from(i).ok();
        for (i, line) in pads.iter().enumerate() {
            let note = line.note.and_then(|note| hits.get_mut(usize::from(note)));
            if let Some(hit) = note {
                *hit = place(i);
            }
        }
        let line = |(i, line): (usize, &PadLine<'_>)| {
            let cut = pads.iter().enumerate();
            let cut = cut.filter(|(other, line)| *other != i && line.cut_by.contains(&i));
            Line {
                list: Arc::clone(&line.pad.list),
                cuts: cut.filter_map(|(other, _)| place(other)).collect(),
            }
        };
        let lines = pads.iter().enumerate().map(line).collect();
        let sent = self.tables.push(Box::new(Table { lines, hits }));
        sent.map_err(|_| DealerBusy)
    }

    /// Frees what the dealer no longer uses.
    pub fn collect_garbage(&mut self) {
        while self.old.pop().is_some() {}
    }
}

/// Gives each pad its own events. The device of a rack's player. Silent itself.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct Dealer {
    tables: Consumer<Box<Table>>,
    table: Option<Box<Table>>,
    old: Producer<Box<Table>>,
    /// An old table that has not been sent back yet, because the queue was full.
    retired: Option<Box<Table>>,
    /// The notes that are down, and the list where each started.
    notes: [Option<(NoteKey, u32)>; NOTES],
    /// How many samples the dealer has been asked for. It also tells the pads, once each
    /// part of the block is done.
    done: u64,
    clock: Arc<AtomicU64>,
}

impl Dealer {
    /// Begins without any pads.
    // Without controls, it could never have any.
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> (Dealer, DealerControls) {
        let (tables_in, tables_out) = channel(TABLES);
        let (old_in, old_out) = channel(TABLES);
        let clock = Arc::new(AtomicU64::new(0));
        let dealer = Dealer {
            tables: tables_out,
            table: None,
            old: old_in,
            retired: None,
            notes: [None; NOTES],
            done: 0,
            clock: Arc::clone(&clock),
        };
        let controls = DealerControls {
            tables: tables_in,
            old: old_out,
            clock,
            next_id: 0,
        };
        (dealer, controls)
    }

    /// Takes the latest table. Real-time safe, because the old one is sent back.
    fn read_tables(&mut self) {
        for _ in 0..TABLES {
            if let Some(old) = self.retired.take()
                && let Err(old) = self.old.push(old)
            {
                self.retired = Some(old);
                return;
            }
            let Some(table) = self.tables.pop() else {
                return;
            };
            self.retired = self.table.replace(table);
        }
    }

    fn deal(&mut self, time: u64, event: DeviceEvent) {
        let Some(table) = &self.table else { return };
        match event {
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                let hit = table.hits.get(usize::from(pitch)).copied().flatten();
                let Some(line) = hit.and_then(|i| table.lines.get(usize::from(i))) else {
                    return;
                };
                for cut in &line.cuts {
                    if let Some(line) = table.lines.get(usize::from(*cut)) {
                        line.list.cut(time);
                    }
                }
                let event = Dealt::On {
                    key,
                    pitch,
                    velocity,
                };
                line.list.write(time, event);
                if let Some(free) = self.notes.iter_mut().find(|note| note.is_none()) {
                    *free = Some((key, line.list.id));
                }
            }
            DeviceEvent::NoteOff { key } => {
                let mut notes = self.notes.iter_mut();
                let note = notes.find(|note| note.is_some_and(|(other, _)| other == key));
                let Some((_, id)) = note.and_then(Option::take) else {
                    // No pad has this note.
                    return;
                };
                if let Some(line) = table.lines.iter().find(|line| line.list.id == id) {
                    line.list.write(time, Dealt::Off { key });
                }
            }
            DeviceEvent::Cut => {
                for line in &table.lines {
                    line.list.cut(time);
                }
            }
            // It has no parameters. Drums ignore both wheels, pressure and how single notes
            // move, as in the drum kit.
            DeviceEvent::SetParameter { .. }
            | DeviceEvent::Join { .. }
            | DeviceEvent::LetGoKept
            | DeviceEvent::Bend { .. }
            | DeviceEvent::Wheel { .. }
            | DeviceEvent::Pressure { .. }
            | DeviceEvent::MoveNote { .. } => {}
        }
    }
}

impl Device for Dealer {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            id: "freequency.drum-rack".into(),
            name: "Drum rack".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    fn prepare(&mut self, _: &ProcessConfig) {}

    fn process(&mut self, context: ProcessContext<'_>) {
        let frames = context.output.len();
        context.output.both(|output| output.fill(0.0));
        self.read_tables();
        for TimedEvent { frame, event } in context.events {
            // The cast cannot lose anything, because a `usize` has at most 64 bits.
            self.deal(self.done + (*frame).min(frames) as u64, *event);
        }
        self.done += frames as u64;
        // Relaxed: see `List`.
        self.clock.store(self.done, Ordering::Relaxed);
    }

    fn reset(&mut self) {
        self.notes = [None; NOTES];
        for line in self.table.iter().flat_map(|table| &table.lines) {
            line.list.write(self.done, Dealt::Stop);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(0)
    }
}

/// Controls a [`PadNode`] from another thread.
pub struct PadControls {
    list: Arc<List>,
    messages: Producer<(ParameterId, f32)>,
    descriptor: Arc<DeviceDescriptor>,
    latency: u32,
}

impl PadControls {
    /// Takes effect at the start of the next block, limited to what the parameter allows.
    /// This ignores a parameter that the instrument does not have, and a value that is not a
    /// number.
    pub fn set_parameter(&mut self, id: ParameterId, value: f32) -> Result<(), DealerBusy> {
        let mut parameters = self.descriptor.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id == id);
        match parameter.and_then(|parameter| parameter.limit(value)) {
            Some(value) => self.messages.push((id, value)).map_err(|_| DealerBusy),
            None => Ok(()),
        }
    }

    /// The instrument's description, for drawing its controls.
    pub fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    /// How late the instrument's sound comes out. It never changes.
    pub fn latency_samples(&self) -> u32 {
        self.latency
    }
}

/// Plays one pad's instrument from what the dealer wrote.
///
/// It takes no notice of the sound of the nodes that it reads, but it must read the dealer's
/// player so that it runs after it.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct PadNode {
    device: Box<dyn Device>,
    list: Arc<List>,
    /// How many events it has read.
    read: u64,
    /// How far the dealer has got, which is the end of this block.
    clock: Arc<AtomicU64>,
    time: Arc<SongTime>,
    swell: Swell,
    messages: Consumer<(ParameterId, f32)>,
    /// Everything in this block, and then one part of it.
    events: EventBuffer,
    due: EventBuffer,
    sent: EventBuffer,
}

impl PadNode {
    /// Fills the list of events for a block of this length.
    fn read_events(&mut self, frames: usize) {
        self.events.clear();
        for _ in 0..MESSAGE_QUEUE {
            let Some((id, value)) = self.messages.pop() else {
                break;
            };
            let event = DeviceEvent::SetParameter { id, value };
            // There is always room, here and below.
            let _ = self.events.push(TimedEvent { frame: 0, event });
        }
        // Relaxed: see `List`. This also applies to everything below.
        let begin = (self.clock.load(Ordering::Relaxed)).saturating_sub(frames as u64);
        let written = self.list.written.load(Ordering::Relaxed);
        while self.read != written {
            let Some((time, _)) = self.list.get(self.read) else {
                break;
            };
            // Those on the same sample, of which there is at least one.
            let mut end = self.read.wrapping_add(1);
            while end != written && self.list.get(end).is_some_and(|(other, _)| other == time) {
                end = end.wrapping_add(1);
            }
            // The engine has only just begun to play this pad, so it missed the start.
            if let Some(frame) = time.checked_sub(begin) {
                self.add(frame as usize, end, |event| event == Dealt::Cut);
                self.add(frame as usize, end, |event| event != Dealt::Cut);
            }
            self.read = end;
        }
        self.list.read.store(self.read, Ordering::Relaxed);
    }

    /// Adds the events up to this number that pass the check.
    fn add(&mut self, frame: usize, end: u64, check: impl Fn(Dealt) -> bool) {
        let mut number = self.read;
        while number != end {
            if let Some((_, event)) = self.list.get(number)
                && check(event)
            {
                let event = event.event();
                let _ = self.events.push(TimedEvent { frame, event });
            }
            number = number.wrapping_add(1);
        }
    }
}

impl Node for PadNode {
    fn process(&mut self, _: &[Stereo<'_>], mut whole: StereoMut<'_>) {
        let mut output = whole.reborrow();
        let frames = output.len();
        self.read_events(frames);
        let mut events = self.events.events();
        let mut parts = self.time.parts().peekable();
        let mut done = 0;
        while let Some((_, transport)) = parts.next() {
            // The last part lasts until the end.
            let next = parts.peek().map(|(frame, _)| *frame);
            let end = next.unwrap_or(frames).clamp(done, frames);
            // What happens where a part ends belongs to the next one.
            let count = match next {
                Some(_) => events.partition_point(|event| event.frame < end),
                None => events.len(),
            };
            let (now, later) = events.split_at_checked(count).unwrap_or((events, &[]));
            events = later;
            // A part that is over at once would only repeat work, but events must arrive.
            if end == done && now.is_empty() {
                continue;
            }
            self.due.clear();
            for TimedEvent { frame, event } in now {
                let frame = frame.saturating_sub(done);
                // There is as much room as in the whole list.
                let _ = self.due.push(TimedEvent {
                    frame,
                    event: *event,
                });
            }
            self.sent.clear();
            self.device.process(ProcessContext {
                inputs: &[],
                output: output.take(end - done),
                events: self.due.events(),
                sent: &mut self.sent,
                transport,
            });
            done = end;
        }
        self.swell.apply(&self.time.swell, whole);
    }

    fn silence(&mut self) {
        self.device.reset();
        // The dealer runs first, and has just written that everything ends. Nothing is left that
        // could. Relaxed: see `List`.
        self.read = self.list.written.load(Ordering::Relaxed);
        self.list.read.store(self.read, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, mpsc};
    use std::thread;

    use super::*;
    use crate::device::Transport;
    use crate::engine::Engine;
    use crate::engine::tests::heap_calls;
    use crate::nodes::{Mix, Synth};
    use crate::plan::{GraphSpec, NodeId, compile};
    use crate::player::{
        LiveAction, LiveKey, LiveNote, Movement, Pattern, PatternNote, Player, PlayerControls,
        Sounding,
    };
    use crate::workers::WorkerHandle;

    const RATE: f64 = 48_000.0;
    const MOST_FRAMES: usize = 4_096;

    #[derive(Default)]
    struct Log {
        samples: usize,
        /// Each event with its sample.
        events: Vec<(usize, DeviceEvent)>,
        /// The time at every sample.
        times: Vec<Transport>,
    }

    /// Writes down what happens. It uses the heap to do so.
    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Log>>);

    impl Recorder {
        fn events(&self) -> Vec<(usize, DeviceEvent)> {
            self.0.lock().unwrap().events.clone()
        }
    }

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut log = self.0.lock().unwrap();
            let at = log.samples;
            let events = context.events.iter();
            log.events
                .extend(events.map(|event| (at + event.frame, event.event)));
            let start = context.transport;
            let frames = context.output.len();
            log.times.extend((0..frames).map(|frame| Transport {
                position: match start.playing {
                    true => start.position + frame as f64 * start.bpm / 60.0 / RATE,
                    false => start.position,
                },
                ..start
            }));
            log.samples += frames;
            context.output.both(|output| output.fill(0.0));
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    /// A rack without an engine.
    struct Rack {
        player: Player,
        controls: PlayerControls,
        dealer: DealerControls,
        pads: Vec<(PadNode, PadControls, Recorder)>,
    }

    impl Rack {
        fn new(pads: usize) -> Self {
            let (dealer, dealer_controls) = Dealer::new();
            let (player, controls) = Player::new(RATE, MOST_FRAMES, Box::new(dealer));
            let mut rack = Self {
                player,
                controls,
                dealer: dealer_controls,
                pads: Vec::new(),
            };
            (0..pads).for_each(|_| rack.add());
            rack
        }

        fn add(&mut self) {
            let recorder = Recorder::default();
            let device = Box::new(recorder.clone());
            let time = self.player.song_time();
            let (node, controls) = self.dealer.new_pad(RATE, MOST_FRAMES, device, time);
            self.pads.push((node, controls, recorder));
        }

        /// The note of each pad, and the pads that cut it.
        fn set(&mut self, lines: &[(Option<u8>, &[usize])]) {
            let lines = lines.iter().zip(&self.pads);
            let lines: Vec<_> = lines
                .map(|((note, cut_by), (_, pad, _))| PadLine {
                    pad,
                    note: *note,
                    cut_by: cut_by.to_vec(),
                })
                .collect();
            self.dealer.set_pads(&lines).unwrap();
        }

        fn run(&mut self, frames: usize, block: usize) {
            let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
            for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
                self.player.process(&[], StereoMut { left, right });
                assert!(left.iter().chain(&*right).all(|s| *s == 0.0));
                for (pad, ..) in &mut self.pads {
                    pad.process(&[], StereoMut { left, right });
                }
            }
        }

        fn live(&mut self, key: u64, action: LiveAction) {
            let note = LiveNote {
                key: LiveKey(key),
                time_nanos: 0,
                action,
            };
            self.controls.play_live(note).unwrap();
        }

        fn events(&self, pad: usize) -> Vec<(usize, DeviceEvent)> {
            self.pads[pad].2.events()
        }

        /// The samples of the hits, the ends and the cuts of a pad.
        fn heard(&self, pad: usize) -> [Vec<usize>; 3] {
            let mut heard = [vec![], vec![], vec![]];
            for (at, event) in self.events(pad) {
                heard[match event {
                    DeviceEvent::NoteOn { .. } => 0,
                    DeviceEvent::NoteOff { .. } => 1,
                    DeviceEvent::Cut => 2,
                    DeviceEvent::SetParameter { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::MoveNote { .. } => panic!("nobody sent one"),
                }]
                .push(at);
            }
            heard
        }
    }

    fn start(pitch: u8) -> LiveAction {
        let velocity = 100;
        LiveAction::Start { pitch, velocity }
    }

    /// Times are in samples.
    fn note(pitch: u8, start: i64, length: i64) -> PatternNote {
        PatternNote {
            pitch,
            velocity: 1 + pitch % 127,
            start,
            length,
        }
    }

    fn pattern(notes: &[PatternNote], end: i64, repeats: bool) -> Pattern {
        Pattern::new(notes, end, repeats.then_some(0..end), 1.0, 24_000).unwrap()
    }

    fn play(controls: &mut PlayerControls, pattern: Pattern) {
        controls.set_pattern(pattern).unwrap();
        controls.play_from(0, Sounding::default()).unwrap();
    }

    #[test]
    fn every_event_fits_into_its_place_in_the_list() {
        for key in [0, 1, 0x1234_5678, u32::MAX].map(NoteKey) {
            for pitch in 0..=255 {
                let velocity = 255 - pitch;
                let on = Dealt::On {
                    key,
                    pitch,
                    velocity,
                };
                assert_eq!(Dealt::unpacked(on.packed()), on);
            }
            let off = Dealt::Off { key };
            assert_eq!(Dealt::unpacked(off.packed()), off);
        }
        for event in [Dealt::Cut, Dealt::Stop] {
            assert_eq!(Dealt::unpacked(event.packed()), event);
        }
    }

    #[test]
    fn each_event_reaches_only_its_pad_on_its_own_sample() {
        // The loop lasts 1,003 samples, so it hardly ever ends with a block. At its end, every
        // pitch at once ends and starts again, which is more than the player's list holds.
        let end = 1_003;
        let mut notes: Vec<_> = (0..128).map(|pitch| note(pitch, 0, 500)).collect();
        notes.extend((0..128).map(|pitch| note(pitch, 600 + i64::from(pitch), end - 730)));
        let (pads, frames) = if cfg!(miri) { (16, 1_100) } else { (64, 5_000) };
        let blocks: &[usize] = if cfg!(miri) {
            &[64, 1_000]
        } else {
            &[1, 7, 64, 1_000]
        };
        for &block in blocks {
            let whole = Recorder::default();
            let (mut player, mut controls) =
                Player::new(RATE, MOST_FRAMES, Box::new(whole.clone()));
            play(&mut controls, pattern(&notes, end, true));
            let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
            for (left, right) in left.chunks_mut(block).zip(right.chunks_mut(block)) {
                player.process(&[], StereoMut { left, right });
            }

            let mut rack = Rack::new(pads);
            // Every second pitch has a pad, in a mixed order.
            let pitch = |pad: usize| (pad * 37 % 64 * 2) as u8;
            let lines: Vec<(_, &[usize])> =
                (0..pads).map(|pad| (Some(pitch(pad)), &[][..])).collect();
            rack.set(&lines);
            play(&mut rack.controls, pattern(&notes, end, true));
            rack.run(frames, block);
            let mut dealt = 0;
            for pad in 0..pads {
                let mut keys = Vec::new();
                let mut expected = whole.events();
                expected.retain(|(_, event)| match event {
                    DeviceEvent::NoteOn { key, pitch: p, .. } => {
                        let own = *p == pitch(pad);
                        keys.extend(own.then_some(*key));
                        own
                    }
                    DeviceEvent::NoteOff { key } => keys.contains(key),
                    _ => panic!("nobody sent one"),
                });
                assert_eq!(rack.events(pad), expected, "pad {pad} at {block}");
                dealt += expected.len();
                // Each pad has the same time as the player's device.
                let (own, whole) = (&rack.pads[pad].2.0, whole.0.lock().unwrap());
                for (own, whole) in own.lock().unwrap().times.iter().zip(&whole.times) {
                    assert_eq!((own.playing, own.bpm), (whole.playing, whole.bpm));
                    assert!((own.position - whole.position).abs() < 1e-9);
                }
            }
            assert!(dealt > pads * 3, "{dealt}");
        }
    }

    #[test]
    fn a_pad_cuts_those_that_name_it_on_the_exact_sample() {
        // The first cuts the second and third, and the third cuts the first.
        let lines: [(_, &[usize]); 4] = [
            (Some(42), &[2]),
            (Some(46), &[0]),
            (Some(48), &[0]),
            (Some(50), &[]),
        ];
        let notes = [
            note(46, 10, 5),
            note(50, 20, 500),
            note(42, 333, 1),
            note(48, 400, 10),
            // Nothing sounds there any more, apart from the first.
            note(48, 500, 10),
        ];
        let blocks: &[usize] = if cfg!(miri) {
            &[64, 1_000]
        } else {
            &[1, 7, 64, 1_000]
        };
        for &block in blocks {
            let mut rack = Rack::new(4);
            rack.set(&lines);
            play(&mut rack.controls, pattern(&notes, 1_000, false));
            rack.run(1_000, block);
            assert_eq!(rack.heard(0), [vec![333], vec![334], vec![400]]);
            assert_eq!(rack.heard(1), [vec![10], vec![15], vec![333]]);
            assert_eq!(rack.heard(2), [vec![400, 500], vec![410, 510], vec![]]);
            assert_eq!(rack.heard(3), [vec![20], vec![520], vec![]]);
        }
    }

    /// Whichever note is lower, a hit on the same sample as a cut is heard.
    #[test]
    fn a_cut_comes_before_a_new_hit_on_the_same_sample() {
        for (cutting, other) in [(42, 46), (46, 42)] {
            let mut rack = Rack::new(2);
            rack.set(&[(Some(cutting), &[]), (Some(other), &[0])]);
            let first = note(other, 5, 10);
            let both = [note(other, 100, 10), note(cutting, 100, 10)];
            let later = note(cutting, 200, 10);
            let notes = [first, both[0], both[1], later];
            play(&mut rack.controls, pattern(&notes, 1_000, false));
            rack.run(1_000, 64);
            let events = rack.events(1);
            let at_100: Vec<_> = events.iter().filter(|(at, _)| *at == 100).collect();
            assert!(matches!(
                at_100[..],
                [(_, DeviceEvent::Cut), (_, DeviceEvent::NoteOn { .. })]
            ));
            // The one that was heard can still be cut.
            assert_eq!(rack.heard(1)[2], [100, 200]);
        }
    }

    #[test]
    fn live_notes_reach_their_pads_too() {
        let mut rack = Rack::new(2);
        rack.set(&[(Some(42), &[]), (Some(46), &[0])]);
        rack.live(1, start(46));
        // Nobody plays this one.
        rack.live(2, start(47));
        rack.run(100, 100);
        rack.live(3, start(42));
        rack.live(1, LiveAction::End);
        rack.live(2, LiveAction::End);
        rack.run(100, 100);
        rack.controls.preview(46, 100).unwrap();
        rack.run(100, 100);
        assert_eq!(rack.heard(0), [vec![100], vec![], vec![]]);
        assert_eq!(rack.heard(1), [vec![0, 200], vec![100], vec![100]]);
    }

    /// Plays a steady sound of 1.
    struct Steady;

    impl Device for Steady {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Recorder::default().descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(1.0);
            context.output.right.fill(1.0);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    #[test]
    fn the_pedals_of_the_player_move_the_level_of_every_pad() {
        let mut rack = Rack::new(0);
        let time = rack.player.song_time();
        let new = |dealer: &mut DealerControls| {
            dealer.new_pad(RATE, MOST_FRAMES, Box::new(Steady), Arc::clone(&time))
        };
        let mut pads = [new(&mut rack.dealer), new(&mut rack.dealer)];
        let mut run = |rack: &mut Rack| {
            let (mut left, mut right) = ([0.0; 1_000], [0.0; 1_000]);
            let (left, right) = (&mut left[..], &mut right[..]);
            rack.player.process(&[], StereoMut { left, right });
            pads.each_mut().map(|(pad, _)| {
                pad.process(&[], StereoMut { left, right });
                assert!(left == right);
                left.to_vec()
            })
        };
        assert_eq!(run(&mut rack), [[1.0; 1_000], [1.0; 1_000]]);
        rack.live(1, LiveAction::Move(Movement::Volume(0)));
        for heard in run(&mut rack) {
            // It glides over 20 ms.
            assert!((heard[479] - 0.5).abs() < 1e-3);
            assert!(heard.is_sorted_by(|a, b| a >= b));
            assert!(heard[960..].iter().all(|sample| *sample == 0.0));
        }
        assert_eq!(run(&mut rack), [[0.0; 1_000], [0.0; 1_000]]);
    }

    #[test]
    fn a_note_ends_on_the_pad_where_it_started() {
        let mut rack = Rack::new(3);
        rack.set(&[(Some(40), &[]), (Some(41), &[])]);
        rack.live(1, start(40));
        rack.live(2, start(41));
        rack.run(10, 10);
        // The first now has another note, its own goes to a new pad, and the second is gone.
        rack.set(&[(Some(41), &[]), (None, &[]), (Some(40), &[])]);
        rack.run(10, 10);
        rack.live(1, LiveAction::End);
        rack.live(3, start(40));
        rack.live(4, start(41));
        rack.run(10, 10);
        rack.live(2, LiveAction::End);
        rack.live(3, LiveAction::End);
        rack.run(10, 10);
        assert_eq!(rack.heard(0), [vec![0, 20], vec![20], vec![]]);
        // It takes no new notes, but is still told of the end of its own.
        assert_eq!(rack.heard(1), [vec![0], vec![30], vec![]]);
        assert_eq!(rack.heard(2), [vec![20], vec![30], vec![]]);
    }

    /// Only a damaged or silly song has this many. Some are left out, but none sticks.
    #[test]
    fn with_more_events_than_fit_no_note_sticks() {
        let mut rack = Rack::new(2);
        rack.set(&[(Some(40), &[]), (Some(41), &[])]);
        let mut notes: Vec<_> = (0..1_000).map(|i| note(40, i * 2, 1)).collect();
        notes.extend([note(41, 0, 1_999), note(40, 3_000, 700)]);
        play(&mut rack.controls, pattern(&notes, 4_096, false));
        rack.run(4_096, 2_048);
        let events = rack.events(0);
        // The first block has 2,000 events for it. The last one that fits is a cut.
        let first: Vec<_> = events.iter().filter(|(at, _)| *at < 2_048).collect();
        assert_eq!(first.len(), EVENTS);
        assert!(matches!(first[EVENTS - 1], (1_023, DeviceEvent::Cut)));
        assert!(matches!(
            first[EVENTS - 2],
            (1_022, DeviceEvent::NoteOn { .. })
        ));
        // Then all is as before.
        let [starts, ends, _] = rack.heard(0);
        assert_eq!((starts.last(), ends.last()), (Some(&3_000), Some(&3_700)));
        // The other pad did not notice.
        assert_eq!(rack.heard(1), [vec![0], vec![1_999], vec![]]);
    }

    #[test]
    fn a_pad_that_cuts_all_the_time_cannot_fill_another_list() {
        let mut rack = Rack::new(2);
        rack.set(&[(Some(40), &[]), (Some(41), &[0])]);
        let mut notes: Vec<_> = (0..1_000).map(|i| note(40, i * 2, 1)).collect();
        notes.push(note(41, 101, 3_000));
        play(&mut rack.controls, pattern(&notes, 4_096, false));
        rack.run(4_096, 4_096);
        assert_eq!(rack.heard(1), [vec![101], vec![3_101], vec![102]]);
    }

    #[test]
    fn a_pad_that_joins_late_hears_nothing_old() {
        let mut rack = Rack::new(2);
        rack.set(&[(Some(40), &[]), (Some(41), &[])]);
        let late = rack.pads.pop().unwrap();
        let notes = [note(41, 5, 20), note(41, 150, 20), note(41, 199, 60)];
        play(&mut rack.controls, pattern(&notes, 1_000, false));
        rack.run(150, 50);
        rack.pads.push(late);
        rack.run(300, 50);
        assert_eq!(rack.heard(1), [vec![0, 49], vec![20, 109], vec![]]);
    }

    #[test]
    fn a_reset_ends_everything() {
        let (mut dealer, mut controls) = Dealer::new();
        let recorder = Recorder::default();
        let time = Arc::default();
        let (mut node, pad) = controls.new_pad(RATE, 64, Box::new(recorder.clone()), time);
        let line = PadLine {
            pad: &pad,
            note: Some(40),
            cut_by: vec![],
        };
        controls.set_pads(&[line]).unwrap();
        let (mut left, mut right) = ([0.0; 10], [0.0; 10]);
        let mut run = |dealer: &mut Dealer, events: &[TimedEvent]| {
            let mut output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            dealer.process(ProcessContext {
                inputs: &[],
                output: output.reborrow(),
                events,
                sent: &mut EventBuffer::new(0),
                transport: Transport {
                    playing: false,
                    bpm: 120.0,
                    position: 0.0,
                },
            });
            node.process(&[], output);
        };
        let key = NoteKey(1);
        let on = DeviceEvent::NoteOn {
            key,
            pitch: 40,
            velocity: 1,
        };
        run(
            &mut dealer,
            &[TimedEvent {
                frame: 3,
                event: on,
            }],
        );
        dealer.reset();
        let event = DeviceEvent::NoteOff { key };
        run(&mut dealer, &[TimedEvent { frame: 5, event }]);
        assert_eq!(recorder.events(), [(3, on), (10, DeviceEvent::Cut)]);
        // A cut of the whole rack does the same, once.
        run(
            &mut dealer,
            &[TimedEvent {
                frame: 0,
                event: on,
            }],
        );
        let event = DeviceEvent::Cut;
        run(
            &mut dealer,
            &[4, 7].map(|frame| TimedEvent { frame, event }),
        );
        assert_eq!(recorder.events()[2..], [(20, on), (34, event)]);
    }

    #[test]
    fn a_busy_dealer_says_so_and_nothing_uses_the_heap() {
        let (block, rounds) = if cfg!(miri) { (64, 11) } else { (256, 300) };
        let (dealer, mut dealer_controls) = Dealer::new();
        let (mut player, mut controls) = Player::new(RATE, block, Box::new(dealer));
        let mut pads: Vec<_> = (0..8)
            .map(|_| {
                let synth = Box::new(Synth::new(RATE).0);
                dealer_controls.new_pad(RATE, block, synth, player.song_time())
            })
            .collect();
        let notes: Vec<_> = (0..500).map(|i| note(40 + i as u8 % 8, i * 2, 9)).collect();
        play(&mut controls, pattern(&notes, 1_009, true));
        let mut heard = 0.0_f32;
        for round in 0..rounds {
            let mut set = || {
                let lines = pads.iter().enumerate().map(|(i, (_, pad))| PadLine {
                    pad,
                    note: Some(40 + ((i + round) % 9) as u8),
                    cut_by: vec![(i + 1) % 8],
                });
                let lines: Vec<_> = lines.collect();
                dealer_controls.set_pads(&lines)
            };
            if round % 10 == 0 {
                // Nothing runs, so in the end there is no room.
                let sent = (0..20).filter(|_| set().is_ok()).count();
                assert_eq!(sent, TABLES);
            } else {
                assert_eq!(set(), Ok(()));
            }
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            let calls = heap_calls(|| {
                let mut output = StereoMut {
                    left: &mut left[..block],
                    right: &mut right[..block],
                };
                player.process(&[], output.reborrow());
                for (pad, _) in &mut pads {
                    pad.process(&[], output.reborrow());
                    heard = output.left.iter().fold(heard, |peak, s| peak.max(s.abs()));
                }
            });
            assert_eq!(calls, 0);
        }
        assert!(heard > 0.01, "{heard}");
    }

    #[test]
    fn a_rack_sounds_the_same_on_any_number_of_threads() {
        let sound = |workers: usize| {
            let (sender, handles) = mpsc::channel();
            for _ in 0..workers {
                let sender = sender.clone();
                // It stops when the engine is dropped.
                thread::spawn(move || {
                    let (handle, mut worker) = WorkerHandle::for_this_thread();
                    sender.send(handle).unwrap();
                    worker.run();
                });
            }
            let handles = handles.iter().take(workers).collect();
            let (mut engine, mut controller) = Engine::with_workers(64, handles);
            let (dealer, mut dealer_controls) = Dealer::new();
            let (player, mut controls) = Player::new(RATE, 64, Box::new(dealer));
            let time = player.song_time();
            let mut nodes: Vec<(_, Box<dyn Node>)> = Vec::new();
            let mut pads = Vec::new();
            for id in 1..=4 {
                let synth = Box::new(Synth::new(RATE).0);
                let (node, pad) = dealer_controls.new_pad(RATE, 64, synth, Arc::clone(&time));
                nodes.push((NodeId(id), Box::new(node)));
                pads.push(pad);
            }
            let line = |(i, pad)| PadLine {
                pad,
                note: Some(40 + i as u8),
                cut_by: vec![3 - i],
            };
            let lines: Vec<_> = pads.iter().enumerate().map(line).collect();
            dealer_controls.set_pads(&lines).unwrap();
            let mut spec = vec![(NodeId(0), vec![])];
            spec.extend(nodes.iter().map(|(id, _)| (*id, vec![NodeId(0)])));
            spec.push((NodeId(9), nodes.iter().map(|(id, _)| *id).collect()));
            nodes.push((NodeId(0), Box::new(player)));
            nodes.push((NodeId(9), Box::new(Mix::new(1.0))));
            let spec = GraphSpec {
                nodes: spec,
                output: NodeId(9),
            };
            controller
                .submit(compile(&spec, 64).unwrap(), nodes)
                .unwrap();
            let notes: Vec<_> = (0..60).map(|i| note(40 + i as u8 % 4, i * 9, 20)).collect();
            play(&mut controls, pattern(&notes, 601, true));
            let frames = if cfg!(miri) { 700 } else { 20_000 };
            let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
            engine.render(&mut left, &mut right);
            assert_eq!(controller.failed_node(), None);
            left
        };
        let alone = sound(0);
        assert!(alone.iter().any(|s| s.abs() > 0.05));
        assert!(sound(3) == alone);
    }
}
