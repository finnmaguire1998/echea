//! The speakers and headphones that sound can play on.

#[cfg(target_os = "macos")]
pub use crate::macos::outputs::{OutputWatch, watch_outputs};
#[cfg(not(target_os = "macos"))]
pub use unsupported::{OutputWatch, watch_outputs};

/// A device's lasting id. It is the same each time the device connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputId(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: OutputId,
    /// As the Mac shows it. No two in a list are the same.
    pub name: String,
    /// How many channels of sound it takes.
    pub channels: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputList {
    pub devices: Vec<OutputDevice>,
    /// What the Mac plays on. `None` if there is nothing.
    pub default: Option<OutputId>,
}

/// Stands in on systems without audio output.
#[cfg(not(target_os = "macos"))]
mod unsupported {
    use super::OutputList;
    use crate::audio::AudioError;

    /// Always fails.
    pub fn watch_outputs(
        _: impl FnMut(OutputList) + Send + 'static,
    ) -> Result<OutputWatch, AudioError> {
        Err(AudioError::Unsupported)
    }

    /// There is never one, because `watch_outputs` always fails.
    pub struct OutputWatch(());

    impl OutputWatch {
        pub fn look_again(&self) {}
    }
}
