//! Bringing the card of what is new, and putting it away.

use super::*;
use crate::whats_new::{self, Card, EVERY_CHANGE, NEWS, Seen, Version};

/// Why the card is wanted.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// This version is newly opened. The version is there until it has been seen.
    Update(Option<Version>),
    /// Someone asked for it.
    Help,
}

pub(super) struct WhatsNew {
    pub card: Card,
    /// This app's version, if it has said which.
    version: Option<Version>,
    why: Option<Why>,
    link: Option<&'static str>,
}

impl WhatsNew {
    pub fn new(card: Card) -> Self {
        Self {
            card,
            version: None,
            why: None,
            link: None,
        }
    }
}

impl<O: Output> Studio<O> {
    /// Call once at the start, with the app's version, unless nobody will see the window.
    /// The card comes if this version is new to whoever has used the app before.
    pub fn open_version(&mut self, version: &str) {
        let Some(version) = Version::read(version) else {
            return;
        };
        self.news.version = Some(version);
        let Some(folder) = self.folder.as_deref() else {
            return;
        };
        let seen = whats_new::seen(folder);
        if matches!(seen, Seen::Version(last) if last >= version) {
            return;
        }
        // The starter loop is enough the first time, and a damaged file is no update.
        let shows = version.has_news()
            && seen != Seen::Damaged
            && !self.files.is_first_launch()
            && self.settings_message.is_none();
        if shows {
            self.news.why = Some(Why::Update(Some(version)));
        } else {
            whats_new::remember(folder, version);
        }
        self.refresh();
    }

    /// Whether there is anything for "What's new" to show.
    pub(super) fn has_news(&self) -> bool {
        self.news.version.is_some_and(Version::has_news)
    }

    /// The card again, as someone asked. Returns whether it opened.
    pub(super) fn open_news(&mut self, text: &mut TextSystem) -> bool {
        if !self.has_news() || self.tree.is_dragging() {
            return false;
        }
        self.news.why = Some(Why::Help);
        self.follow_news();
        self.tracks.to_focus = self.news.card.lines.first().map(|line| line.button);
        self.move_keyboard(text);
        true
    }

    /// Shows the card once nothing is being asked. Returns whether anything changed.
    pub(super) fn follow_news(&mut self) -> bool {
        // A question comes first.
        let open = self.news.why.is_some() && !self.files.is_asking();
        if open
            && let Some(Why::Update(unseen)) = &mut self.news.why
            && let (Some(version), Some(folder)) = (unseen.take(), &self.folder)
        {
            whats_new::remember(folder, version);
        }
        let by_hand = self.news.why == Some(Why::Help);
        let mut changed = self.news.card.set_link(&mut self.tree, by_hand);
        changed |= self.shell().is_news_open() != open;
        self.shell().set_news_open(open);
        changed
    }

    /// Puts the card away if it shows. Returns whether it did.
    pub(super) fn dismiss_news(&mut self) -> bool {
        if !self.shell().is_news_open() {
            return false;
        }
        if self.is_in_news() {
            self.to_panel = true;
        }
        self.news.why = None;
        self.follow_news();
        true
    }

    fn is_in_news(&self) -> bool {
        let focused = self.tree.focused();
        focused.is_some_and(|id| self.news.card.holds(id))
    }

    /// Notices that someone has started to work, which puts the card away. Returns whether
    /// that is all that the event does.
    pub(super) fn leaves_news(&mut self, event: &Event) -> bool {
        if !self.shell().is_news_open() {
            return false;
        }
        match *event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                if !self.tree.rect(self.news.card.id).contains(point) {
                    self.dismiss_news();
                }
            }
            Event::KeyDown {
                key,
                modifiers,
                repeat: false,
            } => {
                // These get to the card's buttons and press them.
                let on_card = !modifiers.command
                    && self.is_in_news()
                    && self.tree.shows_ring()
                    && matches!(key, Key::Enter | Key::Space);
                if on_card || (key == Key::Tab && !modifiers.command) {
                    return false;
                }
                let closes = key == Key::Escape && self.is_in_news();
                self.dismiss_news();
                return closes;
            }
            _ => {}
        }
        false
    }

    /// Does what a button of the card asks. Returns whether it was one.
    pub(super) fn answer_news(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        if !self.news.card.holds(id) {
            return false;
        }
        if !matches!(action, Action::Pressed) {
            return true;
        }
        let line = self
            .news
            .card
            .lines
            .iter()
            .position(|line| line.button == id);
        if id == self.news.card.all {
            self.news.link = Some(EVERY_CHANGE);
        } else if id == self.news.card.close {
            self.dismiss_news();
        } else if let Some(line) = line {
            self.dismiss_news();
            self.run(NEWS.lines[line].shows, false, text);
        }
        true
    }

    /// A page for the browser to open, once.
    pub fn take_link(&mut self) -> Option<&'static str> {
        self.news.link.take()
    }
}
