//! The welcome on a first launch, and the tour of the window: which parts it outlines, what
//! it says of them, and what may be done meanwhile.

use std::path::Path;

use fq_ui::tree::Services;

use super::*;
use crate::windows::Place;
use crate::{
    guide::{self, Asked, Card},
    instruments::{FILES_TAB, INSTRUMENTS_TAB},
    tour_file,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Play,
    Speed,
    Keys,
    Record,
    Sounds,
    Files,
    Tracks,
    Clips,
    Loop,
    Notes,
    Grid,
    Dials,
    Effects,
    Mixer,
    Save,
    Share,
    Find,
}

/// One part of the window, and what is said of it.
pub(super) struct Stop {
    chapter: &'static str,
    part: Part,
    title: &'static str,
    pub(super) words: &'static str,
}

const fn stop(chapter: &'static str, part: Part, title: &'static str, words: &'static str) -> Stop {
    Stop {
        chapter,
        part,
        title,
        words,
    }
}

/// Every stop, in order.
pub(super) const STOPS: [Stop; 17] = [
    stop(
        "Play",
        Part::Play,
        "Play the loop",
        "Press ▸ or Space to hear it. The numbers show the bar, beat and step you have reached.",
    ),
    stop(
        "Play",
        Part::Speed,
        "Set the speed and key",
        "Drag the number to make the song faster or slower. Choose a key, and the notes that \
         fit it are lighter.",
    ),
    stop(
        "Play",
        Part::Keys,
        "Play it yourself",
        "Use the letters on your computer keyboard, or plug in a music keyboard. The Keys \
         button below shows and hides these.",
    ),
    stop(
        "Play",
        Part::Record,
        "Record what you play",
        "Press the round button before you play. If you forget, the button beside it keeps \
         what you just played.",
    ),
    stop(
        "Sounds",
        Part::Sounds,
        "Pick a sound",
        "Click a name to try it on your track, or search for a word such as warm. Drag one \
         below the tracks to add another.",
    ),
    stop(
        "Sounds",
        Part::Files,
        "Use your own sounds",
        "Add the folders where you keep recordings and samples. Then drag a sound onto the \
         song to use it.",
    ),
    stop(
        "Song",
        Part::Tracks,
        "Add tracks",
        "Each track has its own sound and volume, and M silences it. Press + Add track for \
         drums or another part.",
    ),
    stop(
        "Song",
        Part::Clips,
        "Arrange your clips",
        "Each coloured block is a clip of notes. Drag it to move it, and copy it to make the \
         song longer.",
    ),
    stop(
        "Song",
        Part::Loop,
        "Repeat a part",
        "Whatever is under the blue bar repeats while you work. Drag its ends to change \
         that, or press the button to turn it off.",
    ),
    stop(
        "Notes",
        Part::Notes,
        "Write the notes",
        "This is what is inside the chosen clip. Double-click to add a note, and drag a note \
         to move it.",
    ),
    stop(
        "Notes",
        Part::Grid,
        "Set the grid",
        "Choose how long the clip is, and how fine the grid is. The pencil adds a note with \
         one click, and the magnet keeps notes on the grid.",
    ),
    stop(
        "Shape and mix",
        Part::Dials,
        "Shape the sound",
        "These dials change how the chosen track sounds. Play the loop while you turn them \
         to hear the difference.",
    ),
    stop(
        "Shape and mix",
        Part::Effects,
        "Add effects",
        "Press + Add panel for echo, reverb and other effects. Drag an effect along to \
         change the order.",
    ),
    stop(
        "Shape and mix",
        Part::Mixer,
        "Balance the tracks",
        "Each track has a strip for how loud it is, and how far left or right. The one at \
         the far side is for the whole song.",
    ),
    stop(
        "Finish",
        Part::Save,
        "Save your song",
        "Click its name to save it, open another or start a new one. Your edits are also \
         kept safe as you go.",
    ),
    stop(
        "Finish",
        Part::Share,
        "Share it",
        "This makes a sound file that you can send to anyone.",
    ),
    stop(
        "Finish",
        Part::Find,
        "Find anything",
        "Press ⌘K and type what you want to do, or “tour” to see this again. To learn what a \
         button does, rest the pointer on it.",
    ),
];

const WELCOME: &str = "A short loop is ready to play. Would you like a look around first? It \
                       takes about three minutes, and you can jump to any part or leave at \
                       any time.";
const DRUM_NOTES: &str = "Click a box to add a hit, and drag along a row to add several.";
const ONE_EFFECT: &str = "Press + Effect for echo, reverb and other effects. Drag an effect \
                          along to change the order.";

/// What of the window a stop may change in order to show its part.
#[derive(Clone, Copy, PartialEq)]
struct View {
    tab: usize,
    instruments: bool,
    files: bool,
    keys: bool,
    expanded: bool,
}

impl View {
    /// This, with what the part needs in order to show.
    fn for_part(mut self, part: Part) -> Self {
        match part {
            Part::Keys => (self.tab, self.keys) = (NOTES, true),
            Part::Notes | Part::Grid => self.tab = NOTES,
            Part::Dials | Part::Effects => self.tab = SOUND,
            Part::Mixer => self.tab = MIXER,
            Part::Sounds => (self.instruments, self.files) = (true, false),
            Part::Files => (self.instruments, self.files) = (true, true),
            Part::Tracks | Part::Clips | Part::Loop => self.expanded = false,
            _ => {}
        }
        self
    }

    /// Takes from `now` whatever someone has changed since the tour `set` it.
    fn keep_changes(&mut self, set: Self, now: Self) {
        if now.tab != set.tab {
            self.tab = now.tab;
        }
        if now.instruments != set.instruments {
            self.instruments = now.instruments;
        }
        if now.files != set.files {
            self.files = now.files;
        }
        if now.keys != set.keys {
            self.keys = now.keys;
        }
        if now.expanded != set.expanded {
            self.expanded = now.expanded;
        }
    }
}

/// A tour that shows.
struct Tour {
    /// The stop, as a place in [`STOPS`]. `None` is the welcome.
    at: Option<usize>,
    /// The stops whose parts this window can show.
    stops: Vec<usize>,
    /// The window's size when `stops` was found.
    window: Size,
    /// The window as it was, to go back to.
    was: View,
    /// The window as the tour last made it.
    set: View,
}

#[derive(Default)]
pub(super) struct State {
    /// A first launch, which has not answered the welcome.
    due: bool,
    on: Option<Tour>,
    /// A press outside was ignored, so its release is too.
    ignored_press: bool,
}

impl State {
    pub(super) fn new(folder: Option<&Path>) -> Self {
        Self {
            due: tour_file::is_due(folder),
            ..Self::default()
        }
    }
}

/// Whether the words of this stop have the person play the song.
fn plays(part: Part) -> bool {
    matches!(part, Part::Play | Part::Record | Part::Dials)
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Rect::new(x, y, right - x, bottom - y)
}

impl<O: Output> Studio<O> {
    /// Welcomes someone on their first launch. The next layout shows it.
    pub fn offer_tour(&mut self) {
        if !std::mem::take(&mut self.tour.due) {
            return;
        }
        tour_file::offered(self.folder.as_deref());
        let now = self.view();
        self.tour.on = Some(Tour {
            at: None,
            stops: Vec::new(),
            window: Size::new(0.0, 0.0),
            was: now,
            set: now,
        });
        self.to_panel = true;
    }

    /// Starts at the first stop. Returns whether it did.
    pub(super) fn start_tour(&mut self, text: &mut TextSystem) -> bool {
        let shell = self.shell();
        let covered = shell.is_feedback_open() || shell.is_packs_open() || shell.is_check_open();
        if covered || self.tree.is_dragging() {
            return false;
        }
        self.finish_renaming(true);
        self.finish_typing_length(true);
        self.keep_tried();
        self.bring_main();
        // Starting from Help while the welcome is up is an answer to it.
        if self.tour.on.as_ref().is_some_and(|tour| tour.at.is_none()) {
            tour_file::answered(self.folder.as_deref());
        }
        self.end_tour();
        let window = self.window_size();
        let now = self.view();
        self.tour.on = Some(Tour {
            at: Some(0),
            stops: Vec::new(),
            window: Size::new(0.0, 0.0),
            was: now,
            set: now,
        });
        self.find_stops(window, text);
        self.go_to_stop(0, text);
        true
    }

    fn window_size(&self) -> Size {
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        Size::new(w, h)
    }

    fn view(&mut self) -> View {
        let shell = self.shell();
        let (tab, instruments, expanded) = (
            shell.shown_panel(),
            shell.instruments_open(),
            shell.is_expanded(),
        );
        View {
            tab,
            instruments,
            expanded,
            files: self.instruments.tab(&self.tree) == FILES_TAB,
            keys: self.shows_keys(),
        }
    }

    fn shows_keys(&self) -> bool {
        let panel = self.tree.get::<NotesPanel>(self.ids.notes);
        panel.is_some_and(|panel| panel.show_keys)
    }

    /// Makes the window like this, without remembering any of it.
    fn show_view(&mut self, view: View) {
        if view.tab != self.shell().shown_panel() {
            self.show_panel(view.tab, false);
        }
        self.shell().set_instruments_open(view.instruments);
        let tab = if view.files {
            FILES_TAB
        } else {
            INSTRUMENTS_TAB
        };
        if self.instruments.tab(&self.tree) != tab {
            self.instruments.show_tab(&mut self.tree, tab);
        }
        self.show_rail();
        if view.keys != self.shows_keys() {
            self.toggle_keys();
        }
        if view.expanded != self.shell().is_expanded() {
            self.set_expanded(view.expanded);
        }
    }

    /// Changes the window as the stop needs, or back again without one.
    fn show_for(&mut self, part: Option<Part>) {
        let now = self.view();
        let Some(tour) = &mut self.tour.on else {
            return;
        };
        tour.was.keep_changes(tour.set, now);
        let view = part.map_or(tour.was, |part| tour.was.for_part(part));
        tour.set = view;
        self.show_view(view);
    }

    /// Tries each stop in a window of this size, and keeps those whose parts show.
    fn find_stops(&mut self, window: Size, text: &mut TextSystem) {
        let mut stops = Vec::new();
        for (place, stop) in STOPS.iter().enumerate() {
            self.show_for(Some(stop.part));
            self.tree.layout(window, text);
            if self.part_area(stop.part).is_some() {
                stops.push(place);
            }
        }
        if let Some(tour) = &mut self.tour.on {
            (tour.stops, tour.window) = (stops, window);
        }
    }

    /// Where a part was in the last layout, if it was on screen.
    fn part_area(&self, part: Part) -> Option<Rect> {
        let tree = &self.tree;
        let ids = &self.ids;
        let window = tree.rect(tree.root());
        let shown = |id: WidgetId| {
            let area = tree.is_shown(id).then(|| tree.rect(id).intersect(window));
            area.filter(|area| !area.is_empty())
        };
        let all = |widgets: &[WidgetId]| widgets.iter().filter_map(|id| shown(*id)).reduce(union);
        let song = |place: usize| {
            let area = self.tracks.list.areas(tree)[place];
            area.filter(|area| shown(ids.song).is_some() && !area.is_empty())
        };
        // The row of tabs and everything below it.
        let lower = |panel: WidgetId| {
            let (panel, tabs) = (shown(panel)?, shown(ids.tabs)?);
            let height = panel.y + panel.h - tabs.y;
            Some(Rect::new(panel.x, tabs.y, panel.w, height))
        };
        match part {
            Part::Play => all(&[ids.play, ids.record, ids.keep, ids.position]),
            Part::Speed => all(&[ids.tempo, ids.key]),
            Part::Keys => shown(ids.keys),
            Part::Record => all(&[ids.record, ids.keep]),
            Part::Sounds | Part::Files => {
                shown(self.instruments.id())?;
                all(&[ids.rail, self.instruments.id()])
            }
            Part::Tracks => song(0),
            Part::Clips => song(1),
            Part::Loop => song(2),
            Part::Notes => shown(ids.roll),
            Part::Grid => all(&[ids.length_slot, ids.grid, ids.draw, ids.snap]),
            Part::Dials => lower(ids.sound.id),
            Part::Effects => {
                let panel = shown(ids.sound.id)?;
                let buttons = self.sound_panel.add_buttons();
                let inside = |area: &Rect| area.intersect(panel) == *area;
                buttons.into_iter().filter_map(shown).find(inside)
            }
            Part::Mixer => lower(ids.mixer.id),
            Part::Save => shown(ids.song_menu),
            Part::Share => shown(ids.export),
            Part::Find => shown(ids.find),
        }
    }

    /// The part that is outlined now.
    fn tour_part(&self) -> Option<Part> {
        let at = self.tour.on.as_ref()?.at?;
        Some(STOPS[at].part)
    }

    fn go_to_stop(&mut self, place: usize, text: &mut TextSystem) {
        let Some(tour) = &mut self.tour.on else {
            return;
        };
        let Some(&at) = tour.stops.get(place) else {
            return self.end_tour();
        };
        tour.at = Some(at);
        self.show_for(Some(STOPS[at].part));
        // Before anything asks where the keyboard is.
        self.move_keyboard(text);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.focus(self.ids.guide.next, &mut services);
    }

    pub(super) fn follow_guide(&mut self, asked: Asked, text: &mut TextSystem) {
        let Some(tour) = &self.tour.on else {
            return;
        };
        let welcome = tour.at.is_none();
        let place = tour.stops.iter().position(|stop| Some(*stop) == tour.at);
        let place = place.unwrap_or(0);
        if welcome {
            tour_file::answered(self.folder.as_deref());
        }
        match asked {
            Asked::Next if welcome => {
                self.start_tour(text);
            }
            Asked::Next => self.go_to_stop(place + 1, text),
            Asked::Back => self.go_to_stop(place.saturating_sub(1), text),
            Asked::Leave => self.end_tour(),
            Asked::Chapter(chosen) => {
                let chapters = chapters(&tour.stops);
                let Some(name) = chapters.get(chosen) else {
                    return;
                };
                let first = tour.stops.iter().position(|at| STOPS[*at].chapter == *name);
                self.go_to_stop(first.unwrap_or(place), text);
            }
        }
    }

    /// Puts the window back, and takes the card away.
    pub(super) fn end_tour(&mut self) {
        if self.tour.on.is_none() {
            return;
        }
        self.show_for(None);
        self.tour.on = None;
        self.shell().set_guide_at(None);
        self.to_panel = true;
    }

    /// Whether the panel is open and on Files, as someone chose, whatever the tour shows.
    pub(super) fn remembered_panel(&mut self) -> (bool, bool) {
        let now = self.view();
        let view = match &self.tour.on {
            Some(tour) => {
                let mut was = tour.was;
                was.keep_changes(tour.set, now);
                was
            }
            None => now,
        };
        (view.instruments, view.files)
    }

    /// What the card says now.
    fn tour_card(&mut self) -> Card {
        let Some(tour) = &self.tour.on else {
            return Card::default();
        };
        let Some(at) = tour.at else {
            return Card {
                title: "Welcome to Echea".into(),
                words: WELCOME.into(),
                next: "Show me around".into(),
                other: Some("Start making music".into()),
                ..Card::default()
            };
        };
        let place = tour.stops.iter().position(|stop| *stop == at).unwrap_or(0);
        let stop = &STOPS[at];
        let same = |other: &&usize| STOPS[**other].chapter == stop.chapter;
        let of_chapter = tour.stops.iter().filter(same).count();
        let before = tour.stops.iter().take(place).filter(same).count();
        let next = match tour.stops.get(place + 1) {
            None => "Done".into(),
            Some(next) if STOPS[*next].chapter == stop.chapter => "Next".into(),
            Some(next) => format!("Next: {}", STOPS[*next].chapter),
        };
        let chapters = chapters(&tour.stops).into_iter();
        let chapters = chapters.map(|name| (name.to_owned(), name == stop.chapter));
        let mut card = Card {
            chapter: Some(stop.chapter.into()),
            chapters: chapters.collect(),
            title: stop.title.into(),
            words: stop.words.into(),
            count: format!("{} of {of_chapter}", before + 1),
            back: place > 0,
            next,
            other: None,
        };
        match stop.part {
            Part::Play if !self.files.is_starter() => card.title = "Play your song".into(),
            Part::Notes if self.roll().is_drums() => card.words = DRUM_NOTES.into(),
            Part::Effects if !self.sound_panel.is_synth() => card.words = ONE_EFFECT.into(),
            _ => {}
        }
        card
    }

    /// Lays the card and the outline over what was just laid out.
    pub(super) fn settle_tour(&mut self, window: Size, text: &mut TextSystem) {
        let Some(tour) = &self.tour.on else {
            return;
        };
        if tour.at.is_some() && tour.window != window {
            let at = tour.at;
            self.find_stops(window, text);
            // The stop it was on, or the nearest after it that still shows.
            let Some(tour) = &mut self.tour.on else {
                return;
            };
            let next = tour.stops.iter().find(|stop| Some(**stop) >= at);
            tour.at = next.or(tour.stops.last()).copied();
            let part = self.tour_part();
            self.show_for(part);
        }
        let card = self.tour_card();
        self.ids.guide.show(&mut self.tree, card);
        // Once to measure the card and find the part, and again with both in their places.
        self.shell().set_guide_at(Some([0.0, 0.0]));
        self.tree.layout(window, text);
        let part = self.tour_part();
        let spot = part.and_then(|part| self.part_area(part));
        self.ids.guide.set_spot(&mut self.tree, spot);
        let mut clear = Vec::new();
        if part.is_some_and(plays) {
            clear.push(self.tree.rect(self.ids.play));
        }
        if part == Some(Part::Keys) {
            clear.push(self.tree.rect(self.ids.show_keys));
        }
        let size = self.tree.rect(self.ids.guide.card);
        let size = Size::new(size.w, size.h);
        let at = guide::place(size, spot, &clear, window);
        self.shell().set_guide_at(Some(at));
        self.tree.layout(window, text);
    }

    /// What should have the keyboard while the tour shows, if it must move there.
    pub(super) fn tour_keyboard(&self, to_panel: bool) -> Option<WidgetId> {
        self.tour.on.as_ref()?;
        let lost = to_panel || self.tree.focused().is_none();
        lost.then_some(self.ids.guide.next)
    }

    /// Whether a point is on what the tour leaves in use, apart from its card.
    fn is_in_part(&self, point: [f32; 2]) -> bool {
        let spot = self.ids.guide.spot(&self.tree);
        let play = self.tour_part().is_some_and(plays);
        let is_on = |id| self.tree.rect(id).contains(point);
        // With no sound, choosing another output may bring it back, so that stays possible.
        let silent = self.sound.has_problem() && self.tour_part().is_some();
        let recording = self.live.is_recording() && self.tour_part().is_some();
        spot.is_some_and(|spot| spot.contains(point))
            || play && is_on(self.ids.play)
            || recording && is_on(self.ids.record)
            || silent && is_on(self.ids.output)
    }

    /// Whether a point is on the card or on what the tour leaves in use.
    fn is_in_tour(&self, point: [f32; 2]) -> bool {
        self.tree.rect(self.ids.guide.card).contains(point) || self.is_in_part(point)
    }

    fn has_tour_keyboard(&self) -> bool {
        self.tree.focused().is_some_and(|id| {
            let area = self.tree.rect(id);
            let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
            // Not whatever the card happens to cover.
            self.ids.guide.has(id) || self.is_in_part(middle)
        })
    }

    /// Whether this may be done from a shortcut or the menu bar while the tour shows. It may
    /// if it acts on the outlined part, takes an edit back or silences the app.
    pub(super) fn tour_allows(&self, action: ActionId) -> bool {
        if self.tour.on.is_none() {
            return true;
        }
        if matches!(
            action,
            ActionId::Undo
                | ActionId::Redo
                | ActionId::Play
                | ActionId::PlayOn
                | ActionId::StopAll
                | ActionId::ShowTour
                | ActionId::WindowZoomIn
                | ActionId::WindowZoomOut
                | ActionId::WindowZoomReset
        ) {
            return true;
        }
        let Some(part) = self.tour_part() else {
            return false;
        };
        // A take that was started at an earlier stop can be ended at any.
        if action == ActionId::Record && self.live.is_recording() {
            return true;
        }
        match part {
            Part::Play | Part::Record => matches!(action, ActionId::Record | ActionId::Keep),
            Part::Keys => action == ActionId::ShowKeys,
            Part::Sounds | Part::Files => action == ActionId::SearchPanel,
            Part::Loop => matches!(action, ActionId::Loop | ActionId::LoopEdit(_)),
            Part::Notes => action.is_for_grid() && self.tree.focused() == Some(self.ids.roll),
            Part::Clips => action.is_for_grid() && self.has_tour_keyboard(),
            Part::Grid => matches!(action, ActionId::Draw | ActionId::Snap),
            Part::Dials | Part::Mixer => matches!(
                action,
                ActionId::ShowNotes | ActionId::ShowSound | ActionId::ShowMixer
            ),
            Part::Share => action == ActionId::Export,
            Part::Save => matches!(
                action,
                ActionId::Save | ActionId::SaveAs | ActionId::New | ActionId::Open
            ),
            Part::Find => action == ActionId::Find,
            Part::Speed | Part::Tracks | Part::Effects => false,
        }
    }

    /// Deals with input that the tour keeps from the rest of the window, or uses itself.
    /// `None` lets it through; otherwise, whether to draw again.
    pub(super) fn tour_takes(&mut self, event: &Event, text: &mut TextSystem) -> Option<bool> {
        if matches!(event, Event::PointerUp { .. }) && std::mem::take(&mut self.tour.ignored_press)
        {
            return Some(false);
        }
        let welcome = self.tour.on.as_ref()?.at.is_none();
        let shell = self.shell();
        let covered = shell.is_finder_open()
            || shell.is_feedback_open()
            || shell.is_packs_open()
            || shell.is_check_open();
        // A menu takes every press until it closes, and a drag goes on wherever it goes.
        if covered || self.tree.popup().is_some() || self.tree.is_dragging() {
            return None;
        }
        // A section's own window is not dimmed, so it works as usual.
        let point = match *event {
            Event::PointerDown { point, .. }
            | Event::SecondaryDown { point, .. }
            | Event::PointerMove { point }
            | Event::Scroll { point, .. }
            | Event::Zoom { point, .. } => Some(point),
            _ => None,
        };
        let there = point.and_then(|point| self.tree.hit_test(point));
        let main = Place::Main.corner()[0];
        if there.is_some_and(|id| self.tree.window_of_widget(id) != main) {
            return None;
        }
        match *event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                let card = self.tree.hit_test(point) == Some(self.ids.guide.card);
                if card || !self.is_in_tour(point) {
                    self.tour.ignored_press = matches!(event, Event::PointerDown { .. });
                    return Some(false);
                }
                None
            }
            Event::Scroll { point, .. } | Event::Zoom { point, .. } => {
                (!self.is_in_tour(point)).then_some(false)
            }
            Event::PointerMove { point } if !self.is_in_tour(point) => {
                let mut services = Services {
                    text,
                    clipboard: &mut *self.clipboard,
                };
                // So that nothing outside lights up or explains itself.
                let outcome = self.tree.event(&Event::PointerLeave, &mut services);
                Some(outcome.redraw)
            }
            Event::KeyDown {
                key,
                modifiers,
                repeat,
            } => self.tour_key(welcome, key, modifiers, repeat, text),
            _ => None,
        }
    }

    fn tour_key(
        &mut self,
        welcome: bool,
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
        text: &mut TextSystem,
    ) -> Option<bool> {
        let plain = modifiers == Modifiers::default();
        let typing = self.tree.takes_text();
        let on_card = self.tree.focused().is_some_and(|id| self.ids.guide.has(id));
        match key {
            Key::Escape if plain && !typing && self.trying.is_none() => {
                if !repeat {
                    self.follow_guide(Asked::Leave, text);
                }
                Some(true)
            }
            Key::Space if !modifiers.command && !typing => {
                if repeat {
                    return Some(false);
                }
                let on = modifiers.shift && !self.is_playing();
                let action = if on { ActionId::PlayOn } else { ActionId::Play };
                self.run(action, false, text);
                self.record();
                self.refresh();
                Some(true)
            }
            Key::Left | Key::Right if plain && on_card => {
                let next = key == Key::Right;
                let card = self.ids.guide.content(&self.tree);
                let can = !welcome && if next { card.next != "Done" } else { card.back };
                if can {
                    let asked = if next { Asked::Next } else { Asked::Back };
                    self.follow_guide(asked, text);
                }
                Some(can)
            }
            Key::Tab if !modifiers.command => None,
            _ => {
                let pressed = crate::actions::Keys::pressed(key, modifiers);
                let action = pressed.and_then(|keys| self.shortcuts.action(keys));
                match action {
                    Some(action) => (!self.tour_allows(action)).then_some(false),
                    None => (!self.has_tour_keyboard()).then_some(false),
                }
            }
        }
    }

    /// Tab goes round the card and the outlined part, and passes over everything else.
    pub(super) fn keep_tab_in_tour(&mut self, event: &Event, text: &mut TextSystem) {
        let tab = matches!(
            event,
            Event::KeyDown { key: Key::Tab, modifiers, .. } if !modifiers.command
        );
        if !tab || self.tour.on.is_none() {
            return;
        }
        // More than there are widgets that could take the keyboard.
        for _ in 0..1000 {
            if self.has_tour_keyboard() {
                return;
            }
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            self.tree.event(event, &mut services);
        }
    }
}

/// The names of the chapters that have a stop here, in order.
fn chapters(stops: &[usize]) -> Vec<&'static str> {
    let mut names: Vec<_> = stops.iter().map(|at| STOPS[*at].chapter).collect();
    names.dedup();
    names
}
