//! Real-time threads that share the audio device's deadline.
//!
//! Every audio device owns a **workgroup**: the set of threads that must all
//! finish before the device needs its next block. A thread that renders part of
//! a block joins that group, so the system schedules them together.
//!
//! # After a device change
//!
//! A new device has a new workgroup, and only the thread itself can move. When
//! `CoreAudioOutput::next_event` returns `AudioEvent::DeviceChanged`:
//!
//! [`AudioGroup`](crate::audio_group::AudioGroup) does this for the app. By hand:
//!
//! 1. Get the new group from `CoreAudioOutput::workgroup`.
//! 2. Hand it to each worker thread, with the new `StreamConfig`.
//! 3. On the worker, drop the old [`RealtimeThread`] **first**, because a
//!    thread cannot be in two of these groups. Then call [`enter_realtime`].
//!
//! Until then the worker keeps its real-time scheduling. It is only missing
//! from the new device's group, so nothing breaks in the meantime.

use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use crate::audio::StreamConfig;

// None of the approved libraries has these, so they are declared by hand from
// <mach/thread_policy.h>, <mach/mach_time.h>, <pthread.h>, <os/object.h> and
// <os/workgroup_object.h>.
const THREAD_STANDARD_POLICY: u32 = 1;
const THREAD_TIME_CONSTRAINT_POLICY: u32 = 2;
const THREAD_TIME_CONSTRAINT_POLICY_COUNT: u32 = 4;
/// The kernel refuses real-time threads that ask for more time than this.
const MAX_COMPUTATION_NANOS: u64 = 50_000_000;
/// It also refuses less than this.
const MIN_COMPUTATION_NANOS: u64 = 50_000;

#[repr(C)]
struct TimeConstraintPolicy {
    period: u32,
    computation: u32,
    constraint: u32,
    preemptible: c_int,
}

#[repr(C)]
struct TimebaseInfo {
    numer: u32,
    denom: u32,
}

/// `os_workgroup_join_token_s` on 64-bit systems.
#[repr(C, align(8))]
struct JoinToken {
    signature: u32,
    opaque: [u8; 36],
}

unsafe extern "C" {
    fn mach_absolute_time() -> u64;
    fn mach_timebase_info(info: *mut TimebaseInfo) -> c_int;
    fn pthread_self() -> *mut c_void;
    fn pthread_mach_thread_np(thread: *mut c_void) -> u32;
    fn thread_policy_set(thread: u32, flavor: u32, policy: *mut c_int, count: u32) -> c_int;
    fn os_retain(object: *mut c_void) -> *mut c_void;
    fn os_release(object: *mut c_void);
    fn os_workgroup_join(group: *mut c_void, token: *mut JoinToken) -> c_int;
    fn os_workgroup_leave(group: *mut c_void, token: *mut JoinToken);
}

/// Converts the system's clock, which CoreAudio timestamps use, to nanoseconds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HostClock {
    numer: u32,
    denom: u32,
}

impl HostClock {
    pub(crate) fn new() -> Self {
        let mut info = TimebaseInfo { numer: 0, denom: 0 };
        // SAFETY: `info` is a valid place to write the result.
        unsafe { mach_timebase_info(&mut info) };
        Self {
            // The call cannot fail on a supported Mac. One to one is a safe
            // answer if it ever did, and avoids dividing by zero.
            numer: info.numer.max(1),
            denom: info.denom.max(1),
        }
    }

    /// The current time in ticks. Real-time safe.
    pub(crate) fn now(self) -> u64 {
        // SAFETY: this reads a clock and has no requirements.
        unsafe { mach_absolute_time() }
    }

    /// Real-time safe.
    pub(crate) fn to_nanos(self, ticks: u64) -> u64 {
        scale(ticks, self.numer, self.denom)
    }

    pub(crate) fn to_ticks(self, nanos: u64) -> u64 {
        scale(nanos, self.denom, self.numer)
    }
}

/// `value * by / over` without overflow. Real-time safe.
fn scale(value: u64, by: u32, over: u32) -> u64 {
    let scaled = u128::from(value) * u128::from(by);
    let scaled = scaled.checked_div(over.into()).unwrap_or(0);
    u64::try_from(scaled).unwrap_or(u64::MAX)
}

/// An audio device's workgroup. Clones refer to the same group.
#[derive(Debug)]
pub struct Workgroup(NonNull<c_void>);

// SAFETY: an os_workgroup_t is a reference-counted system object whose count
// and functions may be used from any thread.
unsafe impl Send for Workgroup {}
// SAFETY: as above.
unsafe impl Sync for Workgroup {}

impl Workgroup {
    /// Takes ownership of one reference to a workgroup.
    ///
    /// # Safety
    ///
    /// `group` must be null or a valid `os_workgroup_t`, and the caller gives
    /// up one reference to it.
    pub(crate) unsafe fn from_owned(group: *mut c_void) -> Option<Self> {
        NonNull::new(group).map(Self)
    }
}

impl Clone for Workgroup {
    fn clone(&self) -> Self {
        // SAFETY: we hold a reference, so the object is alive.
        unsafe { os_retain(self.0.as_ptr()) };
        Self(self.0)
    }
}

impl Drop for Workgroup {
    fn drop(&mut self) {
        // SAFETY: this gives up the one reference this value owns.
        unsafe { os_release(self.0.as_ptr()) };
    }
}

/// Why a thread could not become a real-time audio thread. The number is the
/// system's own error code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadError {
    /// The thread still holds an earlier `RealtimeThread`. Drop that first.
    AlreadyRealtime,
    /// The system refused real-time scheduling.
    Scheduling(i32),
    /// The thread could not join the workgroup.
    Workgroup(i32),
}

impl fmt::Display for ThreadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRealtime => write!(f, "this thread is already a real-time thread"),
            Self::Scheduling(code) => {
                write!(
                    f,
                    "could not get real-time scheduling (system error {code})"
                )
            }
            Self::Workgroup(code) => {
                write!(
                    f,
                    "could not join the audio workgroup (system error {code})"
                )
            }
        }
    }
}

impl std::error::Error for ThreadError {}

/// Keeps the current thread real-time, and in a workgroup if there is one.
/// Dropping it leaves the workgroup and returns the thread to ordinary
/// scheduling.
///
/// It must be dropped on the thread that made it, so it cannot be sent to
/// another one. Do not `std::mem::forget` it: macOS does not allow a thread to
/// end while it is in a workgroup.
#[must_use = "dropping this leaves the workgroup"]
pub struct RealtimeThread {
    // Fields drop in this order: leave the group, then stop being real-time.
    _membership: Option<Membership>,
    _scheduling: Scheduling,
    _denormals: FlushDenormals,
}

/// Gives the current thread real-time scheduling, then joins `group`.
///
/// Without a group, which some devices do not have, the thread gets the same
/// scheduling and floating-point settings. The system then only knows its
/// deadline from `config`, and not that it works together with the device.
///
/// `config` is the running stream's. The thread is expected to do its work once
/// per block, within the length of that block. Set this up before the thread
/// starts rendering, because it allocates.
///
/// Drop an earlier `RealtimeThread` on this thread first. See the module
/// description for what to do when the device changes.
pub fn enter_realtime(
    group: Option<&Workgroup>,
    config: StreamConfig,
) -> Result<RealtimeThread, ThreadError> {
    // Apple's groups are for threads that are already real-time, so the order
    // matters. If joining fails, dropping `scheduling` undoes the first step.
    let scheduling = Scheduling::real_time(config.block_nanos())?;
    Ok(RealtimeThread {
        _membership: group.map(Membership::join).transpose()?,
        _scheduling: scheduling,
        _denormals: FlushDenormals::new(),
    })
}

/// The current thread's place in a workgroup. macOS ends the program if a
/// thread finishes without leaving, so this leaves even during a panic.
struct Membership {
    group: Workgroup,
    // Boxed because the system was given this address when joining.
    token: Box<JoinToken>,
    _not_send: PhantomData<*mut ()>,
}

impl Membership {
    fn join(group: &Workgroup) -> Result<Self, ThreadError> {
        let mut token = Box::new(JoinToken {
            signature: 0,
            opaque: [0; 36],
        });
        // SAFETY: `group` is alive, and `token` has the size the system expects.
        match unsafe { os_workgroup_join(group.0.as_ptr(), &mut *token) } {
            0 => Ok(Self {
                group: group.clone(),
                token,
                _not_send: PhantomData,
            }),
            code => Err(ThreadError::Workgroup(code)),
        }
    }
}

impl Drop for Membership {
    fn drop(&mut self) {
        // SAFETY: this thread joined `group` with `token`, and has not left it.
        // The type is not `Send`, so it is still the same thread.
        unsafe { os_workgroup_leave(self.group.0.as_ptr(), &mut *self.token) };
    }
}

/// The time a thread may use in each period, and how long it may take overall.
fn computation_and_constraint(period_nanos: u64) -> (u64, u64) {
    let computation = (period_nanos / 2).clamp(MIN_COMPUTATION_NANOS, MAX_COMPUTATION_NANOS);
    (computation, period_nanos.max(computation))
}

thread_local! {
    /// Whether this thread has a `Scheduling`.
    static IS_REAL_TIME: Cell<bool> = const { Cell::new(false) };
}

/// Real-time scheduling for the current thread, until dropped.
struct Scheduling(PhantomData<*mut ()>);

impl Scheduling {
    fn real_time(period_nanos: u64) -> Result<Self, ThreadError> {
        // Dropping a second one would take the first one's scheduling away.
        if IS_REAL_TIME.get() {
            return Err(ThreadError::AlreadyRealtime);
        }
        set_time_constraint(period_nanos)?;
        IS_REAL_TIME.set(true);
        Ok(Self(PhantomData))
    }
}

impl Drop for Scheduling {
    fn drop(&mut self) {
        set_ordinary_scheduling();
        IS_REAL_TIME.set(false);
    }
}

fn set_time_constraint(period_nanos: u64) -> Result<(), ThreadError> {
    let clock = HostClock::new();
    let ticks = |nanos| u32::try_from(clock.to_ticks(nanos)).unwrap_or(u32::MAX);
    let (computation, constraint) = computation_and_constraint(period_nanos);
    let mut policy = TimeConstraintPolicy {
        period: ticks(period_nanos),
        computation: ticks(computation),
        constraint: ticks(constraint),
        preemptible: 1,
    };
    // SAFETY: the policy is four 32-bit integers, as this kind of policy
    // requires. The port belongs to the current thread, so it is valid.
    let status = unsafe {
        thread_policy_set(
            pthread_mach_thread_np(pthread_self()),
            THREAD_TIME_CONSTRAINT_POLICY,
            (&raw mut policy).cast(),
            THREAD_TIME_CONSTRAINT_POLICY_COUNT,
        )
    };
    match status {
        0 => Ok(()),
        code => Err(ThreadError::Scheduling(code)),
    }
}

fn set_ordinary_scheduling() {
    // The standard policy has no values, but the system wants a valid address.
    let mut nothing = 0;
    // SAFETY: with a count of zero, nothing is read through the pointer.
    unsafe {
        thread_policy_set(
            pthread_mach_thread_np(pthread_self()),
            THREAD_STANDARD_POLICY,
            &mut nothing,
            0,
        );
    }
}

/// Makes the current thread treat numbers extremely close to zero as zero,
/// because calculating with them is many times slower. Dropping it restores
/// the earlier setting. Real-time safe.
///
/// This only does something on Apple silicon, the only Mac we ship for.
pub(crate) struct FlushDenormals {
    #[cfg(target_arch = "aarch64")]
    previous: u64,
    _not_send: PhantomData<*mut ()>,
}

impl FlushDenormals {
    pub(crate) fn new() -> Self {
        #[cfg(target_arch = "aarch64")]
        let previous = {
            /// The flush-to-zero bit of the floating-point control register.
            const FLUSH_TO_ZERO: u64 = 1 << 24;
            let previous: u64;
            // SAFETY: this reads and writes a register that belongs to the
            // current thread. It changes only how results near zero round.
            unsafe {
                std::arch::asm!("mrs {}, fpcr", out(reg) previous, options(nomem, nostack));
                std::arch::asm!(
                    "msr fpcr, {}",
                    in(reg) previous | FLUSH_TO_ZERO,
                    options(nostack)
                );
            }
            previous
        };
        Self {
            #[cfg(target_arch = "aarch64")]
            previous,
            _not_send: PhantomData,
        }
    }
}

impl Drop for FlushDenormals {
    fn drop(&mut self) {
        #[cfg(target_arch = "aarch64")]
        // SAFETY: this puts back the value read from the same register on the
        // same thread.
        unsafe {
            std::arch::asm!("msr fpcr, {}", in(reg) self.previous, options(nostack));
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::ffi::c_char;
    use std::hint::black_box;

    const CONFIG: StreamConfig = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 64,
    };

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioWorkIntervalCreate(
            name: *const c_char,
            clock: u32,
            attributes: *mut c_void,
        ) -> *mut c_void;
    }

    /// A workgroup that belongs to no device, so tests need no sound card.
    pub(crate) fn test_group() -> Workgroup {
        const OS_CLOCK_MACH_ABSOLUTE_TIME: u32 = 32;
        // SAFETY: the name is a valid C string, null attributes are allowed,
        // and we own the reference this returns.
        unsafe {
            let group = AudioWorkIntervalCreate(
                c"fq-platform test".as_ptr(),
                OS_CLOCK_MACH_ABSOLUTE_TIME,
                std::ptr::null_mut(),
            );
            Workgroup::from_owned(group).expect("a workgroup")
        }
    }

    /// Runs `test` on its own thread, because scheduling outlives a test.
    fn on_new_thread(test: impl FnOnce() + Send + 'static) {
        std::thread::spawn(test).join().expect("the test passes");
    }

    #[test]
    fn clock_conversion() {
        let clock = HostClock {
            numer: 125,
            denom: 3,
        };
        assert_eq!(clock.to_nanos(24_000_000), 1_000_000_000);
        assert_eq!(clock.to_ticks(1_000_000_000), 24_000_000);
        // The step in between needs more than 64 bits, but the answer fits.
        let two_centuries = 6_307_200_000;
        assert_eq!(
            clock.to_nanos(two_centuries * 24_000_000),
            two_centuries * 1_000_000_000
        );
        assert_eq!(scale(5, 1, 0), 0);
        assert_eq!(scale(u64::MAX, 2, 1), u64::MAX);
    }

    #[test]
    fn asks_for_times_the_kernel_accepts() {
        assert_eq!(computation_and_constraint(1_333_333), (666_666, 1_333_333));
        // Tiny and huge buffers stay inside the kernel's limits.
        assert_eq!(computation_and_constraint(20_000), (50_000, 50_000));
        assert_eq!(
            computation_and_constraint(200_000_000),
            (50_000_000, 200_000_000)
        );
    }

    unsafe extern "C" {
        fn thread_policy_get(
            thread: u32,
            flavor: u32,
            policy: *mut c_int,
            count: *mut u32,
            is_default: *mut c_int,
        ) -> c_int;
        fn os_workgroup_cancel(group: *mut c_void);
    }

    /// The period the current thread asked the system for, or `None` if it has
    /// ordinary scheduling.
    fn real_time_period() -> Option<u32> {
        let mut policy = [0; THREAD_TIME_CONSTRAINT_POLICY_COUNT as usize];
        let (mut count, mut is_default) = (THREAD_TIME_CONSTRAINT_POLICY_COUNT, 0);
        // SAFETY: `policy` has room for `count` integers, and the port belongs
        // to the current thread.
        let status = unsafe {
            thread_policy_get(
                pthread_mach_thread_np(pthread_self()),
                THREAD_TIME_CONSTRAINT_POLICY,
                policy.as_mut_ptr(),
                &mut count,
                &mut is_default,
            )
        };
        assert_eq!(status, 0);
        (is_default == 0).then_some(policy[0] as u32)
    }

    #[test]
    fn threads_are_real_time_only_while_in_a_group() {
        on_new_thread(|| {
            assert_eq!(real_time_period(), None);
            // Moving from one group to another is what a device change needs.
            for group in [test_group(), test_group()] {
                let guard = enter_realtime(Some(&group), CONFIG).expect("joins");
                let ticks = HostClock::new().to_ticks(CONFIG.block_nanos());
                assert_eq!(real_time_period(), Some(ticks as u32));
                drop(guard);
                assert_eq!(real_time_period(), None);
            }
        });
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn a_device_without_a_group_still_gets_real_time_threads() {
        on_new_thread(|| {
            let half_of_smallest = || black_box(f32::MIN_POSITIVE) * black_box(0.5);
            let guard = enter_realtime(None, CONFIG).expect("becomes real-time");
            let ticks = HostClock::new().to_ticks(CONFIG.block_nanos());
            assert_eq!(real_time_period(), Some(ticks as u32));
            assert_eq!(half_of_smallest(), 0.0);
            drop(guard);
            assert_eq!(real_time_period(), None);
            assert!(half_of_smallest() > 0.0);
        });
    }

    #[test]
    fn a_second_call_fails_and_leaves_the_first_alone() {
        on_new_thread(|| {
            let guard = enter_realtime(Some(&test_group()), CONFIG).expect("joins");
            let before = real_time_period();
            let second = enter_realtime(Some(&test_group()), CONFIG);
            assert!(matches!(second, Err(ThreadError::AlreadyRealtime)));
            assert_eq!(real_time_period(), before);
            drop(guard);
            assert!(enter_realtime(Some(&test_group()), CONFIG).is_ok());
        });
    }

    #[test]
    fn a_failed_join_restores_ordinary_scheduling() {
        on_new_thread(|| {
            let group = test_group();
            // SAFETY: the group is alive. Cancelled groups refuse new threads.
            unsafe { os_workgroup_cancel(group.0.as_ptr()) };
            let result = enter_realtime(Some(&group), CONFIG);
            assert!(matches!(result, Err(ThreadError::Workgroup(_))));
            assert_eq!(real_time_period(), None);
        });
    }

    #[test]
    fn a_panic_still_leaves_the_group() {
        // Without that, macOS would end the whole test program.
        let thread = std::thread::spawn(|| {
            let _guard = enter_realtime(Some(&test_group()), CONFIG).expect("joins");
            panic!("expected in this test");
        });
        assert!(thread.join().is_err());
    }

    #[test]
    fn a_guard_keeps_its_group_alive() {
        on_new_thread(|| {
            let group = test_group();
            let guard = enter_realtime(Some(&group.clone()), CONFIG).expect("joins");
            drop(group);
            drop(guard);
        });
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn tiny_numbers_become_zero_only_while_asked() {
        let half_of_smallest = || black_box(f32::MIN_POSITIVE) * black_box(0.5);
        assert!(half_of_smallest() > 0.0);
        let flush = FlushDenormals::new();
        assert_eq!(half_of_smallest(), 0.0);
        drop(flush);
        assert!(half_of_smallest() > 0.0);
    }
}
