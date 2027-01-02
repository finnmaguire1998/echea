//! Permission to use the microphone, which macOS asks the person for once.
//!
//! The Mac app says why in its `Info.plist`, under `NSMicrophoneUsageDescription`. A program
//! started from a terminal uses the terminal's permission.

#[cfg(target_os = "macos")]
pub use macos::{ask, open_settings, permission};
#[cfg(not(target_os = "macos"))]
pub use unsupported::{ask, open_settings, permission};

/// The page of System Settings where the person can change their mind.
pub const SETTINGS_PAGE: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Nobody has been asked. [`ask`] shows the question.
    NotAsked,
    Allowed,
    /// The person said no, or this Mac does not allow it. Asking again shows nothing, so offer
    /// [`open_settings`].
    Refused,
}

impl Permission {
    /// From the number that macOS uses.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn from_status(status: isize) -> Self {
        match status {
            0 => Self::NotAsked,
            3 => Self::Allowed,
            // 1 means that the Mac's owner does not allow it, and 2 that the person said no.
            _ => Self::Refused,
        }
    }
}

/// Systems that do not ask.
#[cfg(not(target_os = "macos"))]
mod unsupported {
    use super::Permission;

    pub fn permission() -> Permission {
        Permission::Allowed
    }

    pub fn ask(answered: impl FnOnce(Permission) + Send + 'static) {
        answered(Permission::Allowed);
    }

    pub fn open_settings() -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::Mutex;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2::{class, msg_send};
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};

    use super::{Permission, SETTINGS_PAGE};

    // None of the approved libraries has these.
    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {
        static AVMediaTypeAudio: &'static NSString;
    }

    /// What the person has said so far. Never asks them.
    pub fn permission() -> Permission {
        // SAFETY: the class has this method, which takes a media type and returns an `NSInteger`.
        let status: isize = unsafe {
            msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio]
        };
        Permission::from_status(status)
    }

    /// Shows the question if nobody has been asked, and returns at once. `answered` gets the
    /// answer later, on a thread of the system's. If they were asked before, it gets the old
    /// answer soon.
    pub fn ask(answered: impl FnOnce(Permission) + Send + 'static) {
        let answered = Mutex::new(Some(answered));
        let block = RcBlock::new(move |is_allowed: Bool| {
            let answered = answered
                .lock()
                .ok()
                .and_then(|mut answered| answered.take());
            if let Some(answered) = answered {
                answered(if is_allowed.as_bool() {
                    Permission::Allowed
                } else {
                    Permission::Refused
                });
            }
        });
        // SAFETY: the class has this method, which takes a media type and a block that gets a
        // `BOOL`. It copies the block, which may be called on any thread: it holds only what is
        // `Send`, behind a lock.
        unsafe {
            let _: () = msg_send![
                class!(AVCaptureDevice),
                requestAccessForMediaType: AVMediaTypeAudio,
                completionHandler: &*block
            ];
        }
    }

    /// Opens the page of System Settings. Returns whether that worked.
    pub fn open_settings() -> bool {
        let address = NSString::from_str(SETTINGS_PAGE);
        // SAFETY: reads the string, and gives nothing if it is not an address.
        let Some(url) = (unsafe { NSURL::URLWithString(&address) }) else {
            return false;
        };
        // SAFETY: both are valid, and the call takes nothing else from us.
        unsafe { NSWorkspace::sharedWorkspace().openURL(&url) }
    }
}

#[test]
fn only_a_clear_yes_is_permission() {
    let all = [0, 1, 2, 3, 4, -1].map(Permission::from_status);
    use Permission::{Allowed, NotAsked, Refused};
    assert_eq!(all, [NotAsked, Refused, Refused, Allowed, Refused, Refused]);
}

/// Without this line, macOS ends the app as soon as it asks.
#[test]
fn the_mac_app_says_why_it_wants_the_microphone() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packaging/macos/Info.plist"
    );
    let plist = std::fs::read_to_string(folder).unwrap();
    let (_, after) = plist
        .split_once("<key>NSMicrophoneUsageDescription</key>")
        .unwrap();
    let why = after.trim_start().strip_prefix("<string>").unwrap();
    assert!(why.split_once("</string>").unwrap().0.len() > 20);
}
