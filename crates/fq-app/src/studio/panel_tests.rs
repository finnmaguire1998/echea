//! The Instruments panel.

use fq_devices::presets::{DEEP_BASSES, KITS, PRESETS};
use fq_model::Track;
use fq_ui::{scroll::ScrollArea, tree::Key};

use super::{
    browser_tests::Sounds,
    file_tests::Folder,
    tests::{Test, drawn},
    *,
};
use crate::{
    instruments::{CLOSE_BELOW, FILES_TAB, INSTRUMENTS_TAB, LEAST_WIDTH, MOST_WIDTH, WIDTH},
    rail::WIDTH as RAIL,
    track_list::FULL,
};

const WIDE: (f32, f32) = (1280.0, 800.0);

impl Test {
    /// A window that is wide enough for the panel.
    pub(super) fn wide() -> Self {
        let mut t = Self::new();
        t.resize(WIDE);
        t
    }

    /// Scrolls the list to the sound first, if it is not in view.
    pub(super) fn sound_at(&mut self, name: &str, from_right: u8) -> [f32; 2] {
        let point = |t: &Self| {
            let instruments = &t.studio.instruments;
            instruments.point(&t.studio.tree, name, from_right)
        };
        let id = self.studio.instruments.sounds_scroll();
        let view = self.studio.tree.rect(id);
        let [_, y] = point(self);
        // The name of a group covers the top of the list, and a row reaches 14 each way.
        if y < view.y + 46.0 || y > view.y + view.h - 14.0 {
            let area = self.studio.tree.get_mut::<ScrollArea>(id).unwrap();
            area.set_scroll(area.scroll() + y - (view.y + view.h / 2.0));
            self.studio.layout(self.size, &mut self.text);
        }
        point(self)
    }

    pub(super) fn click_at(&mut self, point: [f32; 2]) {
        self.drag(point, point);
    }

    /// Clicks a sound's name.
    pub(super) fn pick_sound(&mut self, name: &str) {
        let point = self.sound_at(name, 0);
        self.click_at(point);
    }

    pub(super) fn current(&self) -> &Track {
        let song = self.studio.song();
        song.track(self.studio.tracks.chosen).unwrap()
    }

    pub(super) fn sound_of_chosen(&self) -> String {
        crate::sound_panel::sound_name(self.current())
    }

    fn tracks(&self) -> usize {
        self.studio.song().tracks().count()
    }

    fn listed_names(&self) -> Vec<&str> {
        let shown = self.studio.instruments.shown(&self.studio.tree);
        shown.iter().map(|item| item.name).collect()
    }

    fn has_panel(&self) -> bool {
        self.is_visible(self.studio.instruments.field())
    }

    pub(super) fn search_for(&mut self, typed: &str) {
        self.click_on(self.studio.instruments.field());
        self.type_text(typed);
    }

    /// The middle of the row of the track at this place.
    fn track_point(&self, place: usize) -> [f32; 2] {
        let [name, ..] = self.studio.tracks.list.controls(place);
        self.middle(name)
    }
}

#[test]
fn a_click_gives_the_chosen_track_that_sound_as_one_step() {
    let mut t = Test::wide();
    let before = t.current().clone();
    t.pick_sound("Deep Water");
    assert_eq!(t.current().kind(), Track::SYNTH);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
    assert_eq!(t.tracks(), 1);
    let lit = t.studio.instruments.lit(&t.studio.tree);
    assert_eq!(lit, Some(PRESETS[1].id));
    assert!(t.undo());
    assert_eq!(t.current(), &before);
    assert!(!t.undo());
}

#[test]
fn a_stopped_song_plays_one_note() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    assert!(!t.studio.is_playing());
    assert!(t.hears_a_note(), "one note plays");
}

#[test]
fn a_kit_turns_a_synth_track_into_drums_and_plays_the_kick() {
    let mut t = Test::wide();
    let before = t.current().clone();
    t.pick_sound("Gravel Road");
    assert_eq!(t.current().kind(), fq_model::Track::RACK);
    assert_eq!(t.sound_of_chosen(), "Gravel Road");
    assert!(t.hears_a_note());
    assert!(t.undo());
    assert_eq!(t.current(), &before);
}

#[test]
fn the_lit_sound_keeps_what_was_changed_by_hand() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    let (device, _) = t.current().instrument();
    let control = fq_devices::controls::CUTOFF;
    t.studio.apply(Command::SetControl(
        device,
        fq_model::ControlId(control.0),
        Some(900.0),
    ));
    t.studio.history.end_step();
    let changed = t.current().clone();
    t.pick_sound("Deep Water");
    assert_eq!(t.current(), &changed);
}

#[test]
fn plus_adds_a_track_below_the_others_and_chooses_it() {
    let mut t = Test::wide();
    let first = t.studio.tracks.chosen;
    let point = t.sound_at("Paper Kite", 2);
    t.move_to(point);
    t.click_at(point);
    assert_eq!(t.tracks(), 2);
    assert_ne!(t.studio.tracks.chosen, first);
    assert_eq!(t.studio.chosen_place(), 1);
    assert_eq!(t.sound_of_chosen(), "Paper Kite");
    assert!(t.hears_a_note());
    assert!(t.undo());
    assert_eq!(t.tracks(), 1);
    assert!(!t.undo());
}

#[test]
fn plus_beside_the_lit_sound_adds_and_its_arrow_only_plays() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    let point = t.sound_at("Clear Morning", 1);
    t.click_at(point);
    assert_eq!(t.studio.song(), &before);
    assert!(t.hears_a_note(), "▸ plays the note");
    let point = t.sound_at("Clear Morning", 2);
    t.click_at(point);
    assert_eq!(t.tracks(), 2);
}

#[test]
fn the_arrow_beside_any_sound_plays_it_and_chooses_nothing() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    for name in ["Deep Water", "Gravel Road", "Paper Kite"] {
        let point = t.sound_at(name, 1);
        t.click_at(point);
        assert!(t.hears_a_note(), "{name}");
        assert_eq!(t.studio.song(), &before, "{name}");
        let lit = t.studio.instruments.lit(&t.studio.tree);
        assert_eq!(lit, Some(PRESETS[0].id), "{name}");
    }
    assert!(!t.undo());
}

#[test]
fn a_sound_can_be_tried_while_the_song_plays_and_on_a_muted_track() {
    let mut t = Test::wide();
    let chosen = t.studio.tracks.chosen;
    let mut info = t.current().info().clone();
    info.muted = true;
    t.studio.apply(Command::ChangeTrack(chosen, info));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    for playing in [false, true] {
        if playing {
            t.click_on(t.studio.ids.play);
        }
        let point = t.sound_at("Deep Water", 1);
        t.click_at(point);
        assert!(t.hears_a_note(), "playing: {playing}");
        assert_eq!(t.studio.song(), &before);
    }
}

#[test]
fn the_search_box_is_below_the_title() {
    let t = Test::wide();
    let panel = t.studio.tree.rect(t.studio.instruments.id());
    let field = t.studio.tree.rect(t.studio.instruments.field());
    assert_eq!((field.y - panel.y, field.h), (44.0, 30.0));
}

#[test]
fn a_full_song_takes_no_more_and_says_why() {
    let mut t = Test::wide();
    while t.tracks() < Song::MOST_TRACKS {
        t.studio
            .run(ActionId::AddTrack(Track::SYNTH), false, &mut t.text);
    }
    t.studio.refresh();
    t.resize(WIDE);
    let point = t.sound_at("Deep Water", 2);
    t.move_to(point);
    t.rest();
    assert!(t.help().unwrap().contains(FULL), "{:?}", t.help());
    let before = t.studio.song().clone();
    let point = t.sound_at("Deep Water", 2);
    t.click_at(point);
    assert_eq!(t.studio.song(), &before);
    assert_eq!(t.status(), FULL);
}

#[test]
fn a_drag_onto_a_track_gives_it_the_sound_and_chooses_it() {
    let mut t = Test::wide();
    t.studio
        .run(ActionId::AddTrack(Track::SYNTH), false, &mut t.text);
    t.studio.history.end_step();
    t.resize(WIDE);
    assert_eq!(t.studio.chosen_place(), 1);
    let before = t.studio.song().clone();
    let (from, to) = (t.sound_at("Deep Water", 0), t.track_point(0));
    t.drag(from, to);
    assert_eq!(t.studio.chosen_place(), 0);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
    assert_eq!(t.tracks(), 2);
    assert!(t.undo());
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_drag_below_the_tracks_adds_one() {
    for below_the_song in [false, true] {
        let mut t = Test::wide();
        let from = t.sound_at("Gravel Road", 0);
        let tabs = t.middle(t.studio.ids.tabs);
        let row = t.track_point(0);
        // Under the only row, or on the line of tabs.
        let to = if below_the_song {
            tabs
        } else {
            [row[0], row[1] + 70.0]
        };
        t.drag(from, to);
        assert_eq!(t.tracks(), 2, "{below_the_song}");
        assert_eq!(t.current().kind(), fq_model::Track::RACK);
        assert_eq!(t.sound_of_chosen(), "Gravel Road");
        assert!(t.undo());
        assert_eq!(t.tracks(), 1);
        assert!(!t.undo());
    }
}

#[test]
fn a_drag_elsewhere_or_given_up_does_nothing() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    let from = t.sound_at("Deep Water", 0);
    let elsewhere = t.middle(t.studio.ids.roll);
    t.drag(from, elsewhere);
    assert_eq!(t.studio.song(), &before);
    // Back where it came from.
    t.drag(from, [from[0] + 30.0, from[1]]);
    assert_eq!(t.studio.song(), &before);

    let onto = t.track_point(0);
    t.down(from);
    t.move_to(onto);
    assert!(t.status().contains("Deep Water"), "{}", t.status());
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: onto });
    assert_eq!(t.studio.song(), &before);
    assert!(!t.status().contains("Deep Water"), "{}", t.status());
}

#[test]
fn less_than_four_points_is_a_click() {
    let mut t = Test::wide();
    let from = t.sound_at("Deep Water", 0);
    t.drag(from, [from[0] + 3.0, from[1]]);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
}

#[test]
fn up_and_down_move_to_the_next_sound_and_use_it() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.key(Key::Down);
    assert_eq!(t.sound_of_chosen(), "Loose Wire");
    t.key(Key::Up);
    t.key(Key::Up);
    // The last of the kits, above the first bass.
    assert_eq!(t.sound_of_chosen(), KITS[KITS.len() - 1].name);
    // The whole walk is one step, back to the sound before the first try.
    let first = PRESETS[0].name;
    assert!(t.undo());
    assert_eq!(t.sound_of_chosen(), first);
}

#[test]
fn typing_searches_and_plays_no_note_and_escape_clears() {
    let mut t = Test::wide();
    t.show_keys(true);
    let before = t.studio.song().clone();
    t.search_for("water");
    assert_eq!(t.listed_names(), ["Deep Water"]);
    // A letter that would play a note with the keys showing.
    t.play('a');
    assert!(!t.hears_a_note(), "a letter is text");
    t.lift('a');
    t.key(Key::Escape);
    assert_eq!(
        t.listed_names().len(),
        KITS.len() + PRESETS.len() + DEEP_BASSES.len()
    );
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_second_escape_leaves_the_search_box() {
    let mut t = Test::wide();
    let field = t.studio.instruments.field();
    t.search_for("water");
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(field));
    t.key(Key::Escape);
    assert_ne!(t.focused(), Some(field));
}

#[test]
fn space_plays_after_a_click_on_a_sound() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.key(Key::Space);
    assert!(t.studio.is_playing());
}

#[test]
fn nothing_found_is_said_and_leaves_no_rows() {
    let mut t = Test::wide();
    t.search_for("xyz");
    assert!(t.listed_names().is_empty());
}

#[test]
fn a_sound_can_be_used_while_the_song_plays_and_records() {
    for record in [false, true] {
        let mut t = Test::wide();
        let action = if record {
            ActionId::Record
        } else {
            ActionId::Play
        };
        t.studio.run(action, false, &mut t.text);
        t.studio.refresh();
        t.pick_sound("Deep Water");
        assert!(t.studio.is_playing(), "{record}");
        assert_eq!(t.studio.live.is_recording(), record);
        t.pick_sound("Plain Oak");
        assert_eq!(t.current().kind(), fq_model::Track::RACK);
        // Another instrument ends the recording, as choosing another track does.
        assert!(!t.studio.live.is_recording());
        assert!(t.studio.is_playing());
    }
}

#[test]
fn it_is_open_the_first_time_and_stays_as_it_was_left() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.resize(WIDE);
    assert!(t.has_panel());
    t.click_on(t.studio.rail.button(INSTRUMENTS_TAB));
    assert!(!t.has_panel());
    drop(t);
    let mut t = folder.launch();
    t.resize(WIDE);
    assert!(!t.has_panel());
    t.studio.run(ActionId::Instruments, false, &mut t.text);
    t.resize(WIDE);
    assert!(t.has_panel());
}

impl Test {
    fn panel_width(&self) -> f32 {
        self.studio.tree.rect(self.studio.instruments.id()).w
    }

    /// Drags the panel's right edge this far to the right.
    fn drag_edge(&mut self, by: f32) {
        let from = self.middle(self.studio.instruments.edge());
        self.drag(from, [from[0] + by, from[1]]);
    }
}

#[test]
fn the_arrow_at_the_top_closes_the_panel_and_the_rail_brings_it_back() {
    let mut t = Test::wide();
    t.click_on(t.studio.instruments.close());
    assert!(!t.has_panel());
    assert!(!t.is_visible(t.studio.instruments.edge()));
    t.click_on(t.studio.rail.button(INSTRUMENTS_TAB));
    assert!(t.has_panel());
    assert!(t.is_visible(t.studio.instruments.edge()));
}

#[test]
fn the_rail_stays_and_its_lit_button_closes_the_panel() {
    let mut t = Test::wide();
    let rail = |t: &Test, tab| t.studio.rail.button(tab);
    for tab in [INSTRUMENTS_TAB, FILES_TAB] {
        t.click_on(rail(&t, tab));
        if !t.has_panel() {
            t.click_on(rail(&t, tab));
        }
        assert_eq!(t.studio.instruments.tab(&t.studio.tree), tab);
        t.click_on(rail(&t, tab));
        assert!(!t.has_panel(), "{tab}");
        assert!(t.is_visible(rail(&t, INSTRUMENTS_TAB)));
        assert!(t.is_visible(rail(&t, FILES_TAB)));
    }
}

#[test]
fn the_other_button_of_the_rail_changes_what_the_panel_shows() {
    let mut t = Test::wide();
    let width = t.panel_width();
    t.click_on(t.studio.rail.button(FILES_TAB));
    assert!(t.has_panel());
    assert_eq!(t.studio.instruments.tab(&t.studio.tree), FILES_TAB);
    assert_eq!(t.panel_width(), width);
    t.click_on(t.studio.rail.button(INSTRUMENTS_TAB));
    assert!(t.has_panel());
    assert_eq!(t.studio.instruments.tab(&t.studio.tree), INSTRUMENTS_TAB);
}

#[test]
fn a_drag_far_to_the_left_closes_the_panel_and_it_opens_at_its_first_width() {
    let mut t = Test::wide();
    t.drag_edge(60.0);
    t.drag_edge(-WIDTH - 60.0 + CLOSE_BELOW - 1.0);
    assert!(!t.has_panel());
    t.click_on(t.studio.rail.button(INSTRUMENTS_TAB));
    assert_eq!(t.panel_width(), WIDTH);
    // The drag is over: passing over the edge moves nothing.
    let edge = t.middle(t.studio.instruments.edge());
    t.move_to(edge);
    t.move_to([edge[0] + 50.0, edge[1]]);
    assert_eq!(t.panel_width(), WIDTH);
}

#[test]
fn the_edge_drags_the_panel_wider_and_thinner_within_limits() {
    let mut t = Test::wide();
    assert_eq!(t.panel_width(), WIDTH);
    for (by, width) in [
        (60.0, WIDTH + 60.0),
        (-100.0, WIDTH - 40.0),
        (-30.0, LEAST_WIDTH),
        (900.0, MOST_WIDTH),
    ] {
        t.drag_edge(by);
        assert_eq!(t.panel_width(), width, "{by}");
        assert_eq!(t.studio.tree.rect(t.studio.ids.song).x, RAIL + width);
    }
    // Its rows go with it.
    let point = t.sound_at("Deep Water", 1);
    let right = RAIL + MOST_WIDTH;
    assert!(point[0] > right - 60.0 && point[0] < right);
    t.click_at(point);
    assert!(t.hears_a_note());
    assert!(!t.undo(), "the width is no part of the song");
}

#[test]
fn the_edge_moves_with_the_keys() {
    let mut t = Test::wide();
    t.focus(t.studio.instruments.edge());
    for (key, width) in [
        (Key::Right, WIDTH + 10.0),
        (Key::Left, WIDTH),
        (Key::Home, LEAST_WIDTH),
        (Key::Left, LEAST_WIDTH),
        (Key::End, MOST_WIDTH),
    ] {
        t.key(key);
        assert_eq!(t.panel_width(), width, "{key:?}");
    }
}

#[test]
fn a_smaller_window_keeps_room_beside_a_wide_panel() {
    let mut t = Test::wide();
    t.drag_edge(900.0);
    t.resize((960.0, 500.0));
    assert_eq!(t.panel_width(), 960.0 - RAIL - 640.0);
    // The chosen width comes back with the room for it.
    t.resize(WIDE);
    assert_eq!(t.panel_width(), MOST_WIDTH);
}

#[test]
fn the_width_is_as_it_was_left() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.resize(WIDE);
    t.drag_edge(50.0);
    drop(t);
    let mut t = folder.launch();
    t.resize(WIDE);
    assert_eq!(t.panel_width(), WIDTH + 50.0);
}

#[test]
fn a_narrow_window_has_neither_panel_nor_button() {
    let mut t = Test::new();
    for (width, shown) in [(640.0, false), (959.0, false), (960.0, true)] {
        t.resize((width, 500.0));
        assert_eq!(t.has_panel(), shown, "{width}");
        assert_eq!(
            t.is_visible(t.studio.rail.button(INSTRUMENTS_TAB)),
            shown,
            "{width}"
        );
        let refused = t.studio.refusal(ActionId::Instruments);
        assert_eq!(refused.is_none(), shown);
    }
}

#[test]
fn everything_beside_the_panel_uses_the_rest_of_the_window() {
    let mut t = Test::wide();
    for id in [t.studio.ids.song, t.studio.ids.divider, t.studio.ids.notes] {
        let area = t.studio.tree.rect(id);
        let left = RAIL + WIDTH;
        assert_eq!((area.x, area.w), (left, WIDE.0 - left));
    }
    t.click_on(t.studio.rail.button(INSTRUMENTS_TAB));
    assert_eq!(t.studio.tree.rect(t.studio.ids.song).x, RAIL);
}

#[test]
fn nothing_is_cut_off_with_a_long_track_name() {
    let mut t = Test::wide();
    let id = t.studio.tracks.chosen;
    let mut info = t.current().info().clone();
    info.name = "A very long name for a track ".repeat(4);
    t.studio.apply(Command::ChangeTrack(id, info));
    for size in [(640.0, 420.0), (959.0, 500.0), (960.0, 500.0), WIDE] {
        for _ in 0..2 {
            t.studio.run(ActionId::Instruments, false, &mut t.text);
            t.resize(size);
            let tree = &t.studio.tree;
            let shown = tree.children(tree.root()).iter().copied();
            let panel = |id| id == t.studio.instruments.id() && t.has_panel();
            let shown = shown.filter(|id| t.is_visible(*id) || panel(*id));
            let shown: Vec<_> = shown.map(|id| tree.rect(id)).collect();
            for (i, a) in shown.iter().enumerate() {
                assert!(a.x >= 0.0 && a.x + a.w <= size.0, "{a:?} {size:?}");
                assert!(a.y + a.h <= size.1, "{a:?} {size:?}");
                for b in &shown[i + 1..] {
                    let apart = a.x + a.w <= b.x
                        || b.x + b.w <= a.x
                        || a.y + a.h <= b.y
                        || b.y + b.h <= a.y;
                    assert!(apart, "{a:?} and {b:?} {size:?}");
                }
            }
        }
    }
}

impl Test {
    /// Clicks the row with a group's name, wherever it is now.
    /// Scrolls the list to the group's name first, if it is not in view.
    fn click_group(&mut self, group: &str) {
        let point = |t: &Self| t.studio.instruments.group_point(&t.studio.tree, group);
        let id = self.studio.instruments.sounds_scroll();
        let view = self.studio.tree.rect(id);
        let [_, y] = point(self);
        if y < view.y || y > view.y + view.h - 14.0 {
            let area = self.studio.tree.get::<ScrollArea>(id).unwrap();
            self.scroll_sounds(area.scroll() + y - (view.y + view.h / 2.0));
        }
        self.click_at(point(self));
    }

    /// The sounds that are in a group that is open.
    fn open_names(&self) -> Vec<&str> {
        self.studio.instruments.open_names(&self.studio.tree)
    }

    fn folded(&self, group: &str) -> bool {
        let open = self.open_names();
        let shown = self.studio.instruments.shown(&self.studio.tree);
        let mut names = shown.iter().filter(|item| item.category.name() == group);
        names.all(|item| !open.contains(&item.name))
    }

    /// The group whose name stays at the top of the list.
    fn stuck(&self) -> Option<&str> {
        self.studio.instruments.stuck(&self.studio.tree)
    }

    fn scroll_sounds(&mut self, to: f32) {
        let id = self.studio.instruments.sounds_scroll();
        let area = self.studio.tree.get_mut::<ScrollArea>(id).unwrap();
        area.set_scroll(to);
        self.studio.layout(self.size, &mut self.text);
    }

    /// The name of the track beside the panel's title.
    fn title_track(&self) -> Option<String> {
        self.studio.instruments.title_track(&self.studio.tree)
    }

    fn other_button(&self) -> Option<String> {
        let id = self.studio.instruments.other_tab();
        let shows = self.is_visible(id);
        shows.then(|| self.studio.instruments.other_text(&self.studio.tree))
    }
}

#[test]
fn a_click_on_a_group_folds_it_and_another_opens_it() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    assert!(!t.folded("Bass"));
    t.click_group("Bass");
    assert!(t.folded("Bass"));
    assert!(!t.folded("Keys"));
    assert_eq!(t.studio.song(), &before);
    assert!(!t.hears_a_note());
    t.click_group("Bass");
    assert!(!t.folded("Bass"));
}

#[test]
fn left_folds_the_group_of_the_keyboard_and_right_opens_it() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    t.key(Key::Left);
    assert!(t.folded("Bass"));
    assert_eq!(t.sound_of_chosen(), "Deep Water");
    t.key(Key::Right);
    assert!(!t.folded("Bass"));
    t.key(Key::Left);
    t.key(Key::Down);
    assert_eq!(t.sound_of_chosen(), "Clear Morning");
}

#[test]
fn up_and_down_skip_folded_groups() {
    let mut t = Test::wide();
    // The last bass, with Keys and Organ between it and the first lead.
    t.click_group("Keys");
    t.click_group("Organ");
    t.pick_sound("Broken Speaker");
    t.key(Key::Down);
    assert_eq!(t.sound_of_chosen(), "Paper Kite");
    t.key(Key::Up);
    assert_eq!(t.sound_of_chosen(), "Broken Speaker");
}

#[test]
fn a_search_opens_folded_groups_until_the_words_are_gone() {
    let mut t = Test::wide();
    t.click_group("Bass");
    t.search_for("water");
    assert_eq!(t.open_names(), ["Deep Water"]);
    t.key(Key::Escape);
    assert!(t.folded("Bass"));
}

#[test]
fn folded_groups_stay_folded_after_closing() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.resize(WIDE);
    assert!(!t.folded("Bass") && !t.folded("Pad"), "open at first");
    t.click_group("Bass");
    t.click_group("Pad");
    drop(t);
    let mut t = folder.launch();
    t.resize(WIDE);
    assert!(t.folded("Bass") && t.folded("Pad") && !t.folded("Keys"));
}

const SHORT: (f32, f32) = (1280.0, 500.0);

#[test]
fn the_name_of_the_group_stays_at_the_top_while_scrolling() {
    let mut t = Test::wide();
    t.resize(SHORT);
    // Drums has sixteen sounds, so Bass starts 480 down the list.
    for (scroll, group) in [
        (0.0, None),
        (100.0, Some("Drums")),
        (464.0, Some("Drums")),
        (524.0, Some("Bass")),
    ] {
        t.scroll_sounds(scroll);
        assert_eq!(t.stuck(), group, "{scroll}");
    }
}

#[test]
fn the_next_group_pushes_the_name_at_the_top_away() {
    let mut t = Test::wide();
    t.resize(SHORT);
    let view = t.studio.tree.rect(t.studio.instruments.sounds_scroll());
    let at = |t: &Test| t.studio.instruments.group_point(&t.studio.tree, "Drums")[1];
    t.scroll_sounds(100.0);
    let held = at(&t);
    assert!(held > view.y && held < view.y + 32.0);
    t.scroll_sounds(464.0);
    assert!(at(&t) < held, "Bass is 16 below the top");
}

#[test]
fn a_click_on_the_name_at_the_top_folds_and_chooses_nothing_under_it() {
    let mut t = Test::wide();
    t.resize(SHORT);
    t.scroll_sounds(100.0);
    let before = t.studio.song().clone();
    t.click_group("Drums");
    assert!(t.folded("Drums"));
    assert_eq!(t.studio.song(), &before);
    assert!(!t.hears_a_note());
}

#[test]
fn up_brings_a_sound_into_view_below_the_name_at_the_top() {
    let mut t = Test::wide();
    t.resize(SHORT);
    t.pick_sound("Loose Wire");
    t.scroll_sounds(360.0);
    t.key(Key::Up);
    assert_eq!(t.sound_of_chosen(), "Deep Water");
    let view = t.studio.tree.rect(t.studio.instruments.sounds_scroll());
    let [_, y] = t.sound_at("Deep Water", 0);
    assert!(y - 14.0 >= view.y + 32.0, "{y} under {view:?}");
}

#[test]
fn the_title_row_has_the_name_of_the_chosen_track() {
    let mut t = Test::wide();
    let chosen = t.studio.tracks.chosen;
    let first = t.current().info().name.clone();
    assert_eq!(t.title_track(), Some(first.clone()));
    let mut info = t.current().info().clone();
    info.name = "Low end".into();
    t.studio.apply(Command::ChangeTrack(chosen, info.clone()));
    t.studio.history.end_step();
    t.resize(WIDE);
    assert_eq!(t.title_track(), Some("Low end".into()));
    let point = t.sound_at("Paper Kite", 2);
    t.click_at(point);
    assert_eq!(t.title_track(), Some(t.current().info().name.clone()));
    info.name = "A very long name for a track ".repeat(3).trim().into();
    t.studio
        .apply(Command::ChangeTrack(t.studio.tracks.chosen, info));
    t.studio.history.end_step();
    t.resize(WIDE);
    let shown = t.title_track().unwrap();
    assert!(shown.ends_with('…'), "{shown}");
    // At its thinnest, the panel still has 40 points for it.
    t.drag_edge(-WIDTH);
    t.drag_edge(LEAST_WIDTH - t.panel_width());
    if !t.has_panel() {
        t.click_on(t.studio.rail.button(INSTRUMENTS_TAB));
        t.drag_edge(LEAST_WIDTH - t.panel_width());
    }
    assert_eq!(t.panel_width(), LEAST_WIDTH);
    let thinnest = t.title_track().unwrap();
    assert!(
        thinnest.ends_with('…') && thinnest.len() < shown.len(),
        "{thinnest}"
    );
}

#[test]
fn what_is_only_in_the_other_tab_is_a_button_away() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.click_tab(INSTRUMENTS_TAB);
    assert_eq!(t.other_button(), None);
    t.search_files("loop");
    assert_eq!(t.other_button(), Some("1 in Files".into()));
    t.click_on(t.studio.instruments.other_tab());
    assert_eq!(t.studio.instruments.tab(&t.studio.tree), FILES_TAB);
    assert_eq!(t.studio.instruments.typed(&t.studio.tree), "loop");
    assert_eq!(t.other_button(), None);
    t.search_files("water");
    assert_eq!(t.other_button(), Some("1 in Instruments".into()));
    t.click_on(t.studio.instruments.other_tab());
    assert_eq!(t.listed_names(), ["Deep Water"]);
    t.search_files("xyz");
    assert_eq!(t.other_button(), None);
}

#[test]
fn no_words_run_into_each_other_at_any_width() {
    for width in [LEAST_WIDTH, WIDTH, MOST_WIDTH] {
        let mut t = Test::wide();
        t.studio.shell().set_instruments_width(width);
        t.resize(WIDE);
        assert_eq!(t.panel_width(), width);
        let words = t.studio.instruments.row_words(&t.studio.tree);
        assert_eq!(words.len(), t.listed_names().len());
        let list = t.studio.tree.rect(t.studio.instruments.list());
        for (name, about) in words {
            if let Some(about) = about {
                assert!(about.x - (name.x + name.w) >= 10.0, "{width}");
                assert!(about.x + about.w <= list.x + list.w + 16.0, "{width}");
            }
        }
    }
}

#[test]
fn a_folded_group_and_the_title_have_the_tracks_colour() {
    let mut t = Test::wide();
    t.pick_sound("Deep Water");
    let marks = |t: &Test| {
        let info = t.current().info();
        let panel = t.studio.tree.rect(t.studio.instruments.id());
        let mut marks = drawn(t, t.studio.theme().track(info.color));
        marks.retain(|mark| panel.intersect(*mark) == *mark);
        marks
            .iter()
            .map(|mark| (mark.w, mark.h))
            .collect::<Vec<_>>()
    };
    assert_eq!(marks(&t), [(3.0, 12.0), (2.0, 14.0)]);
    t.click_group("Bass");
    assert_eq!(marks(&t), [(3.0, 12.0), (2.0, 14.0)], "on the group's row");
    t.click_group("Keys");
    assert_eq!(marks(&t).len(), 2, "only the group with the sound");
    let chosen = t.studio.tracks.chosen;
    let mut info = t.current().info().clone();
    info.color += 1;
    t.studio.apply(Command::ChangeTrack(chosen, info));
    t.studio.history.end_step();
    t.resize(WIDE);
    assert_eq!(marks(&t).len(), 2, "in the new colour");
}

#[test]
fn nothing_is_drawn_again_after_the_list_has_scrolled() {
    let mut t = Test::wide();
    t.resize(SHORT);
    t.scroll_sounds(300.0);
    t.studio.update();
    for _ in 0..5 {
        assert!(!t.studio.update());
    }
}

#[test]
fn a_deep_bass_has_six_dials_and_its_own_sounds() {
    let mut t = Test::wide();
    t.pick_sound("Iron Hammer");
    assert_eq!(t.sound_of_chosen(), "Iron Hammer");
    let (_, track) = t.studio.song().tracks().next().unwrap();
    assert_eq!(track.kind(), fq_devices::deep_bass::ID);
    let controls = t.studio.sound_panel.controls();
    let names: Vec<_> = controls.map(|(_, control)| control.name.as_ref()).collect();
    assert_eq!(names, ["Hit", "Length", "Slide", "Drive", "Tone", "Level"]);
}
