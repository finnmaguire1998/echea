//! The interface that every instrument and effect shares.
//!
//! A [`Device`] receives notes and changes to its controls as a list of
//! [`TimedEvent`]s, and applies each one on its exact sample. It describes itself
//! with a [`DeviceDescriptor`], so that its controls can be drawn, saved and
//! automated without knowing what kind of device it is.

use std::borrow::Cow;
use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::meter::Readings;
use crate::plan::{Stereo, StereoMut};
use crate::sample::{Recordings, Runs, Sample};
use crate::scope::Scope;

/// An instrument or effect.
///
/// **Never drop one on the audio thread**, because that frees memory.
pub trait Device: Send {
    /// What the device is and which controls it has. Not for the audio thread.
    fn descriptor(&self) -> Arc<DeviceDescriptor>;
    /// Called before the first `process`, and never on the audio thread. May allocate.
    fn prepare(&mut self, config: &ProcessConfig);
    /// Real-time safe. Applies each event at its exact sample.
    fn process(&mut self, context: ProcessContext<'_>);
    /// Silences everything at once. Parameters keep their values. Real-time safe.
    fn reset(&mut self);
    /// How many samples late the sound comes out. It never changes after `prepare`, because
    /// the other tracks wait for this long. If a setting changes the delay, always report the
    /// longest, and make the sound that late. At most
    /// [`Align::MOST_WAIT`](crate::align::Align::MOST_WAIT).
    fn latency_samples(&self) -> u32;
    fn tail(&self) -> Tail;
    /// Gives it a sound to play, or takes it away. Real-time safe. Devices that play no
    /// sound leave it as it is.
    fn set_sample(&mut self, _sample: Option<Sample>) {}
    /// As [`set_sample`](Self::set_sample), for an instrument made of many recordings.
    fn set_recordings(&mut self, _recordings: Option<Recordings>) {}
    /// Gives it the sounds of the timeline, or takes them away. They are for the tempo of the
    /// next `process`. Real-time safe. Only a track of sound plays them, by the time in
    /// [`ProcessContext::transport`].
    fn set_runs(&mut self, _runs: Option<Runs>) {}
    /// Where it reports what it does to the sound, if it does. Always the same one. Not for
    /// the audio thread.
    fn readings(&self) -> Option<Arc<Readings>> {
        None
    }
    /// Where it sends its sound for a picture, if it does. Always the same one. Not for the
    /// audio thread.
    fn scope(&self) -> Option<Arc<Scope>> {
        None
    }
}

/// How a device will be used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessConfig {
    /// In hertz.
    pub sample_rate: f64,
    pub max_frames: usize,
}

/// Everything a device needs for the next samples.
///
/// A call covers at most [`ProcessConfig::max_frames`] samples, and may cover none.
/// Events still apply then.
pub struct ProcessContext<'a> {
    /// Empty for instruments.
    pub inputs: &'a [Stereo<'a>],
    /// Holds old samples, so write to all of it.
    pub output: StereoMut<'a>,
    /// In the order they happen. Events on the same sample apply in list order.
    pub events: &'a [TimedEvent],
    /// Notes that a [`DeviceKind::Notes`] device sends to the instrument. Empty at the start of
    /// each call. Nothing receives those of other devices.
    pub sent: &'a mut EventBuffer,
    pub transport: Transport,
}

/// The time at the first sample of the call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    pub playing: bool,
    /// Quarter notes per minute.
    pub bpm: f64,
    /// Quarter notes from the start of the song, never below 0. It is 0 while stopped.
    /// It moves in a straight line within a call.
    pub position: f64,
}

/// Something that happens to a device on one sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedEvent {
    /// From 0 up to and including the length of the block.
    pub frame: usize,
    pub event: DeviceEvent,
}

/// Identifies one note from its start to its end. No two sounding notes share one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NoteKey(pub u32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DeviceEvent {
    /// `pitch` and `velocity` use the MIDI range of 0 to 127. A velocity of 0
    /// starts a silent note.
    NoteOn {
        key: NoteKey,
        pitch: u8,
        velocity: u8,
    },
    /// Ends only the note with this key. Ignored if that note is no longer sounding.
    NoteOff {
        key: NoteKey,
    },
    SetParameter {
        id: ParameterId,
        value: f32,
    },
    /// Ends every sounding note within 5 ms, without a click. Later notes are not affected.
    Cut,
    /// The note that starts with this key next, on the same sample, adds its pitch to the
    /// chord that keeps going, or takes it away if it is there. Only a
    /// [`DeviceKind::Notes`] device is told this.
    Join {
        key: NoteKey,
    },
    /// Forgets the notes that go on although their keys came up, as when the keyboard that
    /// played them is unplugged. Only a [`DeviceKind::Notes`] device is told this.
    LetGoKept,
    /// How far all notes are bent, from -1 to 1 of the device's own range.
    Bend {
        amount: f32,
    },
    /// The modulation wheel, from 0 to 1.
    Wheel {
        amount: f32,
    },
    /// How hard the whole keyboard is pressed after its keys are down, from 0 to 1. A note whose
    /// own [`NoteControl::Pressure`] is higher follows that.
    Pressure {
        amount: f32,
    },
    /// Moves one control of only the note with this key. The control is at `from` on this
    /// sample, and goes in a straight line to `to`, which it reaches this many samples later.
    /// There it stays. If `samples` is 0, it is at `to` already.
    ///
    /// Ignored if the key is up, so a note keeps its last value while it fades. Devices ignore
    /// the controls that they do not have.
    MoveNote {
        key: NoteKey,
        control: NoteControl,
        from: f32,
        to: f32,
        /// Not always a whole number.
        samples: f32,
    },
}

/// What can change during one note, while other notes stay as they are. It is 0 at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NoteControl {
    /// In semitones, on top of the pitch wheel.
    Pitch,
    /// From -1 to 1. It moves the filter as the filter's own envelope does.
    Brightness,
    /// From -1, which is silent, to 1, which is 6 dB louder.
    Loudness,
    /// From 0 to 1: how hard its key is pressed after it is down. What that does is up to the
    /// device, which glides to it over 20 ms.
    Pressure,
}

impl NoteControl {
    pub const ALL: [Self; 4] = [
        Self::Pitch,
        Self::Brightness,
        Self::Loudness,
        Self::Pressure,
    ];

    /// The values that it can have. Real-time safe.
    pub fn values(self) -> RangeInclusive<f32> {
        match self {
            Self::Pitch => -48.0..=48.0,
            Self::Brightness | Self::Loudness => -1.0..=1.0,
            Self::Pressure => 0.0..=1.0,
        }
    }
}

/// A list of events with a fixed size. Only [`new`](Self::new) allocates.
#[derive(Debug)]
pub struct EventBuffer {
    /// Never grows past `capacity`, so pushing never allocates.
    events: Vec<TimedEvent>,
    capacity: usize,
}

impl EventBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            events: Vec::with_capacity(capacity),
            capacity,
        }
    }

    /// Adds an event at the end. If its frame is before the last event's, it moves to that
    /// frame, so that the list stays in order. Real-time safe.
    pub fn push(&mut self, mut event: TimedEvent) -> Result<(), EventBufferFull> {
        if self.events.len() >= self.capacity {
            return Err(EventBufferFull);
        }
        if let Some(last) = self.events.last() {
            event.frame = event.frame.max(last.frame);
        }
        // There is room, so this never allocates.
        self.events.push(event);
        Ok(())
    }

    pub fn events(&self) -> &[TimedEvent] {
        &self.events
    }

    /// Real-time safe, because events need no clean-up and the memory is kept.
    pub fn clear(&mut self) {
        self.events.clear();
    }
}

/// There is no room for another event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventBufferFull;

impl fmt::Display for EventBufferFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "there is no room for more events")
    }
}

impl std::error::Error for EventBufferFull {}

/// How long sound can continue after the last note or input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    Samples(u64),
    Infinite,
}

/// Permanent. Never reuse or renumber one, because saved songs will refer to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParameterId(pub u32);

/// What a device is and which controls it has.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceDescriptor {
    /// Permanent, such as "freequency.test-synth".
    pub id: Cow<'static, str>,
    pub name: Cow<'static, str>,
    pub kind: DeviceKind,
    /// In the order that Tab should follow.
    pub parameters: Vec<ParameterDescriptor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Instrument,
    Effect,
    /// Changes the notes of a track before its instrument gets them. See
    /// [`note_stage`](crate::note_stage).
    Notes,
}

/// One control of a device.
#[derive(Clone, Debug, PartialEq)]
pub struct ParameterDescriptor {
    pub id: ParameterId,
    pub name: Cow<'static, str>,
    /// The heading it belongs under, such as "Filter".
    pub group: Cow<'static, str>,
    /// Whether it is one of the few controls to show first.
    pub main: bool,
    /// One sentence for hover help.
    pub help: Option<Cow<'static, str>>,
    pub kind: ParameterKind,
}

/// Every value travels as an `f32`, in real units such as Hz.
#[derive(Clone, Debug, PartialEq)]
pub enum ParameterKind {
    Number {
        /// Such as "Hz", or empty.
        unit: Cow<'static, str>,
        min: f32,
        max: f32,
        default: f32,
        curve: Curve,
        /// How long the device takes to glide to a new value.
        smoothing_ms: f32,
    },
    /// 0 is off and 1 is on.
    Switch { default: bool },
    /// The value is a place in this list, from 0. Saved songs store it, so only ever add
    /// names at the end.
    Choice {
        names: Vec<Cow<'static, str>>,
        default: usize,
    },
}

/// How a control's travel maps to the value. `Exponential` needs `min` above 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Linear,
    Exponential,
}

impl ParameterDescriptor {
    pub fn default_value(&self) -> f32 {
        match &self.kind {
            ParameterKind::Number { default, .. } => *default,
            ParameterKind::Switch { default } => f32::from(*default),
            ParameterKind::Choice { default, .. } => *default as f32,
        }
    }

    /// The nearest allowed value: numbers within their range, switches 0 or 1 (on from 0.5),
    /// and choices rounded to a place in the list. `None` if the value is not finite, or if
    /// a choice has no names.
    pub fn limit(&self, value: f32) -> Option<f32> {
        if !value.is_finite() {
            return None;
        }
        match &self.kind {
            // `clamp` would panic if the limits were the wrong way round.
            ParameterKind::Number { min, max, .. } => Some(value.max(*min).min(*max)),
            ParameterKind::Switch { .. } => Some(f32::from(value >= 0.5)),
            ParameterKind::Choice { names, .. } => {
                let last = names.len().checked_sub(1)?;
                Some(value.round().max(0.0).min(last as f32))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::heap_calls;

    fn at(frame: usize, key: u32) -> TimedEvent {
        TimedEvent {
            frame,
            event: DeviceEvent::NoteOff { key: NoteKey(key) },
        }
    }

    #[test]
    fn an_event_buffer_keeps_events_in_order_and_never_grows() {
        let mut buffer = EventBuffer::new(3);
        assert_eq!(buffer.events(), []);
        for _ in 0..2 {
            let calls = heap_calls(|| {
                assert_eq!(buffer.push(at(5, 1)), Ok(()));
                // This comes too early, so it moves.
                assert_eq!(buffer.push(at(2, 2)), Ok(()));
                assert_eq!(buffer.push(at(9, 3)), Ok(()));
                assert_eq!(buffer.push(at(9, 4)), Err(EventBufferFull));
            });
            assert_eq!(calls, 0);
            assert_eq!(buffer.events(), [at(5, 1), at(5, 2), at(9, 3)]);
            assert_eq!(heap_calls(|| buffer.clear()), 0);
            assert_eq!(buffer.events(), []);
        }
        assert_eq!(EventBuffer::new(0).push(at(0, 0)), Err(EventBufferFull));
    }

    fn parameter(kind: ParameterKind) -> ParameterDescriptor {
        ParameterDescriptor {
            id: ParameterId(1),
            name: "Test".into(),
            group: "".into(),
            main: true,
            help: None,
            kind,
        }
    }

    fn number(min: f32, max: f32) -> ParameterDescriptor {
        parameter(ParameterKind::Number {
            unit: "Hz".into(),
            min,
            max,
            default: 440.0,
            curve: Curve::Exponential,
            smoothing_ms: 5.0,
        })
    }

    fn choice(names: usize) -> ParameterDescriptor {
        parameter(ParameterKind::Choice {
            names: vec!["Same".into(); names],
            default: 2,
        })
    }

    #[test]
    fn values_are_limited_to_what_a_parameter_allows() {
        let switch = parameter(ParameterKind::Switch { default: true });
        for (parameter, value, limited) in [
            (number(20.0, 20_000.0), 19.9, 20.0),
            (number(20.0, 20_000.0), 440.5, 440.5),
            (number(20.0, 20_000.0), f32::MAX, 20_000.0),
            // The wrong way round, so `max` comes last and wins.
            (number(100.0, 50.0), 75.0, 50.0),
            (number(f32::NAN, f32::NAN), 3.0, 3.0),
            (switch.clone(), 0.49, 0.0),
            (switch.clone(), 0.5, 1.0),
            (switch.clone(), -7.0, 0.0),
            (switch.clone(), 7.0, 1.0),
            (choice(3), 1.4, 1.0),
            (choice(3), 1.6, 2.0),
            (choice(3), -3.0, 0.0),
            (choice(3), 99.0, 2.0),
            (choice(1), 5.0, 0.0),
        ] {
            assert_eq!(
                parameter.limit(value),
                Some(limited),
                "{value} {parameter:?}"
            );
        }
        assert_eq!(choice(0).limit(0.0), None);
        for parameter in [number(0.0, 1.0), switch, choice(3)] {
            for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert_eq!(parameter.limit(value), None, "{value} {parameter:?}");
            }
        }
    }

    #[test]
    fn every_kind_has_a_default_value() {
        assert_eq!(number(20.0, 20_000.0).default_value(), 440.0);
        assert_eq!(choice(3).default_value(), 2.0);
        for (default, value) in [(false, 0.0), (true, 1.0)] {
            let switch = parameter(ParameterKind::Switch { default });
            assert_eq!(switch.default_value(), value);
        }
    }
}
