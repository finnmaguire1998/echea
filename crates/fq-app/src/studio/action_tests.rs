//! The list of actions against every button, menu and shortcut, and the box that finds them.

use std::time::Instant;

use fq_devices::{
    drum_kit, echo,
    presets::{KITS, PRESETS},
};
use fq_model::{DeviceId, Track as SongTrack, TrackInfo};
use fq_ui::{finder::Finder, tree::Modifiers};

use super::{tests::Test, *};
use crate::{
    actions::{Entry, Keys as Shortcut, all, find},
    effect_row::{Choice as Change, Request as OfRow},
    synth_panels::Panel,
    track_list::{Choice, INSTRUMENTS, Request as Asked},
};

pub const SMALLEST: (f32, f32) = crate::SMALLEST_WINDOW;
pub const COMMAND: Modifiers = Modifiers {
    shift: false,
    command: true,
    word: false,
    control: false,
};

fn every_widget(tree: &Tree) -> Vec<WidgetId> {
    let mut all = vec![tree.root()];
    let mut next = 0;
    while let Some(id) = all.get(next).copied() {
        all.extend(tree.children(id));
        next += 1;
    }
    all
}

/// Everything that people can see or hear of, apart from where the keyboard is.
#[derive(Debug, PartialEq)]
struct Seen {
    song: Song,
    chosen_track: usize,
    chosen_device: Option<DeviceId>,
    chosen_notes: Vec<(u8, i64, i64)>,
    described: String,
    cell: Rect,
    shows_notes: bool,
    expanded: bool,
    shows_keys: bool,
    draws: bool,
    snap: bool,
    grid: Option<usize>,
    /// What the actions are called says what is on.
    names: Vec<String>,
    status: String,
    asked: Option<String>,
    shows_field: bool,
}

impl Test {
    pub fn is_open(&mut self) -> bool {
        let open = self.studio.shell().is_finder_open();
        assert_eq!(self.is_visible(self.studio.ids.finder), open);
        let focused = self.focused() == Some(self.studio.ids.finder);
        assert_eq!(focused, open);
        open
    }

    pub fn show_box(&mut self) {
        self.shortcut('k');
        assert!(self.is_open());
    }

    pub fn finder(&self) -> &Finder {
        self.studio.tree.get(self.studio.ids.finder).unwrap()
    }

    fn found(&self) -> Vec<String> {
        let rows = self.finder().rows().iter();
        rows.map(|row| row.name.clone()).collect()
    }

    /// Opens the box and presses Enter on an action. Returns whether that closed it.
    pub fn choose_in_box(&mut self, action: ActionId) -> bool {
        self.show_box();
        let mut entries = self.studio.entries().into_iter();
        let entry = entries.find(|entry| entry.action == action);
        let entry = entry.unwrap_or_else(|| panic!("{action:?} is not listed"));
        self.type_text(&entry.name);
        let mut rows = self.studio.finding.rows.iter();
        let place = rows.position(|other| *other == action).unwrap();
        (0..place).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
        !self.is_open()
    }

    /// Types something into the box and presses Enter.
    pub fn ask(&mut self, typed: &str) {
        self.show_box();
        self.type_text(typed);
        self.key(Key::Enter);
        assert!(!self.is_open(), "{typed}");
    }

    /// Presses the keys of an action, if it has any that are not fixed.
    fn press_keys(&mut self, action: ActionId) -> bool {
        let Some(Shortcut::Command { key, shift }) = action.default_keys() else {
            return false;
        };
        let modifiers = Modifiers { shift, ..COMMAND };
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
        true
    }

    /// Does what a button or menu item would, for the first one in sight that means this.
    fn press_button(&mut self, action: ActionId) -> bool {
        let menus = self.studio.tracks.list.menus(&self.studio.tree);
        for id in every_widget(&self.studio.tree) {
            if !self.is_visible(id) {
                continue;
            }
            let mut menus = menus.iter();
            let items = if let Some((_, items)) = menus.find(|(menu, _)| *menu == id) {
                *items
            } else {
                let menu = self.studio.tree.get::<MenuButton>(id);
                menu.map_or(0, |menu| menu.items().len())
            };
            let items = (0..items).map(Action::Chosen);
            for does in items.chain([Action::Pressed]) {
                let other_track = match self.studio.tracks.list.respond(id, &does) {
                    Some(Asked::Mute(place) | Asked::Menu(place, _)) => {
                        place != self.chosen_track()
                    }
                    _ => false,
                };
                let other_effect = match self.studio.sound_panel.asked(&self.studio.tree, id, &does)
                {
                    Some(OfRow::Do(place, _)) => Some(place) != self.studio.chosen_effect(),
                    _ => false,
                };
                if other_track || other_effect || self.studio.meaning(id, &does) != Some(action) {
                    continue;
                }
                let point = self.middle(id);
                let outcome = Outcome {
                    actions: vec![(id, does)],
                    used: true,
                    ..Outcome::default()
                };
                // Pressing the mouse button ended the step before it.
                self.studio.history.end_step();
                self.studio.note_step = None;
                let event = Event::PointerUp { point };
                self.studio.respond(&event, outcome, &mut self.text);
                self.studio.layout(self.size, &mut self.text);
                return true;
            }
        }
        false
    }

    fn seen(&mut self) -> Seen {
        let grid = self.studio.tree.get::<MenuButton>(self.studio.ids.grid);
        let grid = grid.unwrap().chosen();
        let names = self.studio.entries().into_iter().map(|entry| entry.name);
        let names = names.collect();
        Seen {
            song: self.studio.song().clone(),
            chosen_track: self.chosen_track(),
            chosen_device: self.studio.sound_panel.chosen(),
            chosen_notes: self.chosen(),
            described: self.described(),
            cell: self.cell(60, 0),
            shows_notes: self.studio.shows_notes(),
            expanded: self.studio.shell().is_expanded(),
            shows_keys: self.is_visible(self.studio.ids.keys),
            draws: self.studio.roll().draws(),
            snap: self.studio.roll().snap(),
            grid,
            names,
            status: self.status().to_owned(),
            asked: self.studio.next_request().map(|asked| format!("{asked:?}")),
            shows_field: self.focused() == Some(self.studio.tracks.list.field()),
        }
    }

    /// Undoes everything. Returns how many steps there were.
    fn undo_all(&mut self) -> usize {
        // A name that is being typed is not a step.
        self.key(Key::Escape);
        (0..).take_while(|_| self.undo()).count()
    }

    pub fn reason(&mut self, action: ActionId) -> Option<&'static str> {
        self.studio.refusal(action)
    }
}

/// Three tracks with notes that are chosen and copied, something to undo and to redo.
pub fn busy(chosen: usize) -> Test {
    let mut t = Test::with_three();
    t.click_clip(chosen);
    t.click(60, 8);
    t.undo();
    t.shortcut('a');
    t.shortcut('c');
    t
}

fn with_drums() -> Test {
    let mut t = Test::new();
    t.add_with(1);
    t.key(Key::Enter);
    t.shortcut('a');
    t
}

/// Three echoes on the middle track, with the controls of the middle one showing.
fn with_effects() -> Test {
    let mut t = busy(1);
    t.resize((1280.0, 800.0));
    t.show_sound_tab();
    for _ in 0..3 {
        t.studio
            .run(ActionId::AddEffect(echo::ID), false, &mut t.text);
    }
    let middle = t.studio.effect_at(1);
    t.studio.show_device(middle);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t
}

fn full() -> Test {
    let mut t = Test::new();
    while t.names().len() < Song::MOST_TRACKS {
        t.add_track();
    }
    t
}

// The list.

/// Checks that whatever can be pressed is in the list of actions.
fn check_every_button(t: &mut Test) {
    // The Sound tab's lists of values, the settings and buttons of the Reshape panel, and
    // nothing else.
    let mut left_out = t.studio.sound_panel.value_lists();
    let panel = &t.studio.reshape;
    left_out.extend([panel.what, panel.kind, panel.speed, panel.dice]);
    left_out.extend([panel.reset, panel.cancel, panel.keep]);
    left_out.extend([panel.curves.repeats, panel.curves.fit]);
    left_out.extend([panel.curves.to_grid, panel.curves.lengths]);
    left_out.extend([
        panel.patterns.order,
        panel.patterns.each,
        panel.patterns.cuts,
    ]);
    left_out.extend([panel.patterns.all, panel.patterns.every_other]);
    left_out.push(panel.patterns.not_fourth);
    // The button of an empty Files tab.
    left_out.push(t.studio.instruments.add_folder());
    // The sound output is a list of values too, of whatever is plugged in.
    left_out.push(t.studio.ids.output);
    // How that tab plays files.
    let instruments = &t.studio.instruments;
    // How the files are heard is chosen in their own menu.
    left_out.push(instruments.strip.menu());
    // It only says where else a search found something.
    left_out.push(instruments.other_tab());
    // "Keep this search" is about the words in the panel's box, and shows only with some.
    left_out.push(instruments.keep_button());
    // How the list of all effects is set out.
    left_out.push(t.studio.mixer.page().by_kind);
    // Choosing from a list that several pads share is like turning a control.
    left_out.extend(t.studio.sound_panel.pad_card().shared_widgets());
    // The window of packs is about what is installed, not about the song.
    left_out.extend(t.studio.pack_window.buttons());
    // Those of the window of sounds only work inside it.
    left_out.extend(t.studio.sounds_window.buttons());
    // The card of the tour moves around the window, and does nothing to the song.
    let guide = t.studio.ids.guide;
    left_out.extend([guide.close, guide.back, guide.next, guide.other]);
    // The list of knobs and buttons is about the links that it shows.
    left_out.extend(t.studio.links_window.all());
    // The list before an export is about what it found, and the actions have "Check the song".
    left_out.extend(t.studio.check_window.buttons());
    left_out.extend((0..crate::check_window::MOST).map(|line| t.studio.check_window.line(line)));
    let ornaments = &panel.ornaments;
    left_out.extend([ornaments.pitch, ornaments.each, ornaments.what]);
    left_out.extend([ornaments.shuffle, ornaments.mirror]);
    left_out.extend([ornaments.chords, ornaments.by_grid]);
    left_out.extend([panel.melody.shortest, panel.melody.longest]);
    left_out.push(panel.melody.dice);
    // Choosing notes by rules only changes what is chosen.
    let choose = &t.studio.choose;
    left_out.extend(choose.names);
    left_out.extend([choose.octaves, choose.octave, choose.drums]);
    left_out.extend(choose.length);
    left_out.extend([choose.every, choose.first]);
    left_out.extend(choose.beats);
    left_out.extend([choose.turn, choose.reset, choose.done]);
    let movements = &panel.movements;
    left_out.extend([movements.what, movements.shape]);
    left_out.extend([movements.speed, movements.triplet]);
    left_out.push(panel.rhythms.length);
    // The line above the notes. "Tidy up notes" is the action, and these answer it.
    let info = &t.studio.info;
    left_out.extend([info.doubled, info.short, info.tidy, info.cancel]);
    // It only shows the boxes that did not fit.
    left_out.push(info.values_button());
    // Each row's menu, the strip's and that of "Add track", with how many items they have.
    // They wrap a `MenuButton`, so the tree cannot find one.
    let track_menus = t.studio.tracks.list.menus(&t.studio.tree);
    assert!(track_menus.iter().any(|(_, items)| *items > 0));
    // Names, switches and pads wrap a button too.
    let row = &t.studio.sound_panel;
    let effects = 0..t.studio.effect_ids().len();
    let mut wrapped = vec![row.name(None)];
    wrapped.extend(effects.flat_map(|place| row.slot(place).unwrap()[..2].to_vec()));
    wrapped.extend(row.pads());
    // Turning a panel off or taking it away is like turning a control. Only adding one is in
    // the list.
    let mut titles = Vec::new();
    if row.is_synth() {
        let synth = row.synth();
        left_out.extend(synth.panels.iter().map(|panel| panel.menu));
        left_out.extend(synth.core.waves.iter().filter_map(|wave| wave.menu));
        // The three titles in this list do nothing.
        let buttons = row.add_panel();
        titles.extend(
            buttons
                .iter()
                .flat_map(|id| [0, 2, 7].map(|title| (*id, title))),
        );
    }
    // The heading in the menu beside the metronome.
    titles.push((t.studio.ids.click_menu, 5));
    for id in every_widget(&t.studio.tree) {
        let is_button = t.studio.tree.get::<Button>(id).is_some();
        let actions = if is_button || wrapped.contains(&id) {
            vec![Action::Pressed]
        } else if let Some((_, items)) = track_menus.iter().find(|(menu, _)| *menu == id) {
            (0..*items).map(Action::Chosen).collect()
        } else if let Some(menu) = t.studio.tree.get::<MenuButton>(id) {
            (0..menu.items().len()).map(Action::Chosen).collect()
        } else {
            continue;
        };
        if left_out.contains(&id) {
            continue;
        }
        for action in actions {
            let meaning = t.studio.meaning(id, &action);
            let is_title = |(menu, item)| (id, &action) == (menu, &Action::Chosen(item));
            if titles.iter().copied().any(is_title) {
                assert_eq!(meaning, None);
                continue;
            }
            let meaning = meaning.expect("this button or menu item is in the list of actions");
            let entries = t.studio.entries();
            let listed = entries.iter().any(|entry| entry.action == meaning);
            assert!(listed, "{meaning:?}");
        }
    }
}

#[test]
fn every_button_and_menu_item_is_an_action() {
    check_every_button(&mut Test::new());
}

#[test]
fn every_button_is_an_action_with_a_strip_of_tracks() {
    let mut t = busy(1);
    t.resize(SMALLEST);
    check_every_button(&mut t);
}

#[test]
fn every_button_is_an_action_with_effects() {
    check_every_button(&mut with_effects());
}

#[test]
fn everything_is_listed_once_and_has_a_short_name_and_reason() {
    let mut t = full();
    let mut info = t.infos()[0].clone();
    info.name = "Wide name ".repeat(TrackInfo::MOST_NAME / 10);
    let id = t.ids()[0];
    t.studio.apply(Command::ChangeTrack(id, info));
    let mut some_reasons = 0;
    for mut t in [t, Test::new(), with_drums(), busy(0), with_effects()] {
        let entries = t.studio.entries();
        let effects = t.studio.effect_ids().len();
        // Without a starting song, there is none to give up, and without an address there is
        // nowhere to send feedback.
        assert_eq!(entries.len(), all().len() + t.names().len() + effects - 2);
        for (i, Entry { name, action, .. }) in entries.iter().enumerate() {
            assert!((1..=40).contains(&name.chars().count()), "{name}");
            assert!(entries[..i].iter().all(|other| other.action != *action));
        }
        for reason in entries.iter().filter_map(|entry| entry.reason) {
            assert!(reason.chars().count() <= 40, "{reason}");
            some_reasons += 1;
        }
    }
    assert!(some_reasons > 20);
}

#[test]
fn every_instrument_can_be_added_from_the_box() {
    for (item, (_, kind)) in INSTRUMENTS.into_iter().enumerate() {
        assert!(ActionId::AddTrack(kind).id().is_some());
        let [by_menu, by_box] = [false, true].map(|by_box| {
            let mut t = Test::new();
            if by_box {
                assert!(t.choose_in_box(ActionId::AddTrack(kind)));
            } else {
                t.add_with(item);
            }
            assert_eq!(t.focused(), Some(t.studio.ids.roll));
            t.seen()
        });
        assert_eq!(by_menu, by_box);
        let last = by_box.song.tracks().last().unwrap().1;
        // A new drum track is a rack of pads.
        let made = if kind == fq_devices::drum_kit::ID {
            fq_model::Track::RACK
        } else {
            kind
        };
        assert_eq!(last.kind(), made);
    }
}

// The same result every way.

/// Does each action in the same state from the box, from a button and with its keys.
fn check_every_way(state: impl Fn() -> Test) {
    let mut start = state();
    let before = start.seen();
    let steps = start.undo_all();
    let entries = state().studio.entries();
    let mut compared = 0;
    let few = |action: &ActionId| match *action {
        // From the box, it is only there for its keys.
        ActionId::Find => false,
        // The others only differ in their number.
        ActionId::Preset(id) => {
            let few = PRESETS[..2].iter().chain(&KITS[..2]);
            few.into_iter().any(|preset| preset.id == id)
        }
        ActionId::Grid(size) => size == GridSize::Half,
        _ => true,
    };
    for Entry { action, reason, .. } in entries.iter().filter(|entry| few(&entry.action)) {
        let action = *action;
        let mut by_box = state();
        let closed = by_box.choose_in_box(action);
        assert_eq!(closed, reason.is_none(), "{action:?}");
        if reason.is_some() {
            by_box.key(Key::Escape);
            assert_eq!(by_box.seen(), before, "{action:?} changed something");
            let mut t = state();
            if action != ActionId::Export {
                t.studio.run(action, false, &mut t.text);
                t.studio.refresh();
                t.studio.layout(t.size, &mut t.text);
                assert_eq!(t.seen(), before, "{action:?} changed something");
            }
            continue;
        }
        let result = by_box.seen();
        let result = (result, by_box.undo_all());
        for with_keys in [false, true] {
            let has_keys = matches!(action.default_keys(), Some(Shortcut::Command { .. }));
            // From a shortcut, some need the Notes tab.
            if with_keys && (!has_keys || action.is_for_grid() && !before.shows_notes) {
                continue;
            }
            let mut t = state();
            let done = if with_keys {
                t.press_keys(action)
            } else {
                t.press_button(action)
            };
            if done {
                let other = t.seen();
                assert_eq!((other, t.undo_all()), result, "{action:?} {with_keys}");
                compared += 1;
            }
        }
    }
    assert!(compared > 20, "{compared} with {steps} steps");
}

#[test]
fn every_way_is_the_same_in_a_new_song() {
    check_every_way(Test::new);
}

#[test]
fn every_way_is_the_same_on_the_first_track() {
    check_every_way(|| {
        let mut t = busy(0).expanded();
        t.leave();
        t
    });
}

#[test]
fn every_way_is_the_same_on_a_middle_track() {
    check_every_way(|| busy(1));
}

#[test]
fn every_way_is_the_same_on_the_last_track_with_the_sound_showing() {
    check_every_way(|| {
        let mut t = busy(2);
        t.studio.show_panel(SOUND, true);
        t.studio.refresh();
        t.resize((1280.0, 800.0));
        t
    });
}

#[test]
fn every_way_is_the_same_with_drums() {
    check_every_way(with_drums);
}

#[test]
fn every_way_is_the_same_with_effects() {
    check_every_way(with_effects);
}

#[test]
fn every_way_is_the_same_in_the_smallest_window() {
    check_every_way(|| {
        let mut t = busy(1);
        t.resize(SMALLEST);
        t
    });
}

#[test]
fn a_full_song_can_still_move_and_delete_tracks() {
    let state = full();
    let mut t = state;
    assert!(!t.choose_in_box(ActionId::AddTrack(SongTrack::SYNTH)));
    t.key(Key::Escape);
    let ids = t.ids();
    assert!(t.choose_in_box(ActionId::Track(Choice::Up)));
    assert_eq!((t.ids()[14], t.chosen_track()), (ids[15], 14));
    assert!(t.choose_in_box(ActionId::Track(Choice::Delete)));
    assert_eq!(t.names().len(), Song::MOST_TRACKS - 1);
    assert_eq!(t.reason(ActionId::AddTrack(SongTrack::SYNTH)), None);
}

// Reasons.

#[test]
fn every_reason_comes_and_goes() {
    use ActionId::*;
    const CHOOSE: &str = "Choose a note first.";
    let synth = AddTrack(SongTrack::SYNTH);
    let mut new = Test::new();
    let mut busy = busy(1);
    for (action, reason) in [
        (Undo, "There is nothing to undo."),
        (Redo, "There is nothing to redo."),
        (Export, "Add a note first."),
        (Note(NoteAction::ChooseAll), "There are no notes."),
        (Note(NoteAction::Quantise), "There are no notes."),
        (Note(NoteAction::Paste), "Copy a note first."),
        (Note(NoteAction::Cut), CHOOSE),
        (Note(NoteAction::Copy), CHOOSE),
        (Note(NoteAction::Duplicate), CHOOSE),
        (Note(NoteAction::Delete), CHOOSE),
        (Note(NoteAction::OctaveUp), CHOOSE),
        (Note(NoteAction::OctaveDown), CHOOSE),
        (Louder, CHOOSE),
        (Quieter, CHOOSE),
        (Track(Choice::Up), "This is the first track."),
        (Track(Choice::Down), "This is the last track."),
        (Track(Choice::Delete), "A song needs at least one track."),
    ] {
        assert_eq!(new.reason(action), Some(reason), "{action:?}");
        assert_eq!(busy.reason(action), None, "{action:?}");
    }
    assert_eq!(
        new.reason(StartEmpty),
        Some("The starter loop is not open.")
    );
    let mut full = full();
    let reason = Some("A song can have 16 tracks for now.");
    assert_eq!((full.reason(synth), new.reason(synth)), (reason, None));
    // The window's height.
    let rename = Track(Choice::Rename);
    assert_eq!((new.reason(Expand), new.reason(rename)), (None, None));
    new.resize(SMALLEST);
    assert_eq!(new.reason(Expand), Some("The window is too small."));
    assert_eq!(new.reason(rename), Some("The list of tracks is hidden."));
    // The ends of the grid.
    let (up, down) = (Note(NoteAction::OctaveUp), Note(NoteAction::OctaveDown));
    let mut t = Test::new();
    t.click(127, 0);
    let highest = Some("They cannot go any higher.");
    assert_eq!((t.reason(up), t.reason(down)), (highest, None));
    t.click(0, 4);
    let lowest = Some("They cannot go any lower.");
    assert_eq!((t.reason(up), t.reason(down)), (None, lowest));
    // Drums.
    let mut t = with_drums();
    let none = Some("Drums have no octaves.");
    assert_eq!((t.reason(up), t.reason(down)), (none, none));
    let preset = Preset(PRESETS[1].id);
    let only = Some("Only synth tracks have these sounds.");
    assert_eq!((t.reason(preset), busy.reason(preset)), (only, None));
    let kit = Preset(KITS[1].id);
    let only = Some("Only drum tracks have these kits.");
    assert_eq!((t.reason(kit), busy.reason(kit)), (None, only));
    let panel = AddPanel(Panel::Slide);
    let only = Some("Only the synth has panels.");
    assert_eq!((t.reason(panel), busy.reason(panel)), (only, None));
    let only = Some("Only the synth has waves.");
    assert_eq!((t.reason(AddWave), busy.reason(AddWave)), (only, None));
    let there = Some("It is already added.");
    assert_eq!(busy.reason(AddPanel(Panel::Filter)), there);
    // Effects.
    let mut t = with_effects();
    for change in Change::ALL {
        let none = match change {
            crate::effect_row::Choice::CopyAll => "This track has no effects.",
            _ => "Show an effect first.",
        };
        assert_eq!(new.reason(Effect(change)), Some(none));
        assert_eq!(t.reason(Effect(change)), None);
    }
    let (first, last) = (t.studio.effect_at(0), t.studio.effect_at(2));
    t.studio.show_device(first);
    let earlier = Some("This is the first effect.");
    assert_eq!(t.reason(Effect(Change::Earlier)), earlier);
    t.studio.show_device(last);
    let later = Some("This is the last effect.");
    assert_eq!(t.reason(Effect(Change::Later)), later);
    let add = AddEffect(echo::ID);
    assert_eq!(t.reason(add), None);
    for _ in 3..8 {
        t.studio.run(add, false, &mut t.text);
    }
    assert_eq!(t.reason(add), Some("A track can have 8 effects for now."));
}

#[test]
fn an_instrument_that_is_not_known_has_no_sound_controls() {
    let mut t = Test::new();
    let (id, track) = t.studio.song().tracks().next().unwrap();
    let track = track.clone().with_kind("someone.else");
    let song = Song::with_track(id, track).unwrap();
    t.studio.replace_song(Some(song), &mut t.text);
    let reason = t.reason(ActionId::AddPanel(Panel::Slide));
    assert_eq!(reason, Some("Only the synth has panels."));
}

#[test]
fn export_with_an_empty_song_explains_itself_unless_it_comes_from_the_box() {
    let mut t = Test::new();
    assert!(!t.choose_in_box(ActionId::Export));
    assert_eq!(t.studio.next_request(), None);
    t.key(Key::Escape);
    t.shortcut('e');
    assert!(matches!(t.studio.next_request(), Some(Request::Ask { .. })));
}

#[test]
fn a_row_that_can_no_longer_be_used_says_why_and_stays() {
    let mut t = busy(1);
    t.show_box();
    t.type_text("undo");
    let row = &t.finder().rows()[0];
    assert_eq!((row.note.as_str(), row.enabled), ("", true));
    // For example, because the disk's answer opened another song.
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.key(Key::Enter);
    assert!(t.is_open());
    let row = &t.finder().rows()[0];
    assert_eq!(row.note, "There is nothing to undo.");
    assert!(!row.enabled);
}

// The box in the studio.

#[test]
fn typing_a_word_and_enter_does_it() {
    let mut t = Test::new();
    t.click(60, 0);
    t.click(64, 0);
    t.shortcut('a');
    let before = t.velocities();
    t.ask("lou");
    assert!(t.velocities()[0] > before[0]);
    assert_eq!(t.chosen().len(), 2, "the notes stay chosen");
    t.ask("oct up");
    assert_eq!(t.notes(), [(72, 0, 1), (76, 0, 1)]);
    // What was used last comes first.
    t.show_box();
    assert_eq!(t.found()[..2], ["Octave up", "Louder"]);
    t.type_text("xyzzy");
    assert_eq!(t.found(), [""; 0]);
    t.key(Key::Enter);
    assert!(t.is_open());
}

#[test]
fn only_the_last_five_are_remembered() {
    let mut t = Test::new();
    for typed in ["1/2", "1/4", "1/8", "1/16", "1/32", "zoom in", "1/4"] {
        t.ask(typed);
    }
    t.show_box();
    let expected = [
        "Grid: 1/4",
        "Zoom in",
        "Grid: 1/32",
        "Grid: 1/16",
        "Grid: 1/8",
        "Play",
    ];
    assert_eq!(t.found()[..6], expected);
}

/// The window lays everything out only when it next draws.
#[test]
fn keys_go_to_the_right_place_before_the_next_frame() {
    let mut t = Test::new();
    t.click(60, 0);
    let press = |t: &mut Test, key, modifiers| {
        let event = Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        };
        t.studio.event(&event, &mut t.text);
    };
    press(&mut t, Key::Character('k'), COMMAND);
    press(&mut t, Key::Backspace, Modifiers::default());
    assert_eq!(t.notes().len(), 1, "Backspace was for the box");
    t.studio.event(&Event::Text("zoom in".into()), &mut t.text);
    assert_eq!(t.finder().text(), "zoom in");
    // It closed, so the next key is not for the box.
    press(&mut t, Key::Enter, Modifiers::default());
    let zoomed = t.cell(60, 0);
    press(&mut t, Key::Enter, Modifiers::default());
    assert_eq!(t.cell(60, 0), zoomed);
    assert!(!t.is_open());
    press(&mut t, Key::Character('k'), COMMAND);
    press(&mut t, Key::Escape, Modifiers::default());
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
}

#[test]
fn it_opens_and_closes_every_way_and_changes_nothing() {
    let mut t = busy(1);
    let roll = t.studio.ids.roll;
    t.focus(roll);
    let before = t.seen();
    let close: [fn(&mut Test); 3] = [
        |t| t.key(Key::Escape),
        |t| _ = t.shortcut('k'),
        |t| t.drag([5.0, 300.0], [5.0, 300.0]),
    ];
    for close in close {
        t.show_box();
        close(&mut t);
        assert!(!t.is_open());
        assert_eq!(t.focused(), Some(roll));
        assert_eq!(t.seen(), before);
    }
    // Escape that is still held down does not go on to choose no notes.
    t.show_box();
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat,
        });
    }
    assert_eq!(t.seen(), before);
    // Holding the shortcut does not make it flicker.
    t.show_box();
    t.send(Event::KeyDown {
        key: Key::Character('k'),
        modifiers: COMMAND,
        repeat: true,
    });
    assert!(t.is_open());
}

#[test]
fn the_find_button_opens_it_by_mouse_and_by_keyboard() {
    let mut t = Test::new();
    let find = t.studio.ids.find;
    t.click_on(find);
    assert!(t.is_open());
    t.key(Key::Space);
    assert!(!t.studio.is_playing(), "Space is typed");
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.focus(find);
    t.key(Key::Space);
    // The same key also arrives as text.
    t.type_text(" ");
    assert!(t.is_open());
    assert_eq!(t.finder().text(), "");
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(find));
    // It shows in every window.
    t.resize(SMALLEST);
    t.click_on(find);
    assert!(t.is_open());
}

#[test]
fn letters_and_shortcuts_do_nothing_else_while_it_is_open() {
    let mut t = Test::with_keys();
    t.click(60, 0);
    let before = t.studio.song().clone();
    t.show_box();
    t.play('a');
    assert_eq!(t.held(), [0; 0]);
    t.lift('a');
    t.key(Key::Space);
    t.type_text(" ");
    assert!(!t.studio.is_playing());
    assert_eq!(t.finder().text(), "a ");
    for letter in ['z', 'n', 'o', 's', 'e', 'r', 'd', 'u', '=', '0'] {
        t.shortcut(letter);
    }
    t.command_shift_k();
    t.send(Event::KeyDown {
        key: Key::Up,
        modifiers: COMMAND,
        repeat: false,
    });
    assert!(t.is_open() && !t.is_recording());
    assert_eq!(t.studio.next_request(), None);
    assert_eq!(*t.studio.song(), before);
    t.key(Key::Escape);
    assert!(t.is_visible(t.studio.ids.keys));
    // The letters play again.
    t.play('a');
    assert_eq!(t.held().len(), 1);
    t.lift('a');
}

#[test]
fn nothing_behind_it_reacts_to_the_mouse() {
    let mut t = Test::new();
    let grid = t.grid();
    let corner = [grid.x + 20.0, grid.y + grid.h - 20.0];
    t.show_box();
    assert!(!t.studio.moves_window([500.0, 10.0]));
    t.scroll([0.0, 50.0]);
    t.send(Event::SecondaryDown {
        point: corner,
        modifiers: Modifiers::default(),
    });
    assert!(t.is_open());
    t.drag(corner, corner);
    assert!(!t.is_open());
    assert_eq!(t.notes(), []);
}

#[test]
fn a_song_plays_and_records_on() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(1_000);
    t.show_box();
    t.type_text("zoom");
    t.wait(1_000);
    assert!(t.studio.is_playing() && t.is_recording());
    t.key(Key::Enter);
    assert!(t.studio.is_playing() && t.is_recording());
    t.ask("stop rec");
    assert!(t.studio.is_playing() && !t.is_recording());
    t.ask("stop");
    assert!(!t.studio.is_playing());
    assert_eq!(t.device_starts(), 1);
}

#[test]
fn it_does_not_open_during_a_drag() {
    let mut t = Test::new();
    let (from, to) = (t.point(60, 2, 0.5), t.point(60, 6, 0.5));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.shortcut('k');
    assert!(!t.is_open());
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.notes(), [(60, 2, 5)]);
    t.show_box();
}

#[test]
fn a_half_typed_tempo_is_kept() {
    let mut t = Test::new();
    let tempo = t.studio.ids.tempo;
    t.click_on(tempo);
    t.type_text("95");
    t.show_box();
    assert_eq!(t.studio.song().tempo().bpm(), 95.0);
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(tempo));
    assert!(t.undo());
    assert_eq!(t.shown_tempo(), 120.0);
}

#[test]
fn a_half_typed_name_is_kept_and_its_row_gets_the_keyboard_back() {
    let mut t = Test::new();
    let [name, ..] = t.row(0);
    t.focus(name);
    t.key(Key::Enter);
    t.type_text("Bass");
    t.show_box();
    assert_eq!(t.names(), ["Bass"]);
    assert!(t.found().contains(&"Track: Bass".into()));
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(name));
    // Renaming from the box goes the other way.
    t.ask("rename");
    assert_eq!(t.focused(), Some(t.studio.tracks.list.field()));
    t.type_text("Lead");
    // The key that chose it may still be held.
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: Modifiers::default(),
        repeat: true,
    });
    assert_eq!(t.names(), ["Bass"]);
    t.key(Key::Enter);
    assert_eq!(t.names(), ["Lead"]);
}

#[test]
fn a_held_enter_does_not_reach_the_grid() {
    let mut t = Test::new();
    t.show_box();
    t.type_text("snap");
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Enter,
            modifiers: Modifiers::default(),
            repeat,
        });
    }
    assert!(!t.is_open());
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    assert_eq!(t.notes(), []);
    assert!(!t.studio.roll().snap());
}

#[test]
fn what_changes_is_shown() {
    let mut t = busy(1);
    t.ask("deep water");
    assert!(!t.studio.shows_notes());
    assert!(t.listen(4_800) > 0.0, "the new sound is heard");
    // The track changes, but the tab stays.
    t.ask("track: c");
    assert_eq!((t.chosen_track(), t.studio.shows_notes()), (2, false));
    t.ask("paste");
    assert!(t.studio.shows_notes());
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    // Not over a song that is playing.
    t.key(Key::Space);
    t.ask("add panel: slide");
    assert!(!t.studio.shows_notes());
}

#[test]
fn a_new_drum_track_is_ready_for_notes_from_the_box() {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.show_panel(SOUND, true);
    t.resize((1000.0, 700.0));
    let drums = ActionId::AddTrack(drum_kit::ID);
    assert!(t.choose_in_box(drums));
    t.key(Key::Enter);
    assert_eq!(t.pitches(1).len(), 1);
    t.studio.show_panel(SOUND, true);
    t.studio.layout(t.size, &mut t.text);
    t.ask("choose all");
    t.ask("copy");
    assert!(t.studio.shows_notes());
    t.ask("zoom in");
    assert!(t.cell(36, 0).w.is_finite());
}

#[test]
fn louder_works_wherever_the_keyboard_is() {
    let mut t = Test::new();
    t.click(60, 0);
    let before = t.velocities();
    t.focus(t.studio.ids.snap);
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Up,
            modifiers: COMMAND,
            repeat,
        });
    }
    assert_eq!(t.velocities()[0], before[0] + 15);
    assert!(t.undo());
    assert_eq!(t.velocities(), before, "a held key is one step");
    // Not while the notes are out of sight.
    t.studio.show_panel(SOUND, true);
    t.studio.layout(t.size, &mut t.text);
    t.press_keys(ActionId::Quieter);
    assert_eq!(t.velocities(), before);
}

#[test]
fn control_held_with_command_runs_nothing() {
    let mut t = Test::new();
    t.click(60, 0);
    for key in ['z', 'k', 'n', 'r'].map(Key::Character) {
        let modifiers = Modifiers {
            control: true,
            ..COMMAND
        };
        t.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }
    assert!(!t.is_open() && !t.is_recording());
    assert_eq!(t.notes().len(), 1);
}

#[test]
fn it_stays_open_and_fits_when_the_window_changes() {
    let mut t = busy(1);
    for expanded in [false, true] {
        t.expand(expanded);
        t.show_box();
        for (w, h) in [(1280.0, 800.0), SMALLEST, (1000.0, 700.0)] {
            t.resize((w, h));
            assert!(t.is_open());
            let area = t.studio.tree.rect(t.studio.ids.finder);
            assert_eq!(area, Rect::new(0.0, 0.0, w, h));
        }
        t.key(Key::Escape);
        t.resize((1280.0, 800.0));
    }
    // The control that had the keyboard may not fit any more.
    t.expand(false);
    t.focus(t.studio.ids.divider);
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.show_box();
    t.resize(SMALLEST);
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
}

#[test]
fn nothing_is_drawn_while_it_is_open_and_nothing_changes() {
    let mut t = Test::new();
    t.show_box();
    assert!(!t.studio.update());
    assert_eq!(t.studio.wake(), Wake::Never);
    // A pointer that stays on one row changes nothing either.
    let point = [500.0, 200.0];
    t.send(Event::PointerMove { point });
    assert!(!t.send(Event::PointerMove { point }));
}

/// Run with `cargo test --release -p fq-app fast_enough -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, which needs a release build"]
fn finding_is_fast_enough() {
    let mut t = busy(1);
    let entries = t.studio.entries();
    let entries: Vec<_> = entries.into_iter().cycle().take(500).collect();
    t.show_box();
    let mut times = Vec::new();
    let words = ["octave up ", "track sound ", "s", "delete the ", "grid "];
    let letters: Vec<_> = words.iter().flat_map(|word| word.chars()).collect();
    for (i, letter) in letters.iter().cycle().take(200).enumerate() {
        if i % letters.len() == 0 {
            t.shortcut('a');
            t.key(Key::Backspace);
        }
        let event = Event::Text(letter.to_string());
        let began = Instant::now();
        t.studio.event(&event, &mut t.text);
        // The studio has just found its own. This finds 500 as well.
        t.studio.show_matches(&entries);
        t.studio.layout(t.size, &mut t.text);
        times.push(began.elapsed().as_secs_f64() * 1_000.0);
        assert!(find("", &entries, &[]).len() == 500);
    }
    times.sort_by(f64::total_cmp);
    let (middle, worst) = (times[times.len() / 2], times[times.len() - 1]);
    println!(
        "{} letters: middle {middle:.3} ms, worst {worst:.3} ms",
        times.len()
    );
    assert!(worst < 8.0, "{worst} ms");
}
