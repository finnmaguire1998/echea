//! Fetches one file from the internet, with the system's own `NSURLSession`.
//!
//! The call waits until the file is there, so give it a thread of its own.

use std::{
    io::ErrorKind,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64},
};

#[derive(Debug, PartialEq, Eq)]
pub enum DownloadError {
    /// The address is not one that may be fetched.
    Refused,
    /// There is nothing at the address, or it is not open to everyone.
    NotFound,
    /// The server could not be reached, or the connection was lost.
    Offline,
    /// The file could not be written.
    NotKept(ErrorKind),
    Cancelled,
}

/// Whether this is a secure address on GitHub, which is where packs are kept. A download from
/// a release moves on to `githubusercontent.com`.
pub fn is_github(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // A name before an `@` is a user, and the host is what follows it.
    !host.contains(['@', ':']) && (host == "github.com" || host.ends_with(".githubusercontent.com"))
}

/// Puts the file at `url` at `to`. `allowed` is asked about the address, and about the one
/// that the server moved it to. `progress` counts the bytes that have arrived, and setting
/// `cancel` stops it. Nothing is left at `to` unless this succeeds.
#[cfg(target_os = "macos")]
pub fn download(
    url: &str,
    to: &Path,
    allowed: fn(&str) -> bool,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<(), DownloadError> {
    macos::download(url, to, allowed, progress, cancel)
}

/// Other systems cannot fetch files yet.
#[cfg(not(target_os = "macos"))]
pub fn download(
    url: &str,
    _: &Path,
    allowed: fn(&str) -> bool,
    _: &AtomicU64,
    _: &AtomicBool,
) -> Result<(), DownloadError> {
    Err(if allowed(url) {
        DownloadError::Offline
    } else {
        DownloadError::Refused
    })
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc,
        },
        time::Duration,
    };

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2_foundation::{
        NSError, NSHTTPURLResponse, NSString, NSURL, NSURLResponse, NSURLSession,
        NSURLSessionConfiguration,
    };

    use super::DownloadError;

    const LOOK: Duration = Duration::from_millis(50);

    pub fn download(
        url: &str,
        to: &Path,
        allowed: fn(&str) -> bool,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        if !allowed(url) {
            return Err(DownloadError::Refused);
        }
        // SAFETY: A string is all that it needs.
        let address = unsafe { NSURL::URLWithString(&NSString::from_str(url)) };
        let address = address.ok_or(DownloadError::Refused)?;
        let (sender, result) = mpsc::channel();
        let place: PathBuf = to.to_owned();
        let done = RcBlock::new(
            move |file: *mut NSURL, response: *mut NSURLResponse, error: *mut NSError| {
                // SAFETY: Each is nil or alive while this runs.
                let found = unsafe {
                    keep(
                        file.as_ref(),
                        response.as_ref(),
                        !error.is_null(),
                        &place,
                        allowed,
                    )
                };
                // Nobody waits only if the caller is gone.
                let _ = sender.send(found);
            },
        );
        // SAFETY: An ephemeral session keeps no cookies and no cache. The block is copied by
        // the system, and owns everything that it uses.
        let (session, task) = unsafe {
            let settings = NSURLSessionConfiguration::ephemeralSessionConfiguration();
            let session = NSURLSession::sessionWithConfiguration(&settings);
            let task = session.downloadTaskWithURL_completionHandler(&address, &done);
            task.resume();
            (session, task)
        };
        let outcome = loop {
            match result.recv_timeout(LOOK) {
                Ok(outcome) => break outcome,
                Err(mpsc::RecvTimeoutError::Disconnected) => break Err(DownloadError::Offline),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            // SAFETY: Both may be used from any thread.
            unsafe {
                let received = task.countOfBytesReceived();
                progress.store(received.max(0) as u64, Ordering::Relaxed);
                if cancel.load(Ordering::Relaxed) {
                    task.cancel();
                }
            }
        };
        // SAFETY: A session must be ended, or it is never freed.
        unsafe { session.finishTasksAndInvalidate() };
        if cancel.load(Ordering::Relaxed) {
            let _ = fs::remove_file(to);
            return Err(DownloadError::Cancelled);
        }
        outcome
    }

    /// Moves what arrived to its place. The system removes it when the handler returns.
    ///
    /// # Safety
    ///
    /// The references must be from a completion handler.
    unsafe fn keep(
        file: Option<&NSURL>,
        response: Option<&NSURLResponse>,
        failed: bool,
        to: &Path,
        allowed: fn(&str) -> bool,
    ) -> Result<(), DownloadError> {
        let (Some(file), Some(response), false) = (file, response, failed) else {
            return Err(DownloadError::Offline);
        };
        // SAFETY: An answer to a web address is an `NSHTTPURLResponse`.
        let response: &NSHTTPURLResponse =
            unsafe { &*(response as *const NSURLResponse).cast::<NSHTTPURLResponse>() };
        // SAFETY: Reading from a live response and address.
        let (status, moved_to, path): (isize, Option<Retained<NSString>>, _) = unsafe {
            let text = response.URL().and_then(|address| address.absoluteString());
            (response.statusCode(), text, file.path())
        };
        if !moved_to.is_some_and(|url| allowed(&url.to_string())) {
            return Err(DownloadError::Refused);
        }
        match status {
            200 => {}
            401 | 403 | 404 => return Err(DownloadError::NotFound),
            _ => return Err(DownloadError::Offline),
        }
        let path = PathBuf::from(path.ok_or(DownloadError::Offline)?.to_string());
        fs::rename(&path, to)
            // The two may be on different disks.
            .or_else(|_| fs::copy(&path, to).map(drop))
            .map_err(|error| {
                let _ = fs::remove_file(to);
                DownloadError::NotKept(error.kind())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_secure_github_addresses_are_fetched() {
        for good in [
            "https://github.com/a/b/releases/download/packs-1/orchestra.zip",
            "https://objects.githubusercontent.com/x?y=1",
        ] {
            assert!(is_github(good), "{good}");
        }
        for bad in [
            "http://github.com/a",
            "https://github.com.example.com/a",
            "https://github.com@example.com/a",
            "https://example.com/github.com",
            "file:///etc/passwd",
            "https://github.com:8080/a",
        ] {
            assert!(!is_github(bad), "{bad}");
        }
    }
}
