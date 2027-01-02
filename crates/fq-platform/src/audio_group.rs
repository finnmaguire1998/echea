//! Lets other threads share the work of the audio thread, whichever device plays.
//!
//! The output opens the group when a device starts and closes it when that device stops. A
//! thread that helps [joins](AudioGroup::join) it, which gives the thread the audio
//! thread's own priority and deadline. On macOS, it also joins the device's workgroup.
//!
//! Each device has its own deadline, so a member must leave and join again when the device
//! changes. [`AudioGroup::on_change`] says when.

use std::marker::PhantomData;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::audio::StreamConfig;
#[cfg(target_os = "macos")]
use crate::macos::thread::{RealtimeThread, Workgroup, enter_realtime};

/// The audio thread of an output, and those that help it. Clones are the same group. Not for
/// the audio thread, because this locks.
#[derive(Clone, Default)]
pub struct AudioGroup(Arc<Shared>);

#[derive(Default)]
struct Shared {
    /// Missing while nothing plays.
    device: Mutex<Option<Device>>,
    changed: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[derive(Clone)]
struct Device {
    config: StreamConfig,
    #[cfg(target_os = "macos")]
    workgroup: Option<Workgroup>,
}

/// The current thread's place in an [`AudioGroup`]. Dropping it leaves the group and gives
/// the thread its usual priority back.
#[must_use = "dropping this leaves the group"]
pub struct Member {
    #[cfg(target_os = "macos")]
    _thread: RealtimeThread,
    /// It belongs to the thread that joined.
    _not_send: PhantomData<*mut ()>,
}

impl AudioGroup {
    /// Calls this whenever a device starts or stops, from the thread that notices. It must
    /// be quick, and must not call this again. It replaces the one before.
    pub fn on_change(&self, changed: impl Fn() + Send + 'static) {
        *lock(&self.0.changed) = Some(Box::new(changed));
    }

    /// Makes the current thread part of the group. `None` if nothing plays, if the system
    /// refuses, or if the thread is a member already. It must then not do audio work.
    ///
    /// This may allocate, so do it before any work.
    pub fn join(&self) -> Option<Member> {
        // Not held while joining, so that a device never waits for a helper.
        let device = lock(&self.0.device).clone()?;
        device.join()
    }

    /// A device plays like this now. Tests can use it for a pretend device, which has no
    /// workgroup.
    pub fn open(&self, config: StreamConfig) {
        self.set(Some(Device {
            config,
            #[cfg(target_os = "macos")]
            workgroup: None,
        }));
    }

    /// As [`open`](Self::open), for a device with a workgroup.
    #[cfg(target_os = "macos")]
    pub(crate) fn open_with(&self, config: StreamConfig, workgroup: Option<Workgroup>) {
        self.set(Some(Device { config, workgroup }));
    }

    /// Nothing plays now.
    pub fn close(&self) {
        self.set(None);
    }

    fn set(&self, device: Option<Device>) {
        *lock(&self.0.device) = device;
        // After the change, so that whoever this tells finds the new device.
        if let Some(changed) = &*lock(&self.0.changed) {
            changed();
        }
    }
}

impl Device {
    #[cfg(target_os = "macos")]
    fn join(self) -> Option<Member> {
        let thread = enter_realtime(self.workgroup.as_ref(), self.config).ok()?;
        Some(Member {
            _thread: thread,
            _not_send: PhantomData,
        })
    }

    /// Only pretend devices play on other systems, and those have no deadline.
    #[cfg(not(target_os = "macos"))]
    fn join(self) -> Option<Member> {
        (self.config.block_nanos() > 0).then_some(Member {
            _not_send: PhantomData,
        })
    }
}

/// Whoever panicked left nothing half done.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How many threads can share the work of the audio thread. That thread has one of the
/// fast processor cores to itself, and a slow core would hold up the others.
pub fn most_helpers() -> usize {
    helpers_for(fast_cores())
}

fn helpers_for(fast_cores: usize) -> usize {
    /// More than this gains little, and leaves less for the window and other programs.
    const MOST: usize = 3;
    fast_cores.saturating_sub(1).min(MOST)
}

#[cfg(target_os = "macos")]
fn fast_cores() -> usize {
    use std::ffi::{CStr, c_char, c_int, c_void};

    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            old: *mut c_void,
            old_length: *mut usize,
            new: *mut c_void,
            new_length: usize,
        ) -> c_int;
    }
    let read = |name: &CStr| {
        let mut cores: c_int = 0;
        let mut length = size_of::<c_int>();
        // SAFETY: the name ends with a zero, and `length` says how much room `cores` has,
        // which is all that the system writes to. Nothing new is set.
        let failed = unsafe {
            sysctlbyname(
                name.as_ptr(),
                (&raw mut cores).cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        let cores = usize::try_from(cores).ok().filter(|cores| *cores > 0);
        cores.filter(|_| failed == 0 && length == size_of::<c_int>())
    };
    // The first is missing on a Mac whose cores are all alike.
    read(c"hw.perflevel0.physicalcpu")
        .or_else(|| read(c"hw.physicalcpu"))
        .unwrap_or(1)
}

#[cfg(not(target_os = "macos"))]
fn fast_cores() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    const CONFIG: StreamConfig = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 256,
    };

    #[test]
    fn one_fast_core_is_left_for_the_audio_thread() {
        let helpers = [0, 1, 2, 3, 4, 5, 12].map(helpers_for);
        assert_eq!(helpers, [0, 0, 1, 2, 3, 3, 3]);
        let most = most_helpers();
        let cores = thread::available_parallelism().unwrap().get();
        assert!(most <= 3 && most < cores, "{most} helpers on {cores} cores");
    }

    #[test]
    fn threads_can_join_only_while_a_device_plays() {
        let group = AudioGroup::default();
        let joins = |group: &AudioGroup| {
            let group = group.clone();
            // On its own thread, because this changes how the thread is scheduled.
            let thread = thread::spawn(move || group.join().is_some());
            thread.join().unwrap()
        };
        assert!(!joins(&group));
        group.open(CONFIG);
        assert!(joins(&group));
        group.close();
        assert!(!joins(&group));
    }

    #[test]
    fn a_change_is_told_once_it_has_happened() {
        let group = AudioGroup::default();
        let (told, seen) = (Arc::new(AtomicUsize::new(0)), group.clone());
        let count = told.clone();
        group.on_change(move || {
            // The device can be looked at from here.
            let is_open = lock(&seen.0.device).is_some();
            count.fetch_add(if is_open { 10 } else { 1 }, Ordering::Relaxed);
        });
        group.open(CONFIG);
        assert_eq!(told.load(Ordering::Relaxed), 10);
        group.close();
        assert_eq!(told.load(Ordering::Relaxed), 11);
        // This is how it goes when the group and what it calls own each other.
        group.on_change(|| {});
    }
}
