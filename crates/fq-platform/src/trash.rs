//! Moving something to the Bin, from which its owner can still get it back.

use std::{io, path::Path};

/// Moves a file or folder to the Bin.
///
/// # Errors
///
/// Fails if it cannot be moved there. Then it is where it was.
#[cfg(target_os = "macos")]
pub fn move_to_bin(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};

    let path = path
        .to_str()
        .ok_or_else(|| io::Error::other("its name cannot be read"))?;
    // SAFETY: both are plain Foundation calls, which any thread may make, and the string
    // and the address live until they return.
    let moved = unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None)
    };
    moved.map_err(|error| io::Error::other(error.localizedDescription().to_string()))
}

/// Only a Mac has a Bin that this can reach.
#[cfg(not(target_os = "macos"))]
pub fn move_to_bin(_: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "there is no Bin on this system",
    ))
}
