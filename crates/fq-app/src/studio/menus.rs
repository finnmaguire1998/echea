//! What the Mac's menu bar has now, and what choosing from it does.

use fq_platform::menu::Menu;

use super::*;
use crate::menu_bar;

impl<O: Output> Studio<O> {
    /// What the Mac's menu bar has now.
    pub fn menus(&mut self, full_screen: bool) -> Vec<Menu> {
        let choices = menu_bar::choices().map(|action| (action, self.can_choose(action)));
        let can: Vec<_> = choices.collect();
        let recent = crate::recent_file::names(self.files.recent());
        let now = menu_bar::Now {
            recent: &recent,
            scroll_turns: self.scroll_turns,
            start: self.files.has_start(),
            busy: self.shell().is_finder_open() || self.files.is_asking(),
            asks_for_keys: self.is_asking(),
            shortcuts: &self.shortcuts,
            theme: self.theme(),
            follows_mac: self.follows_mac(),
            held_shortcuts: !self.hides_held_shortcuts,
            exporting: self.is_exporting(),
            full_screen,
            feedback: self.has_address,
        };
        menu_bar::menus(&now, |action| can.contains(&(action, true)))
    }

    /// Whether choosing this from the menu bar would do anything.
    pub(super) fn can_choose(&mut self, action: ActionId) -> bool {
        // Only what changes the message.
        if self.shell().is_feedback_open() || self.shell().is_check_open() {
            return edits_text(action);
        }
        let edits = self.is_in_text() && edits_text(action);
        if !self.words_allow(action) || (!edits && !self.tour_allows(action)) {
            return false;
        }
        if self.is_in_text() && action.is_for_grid() {
            // They change the text.
            return true;
        }
        // Undo forgets a name that is being typed.
        let forgets = self.tree.focused() == Some(self.tracks.list.field());
        if forgets && action == ActionId::Undo {
            return true;
        }
        (!action.is_for_grid() || self.grid_has_keys(action)) && self.refusal(action).is_none()
    }

    /// Someone chose this from the menu bar, which does what its shortcut does. Returns
    /// whether to draw again.
    pub fn choose_from_menu(&mut self, id: usize, text: &mut TextSystem) -> bool {
        let Some(action) = menu_bar::chosen(id) else {
            return false;
        };
        self.shortcut_panel.dismiss();
        // A menu that is open in the window would swallow the key press, and nothing would
        // happen. Opening the Mac's own menu does not close it.
        let close = Event::KeyDown {
            key: Key::Escape,
            modifiers: Default::default(),
            repeat: false,
        };
        if self.shell().is_feedback_open() || self.shell().is_check_open() {
            // The message knows the usual keys, whatever people chose.
            let usual = menu_bar::key_press(action, true, &Shortcuts::default());
            let press = usual.filter(|_| edits_text(action));
            return press.is_some_and(|press| self.event(&press, text));
        }
        let edits = self.is_in_text() && edits_text(action);
        if !self.words_allow(action) || (!edits && !self.tour_allows(action)) {
            return false;
        }
        let closed = self.tree.popup().is_some() && self.event(&close, text);
        if let Some(press) = menu_bar::key_press(action, self.is_in_text(), &self.shortcuts) {
            return self.event(&press, text) || closed;
        }
        if action.is_for_grid() && !self.grid_has_keys(action) {
            return closed;
        }
        // As a key press does, so that Undo and Save know about the notes played until now.
        let added = self.follow_playing();
        self.history.end_step();
        self.note_step = None;
        let redraw = self.run(action, false, text);
        self.record();
        self.refresh() || redraw || added || closed
    }
}

/// Whether this is something that a box for text does itself.
fn edits_text(action: ActionId) -> bool {
    matches!(
        action,
        ActionId::Undo
            | ActionId::Redo
            | ActionId::Note(
                NoteAction::Cut | NoteAction::Copy | NoteAction::Paste | NoteAction::ChooseAll
            )
    )
}
