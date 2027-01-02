//! The CoreAudio calls that output and input need.
//!
//! They sit behind a trait so that tests can use a pretend device.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ops::RangeInclusive;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use objc2_core_audio::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::{CFRetained, CFString};

use super::thread::Workgroup;
use crate::audio::{AudioError, RateChange};

/// Audio devices, as output needs them. None of this is real-time safe.
pub(super) trait Hardware: Sync {
    /// What must outlast a stream. Belonging to the hardware, not the program, it
    /// lets tests with different pretend devices run side by side.
    fn state(&self) -> &HardwareState;
    fn default_output(&self) -> Option<AudioObjectID>;
    /// Every device that the Mac offers as its output, in the Mac's order.
    fn outputs(&self) -> Vec<AudioObjectID>;
    fn name(&self, device: AudioObjectID) -> Option<String>;
    /// The device's lasting id, the same each time it connects. `None` if it has
    /// none.
    fn uid(&self, device: AudioObjectID) -> Option<String>;
    /// The device that has this id now, if it is connected.
    fn device_with_uid(&self, uid: &str) -> Option<AudioObjectID>;
    /// A device that does not answer counts as gone.
    fn is_alive(&self, device: AudioObjectID) -> bool;
    /// Fails with [`AudioError::ImplausibleDevice`] if the rate cannot be right.
    fn sample_rate(&self, device: AudioObjectID) -> Result<u32, AudioError>;
    fn offers_sample_rate(&self, device: AudioObjectID, rate: u32) -> Result<bool, AudioError>;
    /// The change happens in the background, so check the rate afterwards.
    fn set_sample_rate(&self, device: AudioObjectID, rate: u32) -> Result<(), AudioError>;
    /// Whether every output stream takes interleaved 32-bit floats.
    fn takes_floats(&self, device: AudioObjectID) -> Result<bool, AudioError>;
    fn buffer_frames(&self, device: AudioObjectID) -> Result<u32, AudioError>;
    fn buffer_frames_range(&self, device: AudioObjectID)
    -> Result<RangeInclusive<u32>, AudioError>;
    fn set_buffer_frames(&self, device: AudioObjectID, frames: u32) -> Result<(), AudioError>;
    /// `None` if the device has no workgroup, which some virtual devices may not.
    fn workgroup(&self, device: AudioObjectID) -> Option<Workgroup>;

    /// Asks for `callback` to be called when a property changes.
    ///
    /// # Safety
    ///
    /// `client` must be what `callback` requires, for ever. CoreAudio does not
    /// say when a removed callback can no longer run.
    unsafe fn add_listener(
        &self,
        object: AudioObjectID,
        selector: AudioObjectPropertySelector,
        callback: AudioObjectPropertyListenerProc,
        client: *mut c_void,
    ) -> Result<(), AudioError>;

    /// Undoes `add_listener` for the same values.
    ///
    /// # Safety
    ///
    /// The same as for `add_listener`.
    unsafe fn remove_listener(
        &self,
        object: AudioObjectID,
        selector: AudioObjectPropertySelector,
        callback: AudioObjectPropertyListenerProc,
        client: *mut c_void,
    );

    /// Registers the function that fills the device's buffers.
    ///
    /// # Safety
    ///
    /// `client` must be what `io_proc` requires, for ever.
    unsafe fn connect(
        &self,
        device: AudioObjectID,
        io_proc: AudioDeviceIOProc,
        client: *mut c_void,
    ) -> Result<AudioDeviceIOProcID, AudioError>;

    /// # Safety
    ///
    /// `id` must come from `connect` for this device.
    unsafe fn start(
        &self,
        device: AudioObjectID,
        id: AudioDeviceIOProcID,
    ) -> Result<(), AudioError>;

    /// Stops the device and undoes `connect`. The device may be gone already,
    /// so failures are ignored.
    ///
    /// # Safety
    ///
    /// `id` must come from `connect` for this device, and not be used again.
    unsafe fn disconnect(&self, device: AudioObjectID, id: AudioDeviceIOProcID);
}

#[derive(Default)]
pub(super) struct HardwareState {
    /// An output has claimed the device.
    in_use: AtomicBool,
    /// Rates to give back to devices that left, by UID.
    kept: Mutex<BTreeMap<String, RateChange>>,
}

impl HardwareState {
    /// Claims the device for one output, until the result is dropped. `None` if
    /// another output has it.
    pub(super) fn claim(&'static self) -> Option<Claim> {
        // Acquire pairs with the Release in `Claim::drop`, so this output sees
        // everything the last one did.
        let claimed = self.in_use.swap(true, Ordering::Acquire);
        (!claimed).then(|| Claim(self))
    }

    #[cfg(test)]
    pub(super) fn is_claimed(&self) -> bool {
        self.in_use.load(Ordering::Relaxed)
    }

    /// Remembers what we did to the rate of a device that has left.
    pub(super) fn keep(&self, uid: String, change: RateChange) {
        self.kept().insert(uid, change);
    }

    /// Takes out what `keep` remembered.
    pub(super) fn take_kept(&self, uid: &str) -> Option<RateChange> {
        self.kept().remove(uid)
    }

    /// Nothing leaves the map half changed, so a panic elsewhere does not matter.
    fn kept(&self) -> MutexGuard<'_, BTreeMap<String, RateChange>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The right to use the device. Only the output that holds it can free it.
pub(super) struct Claim(&'static HardwareState);

impl Drop for Claim {
    fn drop(&mut self) {
        // Release: see `claim`.
        self.0.in_use.store(false, Ordering::Release);
    }
}

/// The Mac's real devices.
pub(super) struct CoreAudio;

impl Hardware for CoreAudio {
    fn state(&self) -> &HardwareState {
        static STATE: HardwareState = HardwareState {
            in_use: AtomicBool::new(false),
            kept: Mutex::new(BTreeMap::new()),
        };
        &STATE
    }

    fn default_output(&self) -> Option<AudioObjectID> {
        get(
            kAudioObjectSystemObject as AudioObjectID,
            global(kAudioHardwarePropertyDefaultOutputDevice),
        )
        .ok()
        .filter(|device| *device != kAudioObjectUnknown)
    }

    fn outputs(&self) -> Vec<AudioObjectID> {
        offered(output)
    }

    fn name(&self, device: AudioObjectID) -> Option<String> {
        get_string(device, kAudioObjectPropertyName)
    }

    fn uid(&self, device: AudioObjectID) -> Option<String> {
        get_string(device, kAudioDevicePropertyDeviceUID)
    }

    fn device_with_uid(&self, uid: &str) -> Option<AudioObjectID> {
        get_for_string(
            kAudioObjectSystemObject as AudioObjectID,
            global(kAudioHardwarePropertyTranslateUIDToDevice),
            &CFString::from_str(uid),
        )
        .ok()
        .filter(|device| *device != kAudioObjectUnknown)
    }

    fn is_alive(&self, device: AudioObjectID) -> bool {
        get::<u32>(device, global(kAudioDevicePropertyDeviceIsAlive)).is_ok_and(|alive| alive != 0)
    }

    fn sample_rate(&self, device: AudioObjectID) -> Result<u32, AudioError> {
        get(device, global(kAudioDevicePropertyNominalSampleRate)).and_then(whole_rate)
    }

    fn offers_sample_rate(&self, device: AudioObjectID, rate: u32) -> Result<bool, AudioError> {
        let offered: Vec<AudioValueRange> = get_all(
            device,
            global(kAudioDevicePropertyAvailableNominalSampleRates),
        )?;
        Ok(offered
            .iter()
            .any(|range| (range.mMinimum..=range.mMaximum).contains(&f64::from(rate))))
    }

    fn set_sample_rate(&self, device: AudioObjectID, rate: u32) -> Result<(), AudioError> {
        set(
            device,
            global(kAudioDevicePropertyNominalSampleRate),
            f64::from(rate),
        )
    }

    fn takes_floats(&self, device: AudioObjectID) -> Result<bool, AudioError> {
        has_floats(device, output(kAudioDevicePropertyStreams))
    }

    fn buffer_frames(&self, device: AudioObjectID) -> Result<u32, AudioError> {
        get(device, global(kAudioDevicePropertyBufferFrameSize))
    }

    fn buffer_frames_range(
        &self,
        device: AudioObjectID,
    ) -> Result<RangeInclusive<u32>, AudioError> {
        let range: AudioValueRange = get(device, global(kAudioDevicePropertyBufferFrameSizeRange))?;
        Ok(range.mMinimum as u32..=range.mMaximum as u32)
    }

    fn set_buffer_frames(&self, device: AudioObjectID, frames: u32) -> Result<(), AudioError> {
        set(device, global(kAudioDevicePropertyBufferFrameSize), frames)
    }

    fn workgroup(&self, device: AudioObjectID) -> Option<Workgroup> {
        let group: *mut c_void =
            get(device, global(kAudioDevicePropertyIOThreadOSWorkgroup)).ok()?;
        // SAFETY: CoreAudio returns null or a workgroup, and says that the
        // caller must release it.
        unsafe { Workgroup::from_owned(group) }
    }

    unsafe fn add_listener(
        &self,
        object: AudioObjectID,
        selector: AudioObjectPropertySelector,
        callback: AudioObjectPropertyListenerProc,
        client: *mut c_void,
    ) -> Result<(), AudioError> {
        let mut address = global(selector);
        // SAFETY: the address is valid, and the caller vouches for `client`.
        check("listen for device changes", unsafe {
            AudioObjectAddPropertyListener(object, NonNull::from(&mut address), callback, client)
        })
    }

    unsafe fn remove_listener(
        &self,
        object: AudioObjectID,
        selector: AudioObjectPropertySelector,
        callback: AudioObjectPropertyListenerProc,
        client: *mut c_void,
    ) {
        let mut address = global(selector);
        // The device may be gone already, so a failure here is fine.
        // SAFETY: the address is valid, and the caller vouches for `client`.
        unsafe {
            AudioObjectRemovePropertyListener(
                object,
                NonNull::from(&mut address),
                callback,
                client,
            );
        }
    }

    unsafe fn connect(
        &self,
        device: AudioObjectID,
        io_proc: AudioDeviceIOProc,
        client: *mut c_void,
    ) -> Result<AudioDeviceIOProcID, AudioError> {
        // SAFETY: the caller vouches for `client`.
        let id = unsafe { connect(device, io_proc, client) }?;
        // A device that also has inputs would use them too, and macOS would ask for the
        // microphone although nobody records.
        turn_off_streams(device, id, input(kAudioDevicePropertyIOProcStreamUsage));
        Ok(id)
    }

    unsafe fn start(
        &self,
        device: AudioObjectID,
        id: AudioDeviceIOProcID,
    ) -> Result<(), AudioError> {
        // SAFETY: the caller promises that `id` belongs to this device.
        check("start the device", unsafe { AudioDeviceStart(device, id) })
    }

    unsafe fn disconnect(&self, device: AudioObjectID, id: AudioDeviceIOProcID) {
        // SAFETY: the caller promises that `id` belongs to this device and is
        // not used again.
        unsafe {
            AudioDeviceStop(device, id);
            AudioDeviceDestroyIOProcID(device, id);
        }
    }
}

/// Registers a function that the device calls for each block.
///
/// # Safety
///
/// `client` must be what `io_proc` requires, for ever.
pub(super) unsafe fn connect(
    device: AudioObjectID,
    io_proc: AudioDeviceIOProc,
    client: *mut c_void,
) -> Result<AudioDeviceIOProcID, AudioError> {
    let mut id: AudioDeviceIOProcID = None;
    // SAFETY: `id` is a valid place for the result, and the caller vouches
    // for `client`.
    check("connect to the device", unsafe {
        AudioDeviceCreateIOProcID(device, io_proc, client, NonNull::from(&mut id))
    })?;
    Ok(id)
}

/// Tells the device that this function does not need the streams on one side of it. `usage` is
/// [`kAudioDevicePropertyIOProcStreamUsage`] for that side. If the device refuses, they stay
/// on, which does no harm to the sound.
pub(super) fn turn_off_streams(
    device: AudioObjectID,
    id: AudioDeviceIOProcID,
    mut usage: AudioObjectPropertyAddress,
) {
    let streams = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyStreams,
        ..usage
    };
    let count = get_all::<AudioObjectID>(device, streams).map_or(0, |streams| streams.len());
    let Some(id) = id.filter(|_| count > 0) else {
        return;
    };
    // An `AudioHardwareIOProcStreamUsage`: the function in 8 bytes, the number of streams in 4,
    // and 4 for each stream, which are 0 for off. Every Mac stores the low bytes first.
    let mut value = vec![0_u64; 2 + count.div_ceil(2)];
    value[0] = id as usize as u64;
    value[1] = count as u64;
    let size = 12 + 4 * count;
    // SAFETY: `value` holds at least `size` bytes, in the layout that the property needs.
    unsafe {
        AudioObjectSetPropertyData(
            device,
            NonNull::from(&mut usage),
            0,
            ptr::null(),
            size as u32,
            NonNull::from(value.as_mut_slice()).cast(),
        );
    }
}

/// Whether every stream on one side of the device has interleaved 32-bit floats. `streams` is
/// [`kAudioDevicePropertyStreams`] for that side.
pub(super) fn has_floats(
    device: AudioObjectID,
    streams: AudioObjectPropertyAddress,
) -> Result<bool, AudioError> {
    let streams: Vec<AudioObjectID> = get_all(device, streams)?;
    for stream in &streams {
        if !is_native_float(&get(*stream, global(kAudioStreamPropertyVirtualFormat))?) {
            return Ok(false);
        }
    }
    Ok(!streams.is_empty())
}

/// The devices that the Mac offers on one side, in its order. `side` is [`input`] or [`output`].
pub(super) fn offered(
    side: fn(AudioObjectPropertySelector) -> AudioObjectPropertyAddress,
) -> Vec<AudioObjectID> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let mut devices: Vec<AudioObjectID> =
        get_all(system, global(kAudioHardwarePropertyDevices)).unwrap_or_default();
    devices.retain(|device| {
        let streams = get_all::<AudioObjectID>(*device, side(kAudioDevicePropertyStreams));
        let offered = side(kAudioDevicePropertyDeviceCanBeDefaultDevice);
        streams.is_ok_and(|streams| !streams.is_empty())
            && get::<u32>(*device, offered).is_ok_and(|offered| offered != 0)
    });
    devices
}

/// The sample rate as a whole number, if it can be right. Rates are whole in
/// practice, and rounding absorbs tiny errors.
pub(super) fn whole_rate(rate: f64) -> Result<u32, AudioError> {
    let rate = rate.round();
    // This refuses NaN too, because no range contains it.
    if (8_000.0..=768_000.0).contains(&rate) {
        Ok(rate as u32)
    } else {
        Err(AudioError::ImplausibleDevice)
    }
}

fn is_native_float(format: &AudioStreamBasicDescription) -> bool {
    let flags = format.mFormatFlags;
    format.mFormatID == kAudioFormatLinearPCM
        && flags & kAudioFormatFlagIsFloat != 0
        && flags & (kAudioFormatFlagIsBigEndian | kAudioFormatFlagIsNonInterleaved) == 0
        && format.mBitsPerChannel == 32
        && format.mBytesPerFrame == format.mChannelsPerFrame * size_of::<f32>() as u32
}

/// Types CoreAudio can write straight into.
///
/// # Safety
///
/// Every pattern of bytes must be a valid value.
pub(super) unsafe trait PropertyValue: Copy {}
// SAFETY: any bytes make a valid integer.
unsafe impl PropertyValue for u32 {}
// SAFETY: any bytes make a valid float.
unsafe impl PropertyValue for f32 {}
// SAFETY: any bytes make a valid float.
unsafe impl PropertyValue for f64 {}
// SAFETY: any bytes make a valid raw pointer. Using it is another matter.
unsafe impl PropertyValue for *mut c_void {}
// SAFETY: it holds only floats.
unsafe impl PropertyValue for AudioValueRange {}
// SAFETY: it holds only numbers.
unsafe impl PropertyValue for AudioStreamBasicDescription {}

pub(super) fn global(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

pub(super) fn output(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mScope: kAudioObjectPropertyScopeOutput,
        ..global(selector)
    }
}

pub(super) fn input(selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mScope: kAudioObjectPropertyScopeInput,
        ..global(selector)
    }
}

/// Reads a property that holds one value.
pub(super) fn get<T: PropertyValue>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
) -> Result<T, AudioError> {
    // SAFETY: there is no qualifier.
    unsafe { get_qualified(object, address, 0, ptr::null()) }
}

/// Reads a property that holds text. The selector must be of one that returns a
/// `CFString` which the caller releases, as a device's name and UID do.
fn get_string(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<String> {
    let string: *mut c_void = get(object, global(selector)).ok()?;
    let string = NonNull::new(string.cast::<CFString>())?;
    // SAFETY: for these selectors, CoreAudio returns a `CFString`, and says that the
    // caller must release it.
    let string = unsafe { CFRetained::from_raw(string) };
    Some(string.to_string())
}

/// Reads a property whose value depends on a string.
fn get_for_string<T: PropertyValue>(
    object: AudioObjectID,
    address: AudioObjectPropertyAddress,
    string: &CFString,
) -> Result<T, AudioError> {
    // CoreAudio wants a pointer to a variable that holds the string's pointer.
    let string = ptr::from_ref(string);
    let size = size_of_val(&string) as u32;
    // SAFETY: the qualifier is a pointer of that size, and it and the string
    // outlive the call.
    unsafe { get_qualified(object, address, size, (&raw const string).cast()) }
}

/// # Safety
///
/// `qualifier` must point to `qualifier_size` bytes of what the property needs,
/// or be null if the size is zero.
unsafe fn get_qualified<T: PropertyValue>(
    object: AudioObjectID,
    mut address: AudioObjectPropertyAddress,
    qualifier_size: u32,
    qualifier: *const c_void,
) -> Result<T, AudioError> {
    let mut value = MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>() as u32;
    // SAFETY: `value` has room for `size` bytes, and CoreAudio writes no more.
    // The caller vouches for the qualifier.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            qualifier_size,
            qualifier,
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    check(READ, status)?;
    if size as usize != size_of::<T>() {
        return Err(AudioError::System {
            operation: READ,
            status: kAudioHardwareBadPropertySizeError,
        });
    }
    // SAFETY: CoreAudio filled every byte, and any bytes are valid for `T`.
    Ok(unsafe { value.assume_init() })
}

/// Reads a property that holds a list.
pub(super) fn get_all<T: PropertyValue>(
    object: AudioObjectID,
    mut address: AudioObjectPropertyAddress,
) -> Result<Vec<T>, AudioError> {
    let mut size = 0;
    // SAFETY: the pointers are valid for this call.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
        )
    };
    check(READ, status)?;
    let mut values = Vec::<T>::with_capacity(size as usize / size_of::<T>());
    // Never ask for more than the list has room for.
    size = (values.capacity().min(size as usize / size_of::<T>()) * size_of::<T>()) as u32;
    if size == 0 {
        return Ok(values);
    }
    // SAFETY: `values` has room for `size` bytes, and CoreAudio writes no more.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            NonNull::from(&mut size),
            NonNull::new_unchecked(values.as_mut_ptr()).cast(),
        )
    };
    check(READ, status)?;
    // SAFETY: CoreAudio filled `size` bytes, and any bytes are valid for `T`.
    unsafe { values.set_len(size as usize / size_of::<T>()) };
    Ok(values)
}

pub(super) fn set<T: PropertyValue>(
    object: AudioObjectID,
    mut address: AudioObjectPropertyAddress,
    mut value: T,
) -> Result<(), AudioError> {
    // SAFETY: `value` holds as many bytes as we say.
    let status = unsafe {
        AudioObjectSetPropertyData(
            object,
            NonNull::from(&mut address),
            0,
            ptr::null(),
            size_of::<T>() as u32,
            NonNull::from(&mut value).cast(),
        )
    };
    check("change the device's settings", status)
}

const READ: &str = "read the device's settings";

fn check(operation: &'static str, status: i32) -> Result<(), AudioError> {
    match status {
        0 => Ok(()),
        status => Err(AudioError::System { operation, status }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays nothing, but needs a device, so it is not run by default:
    /// `cargo test -p fq-platform -- --ignored`
    #[test]
    #[ignore = "needs an output device"]
    fn a_real_device_is_found_by_its_uid() {
        let device = CoreAudio.default_output().expect("an output device");
        let uid = CoreAudio.uid(device).expect("it has a UID");
        assert!(!uid.is_empty());
        assert_eq!(CoreAudio.device_with_uid(&uid), Some(device));
        assert_eq!(CoreAudio.device_with_uid("no such device"), None);
        assert_eq!(CoreAudio.uid(kAudioObjectUnknown), None);
    }

    /// Needs a device too, so see above.
    #[test]
    #[ignore = "needs an output device"]
    fn the_real_default_device_is_offered_and_has_a_name() {
        let device = CoreAudio.default_output().expect("an output device");
        assert!(CoreAudio.outputs().contains(&device));
        assert!(!CoreAudio.name(device).expect("it has a name").is_empty());
        assert_eq!(CoreAudio.name(kAudioObjectUnknown), None);
    }

    /// Always there, even on a Mac with no sound device.
    const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

    /// More devices than any Mac has.
    type TooLong = [AudioObjectID; 1024];
    // SAFETY: it holds only integers.
    unsafe impl PropertyValue for TooLong {}

    fn failed<T>(status: i32) -> Result<T, AudioError> {
        Err(AudioError::System {
            operation: READ,
            status,
        })
    }

    #[test]
    fn properties_are_read_from_the_system() {
        let class = global(kAudioObjectPropertyClass);
        assert_eq!(get(SYSTEM, class), Ok(kAudioSystemObjectClassID));
        assert_eq!(get_all(SYSTEM, class), Ok(vec![kAudioSystemObjectClassID]));
    }

    #[test]
    fn a_property_that_does_not_exist_is_an_error() {
        let missing = global(u32::from_be_bytes(*b"none"));
        let error = kAudioHardwareUnknownPropertyError;
        assert_eq!(get::<u32>(SYSTEM, missing), failed(error));
        assert_eq!(get_all::<u32>(SYSTEM, missing), failed(error));
    }

    #[test]
    fn a_value_of_the_wrong_size_is_not_used() {
        // The class has 4 bytes, and these need 8. CoreAudio refuses this itself.
        let class = global(kAudioObjectPropertyClass);
        let error = kAudioHardwareBadPropertySizeError;
        assert_eq!(get::<f64>(SYSTEM, class), failed(error));
        // It gives as much of a list as there is and calls that a success, so
        // only our own check notices that most of the value was never filled.
        let devices = global(kAudioHardwarePropertyDevices);
        assert_eq!(get::<TooLong>(SYSTEM, devices), failed(error));
        // There is no room for even one, so the list is empty.
        assert_eq!(get_all::<f64>(SYSTEM, class), Ok(vec![]));
    }

    #[test]
    fn only_possible_sample_rates_are_accepted() {
        for (rate, whole) in [
            (44_100.0, 44_100),
            (44_099.999_9, 44_100),
            (8_000.0, 8_000),
            (768_000.0, 768_000),
        ] {
            assert_eq!(whole_rate(rate), Ok(whole), "{rate}");
        }
        for rate in [
            0.0,
            -44_100.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e300,
            7_999.0,
            768_001.0,
        ] {
            let refused = Err(AudioError::ImplausibleDevice);
            assert_eq!(whole_rate(rate), refused, "{rate}");
        }
    }

    #[test]
    fn only_native_floats_are_accepted() {
        let good = AudioStreamBasicDescription {
            mSampleRate: 48_000.0,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 8,
            mFramesPerPacket: 1,
            mBytesPerFrame: 8,
            mChannelsPerFrame: 2,
            mBitsPerChannel: 32,
            mReserved: 0,
        };
        assert!(is_native_float(&good));
        for bad in [
            AudioStreamBasicDescription {
                mFormatFlags: 0,
                ..good
            },
            AudioStreamBasicDescription {
                mFormatFlags: good.mFormatFlags | kAudioFormatFlagIsNonInterleaved,
                ..good
            },
            AudioStreamBasicDescription {
                mBitsPerChannel: 64,
                mBytesPerFrame: 16,
                ..good
            },
            AudioStreamBasicDescription {
                mFormatID: 0,
                ..good
            },
        ] {
            assert!(!is_native_float(&bad));
        }
    }
}
