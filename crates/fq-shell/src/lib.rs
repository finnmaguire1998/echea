//! What Echea and the apps beside it do with a window: open it, draw it, choose its theme
//! and size, and take the files that are dropped on it.
//!
//! Programs keep their own event loop, widgets and settings folder.

pub mod drops;
pub mod midi;
pub mod options;
pub mod pacer;
pub mod theme_file;
pub mod window;
pub mod zoom;
