//! Lists the Mac's sound outputs, and watches the list on a thread of its own. The list of
//! inputs is watched in the same way.
//!
//! The thread sleeps until macOS reports a change, or until it is told to look. Nothing
//! here runs on an audio thread, so it may allocate and lock.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use objc2_core_audio::*;

use super::hardware::{CoreAudio, Hardware, get, get_all, global, output};
use crate::audio::AudioError;
use crate::outputs::{DeviceKind, OutputDevice, OutputId, OutputList};

/// One cable can cause many reports. Wait this long after the first, and look once.
const SETTLE_TIME: Duration = Duration::from_millis(100);

/// Calls `changed` with the list soon after this, and then each time it differs. That
/// happens on a thread of its own, because the Mac can be slow to answer. Returns at
/// once.
pub fn watch_outputs(
    changed: impl FnMut(OutputList) + Send + 'static,
) -> Result<OutputWatch, AudioError> {
    watch_side(&CoreAudio, OUTPUT, || list(&CoreAudio), changed)
}

/// What macOS reports when the default output changes.
const OUTPUT: AudioObjectPropertySelector = kAudioHardwarePropertyDefaultOutputDevice;

/// Watches the devices, and the default that has this property. `list` reads what `changed`
/// gets.
pub(super) fn watch_side<L: Clone + PartialEq>(
    hardware: &'static dyn Hardware,
    default: AudioObjectPropertySelector,
    list: impl Fn() -> L + Send + 'static,
    changed: impl FnMut(L) + Send + 'static,
) -> Result<OutputWatch, AudioError> {
    // Never freed, because macOS does not say when a removed callback can no longer
    // run. This costs under a hundred bytes for each watch.
    let bell: &'static Bell = Box::leak(Box::default());
    thread::Builder::new()
        .name("fq-device-watcher".into())
        .spawn(move || run(hardware, default, bell, list, changed))
        .map_err(|error| AudioError::System {
            operation: "start a thread",
            status: error.raw_os_error().unwrap_or(-1),
        })?;
    Ok(OutputWatch(bell))
}

/// Dropping it ends the watch, without waiting. If `changed` is being called at that
/// moment, that call still finishes.
pub struct OutputWatch(&'static Bell);

impl OutputWatch {
    /// Looks again now, in case the Mac did not report a change.
    pub fn look_again(&self) {
        self.0.ring(|rung| rung.look_now = true);
    }
}

impl Drop for OutputWatch {
    fn drop(&mut self) {
        self.0.ring(|rung| rung.quit = true);
    }
}

/// Wakes the watching thread, and says why.
#[derive(Default)]
struct Bell {
    rung: Mutex<Rung>,
    wake: Condvar,
}

#[derive(Default)]
struct Rung {
    /// macOS reported a change.
    changed: bool,
    /// The sound service restarted, which loses everything a program has set up.
    restarted: bool,
    look_now: bool,
    quit: bool,
}

impl Bell {
    fn ring(&self, why: impl FnOnce(&mut Rung)) {
        why(&mut self.lock());
        self.wake.notify_one();
    }

    /// Nothing leaves the value half changed, so a panic elsewhere does not matter.
    fn lock(&self) -> MutexGuard<'_, Rung> {
        self.rung.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sleeps until there is a reason to look. Returns why, and forgets it.
    fn wait(&self) -> Rung {
        let asleep = |rung: &mut Rung| !(rung.changed || rung.look_now || rung.quit);
        let rung = self.wake.wait_while(self.lock(), asleep);
        let rung = rung.unwrap_or_else(PoisonError::into_inner);
        // The rest of the reports about this change come now.
        let settling = |rung: &mut Rung| !(rung.look_now || rung.quit);
        let settled = self.wake.wait_timeout_while(rung, SETTLE_TIME, settling);
        let mut rung = settled.unwrap_or_else(PoisonError::into_inner).0;
        std::mem::take(&mut *rung)
    }
}

/// The watching thread.
fn run<L: Clone + PartialEq>(
    hardware: &'static dyn Hardware,
    default: AudioObjectPropertySelector,
    bell: &'static Bell,
    list: impl Fn() -> L,
    mut changed: impl FnMut(L),
) {
    // Listening comes first, so that no change is missed.
    let mut listening = Some(Listening::new(hardware, default, bell));
    let mut last = None;
    loop {
        let now = list();
        // The watch may have been dropped while the Mac was slow to answer.
        if bell.lock().quit {
            return;
        }
        if last.as_ref() != Some(&now) {
            last = Some(now.clone());
            changed(now);
        }
        let rung = bell.wait();
        if rung.quit {
            return;
        }
        if rung.restarted {
            // Drop the old one first. Removing it later would remove the new one,
            // because macOS cannot tell them apart.
            drop(listening.take());
            listening = Some(Listening::new(hardware, default, bell));
        }
    }
}

/// Asks macOS to report changes to the devices until dropped. If it refuses,
/// `look_again` still works.
struct Listening {
    hardware: &'static dyn Hardware,
    default: AudioObjectPropertySelector,
    bell: &'static Bell,
}

impl Listening {
    const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

    fn callbacks(
        default: AudioObjectPropertySelector,
    ) -> [(AudioObjectPropertySelector, AudioObjectPropertyListenerProc); 3] {
        [
            (kAudioHardwarePropertyDevices, Some(on_change)),
            (default, Some(on_change)),
            (kAudioHardwarePropertyServiceRestarted, Some(on_restart)),
        ]
    }

    fn new(
        hardware: &'static dyn Hardware,
        default: AudioObjectPropertySelector,
        bell: &'static Bell,
    ) -> Self {
        for (property, callback) in Self::callbacks(default) {
            // SAFETY: the callbacks need a `Bell` that lives for ever, and this one does.
            let _ =
                unsafe { hardware.add_listener(Self::SYSTEM, property, callback, client(bell)) };
        }
        Self {
            hardware,
            default,
            bell,
        }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        for (property, callback) in Self::callbacks(self.default) {
            let client = client(self.bell);
            // SAFETY: these are the values the listener was added with.
            unsafe {
                self.hardware
                    .remove_listener(Self::SYSTEM, property, callback, client);
            }
        }
    }
}

fn client(bell: &'static Bell) -> *mut c_void {
    ptr::from_ref(bell).cast_mut().cast()
}

/// # Safety
///
/// `client` must be a `&'static Bell`.
unsafe extern "C-unwind" fn on_change(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Bell`.
    let bell = unsafe { &*client.cast::<Bell>() };
    bell.ring(|rung| rung.changed = true);
    0
}

/// # Safety
///
/// `client` must be a `&'static Bell`.
unsafe extern "C-unwind" fn on_restart(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Bell`.
    let bell = unsafe { &*client.cast::<Bell>() };
    bell.ring(|rung| {
        rung.changed = true;
        rung.restarted = true;
    });
    0
}

/// The outputs now, in the Mac's order. Leaves out a device without an id, because
/// nobody could choose it.
fn list(hardware: &dyn Hardware) -> OutputList {
    let mut devices: Vec<OutputDevice> = Vec::new();
    for device in hardware.outputs() {
        let Some(uid) = hardware.uid(device) else {
            continue;
        };
        let name = unused_name(hardware.name(device), "Unnamed output", |name| {
            devices.iter().any(|device| device.name == name)
        });
        devices.push(OutputDevice {
            id: OutputId(uid),
            name,
        });
    }
    let default = hardware.default_output();
    OutputList {
        devices,
        default: default
            .and_then(|device| hardware.uid(device))
            .map(OutputId),
    }
}

/// The device's own name, or the other one if it has none. Gets a number if it is taken.
pub(super) fn unused_name(
    own: Option<String>,
    unnamed: &str,
    is_taken: impl Fn(&str) -> bool,
) -> String {
    let own = own.filter(|name| !name.is_empty());
    let own = own.unwrap_or_else(|| unnamed.into());
    let mut name = own.clone();
    let mut number = 2;
    while is_taken(&name) {
        name = format!("{own} ({number})");
        number += 1;
    }
    name
}

/// What the output is, or the Mac's default. `None` if it is not connected.
pub fn output_kind(chosen: Option<&OutputId>) -> Option<DeviceKind> {
    Some(kind(device(chosen)?, output, *b"hdpn"))
}

/// How many of its own samples the output adds after the time that a
/// [`RenderFn`](crate::audio::RenderFn) gets, until the sound leaves it. The Mac cannot know
/// what comes after that, such as a loudspeaker with a delay of its own. `None` if it is not
/// connected.
pub fn output_delay(chosen: Option<&OutputId>) -> Option<u32> {
    Some(delay(device(chosen)?, output))
}

/// The output that has this id, or the default.
pub(super) fn device(chosen: Option<&OutputId>) -> Option<AudioObjectID> {
    match chosen {
        Some(OutputId(uid)) => CoreAudio.device_with_uid(uid),
        None => CoreAudio.default_output(),
    }
}

/// `side` is [`input`](super::hardware::input) or [`output`].
type Side = fn(AudioObjectPropertySelector) -> AudioObjectPropertyAddress;

/// `in_the_socket` is what a built-in device calls what is plugged into the Mac's socket.
pub(super) fn kind(device: AudioObjectID, side: Side, in_the_socket: [u8; 4]) -> DeviceKind {
    #[expect(non_upper_case_globals, reason = "Apple's names")]
    match get::<u32>(device, global(kAudioDevicePropertyTransportType)) {
        Ok(kAudioDeviceTransportTypeBluetooth | kAudioDeviceTransportTypeBluetoothLE) => {
            DeviceKind::Bluetooth
        }
        Ok(kAudioDeviceTransportTypeBuiltIn) => {
            match get::<u32>(device, side(kAudioDevicePropertyDataSource)) {
                Ok(source) if source == u32::from_be_bytes(in_the_socket) => DeviceKind::Other,
                _ => DeviceKind::BuiltIn,
            }
        }
        _ => DeviceKind::Other,
    }
}

/// What the device and its first stream add, in samples. The times that macOS gives with each
/// block already count the block itself and the device's safety margin.
pub(super) fn delay(device: AudioObjectID, side: Side) -> u32 {
    let own: u32 = get(device, side(kAudioDevicePropertyLatency)).unwrap_or(0);
    let streams: Vec<AudioObjectID> =
        get_all(device, side(kAudioDevicePropertyStreams)).unwrap_or_default();
    let stream = streams.first();
    let stream = stream.and_then(|stream| get(*stream, global(kAudioStreamPropertyLatency)).ok());
    own.saturating_add(stream.unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::macos::audio::tests::{Fake, FakeDevice, device};
    use crate::outputs::{OutputDevice, OutputId};

    /// Long enough for a very busy computer. Only a failing test waits for it.
    const PATIENCE: Duration = Duration::from_secs(20);

    fn named(id: AudioObjectID, uid: &'static str, name: &'static str) -> FakeDevice {
        let mut device = device(id);
        device.uid = Some(uid);
        device.name = Some(name);
        device
    }

    fn entry(uid: &str, name: &str) -> OutputDevice {
        OutputDevice {
            id: OutputId(uid.into()),
            name: name.into(),
        }
    }

    #[test]
    fn the_list_keeps_the_macs_order_and_says_which_is_the_default() {
        let fake = Fake::new([named(7, "b", "Speakers"), named(3, "a", "Headphones")]);
        fake.state().default = Some(3);
        let expected = OutputList {
            devices: vec![entry("b", "Speakers"), entry("a", "Headphones")],
            default: Some(OutputId("a".into())),
        };
        assert_eq!(list(fake), expected);
    }

    #[test]
    fn no_two_devices_have_the_same_name() {
        let names = |names: &[&'static str]| -> Vec<String> {
            let uids = ["a", "b", "c", "d"];
            let devices = names.iter().zip(uids).zip(1..);
            let devices: Vec<_> = devices
                .map(|((name, uid), id)| named(id, uid, name))
                .collect();
            let devices = list(Fake::new(devices)).devices;
            devices.into_iter().map(|device| device.name).collect()
        };
        assert_eq!(names(&["A", "B", "A", "A"]), ["A", "B", "A (2)", "A (3)"]);
        // One is really called that.
        assert_eq!(names(&["A (2)", "A", "A"]), ["A (2)", "A", "A (3)"]);
        let clash = names(&["A", "A", "A (2)"]);
        assert_eq!(clash, ["A", "A (2)", "A (2) (2)"]);
    }

    #[test]
    fn only_devices_that_can_be_chosen_are_listed() {
        let mut nameless = named(1, "a", "");
        nameless.name = None;
        let mut without_id = named(2, "", "No id");
        without_id.uid = None;
        let mut hidden = named(3, "c", "Hidden");
        hidden.offered = false;
        let fake = Fake::new([nameless, without_id, hidden]);
        assert_eq!(list(fake).devices, [entry("a", "Unnamed output")]);
        assert_eq!(list(Fake::new([])), OutputList::default());
    }

    /// Watches a Mac with one device, "a". The first list has arrived.
    fn watched() -> (&'static Fake, OutputWatch, Receiver<OutputList>) {
        let fake = Fake::new([named(1, "a", "A")]);
        let (sender, lists) = channel();
        let changed = move |list| _ = sender.send(list);
        let watch = watch_side(fake, OUTPUT, move || list(fake), changed).unwrap();
        assert_eq!(next(&lists), list(fake));
        (fake, watch, lists)
    }

    #[track_caller]
    fn next(lists: &Receiver<OutputList>) -> OutputList {
        lists.recv_timeout(PATIENCE).expect("a list")
    }

    fn wait_until(done: impl Fn() -> bool) {
        let end = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < end, "it never happened");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn each_change_gives_a_new_list() {
        let (fake, _watch, lists) = watched();
        fake.state().devices.push(named(2, "b", "B"));
        fake.report(kAudioHardwarePropertyDevices);
        let both = next(&lists);
        assert_eq!(both.devices, [entry("a", "A"), entry("b", "B")]);
        assert_eq!(both.default, Some(OutputId("a".into())));

        fake.state().default = Some(2);
        fake.report(kAudioHardwarePropertyDefaultOutputDevice);
        assert_eq!(next(&lists).default, Some(OutputId("b".into())));

        fake.state().devices.remove(0);
        fake.report(kAudioHardwarePropertyDevices);
        assert_eq!(next(&lists).devices, [entry("b", "B")]);
    }

    #[test]
    fn many_reports_at_once_are_one_change() {
        let (fake, _watch, lists) = watched();
        // A busy computer can pause this thread between the reports, so one good round
        // is enough.
        let good = (0..5).any(|round| {
            let before = fake.state().lists_read;
            fake.state().default = [None, Some(1)][round % 2];
            for _ in 0..10 {
                fake.report(kAudioHardwarePropertyDevices);
            }
            next(&lists);
            // Long enough for a second look, if there were one.
            let more = lists.recv_timeout(Duration::from_millis(300));
            assert_eq!(more, Err(RecvTimeoutError::Timeout));
            fake.state().lists_read == before + 1
        });
        assert!(good, "it read the list more than once every time");
    }

    #[test]
    fn a_report_that_changes_nothing_is_not_passed_on() {
        let (fake, _watch, lists) = watched();
        let before = fake.state().lists_read;
        fake.report(kAudioHardwarePropertyDevices);
        wait_until(|| fake.state().lists_read > before);
        fake.state().default = None;
        fake.report(kAudioHardwarePropertyDefaultOutputDevice);
        assert_eq!(next(&lists).default, None);
    }

    #[test]
    fn it_only_looks_when_there_is_a_reason() {
        let (fake, watch, lists) = watched();
        let read = || fake.state().lists_read;
        let before = read();
        thread::sleep(Duration::from_millis(500));
        assert_eq!(read(), before);
        // The Mac did not report this.
        fake.state().default = None;
        watch.look_again();
        assert_eq!(next(&lists).default, None);
    }

    #[test]
    fn it_listens_again_after_the_sound_service_restarts() {
        let (fake, _watch, lists) = watched();
        let before = fake.state().listeners.clone();
        assert_eq!(before.len(), 3);
        fake.state().default = None;
        fake.restart_service();
        assert_eq!(next(&lists).default, None);
        assert_eq!(fake.state().listeners, before);
        fake.state().default = Some(1);
        fake.report(kAudioHardwarePropertyDefaultOutputDevice);
        assert_eq!(next(&lists).default, Some(OutputId("a".into())));
    }

    #[test]
    fn dropping_the_watch_ends_it() {
        let (fake, watch, lists) = watched();
        drop(watch);
        // The thread has dropped the other end.
        let ended = lists.recv_timeout(PATIENCE);
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
        wait_until(|| fake.state().listeners.is_empty());
    }
}
