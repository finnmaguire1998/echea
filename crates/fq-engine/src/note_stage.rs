//! Lets a device change the notes of a track before its instrument gets them.
//!
//! ```text
//! pattern and live notes ─→ note device ─┐
//! previews, wheels, controls ────────────┴→ instrument
//! ```
//!
//! A [`Player`](crate::player::Player) can have one **note device**, such as an arpeggiator. It
//! is a [`Device`] of the kind [`Notes`](crate::device::DeviceKind::Notes): it makes no sound,
//! and writes notes in [`sent`](ProcessContext::sent) instead.
//!
//! The stage knows which keys are down. So when the device is switched on or off, no note can
//! be left sounding: each one ends where it started.
//!
//! # What a note device must do
//!
//! - Start each note with a key from [`own_key`], so that it is never the key of another note.
//! - End every note that it starts. At [`DeviceEvent::Cut`] it ends all of them at once, and
//!   forgets the keys that are down.
//! - Leave the output alone. The instrument writes to it afterwards.
//! - Have no latency.

use crate::device::{
    Device, DeviceEvent, EventBuffer, NoteKey, ProcessConfig, ProcessContext, TimedEvent, Transport,
};
use crate::plan::StereoMut;

/// How many events the device is given at once, and how many it can send.
const EVENTS: usize = 256;
/// How many keys can be down: 128 in the pattern and 32 live ones.
const DOWN: usize = 160;
/// Marks the keys of a note device. A player counts its own up from 0, and never gets this far.
const OWN: u32 = 1 << 31;

/// The key for a note that a note device starts. `number` should count up from one note to the
/// next. Real-time safe.
pub fn own_key(number: u32) -> NoteKey {
    NoteKey(number | OWN)
}

/// A key that is down.
#[derive(Clone, Copy)]
struct Down {
    key: NoteKey,
    pitch: u8,
    velocity: u8,
    /// The instrument started it, so the instrument has to end it.
    direct: bool,
}

/// Holds the note device of one player.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub(crate) struct NoteStage {
    device: Box<dyn Device>,
    on: bool,
    down: [Option<Down>; DOWN],
    /// What the device gets next.
    input: EventBuffer,
    sent: EventBuffer,
    /// What the instrument gets.
    merged: EventBuffer,
}

/// The stage has no room until the next [`run`](NoteStage::run).
#[derive(Debug)]
pub(crate) struct StageFull;

impl NoteStage {
    /// Prepares the device, which starts switched off. The instrument is given at most
    /// `direct` events besides those of the device.
    pub fn new(mut device: Box<dyn Device>, config: &ProcessConfig, direct: usize) -> Self {
        device.prepare(config);
        Self {
            device,
            on: false,
            down: [None; DOWN],
            input: EventBuffer::new(EVENTS),
            sent: EventBuffer::new(EVENTS),
            merged: EventBuffer::new(EVENTS + direct),
        }
    }

    /// Takes the start or end of a note that can go through the device. Returns false if it is for
    /// the instrument instead. Real-time safe.
    pub fn take(&mut self, event: TimedEvent) -> Result<bool, StageFull> {
        match event.event {
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => {
                let Some(free) = self.down.iter_mut().find(|down| down.is_none()) else {
                    return Ok(false);
                };
                if self.on {
                    self.input.push(event).map_err(|_| StageFull)?;
                }
                *free = Some(Down {
                    key,
                    pitch,
                    velocity,
                    direct: !self.on,
                });
                Ok(self.on)
            }
            DeviceEvent::NoteOff { key } => {
                let is_it = |down: &&mut Option<Down>| down.is_some_and(|down| down.key == key);
                let Some(down) = self.down.iter_mut().find(is_it) else {
                    return Ok(false);
                };
                if self.on {
                    self.input.push(event).map_err(|_| StageFull)?;
                }
                let direct = down.take().is_some_and(|down| down.direct);
                Ok(!direct)
            }
            _ => Ok(false),
        }
    }

    /// Gives the device something other than a note, whether or not it is on. Real-time safe.
    pub fn tell(&mut self, event: TimedEvent) -> Result<(), StageFull> {
        self.input.push(event).map_err(|_| StageFull)
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Only changes where notes go from now on. The player then moves those that are down.
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
    }

    /// The start of the key at this place, if one is down there, and whether the instrument
    /// plays it. From now on, it does not. Real-time safe.
    pub fn take_down(&mut self, place: usize) -> Option<(DeviceEvent, bool)> {
        let down = self.down.get_mut(place)?.as_mut()?;
        let was_direct = std::mem::replace(&mut down.direct, false);
        let event = DeviceEvent::NoteOn {
            key: down.key,
            pitch: down.pitch,
            velocity: down.velocity,
        };
        Some((event, was_direct))
    }

    /// How many places [`take_down`](Self::take_down) has.
    pub const PLACES: usize = DOWN;

    /// Runs the device for the next samples, and returns what the instrument gets: these events
    /// and the notes of the device. On the same sample, these events come first. `scratch` is as
    /// long as the time that passes, and its sound does not matter. Real-time safe.
    pub fn run<'a>(
        &'a mut self,
        direct: &'a [TimedEvent],
        scratch: StereoMut<'_>,
        transport: Transport,
    ) -> &'a [TimedEvent] {
        if !self.on && self.input.events().is_empty() {
            return direct;
        }
        self.sent.clear();
        self.device.process(ProcessContext {
            inputs: &[],
            output: scratch,
            events: self.input.events(),
            sent: &mut self.sent,
            transport,
        });
        self.input.clear();
        if self.sent.events().is_empty() {
            return direct;
        }
        self.merged.clear();
        let mut sent = self.sent.events().iter().peekable();
        for event in direct {
            while let Some(own) = sent.next_if(|own| own.frame < event.frame) {
                let _ = self.merged.push(*own);
            }
            let _ = self.merged.push(*event);
        }
        // There is room for all of them.
        for own in sent {
            let _ = self.merged.push(*own);
        }
        self.merged.events()
    }
}
