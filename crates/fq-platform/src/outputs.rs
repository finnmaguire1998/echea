//! The speakers and headphones that sound can play on.

#[cfg(target_os = "macos")]
pub use crate::macos::outputs::{OutputWatch, output_delay, output_kind, watch_outputs};
#[cfg(not(target_os = "macos"))]
pub use unsupported::{OutputWatch, output_delay, output_kind, watch_outputs};

/// A device's lasting id. It is the same each time the device connects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputId(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: OutputId,
    /// As the Mac shows it. No two in a list are the same.
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutputList {
    pub devices: Vec<OutputDevice>,
    /// What the Mac plays on. `None` if there is nothing.
    pub default: Option<OutputId>,
}

/// What a device is, as far as it matters to someone who wants to hear themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    /// The Mac's own microphone, or its own loudspeakers, which a microphone would pick up.
    /// What is plugged into the Mac's socket does not count.
    BuiltIn,
    /// Too slow for hearing yourself sing.
    Bluetooth,
    Other,
}

/// Stands in on systems without audio output.
#[cfg(not(target_os = "macos"))]
mod unsupported {
    use super::{DeviceKind, OutputId, OutputList};
    use crate::audio::AudioError;

    /// Always fails.
    pub fn watch_outputs(
        _: impl FnMut(OutputList) + Send + 'static,
    ) -> Result<OutputWatch, AudioError> {
        Err(AudioError::Unsupported)
    }

    pub fn output_kind(_: Option<&OutputId>) -> Option<DeviceKind> {
        None
    }

    pub fn output_delay(_: Option<&OutputId>) -> Option<u32> {
        None
    }

    /// There is never one, because `watch_outputs` always fails.
    pub struct OutputWatch(());

    impl OutputWatch {
        pub fn look_again(&self) {}
    }
}
