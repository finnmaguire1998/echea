//! What macOS knows about scrolling that `winit` does not pass on: whether it is the glide
//! after the fingers have left, and which way round the user scrolls.

#![cfg(target_os = "macos")]

use std::{cell::Cell, ptr::NonNull};

use block2::RcBlock;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventPhase};
use objc2_foundation::MainThreadMarker;

/// What the latest scroll event said about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Latest {
    /// It carries on by itself after the fingers have left.
    pub glides: bool,
    /// Natural scrolling is on, so the distances were turned round.
    pub natural: bool,
}

thread_local! {
    // Events only arrive on the main thread, so this needs no locks.
    static LATEST: Cell<Latest> = const { Cell::new(Latest { glides: false, natural: false }) };
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Starts following the program's scroll events. Calling it again does nothing.
pub fn watch() {
    MainThreadMarker::new().expect("scrolling is followed on the main thread");
    if WATCHING.replace(true) {
        return;
    }
    let block = RcBlock::new(|event: NonNull<NSEvent>| {
        // SAFETY: The monitor is only asked for scroll events, and the event lives while
        // the block runs. Both methods may be used on a scroll event.
        let latest = unsafe {
            let event = event.as_ref();
            Latest {
                glides: event.momentumPhase() != NSEventPhase::None,
                natural: event.isDirectionInvertedFromDevice(),
            }
        };
        LATEST.set(latest);
        // It goes on to the window as it was.
        event.as_ptr()
    });
    // SAFETY: The block returns the event that it was given, which is what a local monitor
    // has to do, and only reads from it.
    let monitor = unsafe {
        NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::ScrollWheel, &block)
    };
    // It is never removed, so it is never let go.
    std::mem::forget(monitor);
}

/// What the latest scroll event said. It arrives here before the window hears of it.
pub fn latest() -> Latest {
    LATEST.get()
}
