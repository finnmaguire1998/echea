//! Building blocks for the Echea interface.

#![forbid(unsafe_code)]

pub mod access;
pub mod button;
pub mod column;
pub mod dial;
pub mod edit;
pub mod fader;
pub mod finder;
pub mod graph;
pub mod help;
pub mod icon;
pub mod lanes;
pub mod list;
pub mod look;
pub mod menu;
pub mod meter;
mod motion;
pub use motion::{AT_ONCE, Glide, SLIDE};
pub mod number;
pub mod piano;
pub mod scroll;
pub mod slider;
pub mod tabs;
#[cfg(test)]
mod testing;
pub mod text_area;
pub mod text_field;
pub mod timeline;
pub mod tree;
pub mod turn;
pub mod wheel;

/// Describes widgets to screen readers.
pub use accesskit;

pub use motion::{BEND, REFLOW, TRAVEL, progress};
