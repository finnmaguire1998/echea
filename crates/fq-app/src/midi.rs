//! Turns MIDI into live notes, and follows which MIDI keyboards are connected. The other
//! apps do the same, so the code is in `fq-shell`.

pub use fq_shell::midi::*;

use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};

use fq_engine::{
    player::{LiveAction, LiveNote},
    spsc::Producer,
};
use fq_platform::{
    clock,
    midi::{MidiFn, MidiMessage},
};

use crate::{
    knobs::{self, Button, Heard, Taken},
    routing::Router,
    touch::Touch,
};

/// What to give to `MidiInput::start`. It is real-time safe. Notes go to the engine with the
/// loudness that `touch` gives them, which is a place in [`Touch::ALL`]. Knobs and buttons go
/// to `heard`, and what is in `taken` goes nowhere else.
pub fn receiver(
    mut router: Router,
    touch: Arc<AtomicU8>,
    mut heard: Producer<Heard>,
    taken: Arc<Taken>,
) -> MidiFn {
    Box::new(move |event| {
        // If there is no room, the window is far behind, and a later turn will tell it.
        if let Some(turned) = knobs::turned(event) {
            let _ = heard.push(Heard::Turned(turned));
            if taken.holds(turned.knob.button()) {
                return;
            }
        }
        // Letting go of a key still ends a note that was held before it became a button.
        if let MidiMessage::NoteOn {
            channel,
            note,
            velocity,
        } = event.message
        {
            let button = Button {
                source: event.source,
                channel,
                number: note,
                note: true,
            };
            if taken.is_waiting() || taken.holds(button) {
                let _ = heard.push(Heard::Key(button, velocity));
                return;
            }
        }
        if let Some(mut note) = live_note(event) {
            if let LiveAction::Start { velocity, .. } = &mut note.action {
                let touch = Touch::ALL.get(usize::from(touch.load(Ordering::Relaxed)));
                *velocity = touch.copied().unwrap_or_default().velocity(*velocity);
            }
            router.send(LiveNote {
                // Another program can send any time it likes.
                time_nanos: clock::recent(note.time_nanos),
                ..note
            });
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use fq_engine::{
        player::{LiveAction, LiveKey, Movement},
        spsc,
    };
    use fq_platform::midi::{MidiEvent, MidiInput, MidiSourceId};

    use super::*;
    use crate::routing;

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
    fn notes_pedals_wheels_and_pressure_are_played() {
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
            let volume = LiveAction::Move(Movement::Volume(value));
            assert_eq!(control(7, value), Some(volume));
            let expression = LiveAction::Move(Movement::Expression(value));
            assert_eq!(control(11, value), Some(expression));
            let pressed = LiveAction::Move(Movement::Pressure(value));
            let message = MidiMessage::ChannelPressure { channel, value };
            assert_eq!(moved(message), Some(pressed));
            let message = MidiMessage::KeyPressure {
                channel,
                note,
                value,
            };
            let one = with(message).unwrap();
            assert_eq!(one.action, LiveAction::Press(value));
            assert_eq!(one.key, off.key, "it is for this note");
        }
        for controller in (0..=127).filter(|c| ![1, 7, 11, 64].contains(c)) {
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
        let (sender, mut keepers, _table) = routing::queues();
        let keeper = &mut keepers[0];
        // Every curve, and knobs that fill their queue.
        let touch = Arc::new(AtomicU8::new(0));
        let (turns, mut turned) = spsc::channel(8);
        // One key is a button, so its notes go to the window.
        let taken = Arc::new(knobs::Taken::default());
        let button = knobs::Button {
            source: on(0, 0, 1).source,
            channel: 0,
            number: 61,
            note: true,
        };
        taken.set([button.code()].into_iter(), false);
        let mut receive = receiver(sender, Arc::clone(&touch), turns, taken);
        let now = clock::now_nanos();
        let calls = heap_calls(|| {
            // More than fit, with every kind of message and time.
            for i in 0..1_000 {
                touch.store((i % 4) as u8, Ordering::Relaxed);
                receive(on(i, [now, 0, u64::MAX][i as usize % 3], 100));
                let channel = 0;
                for message in [
                    MidiMessage::NoteOn {
                        channel,
                        note: 61,
                        velocity: 100,
                    },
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
                    MidiMessage::ControlChange {
                        channel,
                        controller: 11,
                        value: 3,
                    },
                    MidiMessage::ChannelPressure { channel, value: 9 },
                    MidiMessage::KeyPressure {
                        channel,
                        note: 60,
                        value: 9,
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

        let (sender, _keepers, _table) = routing::queues();
        let (turns, _turned) = spsc::channel(8);
        let mut receive = receiver(sender, Arc::default(), turns, Arc::default());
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
