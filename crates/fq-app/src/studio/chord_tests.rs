//! Placing, naming and changing whole chords in the note view.

use fq_model::ChordKind;
use fq_ui::tree::{Event, Key, Modifiers};

use super::tests::Test;
use crate::{
    actions::{ActionId, KeyChoice},
    piano_roll::{ChordChange, NoteAction, PianoRoll},
};

fn act(t: &mut Test, action: ActionId) {
    t.studio.run(action, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

fn note(t: &mut Test, action: NoteAction) {
    act(t, ActionId::Note(action));
}

fn pitches(t: &Test) -> Vec<u8> {
    let mut pitches: Vec<_> = t.notes().iter().map(|(pitch, ..)| *pitch).collect();
    pitches.sort_unstable();
    pitches
}

/// The names above the notes, and where they are in the window.
fn names(t: &Test) -> Vec<(String, [f32; 2])> {
    let roll = t.studio.tree.get::<PianoRoll>(t.studio.ids.roll);
    let rect = t.studio.tree.rect(t.studio.ids.roll);
    roll.expect("the roll").chord_names(rect)
}

fn named(t: &Test) -> Vec<String> {
    names(t).into_iter().map(|(name, _)| name).collect()
}

/// Placing chords, in C major.
fn placing() -> Test {
    let mut t = Test::new();
    act(&mut t, ActionId::Key(KeyChoice::Root(0)));
    note(&mut t, NoteAction::Chords);
    t
}

#[test]
fn one_click_places_the_keys_chord_as_one_step_and_names_it() {
    let mut t = placing();
    t.click(62, 0);
    assert_eq!(pitches(&t), [62, 65, 69]);
    assert_eq!(named(&t), ["Dm"]);
    assert!(t.undo());
    assert!(t.notes().is_empty());
}

#[test]
fn the_next_chord_can_have_more_notes_be_turned_and_spread() {
    let mut t = placing();
    note(&mut t, NoteAction::ChordSize);
    t.click(60, 0);
    assert_eq!(pitches(&t), [60, 64, 67, 71]);
    assert!(t.undo());
    note(&mut t, NoteAction::ChordTurn);
    t.click(60, 0);
    assert_eq!(pitches(&t), [64, 67, 71, 72]);
}

#[test]
fn enter_places_a_chord_by_keyboard() {
    let mut t = placing();
    t.click(60, 0);
    // None are chosen, so the arrows move the keyboard.
    t.key(Key::Escape);
    t.key(Key::Right);
    t.key(Key::Right);
    t.key(Key::Right);
    t.key(Key::Right);
    t.key(Key::Right);
    t.key(Key::Enter);
    assert_eq!(t.notes().len(), 6);
}

#[test]
fn without_the_tool_a_click_still_adds_one_note() {
    let mut t = Test::new();
    t.click(60, 0);
    assert_eq!(pitches(&t), [60]);
    assert!(named(&t).is_empty());
}

#[test]
fn an_unclear_chord_is_left_unnamed() {
    let mut t = Test::new();
    for pitch in [60, 61, 62] {
        t.click(pitch, 0);
    }
    assert!(named(&t).is_empty());
}

#[test]
fn clicking_the_name_opens_its_menu() {
    let mut t = placing();
    t.click(60, 0);
    let (_, point) = names(&t)[0].clone();
    t.down(point);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.tree.popup().is_some());
    assert_eq!(pitches(&t), [60, 64, 67], "clicking it changes nothing");
}

/// Opens the menu from the chord's name and chooses the item that is `down` from the first
/// that can be chosen.
fn choose(t: &mut Test, down: usize) {
    let (_, point) = names(t)[0].clone();
    t.down(point);
    t.send(Event::PointerUp { point });
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.tree.popup().is_some());
    for _ in 0..=down {
        t.key(Key::Down);
    }
    t.key(Key::Enter);
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn changing_a_chord_is_one_step_and_keeps_its_times() {
    let mut t = placing();
    t.click(60, 0);
    let times: Vec<_> = t.notes().iter().map(|n| (n.1, n.2)).collect();
    let major7 = ChordKind::ALL
        .iter()
        .position(|kind| *kind == ChordKind::Major7);
    choose(&mut t, major7.expect("it is a kind"));
    assert_eq!(pitches(&t), [60, 64, 67, 71]);
    assert!(t.notes().iter().all(|n| (n.1, n.2) == times[0]));
    assert_eq!(named(&t), ["Cmaj7"]);
    assert!(t.undo());
    assert_eq!(pitches(&t), [60, 64, 67]);
    // The first inversion comes after every kind.
    choose(&mut t, ChordKind::ALL.len() + 1);
    assert_eq!(pitches(&t), [64, 67, 72]);
    assert_eq!(named(&t), ["C/E"]);
}

#[test]
fn a_chord_tried_from_the_row_is_heard_and_is_what_the_next_click_places() {
    let mut t = placing();
    // The second of them, D minor.
    note(&mut t, NoteAction::ChordTry);
    note(&mut t, NoteAction::ChordTry);
    assert!(t.notes().is_empty(), "trying adds nothing");
    t.click(60, 0);
    assert_eq!(pitches(&t), [62, 65, 69]);
    assert_eq!(named(&t), ["Dm"]);
}

fn change(t: &mut Test, kind: ChordKind) {
    t.studio.history.end_step();
    t.studio.note_step = None;
    let ids: Vec<_> = t.studio.song().notes().map(|(id, _)| id).collect();
    let roll = t.studio.tree.get_mut::<PianoRoll>(t.studio.ids.roll);
    roll.expect("the roll")
        .change_chord(&ids, ChordChange::Kind(kind));
    t.studio.edit_notes();
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn a_bass_note_under_a_chord_stays_when_the_chord_changes() {
    let mut t = Test::new();
    for pitch in [48, 60, 64, 67] {
        t.click(pitch, 0);
    }
    change(&mut t, ChordKind::Minor);
    assert_eq!(pitches(&t), [48, 60, 63, 67]);
    change(&mut t, ChordKind::Minor7);
    assert_eq!(pitches(&t), [48, 60, 63, 67, 70]);
    change(&mut t, ChordKind::Major);
    assert_eq!(pitches(&t), [48, 60, 64, 67]);
}

#[test]
fn notes_at_different_times_are_not_changed_as_one_chord() {
    let mut t = Test::new();
    for (step, pitch) in [(0, 60), (2, 64), (4, 67)] {
        t.click(pitch, step);
    }
    note(&mut t, NoteAction::ChooseAll);
    let before = t.notes();
    assert!(!t.usable().contains(&NoteAction::ChangeChord));
    change(&mut t, ChordKind::Minor);
    assert_eq!(t.notes(), before);
}

#[test]
fn trying_past_the_last_chord_goes_back_to_the_clicked_row() {
    let mut t = placing();
    for _ in 0..8 {
        note(&mut t, NoteAction::ChordTry);
    }
    t.click(64, 0);
    assert_eq!(pitches(&t), [64, 67, 71]);
}

#[test]
fn a_name_takes_no_click_while_chords_are_not_being_placed() {
    let mut t = placing();
    t.click(60, 0);
    note(&mut t, NoteAction::Chords);
    let (_, point) = names(&t)[0].clone();
    t.down(point);
    t.send(Event::PointerUp { point });
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.tree.popup().is_none());
    // A right click still opens its menu.
    t.send(Event::SecondaryDown {
        point,
        modifiers: Modifiers::default(),
    });
    assert!(t.studio.tree.popup().is_some());
}

#[test]
fn one_click_places_a_chord_with_draw_as_it_first_is() {
    let mut t = Test::as_opened(None);
    act(&mut t, ActionId::Key(KeyChoice::Root(0)));
    note(&mut t, NoteAction::Chords);
    t.click(60, 0);
    assert_eq!(pitches(&t), [60, 64, 67]);
}

#[test]
fn placing_a_chord_leaves_the_notes_there_as_they_are() {
    // A later note, and one that already sounds, of the chord's E.
    for (from, to, click) in [(1, 1, 0), (0, 5, 2)] {
        let mut t = Test::new();
        act(&mut t, ActionId::Key(KeyChoice::Root(0)));
        let points = (t.point(64, from, 0.1), t.point(64, to, 0.9));
        t.drag(points.0, points.1);
        // So that the chord is long.
        let points = (t.point(72, 0, 0.1), t.point(72, 7, 0.9));
        t.drag(points.0, points.1);
        note(&mut t, NoteAction::Chords);
        let before = t.notes();
        t.click(60, click);
        let after = t.notes();
        assert!(
            before.iter().all(|n| after.contains(n)),
            "{before:?} {after:?}"
        );
        assert!(after.len() > before.len());
    }
}

#[test]
fn enter_on_a_row_outside_the_key_places_a_chord_of_the_key() {
    let mut t = placing();
    act(&mut t, ActionId::Key(KeyChoice::Keep));
    t.click(60, 0);
    t.key(Key::Escape);
    for _ in 0..5 {
        t.key(Key::Right);
    }
    t.key(Key::Up);
    t.key(Key::Enter);
    let key = fq_model::Key::new(0, fq_model::Scale::Major);
    assert_eq!(t.notes().len(), 6);
    assert!(
        pitches(&t).iter().all(|pitch| key.contains(*pitch)),
        "{:?}",
        pitches(&t)
    );
}

fn roll(t: &Test) -> &PianoRoll {
    let roll = t.studio.tree.get::<PianoRoll>(t.studio.ids.roll);
    roll.expect("the roll")
}

#[test]
fn the_chord_under_the_pointer_is_shown_before_it_is_placed() {
    let mut t = placing();
    t.scroll_to(62, 0);
    let point = t.point(62, 0, 0.5);
    t.send(Event::PointerMove { point });
    let size = t.studio.tree.rect(t.studio.ids.roll);
    let size = fq_ui::tree::Size {
        w: size.w,
        h: size.h,
    };
    assert_eq!(roll(&t).previewed(size), [62, 65, 69]);
    assert!(t.notes().is_empty());
}

#[test]
fn clicking_a_chord_in_the_row_tries_it() {
    let mut t = placing();
    let chips = roll(&t).chord_chips(t.studio.tree.rect(t.studio.ids.roll));
    let point = chips[4];
    t.down(point);
    t.send(Event::PointerUp { point });
    assert!(t.notes().is_empty());
    t.click(60, 0);
    assert_eq!(named(&t), ["G"]);
}

#[test]
fn the_name_menu_spreads_a_chord_out() {
    let mut t = placing();
    t.click(60, 0);
    choose(&mut t, ChordKind::ALL.len() + 3);
    assert_eq!(pitches(&t), [60, 67, 76]);
    assert_eq!(named(&t), ["C"]);
}

#[test]
fn more_can_change_the_chosen_chord() {
    let mut t = placing();
    t.click(60, 0);
    note(&mut t, NoteAction::ChangeChord);
    assert!(t.studio.tree.popup().is_some());
}

#[test]
fn the_row_and_the_menu_fit_the_smallest_window() {
    let mut t = placing();
    t.resize((640.0, 420.0));
    let rect = t.studio.tree.rect(t.studio.ids.roll);
    let chips = roll(&t).chord_chips(rect);
    assert_eq!(chips.len(), 7);
    for [x, y] in chips {
        assert!(x > 0.0 && x < 640.0 && y > 0.0 && y < 420.0, "{x} {y}");
    }
    note(&mut t, NoteAction::ChooseAll);
    t.click(60, 0);
    note(&mut t, NoteAction::ChangeChord);
    let (_, menu) = t.studio.tree.popup().expect("the chord's menu");
    assert!(menu.x >= 0.0 && menu.y >= 0.0, "{menu:?}");
    assert!(
        menu.x + menu.w <= 640.0 && menu.y + menu.h <= 420.0,
        "{menu:?}"
    );
}

#[test]
fn more_opens_the_chord_menu_and_it_stays() {
    let mut t = placing();
    t.click(60, 0);
    t.choose_action(NoteAction::ChangeChord);
    assert!(t.studio.tree.popup().is_some(), "the chord's menu");
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(pitches(&t), [60, 63, 67]);
}
