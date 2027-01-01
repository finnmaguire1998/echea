//! The macOS implementation, written against CoreAudio directly.

pub mod audio;
mod hardware;
pub mod midi;
pub(crate) mod outputs;
pub mod thread;
