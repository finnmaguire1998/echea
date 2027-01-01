//! Where the pointer is while files are dragged over the window. `winit` only says which files.

use std::{ffi::c_void, ptr::NonNull};

use objc2_app_kit::NSView;
use objc2_foundation::MainThreadMarker;

/// In points from the top left corner of the view. `None` if it is outside.
///
/// # Safety
///
/// `view` must be the live `NSView` of a window.
pub unsafe fn pointer(view: NonNull<c_void>) -> Option<[f64; 2]> {
    let _main = MainThreadMarker::new()?;
    // SAFETY: The caller promises that this is a live view.
    let view: &NSView = unsafe { view.cast().as_ref() };
    let window = view.window()?;
    // SAFETY: We are on the main thread, and the window is live.
    let point = unsafe { window.mouseLocationOutsideOfEventStream() };
    let point = view.convertPoint_fromView(point, None);
    let bounds = view.bounds();
    let x = point.x - bounds.origin.x;
    let y = point.y - bounds.origin.y;
    // Views count from the bottom unless they are flipped.
    let y = if view.isFlipped() {
        y
    } else {
        bounds.size.height - y
    };
    let is_inside = (0.0..bounds.size.width).contains(&x) && (0.0..bounds.size.height).contains(&y);
    is_inside.then_some([x, y])
}
