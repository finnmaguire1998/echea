//! How much room is left on a disk.

use std::path::Path;

/// How many bytes can still be written in the folder of this file, or in this folder. `None` if
/// the system does not say.
pub fn free_space(path: &Path) -> Option<u64> {
    // A file that is about to be made is not there yet.
    unix::free_space(path).or_else(|| unix::free_space(path.parent()?))
}

#[cfg(all(target_os = "macos", target_pointer_width = "64"))]
use statvfs as unix;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
use statvfs as unix;
#[cfg(not(all(
    any(target_os = "macos", target_os = "linux"),
    target_pointer_width = "64"
)))]
mod unix {
    pub fn free_space(_: &std::path::Path) -> Option<u64> {
        None
    }
}

#[cfg(all(
    any(target_os = "macos", target_os = "linux"),
    target_pointer_width = "64"
))]
mod statvfs {
    use std::ffi::{CString, c_char, c_int};
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    /// How each system counts blocks.
    #[cfg(target_os = "macos")]
    type Count = u32;
    #[cfg(target_os = "linux")]
    type Count = u64;

    /// The start of `struct statvfs`, from <sys/statvfs.h>.
    #[repr(C)]
    struct Statvfs {
        block: u64,
        /// The size that the numbers below count in.
        fragment: u64,
        blocks: Count,
        free: Count,
        /// For programs without special rights.
        available: Count,
        /// More room than the rest of it needs on either system.
        rest: [u64; 32],
    }

    unsafe extern "C" {
        fn statvfs(path: *const c_char, result: *mut Statvfs) -> c_int;
    }

    pub fn free_space(path: &Path) -> Option<u64> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut result = MaybeUninit::<Statvfs>::zeroed();
        // SAFETY: the path ends with a zero, and there is more room for the result than the
        // system writes.
        if unsafe { statvfs(path.as_ptr(), result.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: it holds only numbers, for which zero is valid too.
        let result = unsafe { result.assume_init() };
        #[allow(clippy::useless_conversion)]
        result.fragment.checked_mul(result.available.into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn it_agrees_with_the_systems_own_tool() {
        let folder = std::env::temp_dir();
        let output = std::process::Command::new("df")
            .arg("-Pk")
            .arg(&folder)
            .output();
        let output = String::from_utf8(output.unwrap().stdout).unwrap();
        let line = output.lines().last().unwrap();
        // The size, what is used, and what is free, in units of 1,024 bytes.
        let numbers: Vec<u64> = line
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        let expected = numbers[2] * 1_024;
        let found = free_space(&folder).unwrap();
        // Other programs write at the same time.
        assert!(found.abs_diff(expected) < 2 << 30, "{found} {expected}");
        assert!(free_space(&folder.join("not there yet.wav")).is_some());
        assert_eq!(free_space(Path::new("/no such folder/at all/x")), None);
    }
}
