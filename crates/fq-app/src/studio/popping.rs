//! The windows that Notes, Sound and the Mixer can have to themselves. See
//! [`crate::windows`].

use super::*;
use crate::windows::Place;

impl<O: Output> Studio<O> {
    /// Whether this section has a window of its own.
    pub fn has_window(&self, place: Place) -> bool {
        place != Place::Main && self.windows.is_open(place)
    }

    /// Whether this tab's section shows at all, in the main window or in its own.
    pub(super) fn shows(&self, tab: usize) -> bool {
        let shell = self.tree.get::<Shell>(self.tree.root());
        self.windows.is_out(tab) || shell.is_some_and(|shell| shell.shown_panel() == tab)
    }

    /// Gives these sections their windows again, as when the app last closed. The main window
    /// keeps the keyboard.
    pub fn restore_windows(&mut self, open: [bool; 3], text: &mut TextSystem) {
        for (place, open) in Place::OWN.into_iter().zip(open) {
            if open && !self.has_window(place) {
                self.toggle_window(place, text);
                self.windows.to_front = None;
                self.windows.restored = true;
                // What had it may be in the other window now.
                self.to_panel = true;
            }
        }
    }

    /// Where the section was in the main window when it got a window of its own, in the
    /// studio's points.
    pub fn came_from(&self, place: Place) -> [f32; 2] {
        place
            .tab()
            .map_or([0.0; 2], |tab| self.windows.came_from[tab])
    }

    /// The window that has to come to the front, since this was last asked.
    pub fn take_to_front(&mut self) -> Option<Place> {
        if std::mem::take(&mut self.windows.restored) {
            return Some(Place::Main);
        }
        self.windows.to_front.take()
    }

    /// How much to enlarge everything in this section's window, if it is this many of the
    /// system's points. See [`zoom_for`](Self::zoom_for).
    pub fn zoom_for_window(&self, place: Place, window: Size) -> f32 {
        self.zoom.fit_another(window, place.smallest_size())
    }

    /// Call before a layout with the size of a section's own window, in the studio's points.
    pub fn set_window_size(&mut self, place: Place, size: Size) {
        if let Some(tab) = place.tab()
            && self.windows.is_out(tab)
        {
            self.windows.sizes[tab] = Some(size);
            self.place_windows();
        }
    }

    /// Puts each section where it belongs now: in an area for its own window, or below the
    /// song.
    fn place_windows(&mut self) {
        let areas = self.windows.areas();
        self.tree
            .set_other_areas(areas.into_iter().flatten().collect());
        self.shell().set_elsewhere(areas);
        let out: Vec<usize> = (0..areas.len())
            .filter(|tab| areas[*tab].is_some())
            .collect();
        let tabs = self.tree.get_mut::<Tabs>(self.ids.tabs);
        let tabs = tabs.expect("this widget is the tabs");
        tabs.set_marks(&out, Icon::OwnWindow);
        self.show_lane_if_room();
    }

    /// Gives a section a window, or puts it back in its tab.
    pub(super) fn toggle_window(&mut self, place: Place, text: &mut TextSystem) {
        let Some(tab) = place.tab() else { return };
        if self.windows.is_out(tab) {
            self.put_back(place, text);
            return;
        }
        self.cancel_drag(text);
        if tab == NOTES {
            self.finish_typing_length(true);
        }
        // The place of the panel that shows, if that is another one.
        let panel = self.shell().panel().map(|panel| self.tree.rect(panel.id));
        self.windows.came_from[tab] = panel.map_or([0.0; 2], |panel| [panel.x, panel.y]);
        let (w, h) = place.first_size();
        self.windows.sizes[tab] = Some(Size::new(w, h));
        self.windows.to_front = Some(place);
        // The main window shows whichever of the others showed there last.
        if self.shell().shown_panel() == tab {
            let mut recent = self.windows.recent.into_iter();
            if let Some(other) = recent.find(|other| !self.windows.is_out(*other)) {
                self.show_panel(other, false);
            }
        }
        self.place_windows();
    }

    /// A section's own window has closed, or is to close. What the main window shows stays
    /// as it is, apart from the mark on the tab, unless it showed nothing.
    pub fn put_back(&mut self, place: Place, text: &mut TextSystem) {
        let Some(tab) = place.tab() else { return };
        if !self.windows.is_out(tab) {
            return;
        }
        self.cancel_drag(text);
        if self.windows.front == place {
            self.set_front(Place::Main, text);
        }
        let shown = self.shell().shown_panel();
        let nothing_showed = self.windows.is_out(shown);
        self.windows.sizes[tab] = None;
        let _ = self.windows.to_front.take_if(|asked| *asked == place);
        self.windows.back[place as usize] = None;
        if nothing_showed {
            self.show_panel(tab, self.windows.front == Place::Main);
        }
        self.place_windows();
    }

    /// A section could not have a window.
    pub fn no_window(&mut self, place: Place, why: &str, text: &mut TextSystem) {
        self.put_back(place, text);
        if let Some(tab) = place.tab() {
            self.show_panel(tab, false);
        }
        let name = match place {
            Place::Mixer => "The Mixer",
            place => place.name(),
        };
        self.note_message = Some(format!("{name} could not open in its own window: {why}."));
        self.refresh();
    }

    /// Another of the app's windows has the keyboard now. Each keeps its own place in what it
    /// shows, so the arrows never move something in a window behind.
    pub fn set_front(&mut self, place: Place, text: &mut TextSystem) {
        let _ = self.windows.to_front.take_if(|asked| *asked == place);
        let before = self.windows.front;
        if before == place || !self.windows.is_open(place) {
            return;
        }
        // As a click anywhere else in the window that is left would.
        let [left, _] = place.corner();
        if self.tree.window_of_widget(self.tracks.list.field()) != left {
            self.finish_renaming(true);
        }
        if self.tree.window_of_widget(self.ids.length_field) != left {
            self.finish_typing_length(true);
        }
        if place != Place::Main && self.shell().is_finder_open() {
            self.close_finder(text);
        }
        self.windows.front = place;
        self.tree.set_front_window(left);
        let focused = self.tree.focused();
        if focused.is_some_and(|id| self.tree.window_of_widget(id) == left) {
            // Such as the box that was opened from the other window.
            self.windows.back[place as usize] = None;
            return;
        }
        self.windows.back[before as usize] = focused;
        let back = self.windows.back[place as usize].take();
        let back = back.filter(|id| self.tree.contains(*id));
        let Some(id) = back.or(self.front_panel().map(|panel| panel.focus)) else {
            return;
        };
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        // Not even the chosen strip scrolls into view, because a click may have brought the
        // window here, and that must land on what was clicked.
        self.tree.focus_in_place(id, &mut services);
        // It may have been hidden meanwhile.
        self.to_panel |= self.tree.focused() != Some(id);
    }

    /// Whether something is being asked on the main window while another is open. The
    /// system keeps input from the main window then, but not from the others. An edit there
    /// could be lost, because the answer may be to open another song.
    pub(super) fn waits_for_answer(&self) -> bool {
        self.windows.sizes.iter().any(Option::is_some) && self.files.is_asking()
    }

    /// Before something in the main window needs to be seen or takes the keyboard.
    pub(super) fn bring_main(&mut self) {
        if self.windows.front != Place::Main {
            self.windows.to_front = Some(Place::Main);
        }
    }

    /// Brings the window forward that shows what has the keyboard, such as a field that has
    /// just started to take text.
    pub(super) fn follow_text_window(&mut self) {
        if let Some(id) = self.tree.focused()
            && self.tree.takes_text()
        {
            let place = Place::at(self.tree.window_of_widget(id));
            if place != self.windows.front {
                self.windows.to_front = Some(place);
            }
        }
    }

    /// What this tab shows.
    fn panel_of(&self, tab: usize) -> Panel {
        self.ids.parts().panels.swap_remove(tab)
    }

    /// The panel that has the keyboard if nothing else has.
    pub(super) fn front_panel(&mut self) -> Option<Panel> {
        match self.windows.front.tab() {
            Some(tab) => Some(self.panel_of(tab)),
            None => {
                let shown = self.shell().shown_panel();
                let panel = self.shell().panel();
                panel.filter(|_| !self.windows.is_out(shown))
            }
        }
    }

    /// Whether the notes show in the window that has the keyboard, so that keys are for them.
    pub(super) fn notes_have_keys(&mut self) -> bool {
        match self.windows.front {
            Place::Notes => true,
            Place::Main => !self.windows.is_out(NOTES) && self.shows(NOTES),
            Place::Sound | Place::Mixer => false,
        }
    }

    /// Shows a section for someone who asked to see it: in its own window, which comes to
    /// the front, or else in its tab. With `focus`, its panel also gets the keyboard.
    pub(super) fn reveal_panel(&mut self, tab: usize, focus: bool) {
        if self.windows.is_out(tab) {
            self.windows.to_front = Some(Place::OWN[tab]);
        } else {
            self.show_panel(tab, focus);
            self.bring_main();
        }
    }

    /// The lane below the grid shows where the notes have nearly all the height.
    pub(super) fn show_lane_if_room(&mut self) {
        let shown = self.shell().is_expanded() || self.windows.is_out(NOTES);
        self.roll().show_lane(shown);
    }
}
