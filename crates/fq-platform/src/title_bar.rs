//! Fits the window's own buttons into a top bar that the program draws.

#![cfg(target_os = "macos")]

use std::{
    ffi::c_void,
    ptr::NonNull,
    sync::atomic::{AtomicU64, Ordering},
};

use block2::RcBlock;
use objc2::{
    rc::Retained,
    runtime::{AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{
    NSView, NSWindow, NSWindowButton, NSWindowDidResizeNotification, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSNotificationCenter, NSRect};

/// The bar's height, as last asked for, for the resizes that come between frames. There is
/// only one window.
static HEIGHT: AtomicU64 = AtomicU64::new(0);

/// Stops macOS from moving the window whenever its top edge is dragged.
/// Otherwise, dragging a slider there would move the window too. The program
/// can still start a move itself.
///
/// This changes the view and not the window, because macOS never rescues a
/// window that is marked as unmovable when its display is unplugged.
///
/// Call it once, for the program's only window.
///
/// # Safety
///
/// `view` must be the live `NSView` of a window, and nothing may have changed
/// or observed its class since the window was made.
pub unsafe fn stop_system_drags(view: NonNull<c_void>) {
    MainThreadMarker::new().expect("windows are only used on the main thread");
    // SAFETY: The caller promises that this is a live view.
    let view: &AnyObject = unsafe { view.cast().as_ref() };
    let mut class = ClassBuilder::new("EcheaTitleBarView", view.class())
        .expect("the title bar is only set up once");
    // SAFETY: The function has the parameters and result that AppKit documents
    // for this method.
    unsafe {
        class.add_method(
            sel!(mouseDownCanMoveWindow),
            never_moves_window as extern "C" fn(_, _) -> _,
        );
    }
    // SAFETY: Our class extends the view's own class without adding storage,
    // so everything that was true of the view still is.
    unsafe { AnyObject::set_class(view, class.register()) };
}

extern "C" fn never_moves_window(_: &NSView, _: Sel) -> Bool {
    Bool::NO
}

/// Keeps the close, minimise and zoom buttons centred in a bar of this height,
/// in points, while the window changes size.
///
/// macOS puts them back at every step of a resize, and shows that step before
/// the program draws its next frame. Waiting for the frame would therefore make
/// them jump, so this moves them at the end of the step itself. Doing it any
/// earlier fails, because macOS is still moving them.
///
/// Call it once, for the program's only window. It lasts until the program ends.
/// Also call [`centre_buttons`] before every frame, because macOS may move them
/// at other times too.
///
/// # Safety
///
/// `view` must be the live `NSView` of a window.
pub unsafe fn keep_buttons_centred(view: NonNull<c_void>, height: f64) {
    MainThreadMarker::new().expect("windows are only used on the main thread");
    // SAFETY: The caller promises that this is a live view.
    let view: &NSView = unsafe { view.cast().as_ref() };
    let Some(window) = view.window() else { return };
    HEIGHT.store(height.to_bits(), Ordering::Relaxed);
    centre(&window, height);
    let resized = RcBlock::new(move |notification: NonNull<NSNotification>| {
        // SAFETY: The system passes a live notification.
        let object = unsafe { notification.as_ref().object() };
        // SAFETY: It is only sent for the window below, on the main thread,
        // where macOS resizes it.
        let window: Option<Retained<NSWindow>> = object.map(|it| unsafe { Retained::cast(it) });
        if let Some(window) = window {
            centre(&window, f64::from_bits(HEIGHT.load(Ordering::Relaxed)));
        }
    });
    // SAFETY: The block takes the one argument that the system passes. With no
    // queue, it runs on the thread that resized the window, which is the main
    // one. The centre keeps the block and its observer, which are never removed.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidResizeNotification),
            Some(&window),
            None,
            &resized,
        );
    }
}

/// Centres the close, minimise and zoom buttons in a bar of this height, in
/// points. Does nothing in full screen, where the system hides them.
///
/// It only touches what is in the wrong place, so it is cheap to call before
/// every frame.
///
/// # Safety
///
/// `view` must be the live `NSView` of a window.
pub unsafe fn centre_buttons(view: NonNull<c_void>, height: f64) {
    MainThreadMarker::new().expect("windows are only used on the main thread");
    // SAFETY: The caller promises that this is a live view.
    let view: &NSView = unsafe { view.cast().as_ref() };
    HEIGHT.store(height.to_bits(), Ordering::Relaxed);
    if let Some(window) = view.window() {
        centre(&window, height);
    }
}

fn centre(window: &NSWindow, height: f64) {
    if window.styleMask().contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    let buttons = [
        NSWindowButton::NSWindowCloseButton,
        NSWindowButton::NSWindowMiniaturizeButton,
        NSWindowButton::NSWindowZoomButton,
    ]
    .map(|button| window.standardWindowButton(button));
    // The buttons sit in a title bar, inside a container that hides whatever
    // reaches outside it. The container must therefore grow first.
    // SAFETY: Reading a view's parent on the main thread has no conditions.
    let container = buttons[0]
        .as_ref()
        .and_then(|button| unsafe { button.superview() })
        .and_then(|title_bar| unsafe { title_bar.superview() });
    let Some(container) = container else { return };
    let top = window.frame().size.height;
    let old = container.frame();
    let mut new = old;
    new.size.height = height;
    new.origin.y = top - height;
    if new != old {
        // SAFETY: Changing a frame on the main thread has no conditions.
        unsafe { container.setFrame(new) };
    }
    for button in buttons.into_iter().flatten() {
        let old = button.frame();
        let new = centred(old, height);
        if new != old {
            // SAFETY: As above.
            unsafe { button.setFrameOrigin(new.origin) };
        }
    }
}

fn centred(mut button: NSRect, height: f64) -> NSRect {
    button.origin.y = ((height - button.size.height) / 2.0).round();
    button
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::{NSPoint, NSSize};

    #[test]
    fn a_button_moves_only_up_or_down() {
        let button = NSRect::new(NSPoint::new(8.0, 3.0), NSSize::new(14.0, 16.0));
        let moved = centred(button, 48.0);
        assert_eq!(moved.origin, NSPoint::new(8.0, 16.0));
        assert_eq!(moved.size, button.size);
        assert_eq!(centred(moved, 48.0), moved);
    }
}
