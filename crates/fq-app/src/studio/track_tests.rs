//! Uses the list of tracks as a person would.

use fq_model::{Clip, ClipId, ClipTimes, Note, NoteId, Track, TrackId, TrackInfo};
use fq_time::TICKS_PER_SIXTEENTH;
use fq_ui::tree::Modifiers;

use super::{
    file_tests::{Folder, two_bars},
    tests::{Test, draw_at, drawn},
    *,
};
use crate::track_list::{Choice, FULL, INSTRUMENTS};

const SOUND: usize = NOTES + 1;
const CHOICES: [Choice; 8] = [
    Choice::Rename,
    Choice::Duplicate,
    Choice::DuplicateEmpty,
    Choice::Lock,
    Choice::Up,
    Choice::Down,
    Choice::Delete,
    Choice::PlayedBy,
];

impl Test {
    /// The name, mute, volume, menu and block of a track.
    pub fn row(&self, place: usize) -> [WidgetId; 5] {
        self.studio.tracks.list.controls(place)
    }

    pub fn infos(&self) -> Vec<TrackInfo> {
        let tracks = self.studio.song().tracks();
        tracks.map(|(_, track)| track.info().clone()).collect()
    }

    pub fn names(&self) -> Vec<String> {
        self.infos().into_iter().map(|info| info.name).collect()
    }

    pub fn ids(&self) -> Vec<TrackId> {
        self.studio.song().tracks().map(|(id, _)| id).collect()
    }

    /// The place of the chosen track.
    pub fn chosen_track(&self) -> usize {
        let chosen = self.studio.tracks.chosen;
        let ids = self.ids();
        ids.iter()
            .position(|id| *id == chosen)
            .expect("it is in the song")
    }

    /// The pitches in a track.
    pub fn pitches(&self, place: usize) -> Vec<u8> {
        let (_, track) = self.studio.song().tracks().nth(place).unwrap();
        let notes = track.clips().flat_map(|(_, clip)| clip.notes());
        notes.map(|(_, note)| note.pitch).collect()
    }

    pub fn add_track(&mut self) {
        self.add_with(0);
    }

    /// Adds a track with this item of the menu, using the mouse.
    pub fn add_with(&mut self, item: usize) {
        let add = self.studio.tracks.list.add();
        self.click_on(add);
        let (owner, popup) = self.studio.tree.popup().expect("the menu is open");
        assert_eq!(owner, add);
        let row = (popup.h - 8.0) / (INSTRUMENTS.len() + 2) as f32;
        let point = [popup.x + 30.0, popup.y + 4.0 + (item as f32 + 0.5) * row];
        self.drag(point, point);
    }

    fn double_click(&mut self, id: WidgetId) {
        let point = self.middle(id);
        for clicks in [1, 2] {
            self.send(Event::PointerDown {
                point,
                clicks,
                modifiers: Modifiers::default(),
            });
            self.send(Event::PointerUp { point });
        }
    }

    /// Chooses from a track's menu with the mouse.
    pub fn use_menu(&mut self, place: usize, choice: Choice) {
        let [_, _, _, menu, _] = self.row(place);
        self.click_on(menu);
        let index = CHOICES.iter().position(|other| *other == choice).unwrap();
        let (owner, popup) = self.studio.tree.popup().expect("the menu is open");
        assert_eq!(owner, menu);
        let row = (popup.h - 8.0) / CHOICES.len() as f32;
        let point = [popup.x + 30.0, popup.y + 4.0 + (index as f32 + 0.5) * row];
        self.drag(point, point);
    }

    /// Chooses from the menu that has the keyboard. `down` counts only what can be used.
    fn use_menu_by_key(&mut self, down: usize) {
        self.key(Key::Enter);
        for _ in 0..down {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }

    fn command_a(&mut self) {
        self.shortcut('a');
    }

    fn shows_field(&self) -> bool {
        self.focused() == Some(self.studio.tracks.list.field())
    }

    pub fn shown_panel(&mut self) -> usize {
        if self.studio.shows_notes() {
            NOTES
        } else {
            SOUND
        }
    }

    /// Three tracks called A, B and C, each with a note of its own, and B chosen.
    pub fn with_three() -> Self {
        let mut t = Self::new();
        t.rename(0, "A");
        t.click(60, 0);
        t.add_track();
        t.rename(1, "B");
        t.click(62, 0);
        t.add_track();
        t.rename(2, "C");
        t.click(64, 0);
        t.click_clip(1);
        assert_eq!(t.names(), ["A", "B", "C"]);
        assert_eq!(t.chosen_track(), 1);
        t
    }

    fn rename(&mut self, place: usize, name: &str) {
        self.double_click(self.row(place)[0]);
        assert!(self.shows_field());
        self.type_text(name);
        self.key(Key::Enter);
    }
}

#[test]
fn a_new_track_is_chosen_and_ready_to_write_in() {
    let mut t = Test::new();
    t.click(60, 0);
    t.show_sound_tab();
    t.add_track();
    assert_eq!((t.ids().len(), t.chosen_track()), (2, 1));
    assert_eq!(t.shown_panel(), NOTES);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    assert_eq!(t.on_screen(), [], "its grid is empty");
    let infos = t.infos();
    assert_ne!(infos[0].name, infos[1].name);
    assert_ne!(infos[0].color, infos[1].color);
    // Enter adds a note where the keyboard is.
    t.key(Key::Enter);
    assert_eq!((t.pitches(0).len(), t.pitches(1).len()), (1, 1));
    t.undo();
    assert!(t.undo(), "adding is one step");
    assert_eq!((t.ids().len(), t.chosen_track()), (1, 0));
    assert_eq!(t.pitches(0), [60]);
    assert!(t.redo());
    assert_eq!((t.ids().len(), t.chosen_track()), (2, 1));
}

#[test]
fn notes_go_in_the_chosen_track() {
    let mut t = Test::with_three();
    t.click(70, 4);
    assert_eq!(
        [0, 1, 2].map(|i| t.pitches(i)),
        [vec![60], vec![62, 70], vec![64]]
    );
    assert_eq!(t.on_screen().len(), 2);
    t.click_clip(0);
    assert_eq!(t.on_screen().len(), 1);
    assert_eq!(t.pitches(1), [62, 70], "each keeps its own");
}

#[test]
fn a_block_shows_notes_and_a_name_shows_the_sound() {
    let mut t = Test::with_three();
    let roll = t.studio.ids.roll;
    let [name, .., block] = t.row(2);
    t.click_on(name);
    assert_eq!((t.chosen_track(), t.shown_panel()), (2, SOUND));
    assert_eq!(t.focused(), Some(name));
    t.click_clip(2);
    assert_eq!((t.chosen_track(), t.shown_panel()), (2, NOTES));
    assert_eq!(t.focused(), Some(block));
    t.key(Key::Enter);
    assert_eq!(t.focused(), Some(roll));
    assert_eq!(t.pitches(2), [64], "the same key does not add a note");
    // A track without notes has more use for the grid.
    t.expand(false);
    t.add_track();
    t.show_sound_tab();
    t.click_on(t.row(3)[0]);
    assert_eq!((t.chosen_track(), t.shown_panel()), (3, NOTES));
}

#[test]
fn choosing_is_not_an_edit() {
    let mut t = Test::with_three();
    let song = t.studio.song().clone();
    t.click_clip(0);
    assert_eq!(*t.studio.song(), song);
    // What is undone is the note in C, which is shown.
    assert!(t.undo());
    assert_eq!((t.pitches(2), t.chosen_track()), (vec![], 2));
}

#[test]
fn a_name_changes_by_mouse_and_by_keyboard() {
    let mut t = Test::new();
    let old = t.names();
    let [name, .., block] = t.row(0);
    // Enter, then type over it.
    t.focus(name);
    t.key(Key::Enter);
    assert!(t.shows_field());
    t.type_text("  Bass ");
    assert_eq!(t.names(), old, "not until it is finished");
    t.key(Key::Enter);
    assert_eq!(t.names(), ["Bass"]);
    assert_eq!(t.focused(), Some(name));
    assert!(t.undo());
    assert_eq!(t.names(), old);
    assert!(!t.undo(), "it was one step");
    t.redo();
    // Escape keeps the old name.
    t.double_click(name);
    t.key(Key::Space);
    assert!(!t.studio.is_playing(), "Space is typed");
    t.type_text("Lead");
    t.key(Key::Escape);
    assert_eq!((t.names()[0].as_str(), t.focused()), ("Bass", Some(name)));
    // So does an empty one.
    t.double_click(name);
    t.command_a();
    t.type_text(" ");
    t.key(Key::Enter);
    assert_eq!(t.names(), ["Bass"]);
    // A click elsewhere keeps what was typed.
    t.double_click(name);
    t.type_text("Lead");
    t.click_on(block);
    assert_eq!((t.names()[0].as_str(), t.focused()), ("Lead", Some(block)));
    // So does Tab.
    t.focus(name);
    t.key(Key::Enter);
    t.type_text("Tab");
    t.key(Key::Tab);
    assert_eq!(t.names(), ["Tab"]);
    assert!(!t.shows_field());
}

#[test]
fn undo_while_typing_a_name_only_stops_the_typing() {
    let mut t = Test::new();
    t.click(60, 0);
    let old = t.names();
    t.double_click(t.row(0)[0]);
    t.type_text("Bass");
    t.undo();
    assert_eq!((t.names(), t.pitches(0)), (old, vec![60]));
    assert!(!t.shows_field());
}

#[test]
fn shortcuts_for_notes_leave_a_name_alone() {
    let mut t = Test::new();
    t.click(60, 0);
    t.command_a();
    t.double_click(t.row(0)[0]);
    for letter in ['a', 'c', 'x', 'v', 'd'] {
        t.shortcut(letter);
    }
    t.type_text("k");
    t.key(Key::Space);
    assert_eq!(t.pitches(0), [60]);
    assert!(!t.studio.is_playing(), "space is part of the name");
}

#[test]
fn a_long_name_is_cut() {
    let mut t = Test::new();
    t.rename(0, &"é".repeat(150));
    assert_eq!(t.names()[0].chars().count(), TrackInfo::MOST_NAME);
}

#[test]
fn saving_keeps_a_name_that_is_being_typed() {
    let folder = Folder::new();
    let mut t = folder.start();
    let path = folder.join("Tune.echea");
    t.save_as(path.clone());
    t.double_click(t.row(0)[0]);
    t.type_text("Bass");
    t.shortcut('s');
    t.studio.update();
    assert_eq!(t.names(), ["Bass"]);
    t.quit();
    drop(t);
    assert_eq!(folder.launch().names(), ["Bass"]);
}

#[test]
fn another_song_can_open_while_something_is_going_on() {
    let folder = Folder::new();
    let mut t = folder.start();
    let path = folder.join("Tune.echea");
    t.add_track();
    t.save_as(path.clone());
    t.save_as(folder.join("Copy.echea"));
    let saved = t.studio.song().clone();
    // While a name is typed.
    t.double_click(t.row(1)[0]);
    t.type_text("Bass");
    t.command('o', false);
    assert_eq!(t.names()[1], "Bass", "it counts as a change to keep");
    t.press("save", "Don’t Save");
    let request = t.studio.next_request();
    assert_eq!(request, Some(crate::files::Request::ChooseProject));
    t.reply(crate::files::Reply::Path(Some(path)));
    assert_eq!((t.studio.song(), t.chosen_track()), (&saved, 0));
    assert!(!t.shows_field());
    // While a volume and a note are dragged.
    for from in [t.middle(t.row(1)[2]), t.point(60, 4, 0.5)] {
        t.down(from);
        let point = [from[0] + 20.0, from[1]];
        t.send(Event::PointerMove { point });
        t.studio.replace_song(Some(saved.clone()), &mut t.text);
        t.resize((1000.0, 700.0));
        t.send(Event::PointerMove { point: from });
        t.send(Event::PointerUp { point: from });
        assert_eq!((t.studio.song(), t.chosen_track()), (&saved, 0));
    }
}

#[test]
fn mute_is_one_step_and_chooses_nothing() {
    let mut t = Test::with_three();
    let [_, mute, ..] = t.row(0);
    t.click_on(mute);
    assert!(t.infos()[0].muted);
    assert_eq!(t.chosen_track(), 1);
    t.key(Key::Space);
    assert!(t.studio.is_playing(), "space still plays after a click");
    t.key(Key::Space);
    t.undo();
    assert!(!t.infos()[0].muted);
    let [_, mute, ..] = t.row(1);
    t.focus(mute);
    t.key(Key::Enter);
    assert!(t.infos()[1].muted);
    assert_eq!(t.focused(), Some(mute));
    t.key(Key::Enter);
    assert!(!t.infos()[1].muted);
}

#[test]
fn a_volume_drag_is_one_step_and_a_double_click_resets() {
    let mut t = Test::new();
    t.rename(0, "Bass");
    let [_, _, volume, ..] = t.row(0);
    let volume_db = |t: &Test| t.infos()[0].volume_db;
    let from = t.middle(volume);
    t.down(from);
    for x in [-5.0, -10.0, 8.0] {
        t.send(Event::PointerMove {
            point: [from[0] + x, from[1]],
        });
        let shown = crate::control::shown(volume_db(&t).into(), "dB", true);
        assert_eq!(t.status(), format!("Bass: {shown}"));
    }
    t.send(Event::PointerUp { point: from });
    let moved = volume_db(&t);
    assert_ne!(moved, 0.0);
    assert!(t.undo());
    assert_eq!(volume_db(&t), 0.0);
    t.redo();
    assert_eq!(volume_db(&t), moved);
    t.double_click(volume);
    assert_eq!(volume_db(&t), 0.0);
    t.undo();
    assert_eq!(volume_db(&t), moved, "a double click is one step");
    // All the way down is off.
    t.drag(from, [from[0] - 500.0, from[1]]);
    assert_eq!(volume_db(&t), TrackInfo::SILENT_DB);
    assert_eq!(t.status(), "Bass: Off");
    t.drag(from, [from[0] + 500.0, from[1]]);
    assert_eq!(volume_db(&t), TrackInfo::LOUDEST_DB);
    t.focus(volume);
    t.key(Key::Left);
    assert_eq!(volume_db(&t), TrackInfo::LOUDEST_DB - 0.5);
    t.undo();
    assert_eq!(volume_db(&t), TrackInfo::LOUDEST_DB);
}

#[test]
fn the_menu_moves_a_track() {
    let mut t = Test::with_three();
    t.use_menu(0, Choice::Down);
    assert_eq!((t.names().concat(), t.chosen_track()), ("BAC".into(), 1));
    t.use_menu(2, Choice::Up);
    assert_eq!((t.names().concat(), t.chosen_track()), ("BCA".into(), 1));
    t.undo();
    t.undo();
    assert_eq!(t.names().concat(), "ABC");
    // By keyboard, which stays with the track.
    t.click_clip(0);
    t.focus(t.row(0)[3]);
    t.use_menu_by_key(4);
    assert_eq!(t.names().concat(), "BAC");
    assert_eq!(t.focused(), Some(t.row(1)[3]));
    t.use_menu_by_key(5);
    assert_eq!(t.names().concat(), "BCA");
    assert_eq!(t.focused(), Some(t.row(2)[3]));
}

#[test]
fn the_menu_renames() {
    let mut t = Test::with_three();
    t.use_menu(2, Choice::Rename);
    assert!(t.shows_field());
    t.type_text("Lead");
    t.key(Key::Enter);
    assert_eq!((t.names()[2].as_str(), t.chosen_track()), ("Lead", 2));
}

#[test]
fn a_deleted_track_makes_way_for_the_next() {
    // Which one is chosen, which is deleted, and what is chosen then.
    for (chosen, deleted, after) in [(1, 1, "C"), (0, 0, "B"), (2, 2, "B"), (0, 1, "C")] {
        let mut t = Test::with_three();
        t.click_clip(chosen);
        let song = t.studio.song().clone();
        t.use_menu(deleted, Choice::Delete);
        assert_eq!(t.names().len(), 2);
        assert_eq!(t.names()[t.chosen_track()], after);
        assert_eq!(t.on_screen().len(), 1, "its notes are shown");
        assert!(t.undo());
        assert_eq!(*t.studio.song(), song);
        assert_eq!(t.chosen_track(), deleted, "it is back, and chosen");
        assert!(t.redo());
        assert_eq!(t.names()[t.chosen_track()], after);
    }
}

#[test]
fn the_only_track_stays() {
    let mut t = Test::new();
    let song = t.studio.song().clone();
    for choice in [Choice::Delete, Choice::Up, Choice::Down] {
        t.use_menu(0, choice);
        assert_eq!(*t.studio.song(), song);
        t.key(Key::Escape);
    }
    assert!(!t.undo());
}

#[test]
fn deleting_by_keyboard_leaves_the_keyboard_in_the_list() {
    let mut t = Test::with_three();
    t.focus(t.row(1)[3]);
    t.use_menu_by_key(6);
    assert_eq!(t.names().concat(), "AC");
    assert_eq!(t.focused(), Some(t.row(1)[0]));
}

#[test]
fn arrows_choose_another_track() {
    let mut t = Test::with_three();
    for control in [0, 1, 4] {
        t.click_clip(1);
        t.focus(t.row(1)[control]);
        for (key, place) in [(Key::Down, 2), (Key::Down, 2), (Key::Up, 1), (Key::Up, 0)] {
            t.key(key);
            assert_eq!(t.chosen_track(), place);
            assert_eq!(t.focused(), Some(t.row(place)[control]));
        }
        t.key(Key::Up);
        assert_eq!(t.chosen_track(), 0);
    }
}

#[test]
fn tab_goes_through_the_chosen_track_only() {
    let mut t = Test::with_three();
    let controls = t.row(1);
    let add = t.studio.tracks.list.add();
    let [name, mute, volume, menu, block] = controls;
    let arrow = t.studio.tracks.list.arrow(1);
    let order = [
        name,
        arrow,
        mute,
        volume,
        menu,
        add,
        block,
        t.studio.ids.divider,
    ];
    t.focus(name);
    for next in &order[1..] {
        t.key(Key::Tab);
        assert_eq!(t.focused(), Some(*next));
    }
    let back = Event::KeyDown {
        key: Key::Tab,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    };
    for next in order[..7].iter().rev() {
        t.send(back.clone());
        assert_eq!(t.focused(), Some(*next));
    }
    t.send(back);
    assert!(
        ![0, 2]
            .iter()
            .any(|i| t.row(*i).map(Some).contains(&t.focused()))
    );
}

#[test]
fn the_button_that_adds_the_last_track_does_not_light_up() {
    let mut t = Test::new();
    for _ in 2..Song::MOST_TRACKS {
        t.add_track();
    }
    let add = t.studio.tracks.list.add();
    let start = Instant::now();
    t.studio.set_motion(Motion::Full);
    draw_at(&mut t, start);
    t.click_on(add);
    draw_at(&mut t, start);
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    draw_at(&mut t, start + Duration::from_secs(1));
    let point = [popup.x + 30.0, popup.y + 10.0];
    t.drag(point, point);
    assert_eq!(t.ids().len(), Song::MOST_TRACKS);
    let area = t.studio.tree.rect(add);
    // It still looks pressed, because the menu was just open.
    let theme = t.studio.theme();
    assert!(!drawn(&t, theme.accent_pressed()).contains(&area));
    assert!(drawn(&t, theme.control_pressed()).contains(&area));
}

#[test]
fn a_full_song_takes_no_more_tracks() {
    let mut t = Test::new();
    for count in 1..Song::MOST_TRACKS {
        assert_ne!(t.status(), FULL);
        t.add_track();
        assert_eq!(t.ids().len(), count + 1);
        assert!(t.is_visible(t.row(count)[0]), "it scrolls to {count}");
        assert!(
            t.is_visible(t.studio.tracks.list.add()),
            "another can be added"
        );
    }
    t.studio.refresh();
    assert_eq!(t.status(), FULL);
    let point = t.middle(t.studio.tracks.list.add());
    t.drag(point, point);
    assert_eq!(t.ids().len(), Song::MOST_TRACKS);
    t.undo();
    assert_ne!(t.status(), FULL);
}

#[test]
fn a_new_track_is_shown_even_with_the_least_room() {
    let mut t = Test::new();
    t.focus(t.studio.ids.divider);
    t.key(Key::Home);
    for count in 1..5 {
        t.studio.add_track(Track::SYNTH, &mut t.text);
        t.resize((1000.0, 700.0));
        assert!(t.is_visible(t.row(count)[0]), "{count}");
    }
}

#[test]
fn undo_shows_the_track_that_changed() {
    let mut t = Test::with_three();
    t.click(70, 4);
    t.click_clip(0);
    t.undo();
    assert_eq!((t.pitches(1), t.chosen_track()), (vec![62], 1));
    t.click_clip(0);
    t.redo();
    assert_eq!((t.pitches(1), t.chosen_track()), (vec![62, 70], 1));
    // A name is no reason to go elsewhere.
    t.rename(2, "Lead");
    t.click_clip(0);
    t.undo();
    assert_eq!(t.chosen_track(), 0);
}

#[test]
fn choosing_a_track_lets_go_of_a_note() {
    let mut t = Test::with_three();
    let song = t.studio.song().clone();
    t.down(t.point(62, 0, 0.5));
    let point = t.point(66, 4, 0.5);
    t.send(Event::PointerMove { point });
    t.studio.choose_place(0, &mut t.text);
    t.send(Event::PointerMove { point });
    t.send(Event::PointerUp { point });
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn each_track_keeps_its_place_in_the_grid() {
    let mut t = Test::with_three();
    t.click_clip(0);
    let before = t.cell(60, 0);
    t.scroll([0.0, 120.0]);
    let scrolled = t.cell(60, 0);
    assert_ne!(before, scrolled);
    t.click_clip(1);
    t.click_clip(0);
    assert_eq!(t.cell(60, 0), scrolled);
}

#[test]
fn the_sound_tab_shows_the_chosen_track() {
    let mut t = Test::with_three();
    t.click_on(t.row(2)[0]);
    t.choose_preset(2);
    let presets = |t: &Test| {
        let tracks = t.studio.song().tracks();
        let sound = |track: &fq_model::Track| track.instrument().1.controls().count();
        tracks.map(|(_, track)| sound(track)).collect::<Vec<_>>()
    };
    let now = presets(&t);
    assert_eq!(now[0], now[1], "only the chosen one changed");
    assert_ne!(now[1], now[2]);
}

#[test]
fn both_tracks_are_heard() {
    let mut t = Test::with_three();
    let heard = |t: &mut Test| {
        // What was tried out dies away, and a mute takes effect.
        t.device.record(48_000);
        t.key(Key::Space);
        let samples = t.device.record(24_000).0;
        t.key(Key::Space);
        samples.iter().map(|s| f64::from(s * s)).sum::<f64>()
    };
    let all = heard(&mut t);
    t.click_on(t.row(0)[1]);
    let two = heard(&mut t);
    t.click_on(t.row(1)[1]);
    let one = heard(&mut t);
    t.click_on(t.row(2)[1]);
    let none = heard(&mut t);
    assert!(
        all > two && two > one && one > 0.0 && none < one / 1e3,
        "{all} {two} {one} {none}"
    );
}

#[test]
fn the_strip_can_change_tracks() {
    let mut t = Test::with_three();
    t.resize(crate::SMALLEST_WINDOW);
    let [menu, block] = t.studio.tracks.list.strip();
    assert!(t.is_visible(menu) && t.is_visible(block));
    assert!(!t.is_visible(t.row(1)[0]));
    let shown = t.studio.tree.get::<crate::song_area::TrackMenu>(menu);
    assert_eq!(shown.unwrap().menu().chosen(), Some(1));
    t.focus(menu);
    t.use_menu_by_key(1);
    assert_eq!(t.chosen_track(), 2);
    assert_eq!(t.on_screen().len(), 1);
    t.show_sound_tab();
    t.click_clip(2);
    assert_eq!(t.shown_panel(), NOTES);
    t.key(Key::Enter);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
}

#[test]
fn every_part_of_the_list_fits() {
    let overlaps = |a: &Rect, b: &Rect| {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    };
    let mut t = Test::with_three();
    t.rename(1, "A very long name that cannot fit in the list");
    // Three tracks and "Add track" need a little more than the song has at first.
    t.focus(t.studio.ids.divider);
    (0..3).for_each(|_| t.key(Key::Down));
    let [strip_menu, strip_block] = t.studio.tracks.list.strip();
    for (size, expanded) in [
        (crate::SMALLEST_WINDOW, false),
        ((1280.0, 800.0), false),
        ((1280.0, 800.0), true),
    ] {
        t.expand(expanded);
        t.resize(size);
        let area = t.studio.tree.rect(t.studio.ids.song);
        let ids: Vec<_> = if area.h <= crate::shell::STRIP {
            vec![strip_menu, strip_block]
        } else {
            let rows = (0..3).flat_map(|place| t.row(place));
            rows.chain([t.studio.tracks.list.add()]).collect()
        };
        assert!(ids.iter().all(|id| t.is_visible(*id)), "{size:?}");
        let rects: Vec<_> = ids.iter().map(|id| t.studio.tree.rect(*id)).collect();
        for (i, a) in rects.iter().enumerate() {
            assert!(a.x >= area.x && a.x + a.w <= area.x + area.w, "{a:?}");
            assert!(a.y >= area.y && a.y + a.h <= area.y + area.h, "{a:?}");
            assert!(!rects[i + 1..].iter().any(|b| overlaps(a, b)), "{a:?}");
        }
    }
}

#[test]
fn nothing_is_drawn_while_nothing_changes() {
    let mut t = Test::new();
    for _ in 1..Song::MOST_TRACKS {
        t.studio.add_track(Track::SYNTH, &mut t.text);
        t.resize((1000.0, 700.0));
    }
    t.studio.update();
    for _ in 0..5 {
        assert!(!t.studio.update());
    }
}

#[test]
fn every_track_comes_back_after_quitting() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.add_track();
    t.rename(1, "Lead");
    t.click(72, 4);
    t.click_on(t.row(0)[1]);
    t.save_as(folder.join("Tune.echea"));
    let song = t.studio.song().clone();
    t.quit();
    drop(t);
    let t = folder.launch();
    assert_eq!(*t.studio.song(), song);
    assert_eq!(t.chosen_track(), 0);
}

#[test]
fn the_first_track_is_still_played_after_it_moves() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.add_track();
    t.save_as(folder.join("Two.echea"));
    t.quit();
    drop(t);
    let mut t = folder.launch();
    // Nothing else has been chosen since the start.
    t.use_menu(0, Choice::Down);
    assert_eq!(t.chosen_track(), 1);
    t.command_shift_k();
    t.shortcut('r');
    t.wait(24_000);
    t.tap('a');
    t.key(Key::Space);
    assert_eq!([0, 1].map(|place| t.pitches(place).len()), [0, 1]);
}

#[test]
fn recording_moves_to_the_chosen_track() {
    let mut t = Test::with_keys();
    t.add_track();
    t.shortcut('r');
    t.wait(24_000);
    t.tap('a');
    // One that is held ends when another track is chosen.
    t.play('d');
    t.wait(6_000);
    t.click_clip(0);
    t.wait(6_000);
    t.lift('d');
    t.wait(6_000);
    t.tap('k');
    t.key(Key::Space);
    assert_eq!([0, 1].map(|place| t.pitches(place).len()), [1, 2]);
    assert_eq!(t.chosen_track(), 0);
    // What finished after the change is one step, and what came before is another.
    assert!(t.undo());
    assert_eq!([0, 1].map(|place| t.pitches(place).len()), [0, 1]);
    assert!(t.undo());
    assert_eq!([0, 1].map(|place| t.pitches(place).len()), [0, 0]);
    assert_eq!(t.chosen_track(), 1);
}

#[test]
fn deleting_a_track_ends_a_drag_of_its_volume() {
    let mut t = Test::with_three();
    t.focus(t.row(1)[3]);
    let from = t.middle(t.row(1)[2]);
    // The keyboard is on the menu again, with the button still down.
    t.down(from);
    t.focus(t.row(1)[3]);
    t.use_menu_by_key(6);
    assert_eq!(t.names().concat(), "AC");
    let infos = t.infos();
    let point = [from[0] - 30.0, from[1]];
    t.send(Event::PointerMove { point });
    t.send(Event::PointerUp { point });
    assert_eq!(t.infos(), infos);
}

#[test]
fn another_song_opens_at_its_first_track() {
    let folder = Folder::new();
    let mut t = folder.start();
    for _ in 0..8 {
        t.add_track();
    }
    let path = folder.join("Tune.echea");
    t.save_as(path.clone());
    t.save_as(folder.join("Copy.echea"));
    t.click_on(t.studio.ids.divider);
    t.studio.choose_place(0, &mut t.text);
    t.resize((1000.0, 700.0));
    let point = t.middle(t.row(0)[4]);
    t.send(Event::Scroll {
        point,
        delta: [0.0, 500.0],
    });
    assert!(!t.is_visible(t.row(0)[0]));
    t.open(path);
    assert!(t.is_visible(t.row(0)[0]));
}

#[test]
fn a_track_chosen_in_the_strip_is_in_sight_in_the_list() {
    let mut t = Test::new();
    for _ in 0..8 {
        t.add_track();
    }
    t.click_on(t.studio.ids.divider);
    t.expand(true);
    t.studio.choose_place(0, &mut t.text);
    t.resize((1000.0, 700.0));
    t.expand(false);
    assert!(t.is_visible(t.row(0)[0]));
}

#[test]
fn a_track_that_undo_brings_back_at_once_goes_on_recording() {
    let mut t = Test::with_keys();
    t.add_track();
    t.shortcut('r');
    t.wait(24_000);
    t.tap('a');
    // One key is down all the while. Its note ends when undo chooses the track again.
    t.play('d');
    t.wait(6_000);
    t.use_menu(1, Choice::Delete);
    assert_eq!(t.studio.song().tracks().count(), 1);
    // Before the track has faded out.
    t.listen(256);
    assert!(t.undo());
    assert_eq!(t.chosen_track(), 1);
    t.wait(12_000);
    t.lift('d');
    t.wait(6_000);
    assert!(t.studio.live.is_recording());
    t.tap('k');
    t.key(Key::Space);
    assert_eq!(lengths(&t, 1), [(48, 1.0), (52, 1.0), (60, 1.0)]);
    assert!(t.pitches(0).is_empty());
}

/// The pitch, and the length in steps, of each note on a track.
fn lengths(t: &Test, place: usize) -> Vec<(u8, f64)> {
    let (_, track) = t.studio.song().tracks().nth(place).unwrap();
    let notes = track.clips().flat_map(|(_, clip)| clip.notes());
    let step = |ticks: i64| (ticks as f64 / fq_time::TICKS_PER_SIXTEENTH as f64).round();
    notes.map(|(_, n)| (n.pitch, step(n.length))).collect()
}

#[test]
fn a_key_pressed_just_after_one_on_another_track_keeps_its_length() {
    let mut t = Test::with_keys();
    t.add_track();
    t.device.0.borrow_mut().time = 1_000_000_000;
    // Keys count from when they were pressed, this long after the last block.
    let after = |t: &mut Test, nanos| {
        let now = t.device.0.borrow().time;
        t.studio.set_input_time(now + nanos);
    };
    after(&mut t, 0);
    t.shortcut('r');
    t.wait(24_000);
    after(&mut t, 0);
    t.play('d');
    t.wait(12_000);
    after(&mut t, 0);
    // Leaving its track ends it.
    t.click_clip(0);
    // The news of both comes together, and that of the first track is read first.
    after(&mut t, 0);
    t.lift('d');
    after(&mut t, 3_000_000);
    t.play('k');
    t.wait(12_000);
    after(&mut t, 0);
    t.lift('k');
    t.wait(6_000);
    assert_eq!(lengths(&t, 0), [(60, 2.0)]);
    assert_eq!(lengths(&t, 1), [(52, 2.0)]);
}

#[test]
fn keys_play_on_after_the_track_of_a_held_one_is_deleted() {
    let mut t = Test::with_keys();
    t.add_track();
    t.shortcut('r');
    t.wait(24_000);
    t.play('d');
    t.wait(6_000);
    t.use_menu(1, Choice::Delete);
    // Until it has faded out.
    t.wait(24_000);
    t.play('k');
    t.wait(6_000);
    // The end of a note that is gone does not end this one.
    t.lift('d');
    t.wait(6_000);
    t.lift('k');
    t.wait(6_000);
    assert_eq!(lengths(&t, 0), [(60, 2.0)]);
}

#[test]
fn a_new_track_has_an_empty_clip_of_two_bars() {
    let mut t = Test::new();
    t.add_track();
    let (_, track) = t.studio.song().tracks().nth(1).unwrap();
    let clips: Vec<_> = track.clips().map(|(_, clip)| clip.clone()).collect();
    assert_eq!(clips, [two_bars()]);
}

/// Adds a second track without a clip, below one that has notes, and chooses it.
fn beside_a_track_without_a_clip() -> Test {
    let mut t = Test::with_keys();
    t.click(60, 0);
    t.click(64, 4);
    let song = t.studio.song();
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
    t.studio.apply(add);
    t
}

#[test]
fn a_track_without_a_clip_shows_no_notes_and_takes_no_edits() {
    let mut t = beside_a_track_without_a_clip();
    t.shortcut('a');
    t.shortcut('c');
    let song = t.studio.song().clone();
    t.studio.choose_place(1, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!((t.chosen_track(), t.on_screen()), (1, vec![]));
    t.focus(t.studio.ids.roll);
    for letter in ['a', 'x', 'v', 'd'] {
        t.shortcut(letter);
        assert_eq!(*t.studio.song(), song, "{letter}");
    }
    for key in [Key::Home, Key::Enter, Key::Delete, Key::Up] {
        t.key(key);
        assert_eq!(*t.studio.song(), song, "{key:?}");
    }
    // Where the other track has a note, and where it has none.
    for (pitch, step) in [(60, 0), (64, 4), (62, 8)] {
        t.click(pitch, step);
        t.drag(t.point(pitch, step, 0.5), t.point(pitch + 1, step + 3, 0.5));
        let point = t.point(pitch, step, 0.5);
        t.send(Event::SecondaryDown {
            point,
            modifiers: Modifiers::default(),
        });
        assert_eq!(*t.studio.song(), song, "{pitch}");
    }
    t.click_on(t.studio.ids.quantise);
    // Recording is the one thing that adds a clip.
    t.shortcut('r');
    t.wait(24_000);
    t.tap('a');
    t.key(Key::Space);
    let second = t.studio.track_at(1).unwrap();
    assert!(t.studio.song().first_clip(second).is_some());
    assert!(t.undo());
    assert_eq!(*t.studio.song(), song);
    // The other track still has its notes, and can be changed.
    t.click_clip(0);
    assert_eq!(t.on_screen().len(), 2);
    t.click(70, 8);
    assert_eq!(t.pitches(0), [60, 64, 70]);
}

/// Undo can also take the clip away while its track is chosen.
#[test]
fn the_grid_empties_when_the_chosen_track_loses_its_clip() {
    let mut t = Test::with_three();
    let (_, track) = t.studio.song().tracks().nth(1).unwrap();
    let clip = track.clips().next().unwrap().0;
    t.studio.apply(Command::RemoveClip(clip));
    assert_eq!((t.chosen_track(), t.on_screen()), (1, vec![]));
    t.click(62, 0);
    assert_eq!([0, 1, 2].map(|i| t.pitches(i).len()), [1, 0, 1]);
}

#[test]
fn every_way_to_add_a_note_uses_the_chosen_track() {
    let mut t = Test::with_keys();
    t.click(60, 0);
    t.shortcut('a');
    t.shortcut('c');
    let first = t.pitches(0);
    t.add_track();
    t.click(70, 4);
    assert_eq!(t.pitches(1), [70]);
    t.key(Key::Home);
    t.shortcut('v');
    assert_eq!(t.pitches(1), [70, 60]);
    t.shortcut('d');
    assert_eq!(t.pitches(1).len(), 3);
    t.shortcut('r');
    t.wait(24_000);
    t.tap('a');
    t.key(Key::Space);
    assert_eq!(t.pitches(1).len(), 4);
    assert_eq!(t.on_screen().len(), 4);
    assert_eq!(t.pitches(0), first);
    // Undo takes each away again, and leaves the first track alone.
    for left in [3, 2, 1, 0] {
        assert!(t.undo());
        assert_eq!((t.pitches(1).len(), t.pitches(0)), (left, first.clone()));
    }
}

#[test]
fn no_room_is_said_even_if_another_track_was_chosen_meanwhile() {
    let mut t = with_a_nearly_full_second_track();
    t.click_clip(1);
    t.focus(t.studio.ids.roll);
    t.click(64, 1);
    t.shortcut('r');
    t.wait(24_000);
    t.play('a');
    t.wait(6_000);
    t.click_clip(0);
    t.wait(6_000);
    t.lift('a');
    t.wait(24_000);
    assert!(!t.studio.live.is_recording());
    assert_eq!(t.status(), live::FULL);
    assert_eq!((t.pitches(0).len(), t.pitches(1).len()), (0, 131));
    // It goes once that track has room again.
    t.undo();
    assert_ne!(t.status(), live::FULL);
}

/// The second track has a clip that repeats so often that only one more note fits in it.
/// The first still has room for more.
fn with_a_nearly_full_second_track() -> Test {
    let mut song = Song::default();
    let notes = (0..130).map(|i| {
        let note = Note {
            pitch: 100,
            start: i as i64,
            length: 1,
            velocity: 1,
        };
        (NoteId::new(i), note)
    });
    let times = ClipTimes::new(0, 2 * TICKS_PER_SIXTEENTH);
    let times = times.with_edges(0, 2_000 * TICKS_PER_SIXTEENTH).unwrap();
    let (clip, first) = (ClipId::new(1), ClipId::new(0));
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let track = track.with_clip(clip, Clip::new(times).with_notes(notes));
    let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
    song.apply(add).unwrap();
    assert_eq!(song.room_in(clip), 1);
    assert!(song.room_in(first) > 1_000);
    let mut t = Test::with_keys();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t
}

#[test]
fn no_room_is_about_the_chosen_track() {
    let mut t = with_a_nearly_full_second_track();
    t.click(60, 0);
    t.shortcut('a');
    t.shortcut('c');
    t.click_clip(1);
    t.focus(t.studio.ids.roll);
    // One more fits, however it is added.
    t.click(64, 1);
    assert_eq!(t.pitches(1).len(), 131);
    t.click(65, 1);
    t.shortcut('v');
    assert_eq!(t.status(), crate::piano_roll::FULL);
    assert_eq!(t.pitches(1).len(), 131);

    t.shortcut('r');
    t.wait(24_000);
    t.tap('a');
    assert!(!t.studio.live.is_recording());
    t.wait(24_000);
    assert_eq!(
        t.status(),
        live::FULL,
        "the first track has room, but it stays"
    );
    assert_eq!(t.pitches(1).len(), 131);

    // The first track does have room, but the message is not about that one.
    t.click_clip(0);
    assert_eq!(t.status(), live::FULL);
    t.shortcut('r');
    assert_ne!(t.status(), live::FULL);
    t.wait(24_000);
    t.tap('a');
    assert!(t.studio.live.is_recording());
    t.key(Key::Space);
    assert_eq!((t.pitches(0).len(), t.pitches(1).len()), (2, 131));
}
