//! Operating system integration: audio output, MIDI input, real-time threads,
//! the clipboard, dialogs, downloads, dates,
//! which Mac this is, keeping it awake, sharing a file, text input, scrolling, the title bar and
//! the setting for less movement.

pub mod about_mac;
pub mod about_window;
pub mod audio;
pub mod audio_group;
pub mod awake;
pub mod clipboard;
pub mod clock;
pub mod control;
pub mod date;
pub mod dialogs;
pub mod download;
#[cfg(target_os = "macos")]
pub mod drag;
pub mod drag_out;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod menu;
pub mod midi;
mod motion;
pub mod outputs;
pub mod picture;
#[cfg(target_os = "macos")]
pub mod scroll;
pub mod share;
pub mod text_input;
pub mod title_bar;

pub use motion::reduces_motion;
