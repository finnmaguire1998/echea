//! Operating system integration: audio output, MIDI input, real-time threads,
//! the clipboard, dialogs, downloads, dates,
//! which Mac this is, sharing a file, text input, the title bar, promised files and the setting
//! for less movement.

pub mod about_mac;
pub mod about_window;
pub mod audio;
pub mod audio_group;
pub mod clipboard;
pub mod clock;
pub mod control;
pub mod date;
pub mod dialogs;
pub mod download;
#[cfg(target_os = "macos")]
pub mod drag;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod menu;
pub mod midi;
mod motion;
pub mod outputs;
#[cfg(target_os = "macos")]
pub mod promise;
pub mod share;
pub mod text_input;
pub mod title_bar;

pub use motion::reduces_motion;
