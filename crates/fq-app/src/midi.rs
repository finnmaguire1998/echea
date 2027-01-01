//! Turns MIDI into live notes, and follows which MIDI keyboards are connected.

use std::{
    ops::RangeInclusive,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use fq_engine::{
    live::LiveSender,
    player::{LiveAction, LiveKey, LiveNote, Movement},
    spsc::Producer,
};
use fq_platform::{
    clock,
    midi::{
        MidiError, MidiEvent, MidiFn, MidiInput, MidiMessage, MidiNews, MidiSource, MidiSourceId,
    },
};

use crate::{
    knobs::{self, Turned},
    touch::Touch,
};

/// Every key that a MIDI note can have. Letters and the pointer count up from 0.
pub const MIDI_KEYS: RangeInclusive<u64> = 1 << 63..=u64::MAX;

/// How often to look for a new keyboard while none is connected.
const FIND_KEYBOARDS: Duration = Duration::from_millis(500);
/// How often to look for news while one is.
const FOLLOW_KEYBOARDS: Duration = Duration::from_millis(100);
/// How often, if its notes light up the keys on the screen.
const LIGHT_KEYS: Duration = Duration::from_millis(30);
/// How long to show a message.
const NOTICE_TIME: Duration = Duration::from_secs(10);
/// The most characters of a keyboard's name to show.
const LONGEST_NAME: usize = 32;

/// The key of a note. It is always the same for this keyboard, channel and note, so nobody
/// has to remember which notes are held.
pub fn live_key(source: MidiSourceId, channel: u8, note: u8) -> LiveKey {
    // Bit 63, then 32 bits of source, 4 of channel and 7 of note.
    let source = u64::from(source.0.cast_unsigned());
    let (channel, note) = (u64::from(channel & 0x0F), u64::from(note & 0x7F));
    LiveKey(1 << 63 | source << 11 | channel << 7 | note)
}

/// Every key of one keyboard.
pub fn keys_of(source: MidiSourceId) -> RangeInclusive<u64> {
    live_key(source, 0, 0).0..=live_key(source, 15, 127).0
}

/// The controller numbers that MIDI gives to the modulation wheel and the sustain pedal.
const MODULATION: u8 = 1;
const SUSTAIN: u8 = 64;
/// A pedal is down from here on.
const DOWN: u8 = 64;

/// `None` for controllers that do nothing yet. Real-time safe.
pub fn live_note(event: MidiEvent) -> Option<LiveNote> {
    let (channel, note, action) = match event.message {
        MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        } => {
            let pitch = note;
            (channel, note, LiveAction::Start { pitch, velocity })
        }
        MidiMessage::NoteOff { channel, note } => (channel, note, LiveAction::End),
        MidiMessage::PitchBend { channel, value } => {
            (channel, 0, LiveAction::Move(Movement::Bend(value)))
        }
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } => {
            let movement = match controller {
                MODULATION => Movement::Wheel(value),
                SUSTAIN => Movement::Pedal(value >= DOWN),
                _ => return None,
            };
            (channel, 0, LiveAction::Move(movement))
        }
    };
    Some(LiveNote {
        key: live_key(event.source, channel, note),
        time_nanos: event.time_nanos,
        action,
    })
}

/// What to give to `MidiInput::start`. It is real-time safe. Notes go to the engine with the
/// loudness that `touch` gives them, which is a place in [`Touch::ALL`]. Knobs go to `turns`.
pub fn receiver(
    mut sender: LiveSender,
    touch: Arc<AtomicU8>,
    mut turns: Producer<Turned>,
) -> MidiFn {
    Box::new(move |event| {
        if let Some(turned) = knobs::turned(event) {
            // If there is no room, the window is far behind, and a later turn will tell it.
            let _ = turns.push(turned);
        }
        if let Some(mut note) = live_note(event) {
            if let LiveAction::Start { velocity, .. } = &mut note.action {
                let touch = Touch::ALL.get(usize::from(touch.load(Ordering::Relaxed)));
                *velocity = touch.copied().unwrap_or_default().velocity(*velocity);
            }
            sender.send(LiveNote {
                // Another program can send any time it likes.
                time_nanos: clock::recent(note.time_nanos),
                ..note
            });
        }
    })
}

/// The keyboards that are connected, and what to say about them.
#[derive(Default)]
pub struct Keyboards {
    input: Option<Box<dyn MidiInput>>,
    connected: Vec<MidiSource>,
    /// What to show, and when to stop showing it.
    notice: Option<(String, Instant)>,
}

/// A keyboard came or went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Connected,
    /// The notes that it was holding will never end by themselves.
    Disconnected(MidiSourceId),
}

impl Keyboards {
    /// MIDI input has started, or could not.
    pub fn started(&mut self, input: Result<Box<dyn MidiInput>, MidiError>) {
        match input {
            Ok(input) => self.input = Some(input),
            Err(MidiError::Unsupported) => {}
            Err(MidiError::System { .. }) => {
                self.tell("MIDI keyboards cannot be used. Restart Echea to try again.".into());
            }
        }
    }

    /// Stops listening.
    pub fn stop(&mut self) {
        self.input = None;
    }

    /// The next keyboard that came or went. Call this regularly.
    pub fn next_change(&mut self) -> Option<Change> {
        if matches!(self.notice, Some((_, until)) if Instant::now() >= until) {
            self.notice = None;
        }
        Some(match self.input.as_mut()?.next_news()? {
            MidiNews::Connected(source) => {
                self.tell(format!("{} is ready to play.", shortened(&source.name)));
                self.connected.retain(|other| other.id != source.id);
                self.connected.push(source);
                Change::Connected
            }
            MidiNews::Disconnected(id) => {
                let gone = self.connected.iter().position(|source| source.id == id);
                if let Some(index) = gone {
                    let name = shortened(&self.connected.remove(index).name);
                    self.tell(format!("{name} was disconnected."));
                }
                Change::Disconnected(id)
            }
        })
    }

    pub fn any_connected(&self) -> bool {
        !self.connected.is_empty()
    }

    pub fn message(&self) -> Option<&str> {
        self.notice.as_ref().map(|(text, _)| text.as_str())
    }

    /// How soon to look for news. `lights_keys` is whether notes light up keys that can be
    /// seen now.
    pub fn wake(&self, lights_keys: bool) -> Option<Duration> {
        let news = self.input.as_ref().map(|_| match self.any_connected() {
            true if lights_keys => LIGHT_KEYS,
            true => FOLLOW_KEYBOARDS,
            false => FIND_KEYBOARDS,
        });
        let notice = self.notice.as_ref();
        let notice = notice.map(|(_, until)| until.saturating_duration_since(Instant::now()));
        news.into_iter().chain(notice).min()
    }

    fn tell(&mut self, text: String) {
        self.notice = Some((text, Instant::now() + NOTICE_TIME));
    }

    /// Acts as if the message has been shown for long enough.
    #[cfg(test)]
    pub fn finish_notice(&mut self) {
        if let Some((_, until)) = &mut self.notice {
            *until = Instant::now();
        }
    }
}

/// A name that fits in a message. Keyboards can have names of any length.
fn shortened(name: &str) -> String {
    let characters = || name.chars().map(|c| if c.is_control() { ' ' } else { c });
    if characters().count() <= LONGEST_NAME {
        return characters().collect();
    }
    let start: String = characters().take(LONGEST_NAME - 1).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use fq_engine::{live::live_queue, spsc};

    use super::*;

    const SOURCES: [i32; 7] = [0, 1, -1, 1_271_519_959, -5, i32::MAX, i32::MIN];

    fn on(source: i32, time_nanos: u64, velocity: u8) -> MidiEvent {
        MidiEvent {
            source: MidiSourceId(source),
            time_nanos,
            message: MidiMessage::NoteOn {
                channel: 3,
                note: 60,
                velocity,
            },
        }
    }

    #[test]
    fn every_key_is_different() {
        let mut keys = HashSet::new();
        for source in SOURCES.map(MidiSourceId) {
            for (channel, note) in (0..16).flat_map(|c| (0..128).map(move |n| (c, n))) {
                let key = live_key(source, channel, note);
                assert!(MIDI_KEYS.contains(&key.0));
                assert!(keys.insert(key));
            }
        }
        let expected = 1 << 63 | 0xFFFF_FFFE << 11 | 2 << 7 | 5;
        assert_eq!(live_key(MidiSourceId(-2), 2, 5), LiveKey(expected));
        assert!(!MIDI_KEYS.contains(&0) && !MIDI_KEYS.contains(&((1 << 63) - 1)));
    }

    #[test]
    fn the_keys_of_a_keyboard_are_its_own() {
        for source in SOURCES {
            let keys = keys_of(MidiSourceId(source));
            assert_eq!(keys.end() - keys.start() + 1, 2_048);
            for (channel, note) in (0..16).flat_map(|c| (0..128).map(move |n| (c, n))) {
                let own = live_key(MidiSourceId(source), channel, note).0;
                assert!(keys.contains(&own));
                for neighbour in [source.wrapping_sub(1), source.wrapping_add(1)] {
                    let key = live_key(MidiSourceId(neighbour), channel, note).0;
                    assert!(!keys.contains(&key), "{source}");
                }
            }
        }
    }

    #[test]
    fn notes_the_pedal_and_both_wheels_are_played() {
        for velocity in 1..=127 {
            let note = live_note(on(7, 5, velocity)).unwrap();
            let pitch = 60;
            assert_eq!(note.action, LiveAction::Start { pitch, velocity });
            assert_eq!(note.time_nanos, 5);
            assert_eq!(note.key, live_key(MidiSourceId(7), 3, 60));
        }
        let with = |message| {
            live_note(MidiEvent {
                message,
                ..on(7, 5, 1)
            })
        };
        let (channel, note) = (3, 60);
        let off = with(MidiMessage::NoteOff { channel, note }).unwrap();
        assert_eq!(off.action, LiveAction::End);
        assert_eq!(off.key, live_key(MidiSourceId(7), 3, 60));
        let keys = keys_of(MidiSourceId(7));
        let moved = |message| {
            let note = with(message)?;
            assert!(keys.contains(&note.key.0));
            assert_eq!(note.time_nanos, 5);
            Some(note.action)
        };
        let control = |controller, value| {
            moved(MidiMessage::ControlChange {
                channel,
                controller,
                value,
            })
        };
        for value in 0..=127 {
            let pedal = LiveAction::Move(Movement::Pedal(value >= 64));
            assert_eq!(control(64, value), Some(pedal));
            let wheel = LiveAction::Move(Movement::Wheel(value));
            assert_eq!(control(1, value), Some(wheel));
        }
        for controller in (0..=127).filter(|c| ![1, 64].contains(c)) {
            assert_eq!(control(controller, 127), None, "{controller}");
        }
        for value in [-8_192, -1, 0, 1, 8_191] {
            let bend = LiveAction::Move(Movement::Bend(value));
            assert_eq!(moved(MidiMessage::PitchBend { channel, value }), Some(bend));
        }
    }

    #[test]
    fn long_names_are_shortened() {
        assert_eq!(shortened("Stage piano"), "Stage piano");
        let fits = "é".repeat(32);
        assert_eq!(shortened(&fits), fits);
        assert_eq!(shortened(&"é".repeat(33)), "é".repeat(31) + "…");
        assert_eq!(shortened("Two\nlines"), "Two lines");
    }

    /// Counts what this thread asks of the system's allocator, using the hook that Apple's
    /// own memory tools use.
    #[cfg(target_os = "macos")]
    fn heap_calls(work: impl FnOnce()) -> usize {
        use std::{
            ffi::c_void,
            sync::atomic::{AtomicPtr, AtomicUsize, Ordering},
        };

        type Hook = unsafe extern "C" fn(u32, usize, usize, usize, usize, u32);
        unsafe extern "C" {
            /// Called for each allocation and free, if it is not null.
            static mut malloc_logger: Option<Hook>;
            fn pthread_self() -> *mut c_void;
        }
        static WATCHED: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn hook(_: u32, _: usize, _: usize, _: usize, _: usize, _: u32) {
            // SAFETY: this has no requirements.
            if unsafe { pthread_self() } == WATCHED.load(Ordering::Relaxed) {
                CALLS.fetch_add(1, Ordering::Relaxed);
            }
        }
        // SAFETY: this has no requirements.
        WATCHED.store(unsafe { pthread_self() }, Ordering::Relaxed);
        // SAFETY: the system reads this pointer whole, and `hook` has the type it expects,
        // uses no memory and lives for ever.
        unsafe { (&raw mut malloc_logger).write_volatile(Some(hook)) };
        work();
        // SAFETY: as above.
        unsafe { (&raw mut malloc_logger).write_volatile(None) };
        CALLS.swap(0, Ordering::Relaxed)
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_receiver_uses_no_memory() {
        let counted = heap_calls(|| drop(std::hint::black_box(Box::new([1_u8; 100]))));
        assert_eq!(counted, 2, "the counter works");
        let (sender, mut keeper) = live_queue();
        // Every curve, and knobs that fill their queue.
        let touch = Arc::new(AtomicU8::new(0));
        let (turns, mut turned) = spsc::channel(8);
        let mut receive = receiver(sender, Arc::clone(&touch), turns);
        let now = clock::now_nanos();
        let calls = heap_calls(|| {
            // More than fit, with every kind of message and time.
            for i in 0..1_000 {
                touch.store((i % 4) as u8, Ordering::Relaxed);
                receive(on(i, [now, 0, u64::MAX][i as usize % 3], 100));
                let channel = 0;
                for message in [
                    MidiMessage::NoteOff { channel, note: 60 },
                    MidiMessage::PitchBend { channel, value: 1 },
                    MidiMessage::ControlChange {
                        channel,
                        controller: 1,
                        value: 1,
                    },
                    MidiMessage::ControlChange {
                        channel,
                        controller: 64,
                        value: 0,
                    },
                    MidiMessage::ControlChange {
                        channel,
                        controller: 74,
                        value: 1,
                    },
                ] {
                    receive(MidiEvent {
                        message,
                        ..on(i, now, 1)
                    });
                }
            }
        });
        assert_eq!(calls, 0);
        assert_eq!(std::iter::from_fn(|| turned.pop()).count(), 8);
        assert!(keeper.lost_an_end() && keeper.discard());
    }

    /// Start this, and then run the pretend keyboard's `--scale` until it has heard enough:
    ///
    /// ```text
    /// cargo test --release -p fq-app from_a_keyboard -- --ignored --nocapture
    /// cargo run --release -p fq-platform --example keyboard -- --scale
    /// ```
    #[test]
    #[ignore = "a measurement, which needs the pretend keyboard"]
    fn time_20_notes_from_a_keyboard() {
        use std::sync::mpsc::channel;

        use fq_platform::midi::SystemMidi;

        let (sender, _keeper) = live_queue();
        let (turns, _turned) = spsc::channel(8);
        let mut receive = receiver(sender, Arc::default(), turns);
        let (tell, times) = channel();
        let mut input = SystemMidi::new();
        let started = input.start(Box::new(move |event| {
            receive(event);
            if matches!(event.message, MidiMessage::NoteOn { .. }) {
                // This allocates, but only once the time is known.
                let _ = tell.send(clock::now_nanos().saturating_sub(event.time_nanos));
            }
        }));
        started.unwrap();
        println!("Now play 20 notes.");
        let mut times: Vec<_> = times.iter().take(20).collect();
        times.sort();
        let ms = |nanos: u64| nanos as f64 / 1e6;
        println!(
            "From a note's MIDI time to its place in the queue: middle {:.3} ms, worst {:.3} ms",
            (ms(times[9]) + ms(times[10])) / 2.0,
            ms(times[19])
        );
    }
}
