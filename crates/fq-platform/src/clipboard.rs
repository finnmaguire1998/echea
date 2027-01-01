//! Copying and pasting text.

#[cfg(target_os = "macos")]
pub use macos::SystemClipboard;
#[cfg(not(target_os = "macos"))]
pub use other::SystemClipboard;

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    /// The clipboard shared by every app. Use it on the main thread.
    pub struct SystemClipboard(Retained<NSPasteboard>);

    impl SystemClipboard {
        pub fn new() -> Self {
            // SAFETY: Returns the shared pasteboard, and has no other effect.
            Self(unsafe { NSPasteboard::generalPasteboard() })
        }

        /// The text on the clipboard, or `None` if it holds something else.
        pub fn read(&self) -> Result<Option<String>, String> {
            // SAFETY: The pasteboard is valid, and the type is a constant that
            // AppKit sets up before any of our code runs.
            let text = unsafe { self.0.stringForType(NSPasteboardTypeString) };
            Ok(text.map(|text| text.to_string()))
        }

        pub fn write(&self, text: &str) -> Result<(), String> {
            let text = NSString::from_str(text);
            // SAFETY: As in `read`. Clearing first is required, because it
            // makes this app the owner of the contents.
            let written = unsafe {
                self.0.clearContents();
                self.0.setString_forType(&text, NSPasteboardTypeString)
            };
            let error = || "macOS did not accept the copied text".to_owned();
            written.then_some(()).ok_or_else(error)
        }
    }

    impl Default for SystemClipboard {
        fn default() -> Self {
            Self::new()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// A private pasteboard, so tests leave the real clipboard alone.
        fn private() -> SystemClipboard {
            // SAFETY: Creates a new pasteboard, and has no other effect.
            SystemClipboard(unsafe { NSPasteboard::pasteboardWithUniqueName() })
        }

        #[test]
        fn text_comes_back_unchanged() {
            let clipboard = private();
            assert_eq!(clipboard.read(), Ok(None));
            for text in ["日本語 é 👩‍👩‍👧", "second", ""] {
                clipboard.write(text).unwrap();
                assert_eq!(clipboard.read().unwrap().as_deref(), Some(text));
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod other {
    const ERROR: &str = "copying and pasting does not work on this system yet";

    /// A placeholder that always fails.
    #[derive(Default)]
    pub struct SystemClipboard;

    impl SystemClipboard {
        pub fn new() -> Self {
            Self
        }

        pub fn read(&self) -> Result<Option<String>, String> {
            Err(ERROR.into())
        }

        pub fn write(&self, _: &str) -> Result<(), String> {
            Err(ERROR.into())
        }
    }
}
