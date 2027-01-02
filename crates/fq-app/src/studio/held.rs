//! What the panel of shortcuts lists, and when it may show.

use fq_ui::tree::Motion;

use super::*;
use crate::{
    actions::{Keys, all},
    pad::Pad,
};

/// What could not be saved.
const FORGOTTEN: &str = "This choice will be forgotten when you quit.";

/// The keys and what they do, one line each.
type Rows = Vec<(String, String)>;

impl<O: Output> Studio<O> {
    /// Command has just gone down in one of the app's windows. A press that began in another
    /// app does not come here.
    pub fn command_pressed(&mut self) {
        let busy = self.pressed || self.tree.is_dragging() || self.hovering.is_some();
        if !self.hides_held_shortcuts && !busy {
            let now = self.playing_time();
            self.shortcut_panel.press(now);
        }
    }

    /// Turns the panel off or on again, and remembers that.
    pub(super) fn toggle_held_shortcuts(&mut self) {
        let hides = !self.hides_held_shortcuts;
        self.hides_held_shortcuts = hides;
        self.shortcut_panel.dismiss();
        let saved = self.settings.as_mut().is_some_and(|file| {
            let saved = file.change(|settings| settings.hides_held_shortcuts = hides);
            saved.is_ok()
        });
        self.settings_message = (!saved).then_some(FORGOTTEN);
    }

    /// Shows the panel once Command has been held for long enough. Returns whether it came.
    pub(super) fn follow_held_shortcuts(&mut self) -> bool {
        let now = self.playing_time();
        if !self.shortcut_panel.is_due(now) {
            return false;
        }
        let shell = self.shell();
        let covered = shell.is_finder_open() || shell.is_feedback_open() || shell.is_packs_open();
        if covered || self.tree.popup().is_some() || self.files.is_asking() {
            return false;
        }
        let (near, far) = self.held_entries();
        self.shortcut_panel.show(near, far, now);
        true
    }

    /// Places the panel in the window that has the keyboard.
    pub(super) fn place_held_shortcuts(&mut self, size: Size, text: &mut TextSystem) {
        let areas = self.windows.areas();
        let own = self.windows.front.tab().and_then(|tab| areas[tab]);
        let window = own.unwrap_or(Rect::new(0.0, 0.0, size.w, size.h));
        let now = self.playing_time();
        let fades = self.motion == Motion::Full;
        self.shortcut_panel.layout(window, now, fades, text);
    }

    /// The keys and names of what works now: what is for the panel with the keyboard, and
    /// what works everywhere.
    fn held_entries(&mut self) -> (Rows, Rows) {
        let focus = self.tree.focused();
        let timeline = focus.is_some_and(|id| self.tracks.list.is_timeline(id));
        let grid = !timeline && self.notes_have_keys();
        let front = self.front_panel().map(|panel| panel.id);
        let sound = front == Some(self.ids.sound.id);
        let mixer = front == Some(self.ids.mixer.id);
        let (mut near, mut far) = (Vec::new(), Vec::new());
        let mut actions = all();
        // Zoom is the least useful of what is for a panel, and stopping all sound of what
        // works everywhere: Stop is usually enough. They are the first to be left out.
        actions.sort_by_key(|action| {
            matches!(
                action,
                ActionId::ZoomIn
                    | ActionId::ZoomOut
                    | ActionId::Note(NoteAction::Fit)
                    | ActionId::StopAll
            )
        });
        for action in actions {
            let Some(keys) = self.shortcuts.keys(action) else {
                continue;
            };
            if !self.works_now(action, keys) {
                continue;
            }
            let name = match action {
                ActionId::Note(note) if self.acts_on_clips(action) => match note {
                    NoteAction::ChooseAll => "Choose all clips".into(),
                    NoteAction::Delete => "Delete the chosen clip".into(),
                    NoteAction::Duplicate => "Duplicate the clip".into(),
                    NoteAction::Cut => "Cut the clip".into(),
                    NoteAction::Copy => "Copy the clip".into(),
                    NoteAction::Paste => "Paste clips".into(),
                    _ => self.name_of(action),
                },
                _ => self.name_of(action),
            };
            let is_near = if timeline {
                self.acts_on_clips(action)
                    || self.zooms_song(action)
                    || matches!(
                        action,
                        ActionId::SplitClips | ActionId::LoopClip | ActionId::DeleteClip
                    )
            } else if grid {
                action.is_for_grid() || action.group() == "Notes"
            } else if sound {
                matches!(action.group(), "Sounds" | "Effects" | "Drum pads")
            } else if mixer {
                action.group() == "Tracks" || action == ActionId::ClearPeak
            } else {
                false
            };
            let row = (keys.shown(), name);
            if is_near {
                near.push(row);
            } else {
                far.push(row);
            }
        }
        (near, far)
    }

    /// Whether these keys would do this now.
    fn works_now(&mut self, action: ActionId, keys: Keys) -> bool {
        if action.is_for_grid() && !self.grid_has_keys(action) {
            return false;
        }
        // Widgets handle these themselves, so only the one with the keyboard does.
        if matches!(keys, Keys::Fixed(_)) {
            let focus = self.tree.focused();
            let on_roll = focus == Some(self.ids.roll);
            let on_clips = focus.is_some_and(|id| self.tracks.list.is_timeline(id));
            let has_keys = match action {
                ActionId::Play | ActionId::PlayOn => {
                    !self.is_in_text() && focus != Some(self.ids.tempo)
                }
                ActionId::MovePad(_) => focus.is_some_and(|id| self.tree.get::<Pad>(id).is_some()),
                ActionId::Note(NoteAction::Delete) => on_roll || on_clips,
                _ => on_roll,
            };
            if !has_keys {
                return false;
            }
        }
        self.refusal(action).is_none()
    }
}
