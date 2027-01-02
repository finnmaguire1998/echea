//! Sound input through CoreAudio's device interface.
//!
//! [`crate::input`] decides which device to open and when, on a thread of its own. This file
//! only does what it asks. The device's **audio thread** calls [`io_proc`], which must be
//! real-time safe.

use std::ffi::c_void;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use objc2_core_audio::*;
use objc2_core_audio_types::*;

use super::audio::{frames_in, samples_in};
use super::hardware::{
    CoreAudio, Hardware, connect, get, get_all, global, has_floats, input, offered, output, set,
    turn_off_streams,
};
use super::outputs::{self, delay, kind, unused_name, watch_side};
use super::thread::HostClock;
use crate::audio::{AudioError, Channels, frames_to_nanos};
use crate::input::{
    Capture, InputClock, InputConfig, InputDevice, InputId, InputList, InputRequest, InputStream,
    InputSystem, Look, copy_from_channels,
};
use crate::slot::Slot;

/// Dropping it ends the watch, without waiting. If `changed` is being called at that moment,
/// that call still finishes.
pub use super::outputs::OutputWatch as InputWatch;

/// Calls `changed` with the list of inputs soon after this, and then each time it differs. That
/// happens on a thread of its own. Needs no permission. Returns at once.
pub fn watch_inputs(
    changed: impl FnMut(InputList) + Send + 'static,
) -> Result<InputWatch, AudioError> {
    watch_side(&CoreAudio, DEFAULT, list, changed)
}

const DEFAULT: AudioObjectPropertySelector = kAudioHardwarePropertyDefaultInputDevice;

fn default_input() -> Option<AudioObjectID> {
    let device = get(kAudioObjectSystemObject as AudioObjectID, global(DEFAULT));
    device.ok().filter(|device| *device != kAudioObjectUnknown)
}

/// Leaves out a device without an id, because nobody could choose it.
fn list() -> InputList {
    let mut devices: Vec<InputDevice> = Vec::new();
    for device in offered(input) {
        let Some(uid) = CoreAudio.uid(device) else {
            continue;
        };
        let name = unused_name(CoreAudio.name(device), "Unnamed input", |name| {
            devices.iter().any(|device| device.name == name)
        });
        devices.push(InputDevice {
            id: InputId(uid),
            name,
            channels: channels(device),
            kind: kind(device, input, *b"emic"),
        });
    }
    let default = default_input().and_then(|device| CoreAudio.uid(device));
    InputList {
        devices,
        default: default.map(InputId),
    }
}

fn channels(device: AudioObjectID) -> u32 {
    let streams: Vec<AudioObjectID> =
        get_all(device, input(kAudioDevicePropertyStreams)).unwrap_or_default();
    let format = |stream: &AudioObjectID| {
        get::<AudioStreamBasicDescription>(*stream, global(kAudioStreamPropertyVirtualFormat))
    };
    let formats = streams.iter().filter_map(|stream| format(stream).ok());
    formats.map(|format| format.mChannelsPerFrame).sum()
}

/// How far the Mac turns this input up, from 0 to 1. `None` if it cannot, because the device
/// has a knob of its own or is not connected.
pub fn input_level(device: &InputId) -> Option<f32> {
    let device = CoreAudio.device_with_uid(&device.0)?;
    let control = *level_controls(device).first()?;
    get(device, control).ok()
}

/// Turns the input up or down, for every program on the Mac. Call it only if
/// [`input_level`] gives something, and the person asked.
pub fn set_input_level(device: &InputId, level: f32) -> Result<(), AudioError> {
    let device = CoreAudio
        .device_with_uid(&device.0)
        .ok_or(AudioError::NoDevice)?;
    for control in level_controls(device) {
        set(device, control, level.clamp(0.0, 1.0))?;
    }
    Ok(())
}

/// One for the whole device, or else one for each channel.
fn level_controls(device: AudioObjectID) -> Vec<AudioObjectPropertyAddress> {
    let control = |element| AudioObjectPropertyAddress {
        mElement: element,
        ..input(kAudioDevicePropertyVolumeScalar)
    };
    let whole = control(kAudioObjectPropertyElementMain);
    if can_set(device, whole) {
        return vec![whole];
    }
    let each = (1..=channels(device)).map(control);
    each.filter(|control| can_set(device, *control)).collect()
}

fn can_set(device: AudioObjectID, mut address: AudioObjectPropertyAddress) -> bool {
    let mut answer = 0;
    // SAFETY: both pointers are valid for this call.
    let status = unsafe {
        AudioObjectIsPropertySettable(
            device,
            NonNull::from(&mut address),
            NonNull::from(&mut answer),
        )
    };
    status == 0 && answer != 0
}

/// Everything that the audio thread can reach.
struct Shared {
    clock: HostClock,
    slot: Slot<Capture>,
    /// The device whose sound counts. A late block from an earlier one is ignored.
    device: AtomicU32,
    /// These three describe the stream. They change only while `device` is unknown.
    number: AtomicU32,
    sample_rate: AtomicU32,
    relation: AtomicU8,
    callbacks: AtomicU64,
    panicked: AtomicBool,
}

/// The Mac's inputs.
pub(crate) struct CoreAudioInputs(
    /// Never freed, because macOS does not say when a removed callback can no longer run. This
    /// costs under a few hundred bytes for each [`InputControl`](crate::input::InputControl).
    &'static Shared,
);

impl CoreAudioInputs {
    pub(crate) fn new() -> Self {
        Self(Box::leak(Box::new(Shared {
            clock: HostClock::new(),
            slot: Slot::new(),
            device: AtomicU32::new(kAudioObjectUnknown),
            number: AtomicU32::new(0),
            sample_rate: AtomicU32::new(0),
            relation: AtomicU8::new(0),
            callbacks: AtomicU64::new(0),
            panicked: AtomicBool::new(false),
        })))
    }
}

/// One device listening. Dropping it stops the device.
pub(crate) struct Session {
    shared: &'static Shared,
    device: AudioObjectID,
    io_proc: AudioDeviceIOProcID,
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: `io_proc` was connected to this device, and this is its last use.
        unsafe { CoreAudio.disconnect(self.device, self.io_proc) };
        let unknown = kAudioObjectUnknown;
        self.shared.device.store(unknown, Ordering::Release);
    }
}

impl InputSystem for CoreAudioInputs {
    type Session = Session;

    fn connected(&mut self, chosen: Option<&InputId>) -> Option<InputId> {
        let device = match chosen {
            Some(InputId(uid)) => CoreAudio.device_with_uid(uid),
            None => default_input(),
        };
        let device = device.filter(|device| CoreAudio.is_alive(*device))?;
        match chosen {
            Some(chosen) => Some(chosen.clone()),
            None => CoreAudio.uid(device).map(InputId),
        }
    }

    fn open(
        &mut self,
        id: &InputId,
        request: &InputRequest,
        number: u32,
    ) -> Result<(Session, InputConfig), AudioError> {
        let shared = self.0;
        let device = CoreAudio
            .device_with_uid(&id.0)
            .ok_or(AudioError::NoDevice)?;
        if !has_floats(device, input(kAudioDevicePropertyStreams))? {
            return Err(AudioError::ImplausibleDevice);
        }
        let playing = outputs::device(request.output.as_ref());
        // The output has already chosen the block size of a device that does both.
        if playing != Some(device) {
            // A device that refuses keeps its own size, which only adds delay.
            let _ = CoreAudio.buffer_frames_range(device).and_then(|range| {
                let (least, most) = (*range.start(), *range.end());
                CoreAudio.set_buffer_frames(device, request.buffer_frames.min(most).max(least))
            });
        }
        let config = InputConfig {
            device: id.clone(),
            sample_rate: CoreAudio.sample_rate(device)?,
            buffer_frames: CoreAudio.buffer_frames(device)?,
            delay: delay(device, input),
            clock: relation(device, playing),
        };
        // Relaxed: the Release below comes after them.
        shared.number.store(number, Ordering::Relaxed);
        let rate = config.sample_rate;
        shared.sample_rate.store(rate, Ordering::Relaxed);
        let relation = to_number(config.clock);
        shared.relation.store(relation, Ordering::Relaxed);
        shared.panicked.store(false, Ordering::Relaxed);

        let client = ptr::from_ref(shared).cast_mut().cast();
        // SAFETY: `io_proc` gets the `Shared` it requires, which lives for ever.
        let io_proc = unsafe { connect(device, Some(io_proc), client) }?;
        // From here on, dropping the session cleans up.
        let session = Session {
            shared,
            device,
            io_proc,
        };
        turn_off_streams(
            device,
            io_proc,
            output(kAudioDevicePropertyIOProcStreamUsage),
        );
        // Release pairs with the Acquire in `io_proc`, which then sees this stream.
        shared.device.store(device, Ordering::Release);
        // SAFETY: `io_proc` was connected to this device above.
        unsafe { CoreAudio.start(device, io_proc) }?;
        Ok((session, config))
    }

    fn look(&mut self, session: &Session) -> Look {
        Look {
            is_alive: CoreAudio.is_alive(session.device),
            sample_rate: CoreAudio.sample_rate(session.device).ok(),
            callbacks: self.0.callbacks.load(Ordering::Relaxed),
        }
    }

    fn slot(&self) -> &Slot<Capture> {
        &self.0.slot
    }
}

/// How the clocks of two devices relate.
fn relation(listening: AudioObjectID, playing: Option<AudioObjectID>) -> InputClock {
    let Some(playing) = playing else {
        return InputClock::Separate;
    };
    if playing == listening {
        return InputClock::SameDevice;
    }
    // 0 means that the device does not know which clock it follows.
    let domain = |device| {
        let domain = get::<u32>(device, global(kAudioDevicePropertyClockDomain));
        domain.ok().filter(|domain| *domain != 0)
    };
    match (domain(listening), domain(playing)) {
        (Some(one), Some(other)) if one == other => InputClock::Shared,
        _ => InputClock::Separate,
    }
}

fn to_number(clock: InputClock) -> u8 {
    match clock {
        InputClock::Separate => 0,
        InputClock::Shared => 1,
        InputClock::SameDevice => 2,
    }
}

/// Undoes [`to_number`].
fn from_number(number: u8) -> InputClock {
    match number {
        2 => InputClock::SameDevice,
        1 => InputClock::Shared,
        _ => InputClock::Separate,
    }
}

/// CoreAudio calls this on the device's audio thread for each block.
///
/// Real-time safe if the capture function is.
///
/// # Safety
///
/// `client` must be a `&'static Shared`. The other pointers must be valid, as CoreAudio
/// promises. `input` must hold 32-bit floats, which `open` checks.
unsafe extern "C-unwind" fn io_proc(
    device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    input_time: NonNull<AudioTimeStamp>,
    _output: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Shared`.
    let shared = unsafe { &*client.cast::<Shared>() };
    let now = shared.clock.to_nanos(shared.clock.now());
    // Acquire: see `open`.
    if shared.device.load(Ordering::Acquire) != device {
        return 0;
    }
    // After a panic nothing counts as arrived, so the device is started again after a while.
    if shared.panicked.load(Ordering::Relaxed) {
        return 0;
    }
    // SAFETY: CoreAudio passes `mNumberBuffers` buffers, one after another. The pointer comes
    // from the whole list, not from its one-element array. They are ours for this call, and
    // nothing below writes to the sound.
    let buffers = unsafe {
        let first = (&raw mut (*input.as_ptr()).mBuffers).cast::<AudioBuffer>();
        std::slice::from_raw_parts_mut(first, (*input.as_ptr()).mNumberBuffers as usize)
    };
    let frames = buffers.iter().map(frames_in).max().unwrap_or(0);
    let counts = buffers.iter().map(|buffer| buffer.mNumberChannels as usize);
    let total = counts.fold(0, usize::saturating_add);
    let stream = InputStream {
        number: shared.number.load(Ordering::Relaxed),
        sample_rate: shared.sample_rate.load(Ordering::Relaxed),
        clock: from_number(shared.relation.load(Ordering::Relaxed)),
    };
    // SAFETY: the caller promises this is valid.
    let time = unsafe { input_time.as_ref() };
    let nanos = if time.mFlags.contains(AudioTimeStampFlags::HostTimeValid) {
        shared.clock.to_nanos(time.mHostTime)
    } else {
        // The last sample came just now.
        now.saturating_sub(frames_to_nanos(frames as u64, stream.sample_rate))
    };
    let has_position = time.mFlags.contains(AudioTimeStampFlags::SampleTimeValid);
    let position = has_position.then_some(time.mSampleTime as i64);
    shared.slot.try_with(|capture| {
        // Letting a panic continue into CoreAudio would end the whole program.
        let result = catch_unwind(AssertUnwindSafe(|| {
            capture.take(frames, (nanos, position), stream, |offset, wanted, out| {
                let mut first = 0;
                for buffer in buffers.iter_mut() {
                    let channels = Channels {
                        count: buffer.mNumberChannels as usize,
                        first,
                        total,
                    };
                    first = first.saturating_add(channels.count);
                    // SAFETY: CoreAudio lends us this buffer for this call. Nothing else
                    // refers to it.
                    let samples = unsafe { samples_in(buffer) };
                    copy_from_channels(samples, channels, wanted, out, offset);
                }
            });
        }));
        if let Err(panic) = result {
            // Freeing is not allowed here, so leak it.
            mem::forget(panic);
            shared.panicked.store(true, Ordering::Relaxed);
        }
    });
    if !shared.panicked.load(Ordering::Relaxed) {
        shared.callbacks.fetch_add(1, Ordering::Relaxed);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_survives_its_number() {
        for clock in [
            InputClock::SameDevice,
            InputClock::Shared,
            InputClock::Separate,
        ] {
            assert_eq!(from_number(to_number(clock)), clock);
        }
    }

    /// Listens to nothing, and needs no permission, but needs a device:
    /// `cargo test -p fq-platform -- --ignored`
    #[test]
    #[ignore = "needs an input device"]
    fn the_real_default_input_is_listed() {
        let list = list();
        let default = list.default.clone().expect("an input device");
        let mut devices = list.devices.iter();
        let device = devices.find(|device| device.id == default);
        assert!(device.expect("it is listed").channels > 0);
    }
}
