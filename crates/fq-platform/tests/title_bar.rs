//! Resizes a real window, which is never shown, and checks that its buttons are
//! already in place before the program could draw a frame.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::buttons_stay_centred_at_every_step_of_a_resize();
    println!("the window's buttons stay centred at every step of a resize");
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ptr::NonNull;

    use fq_platform::title_bar::{centre_buttons, keep_buttons_centred};
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSView, NSWindow, NSWindowButton, NSWindowStyleMask,
    };
    use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

    const BAR: f64 = 52.0;

    fn window(main: MainThreadMarker) -> Retained<NSWindow> {
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let content = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(900.0, 600.0));
        // SAFETY: The arguments are valid, and turning off this setting leaves
        // `Retained` as the window's only owner.
        unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                main.alloc(),
                content,
                style,
                NSBackingStoreType::NSBackingStoreBuffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window.setTitlebarAppearsTransparent(true);
            window
        }
    }

    /// Resizes the window as a drag does, and returns how far any button was
    /// from the middle of the bar at the worst step.
    fn worst_step(window: &NSWindow) -> f64 {
        let mut worst = 0.0_f64;
        for step in 1..=40 {
            let step = f64::from(step);
            let mut frame = window.frame();
            frame.size.width += if step > 20.0 { -7.0 } else { 7.0 };
            frame.size.height += if step > 20.0 { -5.0 } else { 5.0 };
            window.setFrame_display(frame, true);
            for button in [
                NSWindowButton::NSWindowCloseButton,
                NSWindowButton::NSWindowMiniaturizeButton,
                NSWindowButton::NSWindowZoomButton,
            ] {
                let button = window.standardWindowButton(button).expect("a button");
                let in_window = button.convertRect_toView(button.bounds(), None);
                let middle = in_window.origin.y + in_window.size.height / 2.0;
                let from_top = window.frame().size.height - middle;
                worst = worst.max((from_top - BAR / 2.0).abs());
            }
        }
        worst
    }

    pub fn buttons_stay_centred_at_every_step_of_a_resize() {
        let main = MainThreadMarker::new().expect("this test runs on the main thread");
        // Windows need the application object to exist.
        let _app = NSApplication::sharedApplication(main);

        // Only centring before each frame leaves them out of place in between.
        // If this ever fails, macOS has stopped moving them, and
        // `keep_buttons_centred` may no longer be needed.
        let before = window(main);
        let view: Retained<NSView> = before.contentView().expect("a view");
        // SAFETY: The view and its window are alive.
        unsafe { centre_buttons(NonNull::from(&*view).cast(), BAR) };
        let jump = worst_step(&before);
        println!("centred only before each frame: {jump} points out of place");
        assert!(jump > 1.0, "macOS no longer moves the buttons");

        let after = window(main);
        let view: Retained<NSView> = after.contentView().expect("a view");
        // SAFETY: As above.
        unsafe { keep_buttons_centred(NonNull::from(&*view).cast(), BAR) };
        let jump = worst_step(&after);
        println!("kept centred: {jump} points out of place");
        // Buttons sit on whole points, so half a point is not a mistake.
        assert!(jump <= 0.5, "a button was {jump} points out of place");
    }
}
