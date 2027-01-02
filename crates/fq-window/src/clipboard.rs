use std::path::PathBuf;

use fq_platform::clipboard::SystemClipboard;
use fq_ui::tree::Clipboard;

/// Lets widgets copy and paste with other apps. Use it on the main thread.
#[derive(Default)]
pub struct WindowClipboard(SystemClipboard);

impl Clipboard for WindowClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        self.0.read()
    }

    fn write(&mut self, text: &str) -> Result<(), String> {
        self.0.write(text)
    }

    fn files(&mut self) -> Vec<PathBuf> {
        self.0.files()
    }

    fn changes(&mut self) -> u64 {
        self.0.changes()
    }
}
