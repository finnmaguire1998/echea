//! Typing a note's values and tidying up, as a person would.

use fq_model::{Command, Note};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::{
    text_field::TextField,
    tree::{Event, Key, Modifiers, Size},
};

use super::tests::Test;
use crate::{actions::ActionId, piano_roll::NoteAction};

/// One note, middle C on the first step, which is chosen.
fn one_note() -> Test {
    let mut t = Test::new();
    t.close_instruments();
    t.click(60, 0);
    t
}

fn notes(t: &Test) -> Vec<Note> {
    let mut notes: Vec<_> = t.studio.song().notes().map(|(_, note)| note).collect();
    notes.sort_by_key(|note| (note.start, note.pitch));
    notes
}

fn shown(t: &Test) -> [String; 4] {
    t.studio.info.boxes.map(|id| {
        let field = t.studio.tree.get::<TextField>(id).unwrap();
        field.text().to_owned()
    })
}

fn type_in(t: &mut Test, at: usize, typed: &str) {
    t.click_on(t.studio.info.boxes[at]);
    t.send(Event::Text(typed.into()));
}

fn enter(t: &mut Test, at: usize, typed: &str) {
    type_in(t, at, typed);
    t.key(Key::Enter);
}

#[test]
fn the_line_shows_the_chosen_note() {
    let t = one_note();
    assert_eq!(shown(&t), ["1.1.1", "1", "C4", "100"]);
}

#[test]
fn return_changes_the_note_and_is_one_step_to_undo() {
    let mut t = one_note();
    for (at, typed) in [(0, "1.2.3"), (1, "4"), (2, "C#3"), (3, "90")] {
        enter(&mut t, at, typed);
    }
    let expected = Note {
        pitch: 49,
        start: 6 * STEP,
        length: 4 * STEP,
        velocity: 90,
    };
    assert_eq!(notes(&t), [expected]);
    assert_eq!(shown(&t), ["1.2.3", "4", "C♯3", "90"]);
    assert!(t.undo());
    assert_eq!(notes(&t)[0].velocity, 100);
    assert_eq!(notes(&t)[0].pitch, 49);
}

#[test]
fn several_notes_share_a_value_or_show_a_dash() {
    let mut t = one_note();
    t.click(64, 4);
    t.shortcut('a');
    assert_eq!(shown(&t), ["–", "1", "–", "100"]);
    enter(&mut t, 2, "+5");
    let pitches: Vec<_> = notes(&t).iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, [65, 69]);
    enter(&mut t, 3, "-5");
    assert!(notes(&t).iter().all(|note| note.velocity == 95));
    enter(&mut t, 1, "2");
    assert!(notes(&t).iter().all(|note| note.length == 2 * STEP));
}

#[test]
fn if_one_note_cannot_go_that_far_none_do() {
    let mut t = one_note();
    t.click(64, 4);
    t.shortcut('a');
    let before = notes(&t);
    for (at, typed) in [(2, "+64"), (3, "+30"), (1, "40"), (2, "H")] {
        enter(&mut t, at, typed);
        assert_eq!(notes(&t), before, "{typed}");
        assert!(t.studio.note_message.is_some(), "{typed}");
    }
}

#[test]
fn leaving_a_box_without_return_changes_nothing() {
    let mut t = one_note();
    type_in(&mut t, 3, "12");
    t.key(Key::Escape);
    assert_eq!(notes(&t)[0].velocity, 100);
    assert_eq!(shown(&t)[3], "100");
}

#[test]
fn tab_goes_to_the_next_box_and_space_does_not_play() {
    let mut t = one_note();
    type_in(&mut t, 2, "D4");
    t.key(Key::Tab);
    assert_eq!(notes(&t)[0].pitch, 62);
    assert_eq!(t.studio.tree.focused(), Some(t.studio.info.boxes[3]));
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    t.send(Event::Text("70".into()));
    t.key(Key::Enter);
    assert_eq!(notes(&t)[0].velocity, 70);
}

/// Adds a note of this many ticks.
fn add(t: &mut Test, pitch: u8, start: i64, length: i64, velocity: u8) {
    let (clip, id) = (t.studio.tracks.clip.unwrap(), t.studio.song().new_note_id());
    let note = Note {
        pitch,
        start,
        length,
        velocity,
    };
    let added = t.studio.history.apply(Command::AddNote(clip, id, note));
    added.unwrap();
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
}

fn tidy(t: &mut Test) {
    t.send(Event::KeyDown {
        key: Key::Escape,
        modifiers: Modifiers::default(),
        repeat: false,
    });
    let action = ActionId::Note(NoteAction::Tidy);
    t.studio.history.end_step();
    t.studio.note_step = None;
    t.studio.run(action, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn tidying_takes_doubled_and_very_short_notes_and_unticked_ones_stay() {
    let mut t = one_note();
    add(&mut t, 62, 4 * STEP, STEP / 8, 100);
    add(&mut t, 62, 4 * STEP + STEP / 8, STEP, 60);
    add(&mut t, 64, 8 * STEP, STEP / 8, 10);
    let before = notes(&t);
    tidy(&mut t);
    assert!(t.studio.is_tidying());
    assert_eq!(notes(&t), before);
    t.click_on(t.studio.info.short);
    t.click_on(t.studio.info.tidy);
    assert!(!t.studio.is_tidying());
    // The louder of the two stays.
    let pitches: Vec<_> = notes(&t).iter().map(|note| note.pitch).collect();
    assert_eq!(pitches, [60, 62, 64]);
    assert_eq!(notes(&t)[1].velocity, 100);
    assert!(t.undo());
    assert_eq!(notes(&t), before);
}

#[test]
fn cancel_and_escape_change_nothing_and_tidy_notes_are_said_to_be_so() {
    let mut t = one_note();
    tidy(&mut t);
    assert!(!t.studio.is_tidying());
    let said = t.studio.note_message.as_deref();
    assert_eq!(said, Some("These notes are already tidy."));
    add(&mut t, 64, 8 * STEP, STEP / 8, 10);
    let before = notes(&t);
    tidy(&mut t);
    t.click_on(t.studio.info.cancel);
    assert!(!t.studio.is_tidying());
    tidy(&mut t);
    t.key(Key::Escape);
    assert!(!t.studio.is_tidying());
    assert_eq!(notes(&t), before);
}

#[test]
fn a_narrow_window_has_one_button_that_shows_the_boxes() {
    let mut t = one_note();
    t.size = Size { w: 640.0, h: 420.0 };
    t.studio.layout(t.size, &mut t.text);
    let [first, last] = [0, 3].map(|i| t.studio.info.boxes[i]);
    t.click_on(t.studio.info.values_button());
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    for id in [first, last] {
        let field = t.studio.tree.rect(id);
        assert!(
            field.w > 0.0 && field.x + field.w <= roll.x + roll.w,
            "{field:?}"
        );
    }
    enter(&mut t, 3, "90");
    assert_eq!(notes(&t)[0].velocity, 90);
}

#[test]
fn tab_out_of_the_boxes_still_uses_what_was_typed() {
    let mut t = one_note();
    type_in(&mut t, 3, "90");
    t.key(Key::Tab);
    assert_eq!(notes(&t)[0].velocity, 90);
    type_in(&mut t, 0, "1.2.1");
    t.send(Event::KeyDown {
        key: Key::Tab,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!(notes(&t)[0].start, 4 * STEP);
}

#[test]
fn over_a_short_grid_the_line_keeps_clear_of_reshape() {
    let mut t = one_note();
    t.size = Size { w: 640.0, h: 420.0 };
    t.studio.layout(t.size, &mut t.text);
    t.choose_action(NoteAction::Reshape);
    let panel = t.studio.tree.rect(t.studio.reshape.panel);
    let values = t.studio.tree.rect(t.studio.info.values_button());
    assert!(panel.w > 0.0 && values.w > 0.0);
    assert!(values.x + values.w <= panel.x, "{values:?} {panel:?}");
    t.click_on(t.studio.info.values_button());
    for id in t.studio.info.boxes {
        let field = t.studio.tree.rect(id);
        assert!(field.x >= 0.0 && field.x + field.w <= panel.x, "{field:?}");
    }
}
