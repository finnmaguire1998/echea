//! What the trial needs from the system: shared memory, waiting on a number in it from two
//! processes, a clock, and real-time threads.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::sync::atomic::AtomicU32;

/// Maps a file of `size` bytes, shared with every process that maps it. Never unmapped.
pub fn map(file: &File, size: usize) -> *mut u8 {
    // SAFETY: a new mapping at an address the system picks, of a file that is long enough.
    let at = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert!(at != libc::MAP_FAILED, "could not share memory");
    at.cast()
}

/// Processor time used by this process and its ended children, in nanoseconds.
pub fn processor_time() -> u64 {
    let one = |who| {
        // SAFETY: all zeros is a valid `rusage`.
        let mut used: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `used` is a valid place for the result.
        unsafe { libc::getrusage(who, &mut used) };
        let nanos = |t: libc::timeval| t.tv_sec as u64 * 1_000_000_000 + t.tv_usec as u64 * 1_000;
        nanos(used.ru_utime) + nanos(used.ru_stime)
    };
    one(libc::RUSAGE_SELF) + one(libc::RUSAGE_CHILDREN)
}

pub fn parent() -> i32 {
    // SAFETY: no requirements.
    unsafe { libc::getppid() }
}

#[cfg(target_os = "linux")]
mod system {
    use super::AtomicU32;

    /// Sleeps while `at` holds `value`, for `nanos` at most. May also wake for no reason.
    pub fn wait(at: &AtomicU32, value: u32, nanos: u64) {
        let limit = libc::timespec {
            tv_sec: (nanos / 1_000_000_000) as _,
            tv_nsec: (nanos % 1_000_000_000) as _,
        };
        // SAFETY: `at` and `limit` outlive the call. Without the "private" flag this works
        // between processes.
        unsafe {
            libc::syscall(
                libc::SYS_futex,
                at.as_ptr(),
                libc::FUTEX_WAIT,
                value,
                &limit,
            )
        };
    }

    pub fn wake(at: &AtomicU32) {
        // SAFETY: as in `wait`.
        unsafe { libc::syscall(libc::SYS_futex, at.as_ptr(), libc::FUTEX_WAKE, 1) };
    }

    /// Nanoseconds.
    pub fn now() -> u64 {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `time` is a valid place for the result.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
        time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
    }

    pub fn sleep_until(nanos: u64) {
        let time = libc::timespec {
            tv_sec: (nanos / 1_000_000_000) as _,
            tv_nsec: (nanos % 1_000_000_000) as _,
        };
        let clock = libc::CLOCK_MONOTONIC;
        // SAFETY: `time` outlives the call, and no remainder is asked for.
        unsafe { libc::clock_nanosleep(clock, libc::TIMER_ABSTIME, &time, std::ptr::null_mut()) };
    }

    /// Whether the system agreed.
    pub fn real_time(_period: u64) -> bool {
        let priority = libc::sched_param { sched_priority: 50 };
        // SAFETY: 0 is this thread, and `priority` outlives the call.
        unsafe { libc::sched_setscheduler(0, libc::SCHED_FIFO, &priority) == 0 }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::AtomicU32;
    use std::ffi::c_void;
    use std::sync::OnceLock;

    /// Lets another process wake the one that waits.
    const SHARED: u32 = 1;
    /// `OS_CLOCK_MACH_ABSOLUTE_TIME`.
    const CLOCK: u32 = 32;

    // From <os/os_sync_wait_on_address.h>, in macOS 14.4 and later.
    unsafe extern "C" {
        fn os_sync_wait_on_address_with_timeout(
            at: *mut c_void,
            value: u64,
            size: usize,
            flags: u32,
            clock: u32,
            nanos: u64,
        ) -> i32;
        fn os_sync_wake_by_address_any(at: *mut c_void, size: usize, flags: u32) -> i32;
        fn mach_absolute_time() -> u64;
        fn mach_wait_until(ticks: u64) -> i32;
        fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
        fn pthread_mach_thread_np(thread: libc::pthread_t) -> u32;
        fn thread_policy_set(thread: u32, flavor: u32, policy: *mut i32, count: u32) -> i32;
    }

    fn base() -> [u64; 2] {
        static BASE: OnceLock<[u64; 2]> = OnceLock::new();
        *BASE.get_or_init(|| {
            let mut info = [1, 1];
            // SAFETY: the struct is two 32-bit numbers.
            unsafe { mach_timebase_info(&mut info) };
            info.map(u64::from)
        })
    }

    fn ticks(nanos: u64) -> u64 {
        (u128::from(nanos) * u128::from(base()[1]) / u128::from(base()[0])) as u64
    }

    pub fn wait(at: &AtomicU32, value: u32, nanos: u64) {
        let (at, value) = (at.as_ptr().cast(), value.into());
        // SAFETY: `at` is 4 bytes that outlive the call.
        unsafe { os_sync_wait_on_address_with_timeout(at, value, 4, SHARED, CLOCK, nanos) };
    }

    pub fn wake(at: &AtomicU32) {
        // SAFETY: as in `wait`.
        unsafe { os_sync_wake_by_address_any(at.as_ptr().cast(), 4, SHARED) };
    }

    pub fn now() -> u64 {
        // SAFETY: reads a clock.
        let ticks = unsafe { mach_absolute_time() };
        (u128::from(ticks) * u128::from(base()[0]) / u128::from(base()[1])) as u64
    }

    pub fn sleep_until(nanos: u64) {
        // SAFETY: no requirements.
        unsafe { mach_wait_until(ticks(nanos)) };
    }

    pub fn real_time(period: u64) -> bool {
        // Period, computation, constraint, and whether others may interrupt: as the app asks.
        let (all, half) = (ticks(period) as i32, ticks(period / 2) as i32);
        let mut policy = [all, half, all, 1];
        // SAFETY: the time constraint policy (2) is these four numbers, for this thread.
        unsafe {
            let thread = pthread_mach_thread_np(libc::pthread_self());
            thread_policy_set(thread, 2, policy.as_mut_ptr(), 4) == 0
        }
    }
}

pub use system::{now, real_time, sleep_until, wait, wake};
