//! What the Mixer tab does to the song, and what it hears.

use fq_engine::meter::Peak;
use fq_model::TrackInfo;

use super::*;
use crate::windows::{self, Place};
use crate::{
    control,
    mixer::Request,
    track_list::{Request as Asked, short_name},
};

impl<O: Output> Studio<O> {
    pub(super) fn follow_mixer(&mut self, asked: Request, event: &Event, text: &mut TextSystem) {
        match asked {
            Request::Choose(place) => {
                self.choose_place(place, text);
                self.tracks.to_focus = Some(self.mixer.name(self.chosen_place()));
            }
            Request::Step(by) => {
                let last = self.song().tracks().count() - 1;
                let place = self.chosen_place().saturating_add_signed(by).min(last);
                self.choose_place(place, text);
                self.tracks.to_focus = Some(self.mixer.name(place));
            }
            Request::Mute(place) => self.change_tracks(Asked::Mute(place), Some(event), text),
            Request::Solo(place) => {
                self.press_solo(place, self.option_held);
                self.free_space(event, text);
            }
            Request::ClearSolo => {
                self.clear_solo();
                self.free_space(event, text);
            }
            Request::ClearMutes => {
                self.clear_mutes();
                self.free_space(event, text);
            }
            Request::AllEffects => {
                let open = !self.mixer.shows_effects();
                self.show_all_effects(open);
                if open && matches!(event, Event::KeyDown { .. }) {
                    self.tracks.to_focus = Some(self.mixer.page().list);
                } else {
                    self.free_space(event, text);
                }
            }
            Request::GroupByKind => {
                self.mixer.toggle_by_kind(&mut self.tree);
                self.show_effects_list();
                self.free_space(event, text);
            }
            Request::Search => self.show_effects_list(),
            Request::List => {
                if let Some(asked) = self.mixer.take_asked(&mut self.tree) {
                    self.follow_effects_list(asked, event, text);
                }
            }
            Request::Volume(place, volume_db) => {
                self.change_tracks(Asked::Volume(place, volume_db), Some(event), text);
            }
            Request::Pan(place, pan) => self.set_pan(place, pan),
            Request::MainVolume(volume_db) => self.set_main_volume(volume_db),
            Request::ClearPeak => {
                self.mixer.clear_peak(&mut self.tree);
                self.free_space(event, text);
            }
            Request::ClearMark(place) => self.mixer.clear_mark(&mut self.tree, place),
            Request::ClearMainMark => self.mixer.clear_main_mark(&mut self.tree),
        }
    }

    pub(super) fn set_main_volume(&mut self, volume_db: f32) {
        self.apply(Command::SetMainVolume(volume_db));
        // A double click joins the step of the click before it.
        self.tracks.volume_changed();
        let shown = control::shown(volume_db.into(), "dB", true);
        self.note_message = Some(format!("Main: {shown}"));
    }

    pub(super) fn set_pan(&mut self, place: usize, pan: f32) {
        self.change_info(place, |info| info.pan = pan);
        self.tracks.volume_changed();
        let track = self.song().tracks().nth(place);
        self.note_message = track.map(|(_, track)| pan_text(track.info()));
    }

    pub(super) fn toggle_solo(&mut self, place: usize) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        self.before = None;
        if !self.solo.remove(&id) {
            self.solo.insert(id);
        }
        self.show_song();
    }

    /// Forgets the solo of tracks that are gone, and tells the sound and the list of tracks
    /// about the rest. A track that comes back is not soloed.
    pub(super) fn show_solo(&mut self, song: &Song) {
        self.solo.retain(|id| song.track(*id).is_some());
        self.sound.set_solo(&self.solo, song);
        self.tracks.list.set_solo(&self.solo);
    }

    /// Makes the Mixer agree with the song.
    pub(super) fn show_strips(&mut self, song: &Song) {
        let chosen = self.tracks.chosen;
        self.mixer.show(&mut self.tree, song, chosen, &self.solo);
        self.mixer.show_effects(&mut self.tree, song);
        self.show_mixer_parts();
    }

    /// Makes the shell know what of the Mixer gets the keyboard.
    pub(super) fn show_mixer_parts(&mut self) {
        let panel = self.mixer.panel();
        if panel.focus != self.ids.mixer.focus {
            self.ids.mixer = panel;
            let parts = self.ids.parts();
            self.shell().set_parts(parts);
        }
    }

    /// Shows the Mixer's tab, or brings its own window to the front.
    pub(super) fn show_mixer(&mut self) {
        self.mixer.reveal(&mut self.tree);
        if self.has_mixer_window() {
            self.windows.to_front = Some(Place::Mixer);
        } else {
            self.show_panel(MIXER, false);
        }
    }

    /// Whether the Mixer tab is the one shown.
    pub(super) fn shows_mixer(&mut self) -> bool {
        self.shell().shown_panel() == MIXER
    }

    /// Whether the Mixer shows at all, in its tab or in its own window.
    pub(super) fn shows_mixer_panel(&self) -> bool {
        if self.has_mixer_window() {
            return true;
        }
        let shell = self.tree.get::<Shell>(self.tree.root());
        shell.is_some_and(|shell| shell.shown_panel() == MIXER)
    }

    /// Takes the levels, whichever tab shows, so that the peak is right when the Mixer
    /// opens. Returns whether what shows changed.
    pub(super) fn follow_mixer_levels(&mut self, now: Instant) -> bool {
        let sides = |peak: Peak| [peak.left, peak.right];
        let main = sides(self.sound.take_main_peak());
        // Taking a level starts it again from 0, so it is read once, for all who show it.
        let tracks: Vec<TrackId> = self.song().tracks().map(|(id, _)| id).collect();
        let levels: Vec<_> = tracks
            .into_iter()
            .map(|id| (id, sides(self.sound.take_track_peak(id))))
            .collect();
        let take = |track| {
            let level = levels.iter().find(|(id, _)| *id == track);
            level.map_or([0.0; 2], |(_, level)| *level)
        };
        let mixed = self.mixer.hear(&mut self.tree, now, take, main);
        let louder: Vec<_> = levels
            .iter()
            .map(|(id, [left, right])| (*id, left.max(*right)))
            .collect();
        let heard: BTreeSet<TrackId> = louder
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| self.is_heard(*id))
            .collect();
        let position = self.sound.position();
        let moved = self.tracks.list.timeline().follow_loudness(
            self.history.song(),
            &louder,
            |id| heard.contains(&id),
            position,
            now,
        );
        (mixed && self.shows_mixer_panel()) | moved
    }

    /// Whether this track is heard. A solo wins over mute.
    pub(super) fn is_heard(&self, id: TrackId) -> bool {
        if self.solo.is_empty() {
            let track = self.song().track(id);
            track.is_some_and(|track| !track.info().muted)
        } else {
            self.solo.contains(&id)
        }
    }

    /// What to say while solo is on.
    pub(super) fn solo_text(&self) -> Option<String> {
        match self.solo.len() {
            0 => None,
            1 => {
                let track = self.solo.first().and_then(|id| self.song().track(*id))?;
                let name = short_name(track.info());
                Some(format!("Only {name} is heard, because solo is on."))
            }
            count => Some(format!(
                "Only {count} tracks are heard, because solo is on."
            )),
        }
    }
}

/// The window that the Mixer can have to itself. See [`crate::windows`].
impl<O: Output> Studio<O> {
    pub fn has_mixer_window(&self) -> bool {
        self.windows.mixer.is_some()
    }

    /// Where the Mixer was in the main window when it got its own, in the studio's points.
    pub fn mixer_came_from(&self) -> [f32; 2] {
        self.windows.came_from
    }

    /// The window that has to come to the front, since this was last asked.
    pub fn take_to_front(&mut self) -> Option<Place> {
        self.windows.to_front.take()
    }

    /// How much to enlarge everything in the Mixer's own window, if it is this many of the
    /// system's points. See [`zoom_for`](Self::zoom_for).
    pub fn zoom_for_mixer(&self, window: Size) -> f32 {
        self.zoom.fit_another(window, windows::SMALLEST_MIXER)
    }

    /// Call before a layout with the size of the Mixer's own window, in the studio's points.
    pub fn set_mixer_size(&mut self, size: Size) {
        if self.has_mixer_window() {
            self.windows.mixer = Some(size);
            self.place_mixer();
        }
    }

    /// Puts the Mixer where it belongs now: in an area for its own window, or below the song.
    fn place_mixer(&mut self) {
        let area = self.windows.mixer_area();
        self.tree.set_second_area(area);
        self.shell().set_elsewhere(area.map(|area| (MIXER, area)));
        let tabs = self.tree.get_mut::<Tabs>(self.ids.tabs);
        let tabs = tabs.expect("this widget is the tabs");
        tabs.set_mark(area.map(|_| (MIXER, Icon::OwnWindow)));
    }

    /// Gives the Mixer a window, or puts it back in its tab.
    pub(super) fn toggle_mixer_window(&mut self, text: &mut TextSystem) {
        if self.has_mixer_window() {
            self.put_mixer_back(text);
            return;
        }
        self.cancel_drag(text);
        // The place of the panel that shows, if that is another one.
        let panel = self.shell().panel().map(|panel| self.tree.rect(panel.id));
        self.windows.came_from = panel.map_or([0.0; 2], |panel| [panel.x, panel.y]);
        let (w, h) = windows::FIRST_MIXER;
        self.windows.mixer = Some(Size::new(w, h));
        self.windows.to_front = Some(Place::Mixer);
        if self.shows_mixer() {
            self.show_panel(self.windows.other_tab, false);
        }
        self.place_mixer();
    }

    /// The Mixer's own window has closed, or is to close. What the main window shows stays
    /// as it is, apart from the mark on the tab.
    pub fn put_mixer_back(&mut self, text: &mut TextSystem) {
        if !self.has_mixer_window() {
            return;
        }
        self.cancel_drag(text);
        self.set_front(Place::Main, text);
        self.windows.mixer = None;
        self.windows.to_front = None;
        self.windows.back = None;
        self.place_mixer();
    }

    /// The Mixer could not have a window.
    pub fn no_mixer_window(&mut self, why: &str, text: &mut TextSystem) {
        self.put_mixer_back(text);
        self.show_panel(MIXER, false);
        self.note_message = Some(format!(
            "The Mixer could not open in its own window: {why}."
        ));
        self.refresh();
    }

    /// Another of the app's windows has the keyboard now. Each keeps its own place in what it
    /// shows, so the arrows never move something in a window behind.
    pub fn set_front(&mut self, place: Place, text: &mut TextSystem) {
        let _ = self.windows.to_front.take_if(|asked| *asked == place);
        if self.windows.front == place || !self.has_mixer_window() {
            return;
        }
        if place == Place::Mixer {
            // As a click anywhere else in the main window would.
            self.finish_renaming(true);
            self.finish_typing_length(true);
            if self.shell().is_finder_open() {
                self.close_finder(text);
            }
        }
        self.windows.front = place;
        self.tree.set_second_in_front(place == Place::Mixer);
        let is_there = |id: &WidgetId| self.tree.is_in_second(*id) == (place == Place::Mixer);
        let focused = self.tree.focused();
        if focused.as_ref().is_some_and(is_there) {
            // Such as the box that was opened from the other window.
            self.windows.back = None;
            return;
        }
        let back = std::mem::replace(&mut self.windows.back, focused);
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

    /// Whether something is being asked on the main window while the Mixer's is open. The
    /// system keeps input from the main window then, but not from the other. An edit there
    /// could be lost, because the answer may be to open another song.
    pub(super) fn waits_for_answer(&self) -> bool {
        self.has_mixer_window() && self.files.is_asking()
    }

    /// Before something in the main window needs to be seen or takes the keyboard.
    pub(super) fn bring_main(&mut self) {
        if self.windows.front == Place::Mixer {
            self.windows.to_front = Some(Place::Main);
        }
    }

    /// The panel that has the keyboard if nothing else has.
    pub(super) fn front_panel(&mut self) -> Option<Panel> {
        match self.windows.front {
            Place::Main => self.shell().panel(),
            Place::Mixer => Some(self.ids.mixer.clone()),
        }
    }

    /// Whether the notes show in the window that has the keyboard, so that keys are for them.
    pub(super) fn notes_have_keys(&mut self) -> bool {
        self.windows.front == Place::Main && self.shows_notes()
    }
}

/// A pan for the status line, such as "Bass: 30 left".
fn pan_text(info: &TrackInfo) -> String {
    let name = short_name(info);
    let along = (info.pan * 100.0).round();
    let place = if along < 0.0 {
        format!("{} left", -along)
    } else if along > 0.0 {
        format!("{along} right")
    } else {
        "Middle".into()
    };
    format!("{name}: {place}")
}
