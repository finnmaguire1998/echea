//! Whether the person wants less movement on the screen.

/// Whether the system asks apps to avoid movement. False where the system has no such
/// setting. Ask again when the window comes to the front, because it can change.
#[cfg(target_os = "macos")]
pub fn reduces_motion() -> bool {
    use objc2_app_kit::NSWorkspace;
    // SAFETY: Both only read, take no pointers from us, and have no conditions beyond a
    // valid workspace. The first returns the one that every app has.
    unsafe { NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() }
}

/// Whether the system asks apps to avoid movement. This system has no such setting.
#[cfg(not(target_os = "macos"))]
pub fn reduces_motion() -> bool {
    false
}
