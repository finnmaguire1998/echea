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
