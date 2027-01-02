//! Turns MIDI into live notes, and follows which MIDI keyboards are connected.
//!
//! Its tests are with Echea, in `fq-app/src/midi.rs`.

use std::{
    ops::RangeInclusive,
    time::{Duration, Instant},
};

use fq_engine::{
    live::LiveSender,
    player::{LiveAction, LiveKey, LiveNote, Movement},
};
use fq_platform::{
    clock,
    midi::{
        MidiError, MidiEvent, MidiFn, MidiInput, MidiMessage, MidiNews, MidiSource, MidiSourceId,
    },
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
    voice_key(source, channel, note, 0)
}

/// The key of one voice of the chord that a note plays. The first voice is the note's own.
pub fn voice_key(source: MidiSourceId, channel: u8, note: u8, voice: u8) -> LiveKey {
    // Bit 63, then 32 bits of source, 4 of channel, 7 of note and 3 of voice.
    let source = u64::from(source.0.cast_unsigned());
    let (channel, note) = (u64::from(channel & 0x0F), u64::from(note & 0x7F));
    LiveKey(1 << 63 | source << 14 | channel << 10 | note << 3 | u64::from(voice & 7))
}

/// Every key of one keyboard.
pub fn keys_of(source: MidiSourceId) -> RangeInclusive<u64> {
    live_key(source, 0, 0).0..=voice_key(source, 15, 127, 7).0
}

/// The controller numbers that MIDI gives to the modulation wheel and the pedals.
const MODULATION: u8 = 1;
const VOLUME: u8 = 7;
const EXPRESSION: u8 = 11;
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
        MidiMessage::ChannelPressure { channel, value } => {
            (channel, 0, LiveAction::Move(Movement::Pressure(value)))
        }
        MidiMessage::KeyPressure {
            channel,
            note,
            value,
        } => (channel, note, LiveAction::Press(value)),
        MidiMessage::ControlChange {
            channel,
            controller,
            value,
        } => {
            let movement = match controller {
                MODULATION => Movement::Wheel(value),
                VOLUME => Movement::Volume(value),
                EXPRESSION => Movement::Expression(value),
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

/// What to give to `MidiInput::start`. It is real-time safe.
pub fn receiver(mut sender: LiveSender) -> MidiFn {
    Box::new(move |event| {
        if let Some(note) = live_note(event) {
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
    /// What to call the app, where it is not Echea.
    app: Option<&'static str>,
}

/// A keyboard came or went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Connected,
    /// The notes that it was holding will never end by themselves.
    Disconnected(MidiSourceId),
}

impl Keyboards {
    /// For an app that is not Echea, so that it does not ask for Echea to be restarted.
    pub fn for_app(app: &'static str) -> Self {
        Self {
            app: Some(app),
            ..Self::default()
        }
    }

    /// MIDI input has started, or could not.
    pub fn started(&mut self, input: Result<Box<dyn MidiInput>, MidiError>) {
        match input {
            Ok(input) => self.input = Some(input),
            Err(MidiError::Unsupported) => {}
            Err(MidiError::System { .. }) => {
                let app = self.app.unwrap_or("Echea");
                self.tell(format!(
                    "MIDI keyboards cannot be used. Restart {app} to try again."
                ));
            }
        }
    }

    /// Stops listening.
    pub fn stop(&mut self) {
        self.input = None;
    }

    /// The keyboards that are connected now.
    pub fn connected(&self) -> &[MidiSource] {
        &self.connected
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

    /// Acts as if the message has been shown for long enough. For tests.
    #[doc(hidden)]
    pub fn finish_notice(&mut self) {
        if let Some((_, until)) = &mut self.notice {
            *until = Instant::now();
        }
    }
}

/// A name that fits in a message. Keyboards can have names of any length.
pub fn shortened(name: &str) -> String {
    let characters = || name.chars().map(|c| if c.is_control() { ' ' } else { c });
    if characters().count() <= LONGEST_NAME {
        return characters().collect();
    }
    let start: String = characters().take(LONGEST_NAME - 1).collect();
    format!("{}…", start.trim_end())
}
