//! Copying and pasting text, and the files that were copied in the Finder.

#[cfg(target_os = "macos")]
pub use macos::SystemClipboard;
#[cfg(not(target_os = "macos"))]
pub use other::SystemClipboard;

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;

    use objc2::rc::Retained;
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypeString};
    use objc2_foundation::{NSString, NSURL};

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

        /// The files that were copied, as in the Finder. Empty if something else was
        /// copied since.
        pub fn files(&self) -> Vec<PathBuf> {
            // SAFETY: The pasteboard is valid, and gives its items or nothing.
            let Some(items) = (unsafe { self.0.pasteboardItems() }) else {
                return Vec::new();
            };
            let paths = items.iter().filter_map(|item| {
                // SAFETY: The item is valid, and the type is a constant of AppKit.
                let address = unsafe { item.stringForType(NSPasteboardTypeFileURL) }?;
                // SAFETY: Reads the text as an address, and gives nothing if it is not one.
                let url = unsafe { NSURL::URLWithString(&address) }?;
                // SAFETY: The Finder can name a file by a number, which this turns into
                // its place.
                let url = unsafe { url.filePathURL() }.unwrap_or(url);
                // SAFETY: Only reads the address.
                let path = unsafe { url.path() }?;
                Some(PathBuf::from(path.to_string()))
            });
            paths.collect()
        }

        /// A number that changes whenever any app copies something.
        pub fn changes(&self) -> u64 {
            // SAFETY: Only reads the pasteboard's count.
            let count = unsafe { self.0.changeCount() };
            u64::try_from(count).unwrap_or_default()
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
        fn copied_files_are_read_and_text_is_not_taken_for_one() {
            let clipboard = private();
            assert!(clipboard.files().is_empty());
            let before = clipboard.changes();
            // SAFETY: A file address in the type that the Finder writes.
            unsafe {
                clipboard.0.clearContents();
                let address = NSString::from_str("file:///tmp/A%20loop.wav");
                assert!(
                    clipboard
                        .0
                        .setString_forType(&address, NSPasteboardTypeFileURL)
                );
            }
            assert!(clipboard.changes() > before);
            assert_eq!(clipboard.files(), [PathBuf::from("/tmp/A loop.wav")]);
            clipboard.write("/tmp/A loop.wav").unwrap();
            assert!(clipboard.files().is_empty());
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

        pub fn files(&self) -> Vec<std::path::PathBuf> {
            Vec::new()
        }

        pub fn changes(&self) -> u64 {
            0
        }
    }
}
