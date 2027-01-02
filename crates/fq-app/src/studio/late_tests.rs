//! Makes tracks sound a little earlier or later in the Mixer, as a person would.

use fq_model::TrackInfo;
use fq_ui::{look, tree::Modifiers};

use super::{tests::Test, *};
use crate::{late_field::LateField, mixer_effects as fx};

const COMMAND: Modifiers = Modifiers {
    command: true,
    shift: false,
    word: false,
    control: false,
};

impl Test {
    fn lates(&self) -> Vec<i16> {
        self.infos().iter().map(|info| info.late).collect()
    }

    fn late_field(&self, place: usize) -> &LateField {
        let id = self.strip(place).late;
        self.studio.tree.get(id).unwrap()
    }

    /// What the strip at this place shows.
    fn late_shown(&mut self, place: usize) -> String {
        self.studio.layout(self.size, &mut self.text);
        self.late_field(place).shown().0
    }

    /// Presses a key for each letter, as the window sends them.
    fn type_keys(&mut self, letters: &str) {
        for letter in letters.chars() {
            self.key(Key::Character(letter));
            self.send(Event::Text(letter.into()));
        }
    }

    /// Clicks the field of a strip, types this and presses Return.
    fn type_late(&mut self, place: usize, letters: &str) {
        self.click_on(self.strip(place).late);
        self.type_keys(letters);
        self.key(Key::Enter);
    }
}

#[test]
fn a_drag_moves_a_track_in_tenths_as_one_step() {
    let mut t = Test::mixing();
    assert_eq!(t.late_shown(0), "0 ms");
    let id = t.strip(0).late;
    let from = t.middle(id);
    t.down(from);
    for x in [2.0, 5.0, 12.0, 37.0] {
        t.send(Event::PointerMove {
            point: [from[0] + x, from[1]],
        });
    }
    assert_eq!(t.lates(), [37, 0, 0]);
    assert_eq!(t.status(), "A: 3.7 ms late");
    assert_eq!(t.late_shown(0), "+3.7 ms");
    t.send(Event::PointerMove {
        point: [from[0] - 20.0, from[1]],
    });
    assert_eq!(t.status(), "A: 2.0 ms early");
    t.send(Event::PointerUp { point: from });
    assert_eq!(t.late_shown(0), "−2.0 ms");
    assert!(!t.late_field(0).is_typing(), "it was not a click");
    t.undo();
    assert_eq!(t.lates(), [0; 3], "one step");
    t.redo();
    assert_eq!(t.lates(), [-20, 0, 0]);
}

#[test]
fn a_drag_reaches_both_ends_and_goes_no_further() {
    let mut t = Test::mixing();
    let id = t.strip(1).late;
    t.pull(id, [300.0, 0.0]);
    assert_eq!(t.lates()[1], TrackInfo::MOST_LATE);
    t.pull(id, [-9_000.0, 0.0]);
    assert_eq!(t.lates()[1], -TrackInfo::MOST_LATE);
}

#[test]
fn a_number_can_be_typed() {
    let mut t = Test::mixing();
    for (typed, late) in [
        ("-12.5", -125),
        ("7", 70),
        ("+0.1", 1),
        ("3,4", 34),
        ("−2", -20),
        ("250", 1_000),
        ("-999", -1_000),
        ("x1y2z", 120),
    ] {
        t.type_late(0, typed);
        assert_eq!(t.lates(), [late, 0, 0], "{typed}");
    }
    // None of these is a number, so it stays.
    for typed in ["", "-", ".", "+"] {
        t.type_late(0, typed);
        assert_eq!(t.lates(), [120, 0, 0], "{typed}");
    }
    t.click_on(t.strip(0).late);
    t.type_keys("55");
    t.key(Key::Escape);
    assert_eq!(t.lates()[0], 120, "Escape gives up");
    t.click_on(t.strip(0).late);
    t.type_keys("55");
    t.click_on(t.strip(1).name);
    assert_eq!(t.lates()[0], 550, "a click elsewhere keeps it");
}

#[test]
fn a_double_click_puts_it_back_to_0() {
    let mut t = Test::mixing();
    t.type_late(2, "-40");
    t.twice(t.strip(2).late);
    assert_eq!(t.lates(), [0; 3]);
    assert_eq!(t.status(), "C: On time");
    assert!(!t.late_field(2).is_typing());
    t.undo();
    assert_eq!(t.lates(), [0, 0, -400], "one step");
}

#[test]
fn the_keys_change_it() {
    let mut t = Test::mixing();
    t.focus(t.strip(1).late);
    for (key, late) in [
        (Key::Up, 1),
        (Key::Right, 2),
        (Key::PageUp, 12),
        (Key::Down, 11),
        (Key::Left, 10),
        (Key::PageDown, 0),
        (Key::Down, -1),
        (Key::Home, -1_000),
        (Key::Down, -1_000),
        (Key::End, 1_000),
    ] {
        t.key(key);
        assert_eq!(t.lates(), [0, late, 0], "{key:?}");
    }
    t.key(Key::Enter);
    t.type_keys("-1.5");
    t.key(Key::Backspace);
    t.key(Key::Enter);
    assert_eq!(t.lates()[1], -10);
    t.key(Key::Enter);
    t.type_keys("0");
    t.key(Key::Tab);
    assert_eq!(t.lates(), [0; 3], "Tab keeps what was typed");
}

#[test]
fn typing_it_never_edits_or_plays_notes() {
    let mut t = Test::mixing();
    t.click_on(t.strip(1).late);
    let before = t.studio.song().clone();
    for letter in ['a', 'c', 'x', 'v', 'd'] {
        t.send(Event::KeyDown {
            key: Key::Character(letter),
            modifiers: COMMAND,
            repeat: false,
        });
    }
    t.key(Key::Delete);
    assert_eq!(t.studio.song(), &before);
    assert!(!t.studio.grid_has_keys(ActionId::Note(NoteAction::Copy)));
}

#[test]
fn several_chosen_tracks_keep_their_distance() {
    let mut t = Test::mixing();
    t.type_late(2, "95");
    t.click_on(t.strip(1).name);
    let point = t.middle(t.strip(2).name);
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: COMMAND,
    });
    t.send(Event::PointerUp { point });
    t.type_late(1, "10");
    assert_eq!(t.lates(), [0, 100, 1_000], "the end");
    assert_eq!(t.status(), "B: 10.0 ms late, and 1 more track");
    t.type_late(1, "2");
    assert_eq!(t.lates(), [0, 20, 970], "as if there were no end");
    t.studio.option_held = true;
    t.studio.set_late(1, 50);
    assert_eq!(t.lates(), [0, 50, 970], "Option is for one");
}

#[test]
fn a_copied_track_keeps_it() {
    let mut t = Test::mixing();
    t.type_late(1, "-3.5");
    t.studio.change_tracks(
        crate::track_list::Request::Menu(1, crate::track_list::Choice::Duplicate),
        None,
        &mut t.text,
    );
    assert_eq!(t.lates(), [0, -35, -35, 0]);
}

#[test]
fn the_longest_number_fits_and_volumes_are_as_high_as_before() {
    for size in [(640.0, 420.0), (900.0, 700.0), (1280.0, 800.0)] {
        let mut t = Test::mixing();
        t.resize(size);
        for (typed, shown) in [("-100", "−100.0"), ("100", "+100.0")] {
            t.type_late(1, typed);
            // A low window has no room for the unit.
            let unit = if size.1 < 500.0 { "" } else { " ms" };
            assert_eq!(t.late_shown(1), format!("{shown}{unit}"), "{size:?}");
            let (_, width) = t.late_field(1).shown();
            let rect = t.studio.tree.rect(t.strip(1).late);
            assert!(width <= rect.w, "{size:?}: {width} in {}", rect.w);
        }
        let strip = t.studio.mixer.strip_area(&t.studio.tree, 1);
        let late = t.studio.tree.rect(t.strip(1).late);
        assert!(t.is_visible(t.strip(1).late), "{size:?}");
        // The name, pan and buttons, the value and the line below it, as before.
        let without_effects = strip.h - 74.0 - 36.0;
        let listed = without_effects - fx::HEIGHT >= 140.0;
        let height = t.studio.tree.rect(t.strip(1).fader).h;
        let expected = without_effects - if listed { fx::HEIGHT } else { 0.0 };
        assert_eq!(height, expected, "{size:?}");
        if !listed {
            // It shares the line with the volume.
            let value = t.text.layout("−59.9", look::SMALL_TEXT, None);
            let room = late.x - strip.x;
            assert!(value.width() <= room, "{} in {room}", value.width());
        }
    }
}
