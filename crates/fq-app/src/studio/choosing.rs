//! The Choose notes panel at work. It only ever changes which notes are chosen.

use crate::choose_panel::{Asked, Settings, Widgets};

use super::*;

/// The drum rows, from the top, if the rows are drums.
type DrumRows = Option<Vec<(u8, String)>>;

/// Where the panel is.
#[derive(Default)]
pub struct Choosing {
    pub open: bool,
    pub settings: Settings,
    /// What the controls last showed.
    shown: Option<(Settings, DrumRows)>,
}

impl<O: Output> Studio<O> {
    /// Opens the panel, or closes it. The Reshape panel gives way to it.
    pub(super) fn toggle_choose(&mut self) {
        if !self.choosing.open && self.reshaping.open {
            self.toggle_reshape();
        }
        self.show_choose_panel(!self.choosing.open);
    }

    pub(super) fn show_choose_panel(&mut self, open: bool) {
        self.choosing.open = open;
        let panel = self.tree.get_mut::<NotesPanel>(self.ids.notes);
        panel.expect("this widget is the notes panel").show_choose = open;
    }

    /// What was asked of the panel. Returns whether it was one of its controls.
    pub(super) fn follow_choose(&mut self, id: WidgetId, action: &Action) -> bool {
        let rows = self.roll().drum_rows().unwrap_or_default();
        let settings = &mut self.choosing.settings;
        let Some(asked) = self.choose.asked(id, action, settings, &rows) else {
            return false;
        };
        match asked {
            Asked::Choose => {
                let drums = self.roll().is_drums();
                let rules = self.choosing.settings.rules(drums);
                self.roll().choose_matching(&rules);
            }
            Asked::Done => self.show_choose_panel(false),
        }
        true
    }

    /// Keeps the panel in step. Returns whether anything changed.
    pub(super) fn show_choose(&mut self) -> bool {
        if !self.choosing.open {
            return false;
        }
        let drums = self.roll().drum_rows();
        let count = self.roll().chosen_ids().len();
        let notes = if count == 1 { "note" } else { "notes" };
        let text = format!("{count} {notes} chosen");
        let label = self.tree.get_mut::<Label>(self.choose.count);
        let mut changed = label.expect("this widget is a label").set(&text);
        let now = (self.choosing.settings.clone(), drums);
        if self.choosing.shown.as_ref() != Some(&now) {
            self.choose.show(&mut self.tree, &now.0, now.1.as_deref());
            self.choosing.shown = Some(now);
            changed = true;
        }
        changed
    }

    pub(super) fn choose_widgets(tree: &mut Tree, notes: WidgetId) -> Widgets {
        Widgets::new(tree, notes)
    }
}
