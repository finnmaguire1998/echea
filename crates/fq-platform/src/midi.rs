//! MIDI input: the interface every system implements, and the parts that need
//! no keyboard.
//!
//! MIDI is how keyboards send notes. The system calls our code on its own
//! high-priority thread for each message. Code marked "real-time safe" may run
//! on that thread: it never allocates, frees, locks, does I/O or panics.

use std::fmt;

#[cfg(target_os = "macos")]
pub use crate::macos::midi::CoreMidiInput as SystemMidi;
#[cfg(not(target_os = "macos"))]
pub use UnsupportedMidi as SystemMidi;

/// Identifies a source. It stays the same each time a device connects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MidiSourceId(pub i32);

/// Something that sends MIDI, such as a keyboard, or another program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiSource {
    pub id: MidiSourceId,
    /// The name to show people.
    pub name: String,
}

/// Channels are 0 to 15. Notes, velocities, controllers and their values are 0 to 127.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiMessage {
    /// The velocity is at least 1. MIDI's note on with velocity 0 arrives as `NoteOff`.
    NoteOn {
        channel: u8,
        note: u8,
        velocity: u8,
    },
    NoteOff {
        channel: u8,
        note: u8,
    },
    ControlChange {
        channel: u8,
        controller: u8,
        value: u8,
    },
    /// From -8192 to 8191, where 0 is the centre.
    PitchBend {
        channel: u8,
        value: i16,
    },
    /// How hard the keyboard is pressed after its keys are down.
    ChannelPressure {
        channel: u8,
        value: u8,
    },
    /// The same for one key, from a keyboard that can tell them apart.
    KeyPressure {
        channel: u8,
        note: u8,
        value: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiEvent {
    pub source: MidiSourceId,
    /// When it happened, in nanoseconds on the clock that audio deadlines use. The
    /// sender chooses it, so it can be wrong: see [`recent`](crate::clock::recent).
    pub time_nanos: u64,
    pub message: MidiMessage,
}

/// Receives events on the system's MIDI thread, so it must be real-time safe.
/// If it panics, it is not called again until the next `start`.
pub type MidiFn = Box<dyn FnMut(MidiEvent) + Send>;

/// A source that came or went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MidiNews {
    Connected(MidiSource),
    /// Nothing more arrives from this source until it connects again. Notes it
    /// was holding will never end by themselves.
    Disconnected(MidiSourceId),
}

/// Why MIDI input could not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiError {
    /// Echea cannot receive MIDI on this system yet.
    Unsupported,
    /// The system refused to do something. `status` is its own error code.
    System {
        operation: &'static str,
        status: i32,
    },
}

impl fmt::Display for MidiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => write!(f, "MIDI input is not available on this system yet"),
            Self::System { operation, status } => {
                write!(f, "could not {operation} (system error {status})")
            }
        }
    }
}

impl std::error::Error for MidiError {}

/// Receives notes from every MIDI source.
pub trait MidiInput {
    /// Listens to every source, including ones that connect later. Input that
    /// is already running stops first, and its unread news is thrown away.
    fn start(&mut self, receive: MidiFn) -> Result<(), MidiError>;
    /// `receive` is no longer running, and has been dropped on this thread,
    /// when this returns.
    fn stop(&mut self);
    /// Sources that came or went since the last call. `start` reports each
    /// source that is already there as `Connected`. One that goes and returns
    /// before anyone could look is still reported as both. After `stop`, news that was
    /// not read yet is still here, until the next `start`.
    ///
    /// News and notes arrive separately, so a source's first notes can come
    /// before its `Connected`.
    fn next_news(&mut self) -> Option<MidiNews>;
}

/// Stands in on systems without MIDI input. Starting it always fails.
#[derive(Debug, Default)]
pub struct UnsupportedMidi;

impl UnsupportedMidi {
    pub fn new() -> Self {
        Self
    }
}

impl MidiInput for UnsupportedMidi {
    fn start(&mut self, _: MidiFn) -> Result<(), MidiError> {
        Err(MidiError::Unsupported)
    }

    fn stop(&mut self) {}

    fn next_news(&mut self) -> Option<MidiNews> {
        None
    }
}

/// Passes each message in `words` that we use to `emit`, and skips the rest.
/// `words` is one packet in the Universal MIDI Packet format, with channel
/// messages in their MIDI 1.0 form. Real-time safe if `emit` is.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn decode(words: &[u32], mut emit: impl FnMut(MidiMessage)) {
    let mut rest = words;
    while let Some(&first) = rest.first() {
        let length = match first >> 28 {
            0x0..=0x2 | 0x6 | 0x7 => 1,
            0x3 | 0x4 | 0x8..=0xA => 2,
            0xB | 0xC => 3,
            _ => 4,
        };
        // `None` means the message is cut short.
        let Some(next) = rest.get(length..) else {
            return;
        };
        if first >> 28 == 0x2
            && let Some(message) = channel_message(first)
        {
            emit(message);
        }
        rest = next;
    }
}

/// Reads a MIDI 1.0 channel message: a type and group, a status with its
/// channel, and two data bytes. Real-time safe.
fn channel_message(word: u32) -> Option<MidiMessage> {
    let [_, status, first, second] = word.to_be_bytes();
    let channel = status & 0x0F;
    // The top bit of a data byte is always 0 in a valid message.
    let (first, second) = (first & 0x7F, second & 0x7F);
    match status >> 4 {
        0x9 if second > 0 => Some(MidiMessage::NoteOn {
            channel,
            note: first,
            velocity: second,
        }),
        0x8 | 0x9 => Some(MidiMessage::NoteOff {
            channel,
            note: first,
        }),
        0xA => Some(MidiMessage::KeyPressure {
            channel,
            note: first,
            value: second,
        }),
        // It has only one data byte.
        0xD => Some(MidiMessage::ChannelPressure {
            channel,
            value: first,
        }),
        0xB => Some(MidiMessage::ControlChange {
            channel,
            controller: first,
            value: second,
        }),
        0xE => Some(MidiMessage::PitchBend {
            channel,
            // 14 bits with the lower half first, so this cannot overflow.
            value: (i16::from(second) << 7 | i16::from(first)) - 8192,
        }),
        _ => None,
    }
}

/// A source as the system lists it now.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Listed {
    pub(crate) source: MidiSource,
    /// The system's own reference, which is new if the source was made again.
    pub(crate) endpoint: u32,
    /// The system remembers the source, but it is unplugged.
    pub(crate) offline: bool,
}

/// What to do about one source.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Connect(Listed),
    Disconnect(MidiSourceId),
}

/// Compares the sources we listen to, each with its endpoint, with the ones the
/// system lists now. Disconnections come first, so that a source that was
/// replaced is let go before it connects again.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn changes(known: &[(MidiSourceId, u32)], listed: Vec<Listed>) -> Vec<Change> {
    let present = |id: MidiSourceId, endpoint: u32| {
        listed
            .iter()
            .any(|now| !now.offline && now.source.id == id && now.endpoint == endpoint)
    };
    let mut changes: Vec<Change> = known
        .iter()
        .filter(|(id, endpoint)| !present(*id, *endpoint))
        .map(|(id, _)| Change::Disconnect(*id))
        .collect();
    let arrived = listed
        .into_iter()
        .filter(|now| !now.offline && !known.contains(&(now.source.id, now.endpoint)));
    changes.extend(arrived.map(Change::Connect));
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(words: &[u32]) -> Vec<MidiMessage> {
        let mut messages = Vec::new();
        decode(words, |message| messages.push(message));
        messages
    }

    const NOTE: u32 = 0x2090_3C64;
    const NOTE_ON: MidiMessage = MidiMessage::NoteOn {
        channel: 0,
        note: 60,
        velocity: 100,
    };

    #[test]
    fn every_kind_of_message() {
        let cases = [
            (NOTE, NOTE_ON),
            (
                // The group, which is the second digit, does not matter.
                0x2F9F_7F01,
                MidiMessage::NoteOn {
                    channel: 15,
                    note: 127,
                    velocity: 1,
                },
            ),
            (
                0x2083_3C40,
                MidiMessage::NoteOff {
                    channel: 3,
                    note: 60,
                },
            ),
            (
                0x20B1_407F,
                MidiMessage::ControlChange {
                    channel: 1,
                    controller: 64,
                    value: 127,
                },
            ),
            (
                0x20A4_3C40,
                MidiMessage::KeyPressure {
                    channel: 4,
                    note: 60,
                    value: 64,
                },
            ),
            (
                // A third byte would mean nothing.
                0x20D5_7F11,
                MidiMessage::ChannelPressure {
                    channel: 5,
                    value: 127,
                },
            ),
        ];
        for (word, message) in cases {
            assert_eq!(decoded(&[word]), [message], "{word:08X}");
        }
    }

    #[test]
    fn a_note_on_without_velocity_is_a_note_off() {
        let off = MidiMessage::NoteOff {
            channel: 2,
            note: 60,
        };
        assert_eq!(decoded(&[0x2092_3C00]), [off]);
    }

    #[test]
    fn pitch_bend_range() {
        for (word, value) in [
            (0x20E0_0000, -8192),
            (0x20E0_7F3F, -1),
            (0x20E0_0040, 0),
            (0x20E0_0140, 1),
            (0x20E0_7F7F, 8191),
        ] {
            let bend = MidiMessage::PitchBend { channel: 0, value };
            assert_eq!(decoded(&[word]), [bend], "{word:08X}");
        }
    }

    #[test]
    fn channel_messages_we_do_not_use_are_skipped() {
        // Program change, and one that only exists without a channel.
        let words = [0x20C0_0500, 0x20F8_0000, NOTE];
        assert_eq!(decoded(&words), [NOTE_ON]);
    }

    #[test]
    fn several_messages_in_one_packet() {
        let off = MidiMessage::NoteOff {
            channel: 0,
            note: 60,
        };
        assert_eq!(decoded(&[NOTE, 0x2080_3C00, NOTE]), [NOTE_ON, off, NOTE_ON]);
    }

    #[test]
    fn other_types_are_skipped_by_their_length() {
        for (kind, length) in [
            (0x0, 1),
            (0x1, 1),
            (0x3, 2),
            (0x4, 2),
            (0x5, 4),
            (0x6, 1),
            (0x7, 1),
            (0x8, 2),
            (0x9, 2),
            (0xA, 2),
            (0xB, 3),
            (0xC, 3),
            (0xD, 4),
            (0xE, 4),
            (0xF, 4),
        ] {
            // The rest of the message looks like notes, which must not play.
            let mut words = vec![0x2090_0101; length];
            words[0] = kind << 28 | 0x0090_0101;
            words.push(NOTE);
            assert_eq!(decoded(&words), [NOTE_ON], "type {kind:X}");
        }
    }

    #[test]
    fn a_message_cut_short_ends_the_packet() {
        // Four words are promised, and what follows is not a message.
        assert_eq!(decoded(&[NOTE, 0x5000_0000, NOTE, NOTE]), [NOTE_ON]);
        assert_eq!(decoded(&[0x3000_0000]), []);
        assert_eq!(decoded(&[]), []);
    }

    #[test]
    fn random_words_never_panic_or_leave_the_range() {
        // A xorshift generator, so that a failure happens again.
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut seen = 0;
        for _ in 0..100_000 {
            let words: Vec<u32> = (0..next() % 12).map(|_| next() as u32).collect();
            decode(&words, |message| {
                seen += 1;
                let (channel, data) = match message {
                    MidiMessage::NoteOn {
                        channel,
                        note,
                        velocity,
                    } => {
                        assert!(velocity > 0);
                        (channel, [note, velocity])
                    }
                    MidiMessage::NoteOff { channel, note } => (channel, [note, 0]),
                    MidiMessage::ControlChange {
                        channel,
                        controller,
                        value,
                    } => (channel, [controller, value]),
                    MidiMessage::PitchBend { channel, value } => {
                        assert!((-8192..=8191).contains(&value));
                        (channel, [0, 0])
                    }
                    MidiMessage::ChannelPressure { channel, value } => (channel, [value, 0]),
                    MidiMessage::KeyPressure {
                        channel,
                        note,
                        value,
                    } => (channel, [note, value]),
                };
                assert!(channel < 16 && data.iter().all(|byte| *byte < 128));
            });
        }
        assert!(seen > 1_000, "only {seen} messages");
    }

    fn listed(id: i32, endpoint: u32) -> Listed {
        Listed {
            source: MidiSource {
                id: MidiSourceId(id),
                name: format!("Keyboard {id}"),
            },
            endpoint,
            offline: false,
        }
    }

    const ONE: (MidiSourceId, u32) = (MidiSourceId(1), 10);
    const TWO: (MidiSourceId, u32) = (MidiSourceId(2), 20);

    #[test]
    fn a_source_arrives() {
        let now = vec![listed(1, 10), listed(2, 20)];
        assert_eq!(changes(&[ONE], now), [Change::Connect(listed(2, 20))]);
    }

    #[test]
    fn a_source_leaves() {
        assert_eq!(
            changes(&[ONE, TWO], vec![listed(2, 20)]),
            [Change::Disconnect(ONE.0)]
        );
    }

    #[test]
    fn one_leaves_as_another_arrives() {
        assert_eq!(
            changes(&[ONE], vec![listed(2, 20)]),
            [Change::Disconnect(ONE.0), Change::Connect(listed(2, 20))]
        );
    }

    #[test]
    fn a_rename_is_not_news() {
        let mut renamed = listed(1, 10);
        renamed.source.name = "Stage piano".into();
        assert_eq!(changes(&[ONE], vec![renamed]), []);
    }

    #[test]
    fn an_offline_source_is_gone() {
        let mut unplugged = listed(1, 10);
        unplugged.offline = true;
        assert_eq!(
            changes(&[ONE], vec![unplugged.clone()]),
            [Change::Disconnect(ONE.0)]
        );
        // Nor does it arrive while it is offline.
        assert_eq!(changes(&[], vec![unplugged]), []);
    }

    #[test]
    fn a_source_that_was_replaced_connects_again() {
        // It went and came back before we looked, so the old connection is dead.
        assert_eq!(
            changes(&[ONE], vec![listed(1, 11)]),
            [Change::Disconnect(ONE.0), Change::Connect(listed(1, 11))]
        );
    }

    #[test]
    fn unsupported_systems_say_so() {
        let mut input = UnsupportedMidi::new();
        let result = input.start(Box::new(|_| {}));
        assert_eq!(result, Err(MidiError::Unsupported));
        assert_eq!(input.next_news(), None);
        input.stop();
    }

    #[test]
    fn errors_explain_themselves() {
        assert_eq!(
            MidiError::Unsupported.to_string(),
            "MIDI input is not available on this system yet"
        );
        let refused = MidiError::System {
            operation: "open a MIDI port",
            status: -10844,
        };
        assert_eq!(
            refused.to_string(),
            "could not open a MIDI port (system error -10844)"
        );
    }
}
