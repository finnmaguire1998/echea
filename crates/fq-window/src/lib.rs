//! Connects a `winit` window to the widgets in `fq-ui`: the pointer, the
//! keyboard, typed text and the clipboard.
//!
//! Programs keep their own widgets and drawing.

mod clipboard;
mod input;
mod text;

pub use clipboard::WindowClipboard;
pub use input::{Input, command_alone, is_command_key};
pub use text::TextInput;

#[cfg(target_os = "macos")]
use std::{ffi::c_void, ptr::NonNull};

/// The window's `NSView`, for the parts of macOS that `winit` does not cover.
#[cfg(target_os = "macos")]
pub fn view(window: &winit::window::Window) -> Option<NonNull<c_void>> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(handle) => Some(handle.ns_view),
        _ => None,
    }
}
