//! The menus of a right click in the song: each item does what its button or shortcut does,
//! and opening a menu never changes the song.

use fq_devices::presets::KITS;
use fq_model::ClipId;
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::track_list::{Choice, INSTRUMENTS};

const NONE: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: false,
    control: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const OPTION: Modifiers = Modifiers { word: true, ..NONE };

impl Test {
    /// The items of the open menu, or none if it is closed.
    pub(super) fn context(&self) -> Vec<MenuItem> {
        let menu = self.studio.tree.get::<MenuButton>(self.studio.ids.context);
        let menu = menu.unwrap();
        if menu.is_open() {
            menu.items().to_vec()
        } else {
            Vec::new()
        }
    }

    /// Chooses from the open menu with the keyboard, which passes over what is faint.
    pub(super) fn choose_context(&mut self, name: &str) {
        let items = self.context();
        let usable: Vec<_> = items.iter().filter(|item| !item.is_disabled()).collect();
        let index = usable.iter().position(|item| item.label() == name);
        let index = index.unwrap_or_else(|| panic!("{name} cannot be chosen from {items:?}"));
        self.key(Key::Home);
        (0..index).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    /// Does this to the chosen track, as its row's menu does.
    pub(super) fn act_on_track(&mut self, choice: Choice) {
        self.act_on(ActionId::Track(choice));
    }

    pub(super) fn act_on(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    pub(super) fn secondary(&mut self, point: [f32; 2]) {
        self.send(Event::SecondaryDown {
            point,
            modifiers: NONE,
        });
    }

    fn click_with(&mut self, point: [f32; 2], modifiers: Modifiers) {
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers,
        });
        self.send(Event::PointerUp { point });
    }

    fn selected_clips(&self) -> Vec<ClipId> {
        let mut ids = self.studio.tracks.list.timeline().selection();
        ids.sort_by_key(|id| id.number());
        ids
    }
}

/// The names of the items, with a dash where a line is and brackets round a faint one.
pub(super) fn names(t: &Test) -> Vec<String> {
    let mut names = Vec::new();
    for item in t.context() {
        if item.has_line_above() {
            names.push("-".to_owned());
        }
        if item.is_disabled() {
            names.push(format!("({})", item.label()));
        } else {
            names.push(item.label().to_owned());
        }
    }
    names
}

/// Two tracks, the first with clips in bars 1 and 5, the second with one in bar 3. The first
/// clip is chosen.
fn song() -> (Test, [ClipId; 3]) {
    let mut t = Test::new();
    t.click(60, 0);
    let later = t.add_clip(0, 4, 2, 62);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    let second = t.studio.track_at(1).unwrap();
    let clip = t.studio.song().first_clip(second).unwrap().0;
    t.studio.apply(Command::RemoveClip(clip));
    let other = t.add_clip(1, 2, 2, 64);
    let first = t.studio.track_at(0).unwrap();
    let first = t.studio.song().first_clip(first).unwrap().0;
    let at = t.row_point(0, bar_start(1) / 2);
    t.drag(at, at);
    let ids = [first, ClipId::new(later), ClipId::new(other)];
    (t, ids)
}

/// The middle of the first bar of the second clip of the first track.
fn later_clip(t: &Test) -> [f32; 2] {
    t.row_point(0, bar_start(4) + bar_start(1) / 2)
}

/// Checks that the menu's item does what `other` does, and that one undo restores.
fn same_as(
    make: impl Fn() -> Test,
    at: impl Fn(&Test) -> [f32; 2],
    name: &str,
    other: impl Fn(&mut Test),
) {
    let mut menu = make();
    let before = menu.studio.song().clone();
    let point = at(&menu);
    menu.secondary(point);
    assert_eq!(*menu.studio.song(), before, "opening changes nothing");
    menu.choose_context(name);
    assert!(menu.context().is_empty(), "the menu closes");
    let mut plain = make();
    other(&mut plain);
    assert_eq!(menu.studio.song(), plain.studio.song(), "{name}");
    if *menu.studio.song() != before {
        assert!(menu.undo());
        assert_eq!(*menu.studio.song(), before, "{name}: one step");
    }
}

/// Clicks the second clip of the first track, which chooses it.
fn choose_later(t: &mut Test) {
    let at = later_clip(t);
    t.drag(at, at);
}

fn clips(t: &Test) -> usize {
    let tracks = t.studio.song().tracks();
    tracks.map(|(_, track)| track.clips().count()).sum()
}

#[test]
fn the_menu_of_a_clip() {
    let (mut t, [_, later, _]) = song();
    let point = later_clip(&t);
    t.secondary(point);
    assert_eq!(
        names(&t),
        [
            "Open notes",
            "-",
            "Cut",
            "Copy",
            "Duplicate",
            "-",
            "Split here",
            "Loop this clip",
            "-",
            "Export as a sound file…",
            "-",
            "Delete",
            "-",
            "Lock"
        ]
    );
    assert_eq!(t.selected_clips(), [later], "it becomes chosen first");
}

#[test]
fn a_clips_items_do_what_their_shortcuts_do() {
    for (name, action) in [
        ("Cut", NoteAction::Cut),
        ("Copy", NoteAction::Copy),
        ("Duplicate", NoteAction::Duplicate),
        ("Delete", NoteAction::Delete),
    ] {
        same_as(
            || song().0,
            later_clip,
            name,
            |t| {
                choose_later(t);
                t.act_on(ActionId::Note(action));
            },
        );
    }
    same_as(
        || song().0,
        later_clip,
        "Loop this clip",
        |t| {
            choose_later(t);
            t.act_on(ActionId::LoopClip);
        },
    );
}

#[test]
fn split_here_cuts_at_the_pointer_and_leaves_the_cursor() {
    let at = |t: &Test| t.row_point(0, bar_start(5));
    same_as(
        || song().0,
        at,
        "Split here",
        |t| {
            choose_later(t);
            let ruler = t.ruler_point(bar_start(5));
            t.drag(ruler, ruler);
            t.act_on(ActionId::SplitClips);
        },
    );
    let (mut t, _) = song();
    let cursor = t.cursor();
    let point = at(&t);
    t.secondary(point);
    t.choose_context("Split here");
    assert_eq!(t.cursor(), cursor);
    // At a clip's very start there is nothing to cut.
    let (mut t, _) = song();
    let [x, y] = t.row_point(0, bar_start(4));
    t.secondary([x + 4.0, y]);
    assert!(
        names(&t).contains(&"(Split here)".to_owned()),
        "{:?}",
        names(&t)
    );
}

#[test]
fn open_notes_shows_the_clips_notes() {
    let (mut t, [_, later, _]) = song();
    let before = t.studio.song().clone();
    let point = later_clip(&t);
    t.secondary(point);
    t.choose_context("Open notes");
    assert_eq!(t.studio.tracks.clip, Some(later));
    assert!(t.studio.shows_notes());
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn delete_removes_all_the_chosen_clips_or_only_the_one_clicked_outside_them() {
    let make = || {
        let (mut t, _) = song();
        t.add_clip(1, 6, 1, 65);
        // The first clip is chosen already. Two more join it.
        let later = later_clip(&t);
        t.click_with(later, SHIFT);
        let other = t.row_point(1, bar_start(2) + bar_start(1) / 2);
        t.click_with(other, SHIFT);
        assert_eq!(t.selected_clips().len(), 3);
        t
    };
    let mut t = make();
    let point = later_clip(&t);
    t.secondary(point);
    assert_eq!(t.selected_clips().len(), 3, "they stay chosen");
    t.choose_context("Delete");
    assert_eq!(clips(&t), 1);
    let mut t = make();
    let fourth = t.row_point(1, bar_start(6) + bar_start(1) / 2);
    t.secondary(fourth);
    assert_eq!(t.selected_clips().len(), 1);
    t.choose_context("Delete");
    assert_eq!(clips(&t), 3);
}

#[test]
fn the_menu_of_an_empty_part_of_a_track() {
    let (mut t, _) = song();
    let at = |t: &Test| t.row_point(1, bar_start(6) + STEP / 8);
    let point = at(&t);
    t.secondary(point);
    assert_eq!(names(&t), ["Add a clip here", "(Paste here)"]);
    t.key(Key::Escape);
    same_as(
        || song().0,
        at,
        "Add a clip here",
        |t| {
            let point = at(t);
            t.click_with(point, NONE);
            t.send(Event::PointerDown {
                point,
                clicks: 2,
                modifiers: NONE,
            });
            t.send(Event::PointerUp { point });
        },
    );
}

#[test]
fn paste_here_pastes_at_the_pointer() {
    let copied = || {
        let (mut t, _) = song();
        t.act_on(ActionId::Note(NoteAction::Copy));
        t
    };
    let at = |t: &Test| t.row_point(1, bar_start(6));
    same_as(copied, at, "Paste here", |t| {
        let name = name_of(t, 1);
        t.click_with(name, NONE);
        let ruler = t.ruler_point(bar_start(6));
        t.drag(ruler, ruler);
        t.act_on(ActionId::Note(NoteAction::Paste));
    });
}

#[test]
fn below_the_last_track_adds_one_of_any_kind() {
    let below = |t: &Test| {
        let [x, y] = t.row_point(1, bar_start(2));
        [x, y + 50.0]
    };
    let (mut t, _) = song();
    let point = below(&t);
    t.secondary(point);
    let names = names(&t);
    let files = ["Sound file…", "Sound file played by notes…"];
    assert_eq!(names[INSTRUMENTS.len()..], files);
    assert_eq!(names.len(), INSTRUMENTS.len() + 2);
    t.key(Key::Escape);
    for (name, (_, kind)) in names.iter().zip(INSTRUMENTS) {
        same_as(
            || song().0,
            below,
            name,
            |t| t.act_on(ActionId::AddTrack(kind)),
        );
    }
    let (mut t, _) = song();
    let point = below(&t);
    t.secondary(point);
    t.choose_context("Sound file…");
    let request = t.studio.next_request();
    let (mut plain, _) = song();
    plain.act_on(ActionId::AddSound);
    assert_eq!(request, plain.studio.next_request());
    assert!(request.is_some());
}

/// The name of a track in the list.
fn name_of(t: &Test, place: usize) -> [f32; 2] {
    let rect = t.studio.tree.rect(t.row(place)[0]);
    [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
}

#[test]
fn the_menu_of_a_track_leaves_the_chosen_track() {
    let (mut t, _) = song();
    let chosen = t.studio.tracks.chosen;
    assert_eq!(Some(chosen), t.studio.track_at(0));
    let point = name_of(&t, 1);
    t.secondary(point);
    assert_eq!(
        names(&t),
        [
            "Rename",
            "Duplicate track",
            "Duplicate without clips",
            "Export as a sound file…",
            "-",
            "Mute",
            "Lock",
            "-",
            "Move up",
            "(Move down)",
            "-",
            "Delete",
            "-",
            "Played by…"
        ]
    );
    assert_eq!(t.studio.tracks.chosen, chosen);
    t.key(Key::Escape);
    // So does the strip, where it has no control.
    let mute = t.studio.tree.rect(t.row(1)[1]);
    t.secondary([mute.x + mute.w + 4.0, mute.y - 6.0]);
    assert_eq!(names(&t).first().map(String::as_str), Some("Rename"));
}

#[test]
fn a_tracks_items_do_what_its_buttons_do() {
    let at = |t: &Test| name_of(t, 1);
    let second = |t: &mut Test| {
        let name = name_of(t, 1);
        t.click_with(name, NONE);
    };
    same_as(
        || song().0,
        at,
        "Mute",
        |t| {
            second(t);
            t.act_on(ActionId::MuteTrack);
        },
    );
    for (name, choice) in [
        ("Duplicate track", Choice::Duplicate),
        ("Move up", Choice::Up),
        ("Delete", Choice::Delete),
    ] {
        same_as(
            || song().0,
            at,
            name,
            |t| {
                second(t);
                t.act_on(ActionId::Track(choice));
            },
        );
    }
    same_as(
        || song().0,
        |t| name_of(t, 0),
        "Move down",
        |t| t.act_on(ActionId::Track(Choice::Down)),
    );
    let (mut t, _) = song();
    let chosen = t.studio.tracks.chosen;
    let point = at(&t);
    t.secondary(point);
    t.choose_context("Rename");
    assert_eq!(t.studio.tracks.chosen, chosen);
    t.send(Event::Text("Bass".into()));
    t.key(Key::Enter);
    let second = t.studio.track_at(1).unwrap();
    assert_eq!(t.studio.song().track(second).unwrap().info().name, "Bass");
    // The keyboard is not left on another track's name.
    let [name, ..] = t.studio.tracks.list.controls(0);
    assert_ne!(t.focused(), Some(name));
    // One step puts the old name back.
    assert!(t.undo());
    assert_ne!(t.studio.song().track(second).unwrap().info().name, "Bass");
    // A muted track offers the way back.
    let muted = || {
        let (mut t, _) = song();
        let name = name_of(&t, 1);
        t.click_with(name, NONE);
        t.act_on(ActionId::MuteTrack);
        t
    };
    same_as(muted, at, "Unmute", |t| t.act_on(ActionId::MuteTrack));
}

const NOTES: [(u8, i64, i64); 4] = [
    (60, 0, 4 * STEP),
    (60, 4 * STEP, 8 * STEP),
    (64, 8 * STEP, 12 * STEP),
    (67, 12 * STEP, 16 * STEP),
];

/// Inside the second note, a quarter of the way along.
fn second_note(t: &Test) -> [f32; 2] {
    t.at(60, 5 * STEP)
}

#[test]
fn the_menu_of_a_note() {
    let mut t = Test::with_notes(&NOTES);
    let point = second_note(&t);
    t.secondary(point);
    assert_eq!(
        names(&t),
        [
            "Cut",
            "Copy",
            "Duplicate",
            "-",
            "Cut in two here",
            "(Join)",
            "Octave up",
            "Octave down",
            "-",
            "Quantise",
            "Reshape",
            "-",
            "Delete"
        ]
    );
    assert_eq!(t.chosen(), NOTES[1..2]);
}

#[test]
fn a_notes_items_do_what_their_buttons_do() {
    let make = || Test::with_notes(&NOTES);
    // With Draw off, a click only chooses.
    let opened = || {
        let mut t = Test::with_notes(&NOTES);
        t.act_on(ActionId::Draw);
        t
    };
    let choose = |t: &mut Test| {
        let point = second_note(t);
        t.click_with(point, NONE);
    };
    for (name, action) in [
        ("Cut", NoteAction::Cut),
        ("Copy", NoteAction::Copy),
        ("Duplicate", NoteAction::Duplicate),
        ("Octave up", NoteAction::OctaveUp),
        ("Octave down", NoteAction::OctaveDown),
        ("Quantise", NoteAction::Quantise),
        ("Delete", NoteAction::Delete),
    ] {
        same_as(opened, second_note, name, |t| {
            choose(t);
            t.act_on(ActionId::Note(action));
        });
    }
    same_as(make, second_note, "Cut in two here", |t| {
        let point = second_note(t);
        t.send(Event::SecondaryDown {
            point,
            modifiers: OPTION,
        });
    });
    let mut t = opened();
    let point = second_note(&t);
    t.secondary(point);
    t.choose_context("Reshape");
    let mut plain = opened();
    choose(&mut plain);
    plain.act_on(ActionId::Note(NoteAction::Reshape));
    assert!(t.studio.reshaping.open && plain.studio.reshaping.open);
}

#[test]
fn delete_removes_all_the_chosen_notes_or_only_the_one_clicked_outside_them() {
    let make = || {
        let mut t = Test::with_notes(&NOTES);
        t.act_on(ActionId::Draw);
        for (index, note) in NOTES[..3].iter().enumerate() {
            let point = t.at(note.0, note.1 + 2 * STEP);
            t.click_with(point, if index == 0 { NONE } else { SHIFT });
        }
        assert_eq!(t.chosen(), NOTES[..3]);
        t
    };
    let mut t = make();
    let point = second_note(&t);
    t.secondary(point);
    t.choose_context("Delete");
    assert_eq!(t.ticks(), NOTES[3..]);
    let mut t = make();
    let fourth = t.at(67, 14 * STEP);
    t.secondary(fourth);
    t.choose_context("Delete");
    assert_eq!(t.ticks(), NOTES[..3]);
}

#[test]
fn the_menu_of_a_step_with_a_hit() {
    let make = || {
        let mut t = Test::with_steps();
        t.click(36, 0);
        t.click(38, 4);
        t
    };
    let at = |t: &Test| t.point(36, 0, 0.5);
    let mut t = make();
    let point = at(&t);
    t.secondary(point);
    assert_eq!(names(&t), ["Cut", "Copy", "Duplicate", "-", "Delete"]);
    // A click on a hit takes it away, so the other way chooses it by closing the menu.
    for (name, action) in [
        ("Cut", NoteAction::Cut),
        ("Copy", NoteAction::Copy),
        ("Duplicate", NoteAction::Duplicate),
        ("Delete", NoteAction::Delete),
    ] {
        same_as(make, at, name, |t| {
            let point = at(t);
            t.secondary(point);
            t.key(Key::Escape);
            t.act_on(ActionId::Note(action));
        });
    }
}

#[test]
fn opening_a_menu_asks_for_a_new_picture() {
    let (mut t, _) = song();
    let point = name_of(&t, 1);
    let redraw = t.studio.event(
        &Event::SecondaryDown {
            point,
            modifiers: NONE,
        },
        &mut t.text,
    );
    assert!(redraw);
}

#[test]
fn a_right_click_during_a_drag_opens_nothing() {
    let (mut t, _) = song();
    let from = later_clip(&t);
    let [x, y] = name_of(&t, 1);
    t.down(from);
    t.send(Event::PointerMove {
        point: [from[0] + 40.0, y + 50.0],
    });
    t.secondary([x, y]);
    assert!(t.context().is_empty());
}

#[test]
fn escape_and_a_click_elsewhere_leave_the_song_as_it_was() {
    let (mut t, _) = song();
    let before = t.studio.song().clone();
    let points = [
        later_clip(&t),
        t.row_point(1, bar_start(6)),
        name_of(&t, 1),
        t.at(60, STEP / 2),
    ];
    for point in points {
        t.secondary(point);
        assert!(!t.context().is_empty(), "a menu at {point:?}");
        t.key(Key::Escape);
        assert!(t.context().is_empty());
        t.secondary(point);
        let ruler = t.ruler_point(bar_start(3));
        let cursor = t.cursor();
        t.drag(ruler, ruler);
        assert!(t.context().is_empty());
        assert_eq!(t.cursor(), cursor, "that click does nothing else");
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn a_choice_about_something_that_has_gone_does_nothing() {
    let (mut t, [_, later, _]) = song();
    let point = later_clip(&t);
    t.secondary(point);
    t.studio.apply(Command::RemoveClip(later));
    let before = t.studio.song().clone();
    t.choose_context("Delete");
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_keyboard_goes_back_where_the_menu_came_from() {
    let (mut t, _) = song();
    let point = later_clip(&t);
    t.secondary(point);
    assert_eq!(t.focused(), Some(t.studio.ids.context));
    t.key(Key::Escape);
    let timeline = t.focused();
    t.key(Key::Delete);
    assert_eq!(clips(&t), 2, "{timeline:?}");
    let point = t.at(60, STEP / 2);
    t.secondary(point);
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
}

#[test]
fn a_menu_stays_inside_the_smallest_window() {
    let (w, h) = crate::SMALLEST_WINDOW;
    let mut t = Test::with_notes(&NOTES);
    t.size = Size::new(w, h);
    t.studio.layout(t.size, &mut t.text);
    let note = second_note(&t);
    t.secondary(note);
    assert!(!t.context().is_empty());
    for corner in [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]] {
        let root = t.studio.tree.root();
        t.studio.tree.get_mut::<Shell>(root).unwrap().context_at = corner;
        t.studio.layout(t.size, &mut t.text);
        let (_, popup) = t.studio.tree.popup().expect("the menu is open");
        assert!(popup.x >= 0.0 && popup.y >= 0.0, "{corner:?} {popup:?}");
        assert!(popup.x + popup.w <= w, "{corner:?} {popup:?}");
        assert!(popup.y + popup.h <= h, "{corner:?} {popup:?}");
    }
}

/// Copy changes nothing by itself, so what it took is seen by pasting it.
fn copies(
    what: &str,
    make: impl Fn() -> Test,
    at: impl Fn(&Test) -> [f32; 2],
    choose: impl Fn(&mut Test),
    paste: impl Fn(&mut Test),
) {
    let mut menu = make();
    let point = at(&menu);
    menu.secondary(point);
    menu.choose_context("Copy");
    let before = menu.studio.song().clone();
    paste(&mut menu);
    let mut plain = make();
    choose(&mut plain);
    plain.act_on(ActionId::Note(NoteAction::Copy));
    paste(&mut plain);
    assert_ne!(*menu.studio.song(), before, "{what}: something was pasted");
    assert_eq!(menu.studio.song(), plain.studio.song(), "{what}");
}

#[test]
fn copy_from_a_menu_takes_what_the_shortcut_takes() {
    let paste = |t: &mut Test| {
        // Where there is room for it.
        let at = t.row_point(1, bar_start(6));
        t.secondary(at);
        t.choose_context("Paste here");
    };
    copies("clips", || song().0, later_clip, choose_later, paste);
    let notes = || {
        let mut t = Test::with_notes(&NOTES);
        t.act_on(ActionId::Draw);
        t
    };
    let choose = |t: &mut Test| {
        let point = second_note(t);
        t.click_with(point, NONE);
    };
    // A click on an empty step first, so that both paste in the same place.
    let paste = |t: &mut Test| {
        let point = t.at(62, 12 * STEP);
        t.click_with(point, NONE);
        t.act_on(ActionId::Note(NoteAction::Paste));
    };
    copies("notes", notes, second_note, choose, paste);
    let steps = || {
        let mut t = Test::with_steps();
        t.click(36, 0);
        t.click(38, 4);
        t
    };
    let hit = |t: &Test| t.point(36, 0, 0.5);
    let choose = |t: &mut Test| {
        let point = hit(t);
        t.secondary(point);
        t.key(Key::Escape);
    };
    copies("steps", steps, hit, choose, paste);
}

#[test]
fn join_from_a_menu_does_what_its_shortcut_does() {
    // Two notes of one pitch, end to end, both chosen.
    let make = || {
        let mut t = Test::with_notes(&NOTES);
        t.act_on(ActionId::Draw);
        for (index, note) in NOTES[..2].iter().enumerate() {
            let point = t.at(note.0, note.1 + 2 * STEP);
            t.click_with(point, if index == 0 { NONE } else { SHIFT });
        }
        t
    };
    let mut t = make();
    let before = t.studio.song().clone();
    let point = second_note(&t);
    t.secondary(point);
    t.choose_context("Join");
    assert_ne!(*t.studio.song(), before, "they are joined");
    same_as(make, second_note, "Join", |t| {
        t.act_on(ActionId::Note(NoteAction::Join));
    });
}

/// The point of a sound's name, in a window with room for the panel.
fn on_sound(t: &mut Test, name: &str) -> [f32; 2] {
    t.sound_at(name, 0)
}

/// A bass, which the first track of a new song does not have.
const BASS: &str = "Deep Water";

#[test]
fn the_menu_of_a_sound() {
    for sound in [BASS, KITS[0].name] {
        let mut t = Test::wide();
        let before = t.studio.song().clone();
        let point = on_sound(&mut t, sound);
        t.secondary(point);
        let mut items = vec!["Hear it", "-", "Use on this track", "Add as a new track"];
        if sound == BASS {
            items.extend(["-", "Use for new tracks"]);
        }
        assert_eq!(names(&t), items);
        assert_eq!(*t.studio.song(), before, "it is not chosen");
        assert_eq!(t.studio.sound.phrase(), None, "nor played");
        assert!(!t.hears_a_note());
    }
}

#[test]
fn with_sixteen_tracks_a_sound_cannot_have_a_new_one() {
    let mut t = Test::wide();
    while t.studio.song().tracks().count() < Song::MOST_TRACKS {
        t.studio.add_track(Track::SYNTH, &mut t.text);
    }
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let point = on_sound(&mut t, BASS);
    t.secondary(point);
    assert_eq!(names(&t)[3], "(Add as a new track)");
}

#[test]
fn use_and_add_do_what_a_click_and_the_plus_do() {
    for sound in [BASS, KITS[0].name] {
        for (name, from_right) in [("Use on this track", 0), ("Add as a new track", 2)] {
            let mut menu = Test::wide();
            let before = menu.studio.song().clone();
            let point = on_sound(&mut menu, sound);
            menu.secondary(point);
            menu.choose_context(name);
            let mut plain = Test::wide();
            let point = plain.sound_at(sound, from_right);
            plain.click_at(point);
            assert_eq!(menu.studio.song(), plain.studio.song(), "{name}: {sound}");
            assert!(menu.undo());
            assert_eq!(*menu.studio.song(), before, "{name}: one step");
        }
    }
}

#[test]
fn hear_it_does_what_the_play_button_does() {
    let mut t = Test::wide();
    let point = on_sound(&mut t, BASS);
    t.secondary(point);
    t.choose_context("Hear it");
    let bass = crate::instruments::items(&[]);
    let bass = bass.into_iter().find(|item| item.name == BASS).unwrap();
    assert_eq!(t.studio.sound.phrase(), Some((bass.id, true)));
    // While it is heard, the button says Pause, and so does the menu.
    t.secondary(point);
    assert_eq!(names(&t)[0], "Pause");
    t.choose_context("Pause");
    assert_eq!(t.studio.sound.phrase(), Some((bass.id, false)));
    t.secondary(point);
    assert_eq!(names(&t)[0], "Hear it");
}

#[test]
fn escape_closes_a_sounds_menu_and_leaves_the_song_and_what_is_playing() {
    let mut t = Test::wide();
    let before = t.studio.song().clone();
    let button = t.sound_at(BASS, 1);
    t.click_at(button);
    let playing = t.studio.sound.phrase();
    assert!(playing.is_some_and(|(_, heard)| heard));
    let point = on_sound(&mut t, "Clear Morning");
    t.secondary(point);
    t.key(Key::Escape);
    assert!(t.context().is_empty());
    assert_eq!(t.studio.sound.phrase(), playing);
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo());
}

#[test]
fn the_name_of_a_group_has_no_menu() {
    let mut t = Test::wide();
    let point = t.studio.instruments.group_point(&t.studio.tree, "Bass");
    t.secondary(point);
    assert!(t.context().is_empty());
}
