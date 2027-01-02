//! Draws the Echea interface with the GPU.
//!
//! Views describe a frame as a [`Scene`], and [`Renderer`] draws it.

/// Lets unit tests share the drawing helpers in `tests/common`.
#[cfg(test)]
extern crate self as fq_gfx;

mod atlas;
mod block_on;
mod image;
mod renderer;
mod scene;
mod text;
mod timer;
mod window;

pub use image::Image;
pub use renderer::{FrameStats, Renderer};
pub use scene::{Color, Primitive, Rect, Scene};
pub use text::{CaretSide, TextLayout, TextStyle, TextSystem};
#[doc(hidden)]
pub use window::Gpu;
pub use window::{Frame, FrameTime, WindowRenderer};
