//! What the tool asks macOS about threads and memory.

/// A number that differs between threads that are running. Real-time safe.
pub fn thread_id() -> usize {
    #[cfg(target_os = "macos")]
    // SAFETY: this reads the current thread's own address and has no requirements.
    return unsafe { mac::pthread_self() }.addr();
    #[cfg(not(target_os = "macos"))]
    {
        thread_local!(static HERE: u8 = const { 0 });
        HERE.with(|here| std::ptr::from_ref(here).addr())
    }
}

/// Processor time the current thread has used, in nanoseconds. Real-time safe.
pub fn thread_cpu_nanos() -> u64 {
    #[cfg(target_os = "macos")]
    // SAFETY: this reads a clock that every thread has.
    return unsafe { mac::clock_gettime_nsec_np(mac::CLOCK_THREAD_CPUTIME_ID) };
    #[cfg(not(target_os = "macos"))]
    0
}

/// The name that [`priority`] knows the current thread by. Real-time safe.
pub fn thread_port() -> u32 {
    #[cfg(target_os = "macos")]
    // SAFETY: the current thread is alive, so it has a port.
    return unsafe { mac::pthread_mach_thread_np(mac::pthread_self()) };
    #[cfg(not(target_os = "macos"))]
    0
}

/// The scheduling priority of a thread in this program. Higher runs first, and
/// real-time threads are near 97.
pub fn priority(port: u32) -> Option<i32> {
    #[cfg(target_os = "macos")]
    {
        let mut info = mac::ThreadExtendedInfo::default();
        let mut count = (size_of::<mac::ThreadExtendedInfo>() / 4) as u32;
        // SAFETY: `info` has room for `count` integers. An unknown port gives an
        // error.
        let status = unsafe {
            mac::thread_info(
                port,
                mac::THREAD_EXTENDED_INFO,
                (&raw mut info).cast(),
                &mut count,
            )
        };
        (status == 0).then_some(info.priority)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = port;
        None
    }
}

/// The memory this program uses, as Activity Monitor counts it, in bytes.
pub fn memory() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let mut usage = mac::ResourceUsage::default();
        // SAFETY: `usage` has the layout of version 0, which is asked for.
        let status =
            unsafe { mac::proc_pid_rusage(std::process::id() as i32, 0, (&raw mut usage).cast()) };
        (status == 0).then_some(usage.physical_footprint)
    }
    #[cfg(not(target_os = "macos"))]
    None
}

// None of the approved libraries has these, so they are declared by hand from
// <pthread.h>, <time.h>, <mach/thread_info.h> and <libproc.h>.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_int, c_void};

    pub const CLOCK_THREAD_CPUTIME_ID: u32 = 16;
    pub const THREAD_EXTENDED_INFO: u32 = 5;

    /// `thread_extended_info`.
    #[repr(C)]
    pub struct ThreadExtendedInfo {
        user_time: u64,
        system_time: u64,
        cpu_usage: i32,
        policy: i32,
        run_state: i32,
        flags: i32,
        sleep_time: i32,
        current_priority: i32,
        /// Unlike the current priority, this does not change from moment to moment.
        pub priority: i32,
        max_priority: i32,
        name: [u8; 64],
    }

    impl Default for ThreadExtendedInfo {
        fn default() -> Self {
            // SAFETY: every field is a plain number, for which zero is valid.
            unsafe { std::mem::zeroed() }
        }
    }

    /// `rusage_info_v0`.
    #[repr(C)]
    #[derive(Default)]
    pub struct ResourceUsage {
        uuid: [u8; 16],
        times_and_wakeups: [u64; 4],
        page_ins: u64,
        wired: u64,
        resident: u64,
        pub physical_footprint: u64,
        start_and_exit: [u64; 2],
    }

    unsafe extern "C" {
        pub fn pthread_self() -> *mut c_void;
        pub fn pthread_mach_thread_np(thread: *mut c_void) -> u32;
        pub fn clock_gettime_nsec_np(clock: u32) -> u64;
        pub fn thread_info(thread: u32, flavor: u32, info: *mut c_int, count: *mut u32) -> c_int;
        pub fn proc_pid_rusage(pid: c_int, flavor: c_int, buffer: *mut c_void) -> c_int;
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn reads_believable_values() {
        let other = std::thread::spawn(thread_id).join().unwrap();
        assert_ne!(thread_id(), other);
        assert!((1..=127).contains(&priority(thread_port()).unwrap()));
        assert_eq!(priority(0), None);

        let before = thread_cpu_nanos();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let slept = thread_cpu_nanos() - before;
        assert!(slept < 25_000_000, "sleeping used {slept} ns");

        let before = memory().unwrap();
        let block = std::hint::black_box(vec![1_u8; 32 << 20]);
        let grown = memory().unwrap() - before;
        assert!(grown > 24 << 20, "32 MiB added {grown} bytes");
        drop(block);
    }
}
