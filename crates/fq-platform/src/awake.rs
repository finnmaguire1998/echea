//! Asks the Mac not to go to sleep while there is work that sleep would cut off.
//!
//! Closing the lid still puts it to sleep. `pmset -g assertions` shows the promise and its
//! reason. None of this is for the audio thread.

/// The Mac's promise to stay awake, which dropping this gives back. It does nothing on
/// other systems, or if the Mac does not make the promise.
pub struct Awake {
    #[cfg(target_os = "macos")]
    _activity: macos::Activity,
}

impl Awake {
    /// `why` is what the Mac's own tools show. The screen may go dark unless `screen_too`.
    pub fn new(why: &str, screen_too: bool) -> Self {
        #[cfg(not(target_os = "macos"))]
        let _ = (why, screen_too);
        Self {
            #[cfg(target_os = "macos")]
            _activity: macos::Activity::begin(why, screen_too),
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2_foundation::{NSActivityOptions, NSObject, NSProcessInfo, NSString};

    /// What `beginActivityWithOptions` gave, until it is ended.
    pub struct Activity(Retained<NSObject>);

    impl Activity {
        pub fn begin(why: &str, screen_too: bool) -> Self {
            // The user asked for this work, so the Mac should not go to sleep by itself.
            let mut options = NSActivityOptions::NSActivityUserInitiated;
            if screen_too {
                options |= NSActivityOptions::NSActivityIdleDisplaySleepDisabled;
            }
            let why = NSString::from_str(why);
            // SAFETY: Any thread may use `NSProcessInfo`. The options are ones that it
            // declares, and the reason is a string that lives through the call.
            let activity = unsafe {
                NSProcessInfo::processInfo().beginActivityWithOptions_reason(options, &why)
            };
            Self(activity)
        }
    }

    impl Drop for Activity {
        fn drop(&mut self) {
            // SAFETY: This is what `beginActivityWithOptions` gave, and it is ended only
            // here, once.
            unsafe { NSProcessInfo::processInfo().endActivity(&self.0) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_promise_can_be_made_and_given_back() {
        for screen_too in [false, true] {
            let _awake = Awake::new("Echea is testing", screen_too);
        }
    }
}
