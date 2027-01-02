//! Pasting files that were copied in the Finder. The newest copy wins, whether it was made
//! there or in the app.

use std::path::PathBuf;

use super::*;
use crate::drop::Over;

/// What has been copied, here and elsewhere.
pub struct Pasting {
    /// The clipboard's count when something was last copied in the app.
    copied_at: u64,
    /// The files of the clipboard, and its count when they were read.
    files: Option<(u64, Vec<PathBuf>)>,
}

impl Default for Pasting {
    fn default() -> Self {
        // No count yet, so that files copied before the app opened can be pasted.
        Self {
            copied_at: u64::MAX,
            files: None,
        }
    }
}

impl<O: Output> Studio<O> {
    /// Call this when a clip, notes or an effect are copied. Files that are on the
    /// clipboard are older than that.
    pub(super) fn mark_copied(&mut self) {
        self.pasting.copied_at = self.clipboard.changes();
    }

    /// The files that Paste means, if files are what was copied last.
    pub(super) fn files_to_paste(&mut self) -> Option<Vec<PathBuf>> {
        let now = self.clipboard.changes();
        if now == self.pasting.copied_at {
            return None;
        }
        // This is asked often, and the files change only when the count does.
        if self.pasting.files.as_ref().is_none_or(|(at, _)| *at != now) {
            self.pasting.files = Some((now, self.clipboard.files()));
        }
        let files = self.pasting.files.as_ref().map(|(_, files)| files);
        files.filter(|files| !files.is_empty()).cloned()
    }

    /// The drum pad that the keyboard is on, if there are files to give it.
    pub(super) fn pad_to_paste_on(&mut self, action: ActionId) -> Option<Over> {
        if action != ActionId::Note(NoteAction::Paste) || !self.shows(SOUND) {
            return None;
        }
        // While the box that finds actions is open, what counts is where the keyboard was.
        let focused = if self.shell().is_finder_open() {
            self.finding.back
        } else {
            self.tree.focused()
        }?;
        let panel = &self.sound_panel;
        if !panel.is_rack() {
            return None;
        }
        let place = panel.board.pads.iter().position(|id| *id == focused)?;
        let over = Over::Pad(self.tracks.chosen, panel.pad_note(place));
        self.files_to_paste().map(|_| over)
    }

    /// Clicking an empty pad opens its menu, which would swallow the keys. This closes it if
    /// they are about to paste a file on the pad.
    pub(super) fn close_pad_menu_for_paste(&mut self, event: &Event, text: &mut TextSystem) {
        let Event::KeyDown { key, modifiers, .. } = *event else {
            return;
        };
        let paste = ActionId::Note(NoteAction::Paste);
        let keys = crate::actions::Keys::pressed(key, modifiers);
        if keys.and_then(|keys| self.shortcuts.action(keys)) != Some(paste) {
            return;
        }
        let menu = self.tree.popup().map(|(owner, _)| owner);
        if menu.is_some() && menu == self.tree.focused() && self.pad_to_paste_on(paste).is_some() {
            let close = Event::KeyDown {
                key: Key::Escape,
                modifiers: Default::default(),
                repeat: false,
            };
            self.event(&close, text);
        }
    }

    /// Puts the copied files there, as if they had been dropped.
    pub(super) fn paste_files(&mut self, over: Over) {
        if let Some(files) = self.files_to_paste() {
            self.put_files(files, Some(over));
        }
    }
}
