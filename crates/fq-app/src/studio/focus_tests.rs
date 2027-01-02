//! Shows only some tracks as a person would.

use fq_model::TrackId;
use fq_ui::{accesskit, look, tree::Modifiers, tree::Widget};

use super::{context_tests::names, tests::Test, *};

impl Test {
    fn run_focus(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// The places of the tracks that show in the list.
    fn in_list(&self) -> Vec<usize> {
        let hidden = self.studio.tracks.focus.hidden();
        let tracks = self.studio.song().tracks().enumerate();
        let shown = tracks.filter(|(_, (id, _))| !hidden.contains(id));
        shown.map(|(place, _)| place).collect()
    }

    fn track_name(&self, place: usize) -> WidgetId {
        self.studio.tracks.list.controls(place)[0]
    }

    fn press_name(&mut self, place: usize, modifiers: Modifiers) {
        let id = self.track_name(place);
        self.reach(id);
        let rect = self.studio.tree.rect(id);
        let point = [rect.x + 60.0, rect.y + rect.h / 2.0];
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers,
        });
        self.send(Event::PointerUp { point });
    }

    fn right_click_name(&mut self, place: usize) {
        self.reach(self.track_name(place));
        let rect = self.studio.tree.rect(self.track_name(place));
        self.send(Event::SecondaryDown {
            point: [rect.x + 60.0, rect.y + rect.h / 2.0],
            modifiers: Modifiers::default(),
        });
    }

    fn press_with(&mut self, key: Key, modifiers: Modifiers) {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }

    fn type_letters(&mut self, text: &str) {
        for letter in text.chars() {
            self.send(Event::Text(letter.to_string()));
        }
    }

    fn call_track(&mut self, place: usize, name: &str) {
        self.studio
            .change_info(place, |info| info.name = name.to_owned());
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Scrolls the list to its top, where its first three rows can be pressed.
    fn scroll_up(&mut self) {
        let list = self.studio.tree.rect(self.studio.tracks.list.id());
        let point = [list.x + 100.0, list.y + 60.0];
        let delta = [0.0, -1000.0];
        self.send(Event::Scroll { point, delta });
        self.studio.layout(self.size, &mut self.text);
    }

    /// Four tracks, with names to search for.
    fn four() -> Self {
        let mut t = Test::new();
        t.resize((1280.0, 800.0));
        for _ in 0..3 {
            t.add_track();
        }
        for (place, name) in ["Kick", "Bass", "Sub bass", "Lead"].iter().enumerate() {
            t.call_track(place, name);
        }
        t
    }
}

const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};

const COMMAND: Modifiers = Modifiers {
    shift: false,
    command: true,
    word: false,
    control: false,
};

#[test]
fn the_picked_tracks_alone_are_shown_by_mouse_and_escape_brings_the_rest_back() {
    let mut t = Test::four();
    let before = t.studio.song().clone();
    t.scroll_up();
    t.press_name(0, Modifiers::default());
    t.press_name(2, COMMAND);
    t.right_click_name(0);
    t.choose_context("Show only these tracks");
    assert_eq!(t.in_list(), [0, 2]);
    assert_eq!(*t.studio.song(), before);
    t.press_name(2, Modifiers::default());
    t.key(Key::Escape);
    assert_eq!(t.in_list(), [0, 1, 2, 3]);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn tracks_are_picked_by_keyboard_and_the_rows_step_past_those_left_out() {
    let mut t = Test::four();
    t.scroll_up();
    t.press_name(0, Modifiers::default());
    t.press_with(Key::Down, SHIFT);
    t.press_with(Key::Down, SHIFT);
    t.press_with(Key::Up, SHIFT);
    t.run_focus(ActionId::ShowOnlyChosen);
    assert_eq!(t.in_list(), [0, 1]);
    assert_eq!(t.status(), "Showing 2 tracks.");
    t.press_name(0, Modifiers::default());
    t.key(Key::Down);
    assert_eq!(t.chosen_track(), 1);
    t.key(Key::Down);
    assert_eq!(t.chosen_track(), 1);
    t.run_focus(ActionId::ShowAllTracks);
    assert_eq!(t.in_list(), [0, 1, 2, 3]);
}

#[test]
fn hiding_adds_no_step_to_undo() {
    let mut t = Test::four();
    let before = t.studio.song().clone();
    t.run_focus(ActionId::ShowOnlyChosen);
    assert_eq!(t.in_list(), [3]);
    t.undo();
    assert_ne!(*t.studio.song(), before, "undo took back the last rename");
}

#[test]
fn letters_typed_show_the_names_that_have_them_and_enter_keeps_that() {
    let mut t = Test::four();
    t.run_focus(ActionId::ShowByName);
    t.type_letters("BASS");
    assert_eq!(t.in_list(), [1, 2]);
    t.key(Key::Enter);
    assert_eq!(t.in_list(), [1, 2]);
    assert!(!t.studio.tracks.focus.is_searching());
    // Escape in the field brings them all back.
    t.run_focus(ActionId::ShowByName);
    t.type_letters("lead");
    assert_eq!(t.in_list(), [3]);
    t.key(Key::Escape);
    assert_eq!(t.in_list(), [0, 1, 2, 3]);
}

#[test]
fn a_name_that_no_track_has_shows_none_until_the_field_is_left() {
    let mut t = Test::four();
    t.run_focus(ActionId::ShowByName);
    t.type_letters("zzz");
    assert!(t.in_list().is_empty());
    t.key(Key::Enter);
    assert_eq!(t.in_list(), [0, 1, 2, 3]);
}

#[test]
fn the_button_says_how_many_are_hidden_and_shows_them_all() {
    let mut t = Test::four();
    let back = t.studio.tracks.list.back();
    assert!(!t.studio.tree.is_shown(back));
    t.run_focus(ActionId::ShowOnlyChosen);
    let mut node = accesskit::Node::default();
    t.studio.tree.get::<Button>(back).unwrap().access(&mut node);
    assert_eq!(node.label(), Some("Show all (3 hidden)"));
    t.click_on(back);
    assert_eq!(t.in_list(), [0, 1, 2, 3]);
    assert!(!t.studio.tree.is_shown(back));
}

#[test]
fn only_the_tracks_with_a_part_at_the_cursor_are_shown() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.click(60, 0);
    t.add_track();
    // The new track's first clip is taken out again.
    let clips: Vec<_> = t.studio.song().tracks().nth(1).unwrap().1.clips().collect();
    let clips: Vec<_> = clips.into_iter().map(|(id, _)| id).collect();
    t.studio.remove_clips(&clips);
    t.studio.refresh();
    t.run_focus(ActionId::ShowOnlyPlaying);
    assert_eq!(t.in_list(), [0]);
    assert_eq!(t.chosen_track(), 0);
    t.right_click_name(0);
    assert!(names(&t).contains(&"Show all tracks".to_owned()));
}

#[test]
fn a_new_track_shows_while_others_are_hidden() {
    let mut t = Test::four();
    t.run_focus(ActionId::ShowOnlyChosen);
    t.add_track();
    assert_eq!(t.in_list(), [3, 4]);
}

#[test]
fn hidden_rows_take_no_height_in_the_timeline_and_are_heard_as_before() {
    let mut t = Test::four();
    t.press_name(3, Modifiers::default());
    let heard: Vec<TrackId> = t.ids();
    t.run_focus(ActionId::ShowOnlyChosen);
    let timeline = t.studio.tracks.list.timeline();
    assert_eq!(timeline.span(0).1, 0.0);
    assert_eq!(timeline.place_at(1.0), 3);
    assert_eq!(timeline.span(3).0, 0.0);
    drop(timeline);
    assert_eq!(t.ids(), heard);
    assert!(
        t.studio
            .song()
            .tracks()
            .all(|(_, track)| !track.info().muted)
    );
}

#[test]
fn another_song_shows_every_track() {
    let mut t = Test::four();
    t.run_focus(ActionId::ShowOnlyChosen);
    assert!(t.studio.replace_song(Some(Song::default()), &mut t.text));
    assert!(!t.studio.tracks.focus.is_hiding());
}

#[test]
fn nothing_is_cut_off_at_the_smallest_size() {
    let mut t = Test::four();
    t.resize((640.0, 420.0));
    t.run_focus(ActionId::ShowOnlyChosen);
    let list = &t.studio.tracks.list;
    assert!(!list.is_shown(&t.studio.tree), "there is only a strip");
    let button = t.studio.tree.rect(list.back());
    let song = t.studio.tree.rect(list.id());
    assert!(t.studio.tree.is_shown(list.back()));
    assert!(button.x + button.w <= song.x + song.w && button.h <= song.h);
    // The longest that it can say fits on the button.
    let text = t
        .text
        .layout("Show all (15 hidden)", look::STRONG_TEXT, None);
    assert!(
        text.width() + 2.0 * look::PADDING <= button.w,
        "{}",
        text.width()
    );
    // The field for a name fits as well.
    t.run_focus(ActionId::ShowByName);
    let field = t.studio.tree.rect(t.studio.tracks.list.search_field());
    assert!(field.w > 100.0 && field.x + field.w <= song.x + song.w);
}
