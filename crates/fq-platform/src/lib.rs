//! Operating system integration: audio output and input, MIDI input, real-time threads,
//! the clipboard, dialogs, downloads, dates,
//! which Mac this is, sharing a file, text input, the title bar and the setting for less movement.

pub mod about_mac;
pub mod about_window;
pub mod audio;
pub mod audio_group;
pub mod clipboard;
pub mod clock;
pub mod control;
pub mod date;
pub mod dialogs;
pub mod disk_space;
pub mod download;
#[cfg(target_os = "macos")]
pub mod drag;
pub mod input;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod menu;
pub mod microphone;
pub mod midi;
mod motion;
pub mod outputs;
pub mod share;
pub mod simulated;
mod slot;
pub mod text_input;
pub mod title_bar;

pub use motion::reduces_motion;
