//! A picture that can be drawn in a scene.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// A picture's dots. Cheap to copy, and drawn from the graphics card's memory after the
/// first time.
#[derive(Clone)]
pub struct Image {
    pub(crate) id: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Arc<[u8]>,
}

impl Image {
    /// The most dots along a side.
    pub const LARGEST: u32 = 1_024;

    /// Four bytes a dot, row by row from the top left: red, green, blue and opacity, as
    /// shown on screen. `None` if the size is 0 or above [`Self::LARGEST`], or the bytes
    /// do not match it.
    pub fn new(width: u32, height: u32, rgba: &[u8]) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let fits = |side| (1..=Self::LARGEST).contains(&side);
        let good = fits(width) && fits(height) && rgba.len() == (width * height * 4) as usize;
        good.then(|| Self {
            // Relaxed: only that no two are the same matters.
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba: rgba.into(),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image {} ({} × {})", self.id, self.width, self.height)
    }
}
