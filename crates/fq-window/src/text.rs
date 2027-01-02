use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use fq_gfx::Rect;
use fq_ui::tree::Event;
use winit::{
    dpi::{LogicalPosition, LogicalSize},
    window::{Window, WindowId},
};

/// Text that `winit` does not report as a key press, and where typing goes.
#[derive(Default)]
pub struct TextInput {
    /// Collected before the next event, so that text stays in order.
    waiting: Rc<RefCell<VecDeque<Event>>>,
    /// The window and place that the system was last told.
    caret: Option<(WindowId, Option<Rect>)>,
}

impl TextInput {
    /// Collects text that `winit` does not report. `wake` is called when there
    /// is some, and should make the program call [`next`](Self::next).
    ///
    /// Call it once for each window, before the window is shown. The text of all of them
    /// comes out of [`next`](Self::next), in order.
    #[cfg(target_os = "macos")]
    pub fn watch(&self, window: &Window, wake: impl Fn() + 'static) {
        let Some(view) = crate::view(window) else {
            return;
        };
        let waiting = Rc::clone(&self.waiting);
        // SAFETY: The view was just taken from a live `winit` window.
        unsafe {
            fq_platform::text_input::watch(view, move |inserted| {
                waiting
                    .borrow_mut()
                    .push_back(event(inserted.text, inserted.replaces));
                wake();
            });
        }
    }

    /// The oldest text still waiting. Take it all before handling a window
    /// event: a key can overtake the wake-up, but must not overtake the text.
    pub fn next(&self) -> Option<Event> {
        self.waiting.borrow_mut().pop_front()
    }

    /// Tells the system where the caret is, or that nothing takes text. Returns
    /// whether that changed.
    pub fn place_caret(&mut self, window: &Window, caret: Option<Rect>) -> bool {
        let told = (window.id(), caret);
        // Nothing was ever told, and nothing takes text.
        if self.caret == Some(told) || self.caret.is_none() && caret.is_none() {
            return false;
        }
        window.set_ime_allowed(caret.is_some());
        if let Some(area) = caret {
            window.set_ime_cursor_area(
                LogicalPosition::new(area.x, area.y),
                LogicalSize::new(area.w, area.h),
            );
        }
        self.caret = Some(told);
        true
    }

    /// Does what [`Outcome::reset_input_method`] asks for.
    ///
    /// [`Outcome::reset_input_method`]: fq_ui::tree::Outcome::reset_input_method
    pub fn reset(&self, window: &Window) {
        #[cfg(target_os = "macos")]
        if let Some(view) = crate::view(window) {
            // SAFETY: The view was just taken from a live `winit` window.
            unsafe { fq_platform::text_input::forget_composition(view) };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }
}

/// `replaces` is how much text before the caret to replace, in UTF-16 units.
#[cfg(target_os = "macos")]
fn event(text: String, replaces: usize) -> Event {
    match replaces {
        0 => Event::Text(text),
        units => Event::ReplaceBefore { text, units },
    }
}
