//! Sharing the last export. The studio only says what should be done with the file, and the
//! window asks the Mac to do it. Nothing is sent from here.

use std::path::{Path, PathBuf};

use fq_ui::menu::{MenuButton, MenuItem};

use super::*;

/// What the Mac is asked to do with an exported file.
#[derive(Debug, PartialEq, Eq)]
pub enum Share {
    /// Open the page for uploading, and show the file to drag onto it.
    Upload(PathBuf),
    /// Open the Mac's own sharing menu.
    Send(PathBuf),
    /// Show the file in Finder.
    Reveal(PathBuf),
}

/// One for each item of the menu, in order.
const CHOICES: [fn(PathBuf) -> Share; 3] = [Share::Upload, Share::Send, Share::Reveal];

#[derive(Default)]
pub(super) struct Sharing {
    /// Where the export that just ended went.
    pub ended: PathBuf,
    /// The last export that worked.
    last: Option<PathBuf>,
    /// The news that the Share button belongs to.
    offer: Option<String>,
    /// What was chosen, until the window takes it.
    asked: Option<Share>,
    /// The name of the file that is being uploaded.
    uploading: String,
    /// The menu gets the keyboard once it has been laid out.
    to_menu: bool,
    /// The keyboard goes back to the button afterwards.
    from_button: bool,
}

impl<O: Output> Studio<O> {
    /// An export has just worked, and this says so.
    pub(super) fn offer_share(&mut self, news: &str) {
        self.sharing.last = Some(std::mem::take(&mut self.sharing.ended));
        self.sharing.offer = Some(news.to_owned());
    }

    /// Whether the status line, which says this, has the Share button.
    pub(super) fn offers_share(&self, status: &str) -> bool {
        self.exported.is_some() && self.sharing.offer.as_deref() == Some(status)
    }

    pub(super) fn can_share(&self) -> bool {
        self.sharing.last.is_some()
    }

    pub(super) fn open_share_menu(&mut self) {
        let items = vec![
            MenuItem::new("Upload to SoundCloud…"),
            MenuItem::new("Send…"),
            MenuItem::new("Show in Finder").line_above(),
        ];
        // Its menu is in the main window.
        self.bring_main();
        self.sharing.from_button = self.tree.focused() == Some(self.ids.share);
        let menu = self.tree.get_mut::<MenuButton>(self.ids.share_menu);
        menu.expect("this widget is a menu").open_at(items);
        self.sharing.to_menu = true;
    }

    pub(super) fn focus_share(&mut self, text: &mut TextSystem) {
        if std::mem::take(&mut self.sharing.to_menu) {
            self.give_keyboard(self.ids.share_menu, text);
        }
    }

    /// Does what was chosen from the menu, or nothing if it only closed.
    pub(super) fn use_share(&mut self, action: &Action, text: &mut TextSystem) {
        let chosen = match action {
            Action::Chosen(item) => CHOICES.get(*item),
            // Something else may have taken the keyboard, which keeps it.
            _ if self
                .tree
                .focused()
                .is_some_and(|id| id != self.ids.share_menu) =>
            {
                return;
            }
            _ => None,
        };
        let back = if self.sharing.from_button {
            Some(self.ids.share)
        } else {
            self.front_panel().map(|panel| panel.focus)
        };
        if let Some(back) = back {
            self.give_keyboard(back, text);
        }
        let Some((choice, place)) = chosen.zip(self.sharing.last.clone()) else {
            return;
        };
        let name = crate::drop::shorter(&file_name(&place));
        if place.is_file() {
            self.sharing.uploading = name;
            self.sharing.asked = Some(choice(place));
        } else {
            self.say_of_sharing(format!(
                "“{name}” is no longer where it was saved. Export it again to share it."
            ));
        }
    }

    /// Has the window ask the Mac to do this.
    pub(super) fn ask_the_mac(&mut self, asked: Share) {
        self.sharing.asked = Some(asked);
    }

    /// What the window should ask the Mac to do, once.
    pub fn take_share(&mut self) -> Option<Share> {
        self.sharing.asked.take()
    }

    /// Whether the browser took the address of the page for uploading.
    pub fn upload_opened(&mut self, opened: bool) {
        let news = if opened {
            format!(
                "Drag “{}” onto the page to upload it.",
                self.sharing.uploading
            )
        } else {
            "The browser didn't open. You can upload the file at soundcloud.com.".into()
        };
        self.say_of_sharing(news);
    }

    #[cfg(test)]
    pub(super) fn sharing_uploads_for_test(&mut self, name: &str) {
        self.sharing.uploading = crate::drop::shorter(name);
    }

    /// Where the Mac's sharing menu opens from, in the studio's points.
    #[cfg_attr(
        not(target_os = "macos"),
        expect(dead_code, reason = "only the Mac has it")
    )]
    pub fn share_anchor(&self) -> [f32; 2] {
        let place = self.tree.rect(self.ids.share_menu);
        [place.x, place.y]
    }

    /// Takes the place of the news of the export, and of its button.
    fn say_of_sharing(&mut self, news: String) {
        self.sharing.offer = None;
        self.exported = Some((news, Instant::now() + EXPORTED_TIME));
    }

    fn give_keyboard(&mut self, id: WidgetId, text: &mut TextSystem) {
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.focus(id, &mut services);
    }
}

fn file_name(place: &Path) -> String {
    let name = place.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
