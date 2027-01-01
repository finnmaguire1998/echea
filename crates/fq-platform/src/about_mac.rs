//! Which Mac this is, and opening an email in the person's own email app.

#[cfg(target_os = "macos")]
pub use macos::{mac_model, macos_version, open_mail};

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{CStr, c_char, c_int, c_void};

    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSProcessInfo, NSString, NSURL};

    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            old: *mut c_void,
            old_length: *mut usize,
            new: *mut c_void,
            new_length: usize,
        ) -> c_int;
    }

    /// Such as "15.2".
    pub fn macos_version() -> Option<String> {
        let version = NSProcessInfo::processInfo().operatingSystemVersion();
        let (major, minor, patch) = (
            version.majorVersion,
            version.minorVersion,
            version.patchVersion,
        );
        Some(match patch {
            0 => format!("{major}.{minor}"),
            _ => format!("{major}.{minor}.{patch}"),
        })
    }

    /// Such as "Mac15,3".
    pub fn mac_model() -> Option<String> {
        let mut text = [0_u8; 64];
        let mut length = text.len();
        // SAFETY: The name ends with a zero, and `length` says how much room `text` has,
        // which is all that the system writes to. Nothing new is set.
        let failed = unsafe {
            sysctlbyname(
                c"hw.model".as_ptr(),
                text.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if failed != 0 {
            return None;
        }
        let model = CStr::from_bytes_until_nul(&text).ok()?.to_str().ok()?;
        (!model.is_empty()).then(|| model.to_owned())
    }

    /// Opens a `mailto:` address in the person's email app. Returns whether one took it.
    pub fn open_mail(address: &str) -> bool {
        if !address.starts_with("mailto:") {
            return false;
        }
        let address = NSString::from_str(address);
        // SAFETY: Reads the string, and gives nothing if it is not an address.
        let Some(url) = (unsafe { NSURL::URLWithString(&address) }) else {
            return false;
        };
        // SAFETY: Both are valid, and the call takes nothing else from us.
        unsafe { NSWorkspace::sharedWorkspace().openURL(&url) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn this_mac_says_what_it_is() {
            let version = macos_version().unwrap();
            assert!(version.contains('.'), "{version}");
            assert!(mac_model().is_some());
        }

        #[test]
        fn only_an_email_address_is_opened() {
            assert!(!open_mail("https://example.com"));
        }
    }
}

/// Other systems do not say.
#[cfg(not(target_os = "macos"))]
pub fn macos_version() -> Option<String> {
    None
}

/// Other systems do not say.
#[cfg(not(target_os = "macos"))]
pub fn mac_model() -> Option<String> {
    None
}

/// Other systems cannot open an email yet.
#[cfg(not(target_os = "macos"))]
pub fn open_mail(_: &str) -> bool {
    false
}
