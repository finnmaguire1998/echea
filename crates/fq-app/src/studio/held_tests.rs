//! The panel of shortcuts that shows while Command is held.

use std::time::{Duration, Instant};

use fq_ui::tree::{Modifiers, Motion};

use super::{
    action_tests::{COMMAND, SMALLEST},
    file_tests::Folder,
    tests::Test,
    *,
};
use crate::{menu_bar, shortcut_panel::FADE, windows::Place};

const NONE: Modifiers = Modifiers {
    command: false,
    ..COMMAND
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..COMMAND
};
const SECOND: Duration = Duration::from_secs(1);

/// A test with a clock of its own.
struct Held {
    t: Test,
    now: Instant,
}

impl Held {
    fn new() -> Self {
        Self::of(Test::new())
    }

    fn of(mut t: Test) -> Self {
        let now = Instant::now();
        t.studio.pretend_time = Some(now);
        Self { t, now }
    }

    fn wait(&mut self, time: Duration) {
        self.now += time;
        self.t.studio.pretend_time = Some(self.now);
        self.t.studio.set_time(self.now);
        self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    /// Command goes down, as the window reports it.
    fn press(&mut self) {
        self.t.studio.command_pressed();
        self.t.send(Event::ModifiersChanged(COMMAND));
    }

    fn let_go(&mut self) {
        self.t.send(Event::ModifiersChanged(NONE));
    }

    fn hold(&mut self) {
        self.press();
        self.wait(SECOND);
    }

    fn rows(&self) -> Vec<(String, String)> {
        self.t.studio.shortcut_panel.rows()
    }

    fn names(&self) -> Vec<String> {
        self.rows().into_iter().map(|(_, name)| name).collect()
    }

    fn is_shown(&self) -> bool {
        !self.rows().is_empty()
    }

    fn keys_for(&self, name: &str) -> Option<String> {
        let mut rows = self.rows().into_iter();
        rows.find(|(_, other)| other == name).map(|(keys, _)| keys)
    }
}

#[test]
fn holding_command_for_a_second_shows_it_and_letting_go_takes_it_away() {
    let mut held = Held::new();
    held.press();
    held.wait(SECOND - Duration::from_millis(1));
    assert!(!held.is_shown());
    assert_eq!(
        held.t.studio.wake_at(held.now),
        Wake::After(Duration::from_millis(1))
    );
    held.wait(Duration::from_millis(1));
    assert_eq!(held.keys_for("Undo"), None, "there is nothing to undo");
    assert_eq!(held.keys_for("Play"), Some("Space".into()));
    assert_eq!(held.keys_for("Save"), Some("⌘S".into()));
    assert!(held.rows().len() <= 24);
    let area = held.t.studio.shortcut_panel.area().unwrap();
    assert!(
        area.y > held.t.size.h / 2.0,
        "it is in the lower part: {area:?}"
    );
    held.let_go();
    assert!(!held.is_shown());
}

#[test]
fn a_quick_shortcut_never_shows_it() {
    let mut held = Held::new();
    held.press();
    held.wait(Duration::from_millis(100));
    held.t.shortcut('s');
    held.wait(SECOND);
    assert!(!held.is_shown());
    assert_eq!(held.t.studio.wake_at(held.now), Wake::Never);
}

#[test]
fn a_shortcut_pressed_while_it_shows_works_and_it_goes() {
    let mut held = Held::new();
    held.hold();
    let before = held.t.notes().len();
    held.t.click(60, 0);
    assert!(!held.is_shown(), "a click takes it away");
    held.hold();
    assert_eq!(held.keys_for("Undo"), Some("⌘Z".into()));
    held.t.shortcut('z');
    assert!(!held.is_shown());
    assert_eq!(held.t.notes().len(), before);
    held.wait(SECOND);
    assert!(!held.is_shown(), "only another press brings it back");
}

#[test]
fn a_click_a_scroll_a_drag_and_shift_keep_it_away() {
    let point = [300.0, 500.0];
    let events = [
        Event::PointerDown {
            point,
            clicks: 1,
            modifiers: COMMAND,
        },
        Event::SecondaryDown {
            point,
            modifiers: COMMAND,
        },
        Event::Scroll {
            point,
            delta: [0.0, 10.0],
        },
        Event::Zoom {
            point,
            amount: [1.1, 1.0],
        },
        Event::PointerCancel,
        Event::ModifiersChanged(SHIFT),
    ];
    for event in events {
        let mut held = Held::new();
        held.press();
        held.t.send(event.clone());
        held.wait(SECOND);
        assert!(!held.is_shown(), "{event:?}");
    }
}

#[test]
fn command_pressed_during_a_drag_brings_nothing() {
    let mut held = Held::new();
    let point = held.t.point(60, 0, 0.5);
    held.t.down(point);
    held.hold();
    assert!(!held.is_shown());
}

#[test]
fn a_press_that_began_in_another_app_brings_nothing() {
    let mut held = Held::new();
    // Only the modifiers are heard of, without the key going down here.
    held.t.send(Event::ModifiersChanged(COMMAND));
    held.wait(SECOND);
    assert!(!held.is_shown());
    held.press();
    held.t.studio.set_window_active(false);
    held.wait(SECOND);
    assert!(!held.is_shown(), "another app came in front");
}

#[test]
fn the_grid_comes_first_and_the_users_own_keys_are_shown() {
    let mut held = Held::new();
    held.t.click(60, 0);
    held.t.studio.shortcuts.set(
        ActionId::Note(NoteAction::Quantise),
        Some(crate::actions::Keys::read("cmd+j").unwrap()),
    );
    held.hold();
    let names = held.names();
    let place = |name: &str| names.iter().position(|other| other == name).unwrap();
    assert!(place("Choose all notes") < place("Save"), "{names:?}");
    assert_eq!(held.keys_for("Quantise"), Some("⌘J".into()));
}

#[test]
fn the_timeline_lists_what_it_does_with_clips() {
    let mut held = Held::new();
    held.t.click(60, 0);
    held.t.click_clip(0);
    held.hold();
    let names = held.names();
    let place = |name: &str| names.iter().position(|other| other == name);
    for near in [
        "Duplicate the clip",
        "Loop the chosen clip",
        "Show the whole song",
    ] {
        let near = place(near).unwrap_or_else(|| panic!("no {near}: {names:?}"));
        assert!(near < place("Save").unwrap(), "{names:?}");
    }
}

#[test]
fn a_small_window_has_one_column_with_nothing_cut_off() {
    let mut held = Held::new();
    let size = Size::new(SMALLEST.0, SMALLEST.1);
    held.t.size = size;
    held.t.studio.layout(size, &mut held.t.text);
    held.t.click(60, 0);
    held.hold();
    let panel = &held.t.studio.shortcut_panel;
    assert_eq!(panel.columns(), 1);
    assert!(panel.rows().len() >= 8, "{}", panel.rows().len());
    // Both what is for the grid and what works everywhere.
    let names = held.names();
    for name in ["Duplicate", "Play", "Undo"] {
        assert!(names.contains(&name.to_owned()), "no {name}: {names:?}");
    }
    let area = panel.area().unwrap();
    assert!(area.x >= 0.0 && area.x + area.w <= size.w, "{area:?}");
    assert!(area.y >= 52.0 && area.y + area.h <= size.h, "{area:?}");
}

#[test]
fn a_wide_window_has_more_columns() {
    let mut held = Held::new();
    held.t.click(60, 0);
    held.hold();
    assert!(held.t.studio.shortcut_panel.columns() > 1);
}

#[test]
fn it_takes_no_clicks_and_never_gets_the_keyboard() {
    let mut held = Held::new();
    let focus = held.t.studio.tree.focused();
    held.hold();
    assert_eq!(held.t.studio.tree.focused(), focus);
    let area = held.t.studio.shortcut_panel.area().unwrap();
    let point = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    let under = held.t.studio.tree.hit_test(point);
    held.let_go();
    assert_eq!(held.t.studio.tree.hit_test(point), under);
}

#[test]
fn it_fades_in_unless_the_mac_asks_for_less_movement() {
    for (motion, fades) in [(Motion::Full, true), (Motion::FadesOnly, false)] {
        let mut held = Held::new();
        held.t.studio.set_motion(motion);
        held.hold();
        let first = held.t.studio.shortcut_panel.opacity();
        assert_eq!(first < 1.0, fades, "{motion:?} {first}");
        held.wait(FADE);
        assert_eq!(held.t.studio.shortcut_panel.opacity(), 1.0);
    }
}

#[test]
fn it_does_not_show_over_the_box_that_finds_actions() {
    let mut held = Held::new();
    held.t.shortcut('k');
    held.hold();
    assert!(!held.is_shown());
}

#[test]
fn the_help_menu_turns_it_off_and_that_is_remembered() {
    let folder = Folder::new();
    let mut held = Held::of(Test::with_folder(Some(&folder.join("Data"))));
    let choice = |t: &mut Test| {
        let menus = t.studio.menus(false);
        let help = menus.into_iter().find(|menu| menu.title == "Help").unwrap();
        help.items
            .into_iter()
            .find_map(|item| match item {
                fq_platform::menu::Item::Choice {
                    id, name, ticked, ..
                } if name == "Show shortcuts while I hold ⌘" => Some((id, ticked)),
                _ => None,
            })
            .unwrap()
    };
    let (id, ticked) = choice(&mut held.t);
    assert!(ticked);
    assert_eq!(menu_bar::chosen(id), Some(ActionId::HeldShortcuts));
    held.t.studio.choose_from_menu(id, &mut held.t.text);
    assert!(!choice(&mut held.t).1);
    held.hold();
    assert!(!held.is_shown());

    let mut again = Held::of(Test::with_folder(Some(&folder.join("Data"))));
    assert!(!choice(&mut again.t).1);
    again.hold();
    assert!(!again.is_shown());
    // Find does it by keyboard.
    again.let_go();
    again
        .t
        .studio
        .run(ActionId::HeldShortcuts, false, &mut again.t.text);
    again.hold();
    assert!(again.is_shown());
}

#[test]
fn it_shows_in_whichever_window_has_the_keyboard() {
    for place in Place::OWN {
        let mut held = Held::new();
        held.t.studio.toggle_window(place, &mut held.t.text);
        held.t.studio.set_front(place, &mut held.t.text);
        held.hold();
        let area = held.t.studio.shortcut_panel.area().expect("it shows");
        let tab = place.tab().expect("a window of its own");
        let window = held.t.studio.windows.areas()[tab].expect("it is open");
        assert!(window.contains([area.x, area.y]), "{place:?}: {area:?}");
        assert!(
            area.x + area.w <= window.x + window.w,
            "{place:?}: {area:?}"
        );
    }
}
