//! Turns MIDI into live notes, and follows which MIDI keyboards are connected. The other
//! apps do the same, so the code is in `fq-shell`.

use std::sync::{
    Arc,
    atomic::{AtomicU8, AtomicU32, Ordering},
};

use fq_engine::{
    player::{LiveAction, LiveNote},
    spsc::Producer,
};
use fq_model::{Play, Player};
use fq_platform::{
    clock,
    midi::{MidiEvent, MidiFn, MidiMessage},
};

use crate::{
    knobs::{self, Button, Heard, Taken},
    routing::Router,
    touch::Touch,
};

pub use fq_shell::midi::*;

/// What the window and the thread that listens to keyboards tell each other.
#[derive(Debug, Default)]
pub struct Shared {
    /// How keys play now. See [`Play::pack`].
    pub plays: AtomicU32,
    /// One more than the place in the key's scale of the last chord that a keyboard played,
    /// until the window has taken it. 0 if there is none.
    pub chord: AtomicU32,
}

/// The most notes that can be held at once and still be remembered.
const MOST_HELD: usize = 256;

/// Turns what a keyboard plays into live notes, as the song's key and the choices for
/// playing in it say. It remembers what each held key started, so that letting go ends
/// that, even after the choices have changed. It does not allocate once made.
pub struct Translator {
    shared: Arc<Shared>,
    player: Player,
    /// What is played now goes to a track whose notes are its own, such as drums.
    pub plain: bool,
    /// The first key and the number of voices of each note that is held, on any keyboard.
    /// A place with no voices is free.
    held: Box<[(u64, u8); MOST_HELD]>,
}

impl Translator {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            player: Player::default(),
            plain: false,
            held: Box::new([(0, 0); MOST_HELD]),
        }
    }

    /// Passes on each live note that a message stands for. Real-time safe.
    pub fn translate(&mut self, event: MidiEvent, mut send: impl FnMut(LiveNote)) {
        let Some(note) = live_note(event) else {
            return;
        };
        let (channel, pressed) = match event.message {
            MidiMessage::NoteOn { channel, note, .. } | MidiMessage::NoteOff { channel, note } => {
                (channel & 0x0F, note & 0x7F)
            }
            // Every note of a chord feels the pressure on its key.
            MidiMessage::KeyPressure {
                channel, note: key, ..
            } => {
                let of = |voice| voice_key(event.source, channel & 0x0F, key & 0x7F, voice);
                let mut held = self.held.iter();
                let voices = held.find(|(first, voices)| *first == of(0).0 && *voices > 0);
                for voice in 0..voices.map_or(1, |(_, voices)| *voices) {
                    send(LiveNote {
                        key: of(voice),
                        ..note
                    });
                }
                return;
            }
            _ => return send(note),
        };
        let key = |voice| voice_key(event.source, channel, pressed, voice);
        let first = key(0).0;
        let held = self.held.iter_mut();
        let mut place = held.filter(|(of, voices)| *of == first && *voices > 0);
        let place = place.next();
        let start = matches!(note.action, LiveAction::Start { .. });
        // A key that is pressed again without coming up lets go first.
        if let Some((_, voices)) = place {
            for voice in 0..std::mem::take(voices) {
                send(LiveNote {
                    key: key(voice),
                    action: LiveAction::End,
                    ..note
                });
            }
        } else if !start {
            // It may be a note that there was no room to remember.
            return send(note);
        }
        let LiveAction::Start { velocity, .. } = note.action else {
            return;
        };
        let play = Play::unpack(self.shared.plays.load(Ordering::Relaxed));
        let play = play.filter(|_| !self.plain);
        let voicing = self.player.press(play, pressed);
        if let Some((_, degree)) = play.and_then(|play| play.chord(pressed)) {
            let last = degree as u32 + 1;
            self.shared.chord.store(last, Ordering::Relaxed);
        }
        let Some(free) = self.held.iter_mut().find(|(_, voices)| *voices == 0) else {
            return send(note);
        };
        free.0 = first;
        for (voice, &pitch) in (0..).zip(voicing.pitches()) {
            send(LiveNote {
                key: key(voice),
                action: LiveAction::Start { pitch, velocity },
                ..note
            });
            free.1 = voice + 1;
        }
    }
}

/// The volume and expression pedals, which move the level of a track.
const LEVEL_CONTROLS: [u8; 2] = [7, 11];

/// The level controls that are below full, each with the message that puts it back. A place
/// with no code is free. It does not allocate.
#[derive(Default)]
struct Lowered([(u64, Option<MidiMessage>); 32]);

impl Lowered {
    fn note(&mut self, code: u64, value: u8, message: MidiMessage) {
        let MidiMessage::ControlChange {
            channel,
            controller,
            ..
        } = message
        else {
            return;
        };
        let full = (value < 127).then_some(MidiMessage::ControlChange {
            channel,
            controller,
            value: 127,
        });
        self.forget(code);
        if full.is_some()
            && let Some(free) = self.0.iter_mut().find(|(other, _)| *other == 0)
        {
            *free = (code, full);
        }
    }

    fn forget(&mut self, code: u64) -> Option<MidiMessage> {
        let place = self.0.iter_mut().find(|(other, _)| *other == code)?;
        std::mem::take(place).1
    }
}

/// What to give to `MidiInput::start`. It is real-time safe. Notes are played as `shared`
/// says, and go to the engine with the loudness that `touch` gives them, which is a place in
/// [`Touch::ALL`]. Knobs and buttons go to `heard`, and what is in `taken` goes nowhere else.
pub fn receiver(
    mut router: Router,
    shared: Arc<Shared>,
    touch: Arc<AtomicU8>,
    mut heard: Producer<Heard>,
    taken: Arc<Taken>,
) -> MidiFn {
    let mut translator = Translator::new(shared);
    let mut lowered = Lowered::default();
    Box::new(move |mut event| {
        // If there is no room, the window is far behind, and a later turn will tell it.
        if let Some(turned) = knobs::turned(event) {
            let _ = heard.push(Heard::Turned(turned));
            let button = turned.knob.button();
            let level = LEVEL_CONTROLS.contains(&turned.knob.controller);
            if taken.holds(button) {
                // A control that lowered the level before it was linked would leave the
                // track there, so it is put back to full, once.
                let Some(full) = lowered.forget(button.code()) else {
                    return;
                };
                event.message = full;
            } else if level && taken.is_linking() {
                // It may be the control that is about to be linked.
                return;
            } else if level {
                lowered.note(button.code(), turned.value, event.message);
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
        // Drums keep their own notes, whichever track the window has chosen.
        if let MidiMessage::NoteOn { channel, .. } = event.message {
            translator.plain = router.plays_plain(event.source, channel);
        }
        translator.translate(event, |mut note| {
            if let LiveAction::Start { velocity, .. } = &mut note.action {
                let touch = Touch::ALL.get(usize::from(touch.load(Ordering::Relaxed)));
                *velocity = touch.copied().unwrap_or_default().velocity(*velocity);
            }
            router.send(LiveNote {
                // Another program can send any time it likes.
                time_nanos: clock::recent(note.time_nanos),
                ..note
            });
        });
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
        let expected = 1 << 63 | 0xFFFF_FFFE << 14 | 2 << 10 | 5 << 3;
        assert_eq!(live_key(MidiSourceId(-2), 2, 5), LiveKey(expected));
        assert!(!MIDI_KEYS.contains(&0) && !MIDI_KEYS.contains(&((1 << 63) - 1)));
    }

    #[test]
    fn the_keys_of_a_keyboard_are_its_own() {
        for source in SOURCES {
            let keys = keys_of(MidiSourceId(source));
            // Room for the voices of a chord on each note.
            assert_eq!(keys.end() - keys.start() + 1, 16_384);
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
        let mut receive = receiver(sender, Default::default(), Arc::clone(&touch), turns, taken);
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
        let mut receive = receiver(
            sender,
            Arc::default(),
            Arc::default(),
            turns,
            Arc::default(),
        );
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
