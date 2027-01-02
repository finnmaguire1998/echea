//! Opening and closing the box of Send feedback.

use super::*;
use crate::feedback::{self, FeedbackBox};

/// The box, with the line about this build and this Mac.
pub fn feedback_box() -> FeedbackBox {
    let macos = fq_platform::about_mac::macos_version();
    let model = fq_platform::about_mac::mac_model();
    FeedbackBox::new(feedback::details(
        env!("CARGO_PKG_VERSION"),
        env!("ECHEA_COMMIT"),
        macos.as_deref(),
        model.as_deref(),
    ))
}

impl<O: Output> Studio<O> {
    /// Returns whether it opened.
    pub(super) fn open_feedback(&mut self, text: &mut TextSystem) -> bool {
        // Keys chosen for it earlier must not open it either.
        if !self.has_address || self.tree.is_dragging() || self.is_box_open() {
            return false;
        }
        self.box_back = if self.finish_renaming(true) {
            let [name, ..] = self.tracks.list.controls(self.chosen_place());
            Some(name)
        } else {
            self.tree.focused()
        };
        self.feedback_box().open();
        self.shell().set_feedback_open(true);
        self.tracks.to_focus = Some(self.ids.feedback);
        self.move_keyboard(text);
        true
    }

    /// Does what the box asked for.
    pub(super) fn follow_feedback(&mut self, action: &Action, text: &mut TextSystem) {
        match action {
            Action::Submitted => self.mail = Some(self.feedback_box().address()),
            Action::Closed => {
                self.shell().set_feedback_open(false);
                self.tracks.to_focus = self.box_back.take();
                self.move_keyboard(text);
            }
            _ => {}
        }
    }

    /// An address for an email app to open, once.
    pub fn take_mail(&mut self) -> Option<String> {
        self.mail.take()
    }

    /// Whether an email app took the address.
    pub fn mail_opened(&mut self, opened: bool) {
        self.feedback_box().opened(opened);
    }

    /// Whether a box that takes the keyboard covers everything.
    pub(super) fn is_box_open(&mut self) -> bool {
        let shell = self.shell();
        shell.is_feedback_open()
            || shell.is_details_open()
            || shell.is_sounds_open()
            || shell.is_check_open()
    }

    fn feedback_box(&mut self) -> &mut FeedbackBox {
        let feedback = self.tree.get_mut(self.ids.feedback);
        feedback.expect("this widget is the feedback box")
    }
}
