//! The song's key, in the window.

use fq_model::{Command, Key as SongKey, Note, Scale};
use fq_time::TICKS_PER_SIXTEENTH;
use fq_ui::{
    menu::MenuButton,
    tree::{Event, Key, Modifiers},
};

use super::tests::Test;
use crate::{
    actions::{ActionId, KeyChoice},
    piano_roll::NoteAction,
    reshape::ToolKind,
};

fn run(t: &mut Test, choice: KeyChoice) {
    act(t, ActionId::Key(choice));
}

fn act(t: &mut Test, action: ActionId) {
    t.studio.run(action, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

fn key_of(t: &Test) -> Option<SongKey> {
    t.studio.song().key()
}

fn face(t: &Test) -> String {
    let menu = t.studio.tree.get::<MenuButton>(t.studio.ids.key);
    menu.expect("this widget is a menu").face_text().to_string()
}

fn pitches(t: &Test) -> Vec<u8> {
    let mut notes: Vec<_> = t.studio.song().notes().map(|(_, note)| note).collect();
    notes.sort_by_key(|note| (note.start, note.pitch));
    notes.iter().map(|note| note.pitch).collect()
}

/// F major, with a note chosen on each of these pitches, one after another.
fn in_f(pitches: &[u8]) -> Test {
    let mut t = Test::new();
    for (step, pitch) in (0..).zip(pitches) {
        t.click(*pitch, step * 2);
    }
    run(&mut t, KeyChoice::Root(5));
    t
}

#[test]
fn there_is_no_key_until_one_is_chosen_and_each_choice_is_one_step() {
    let mut t = Test::new();
    assert_eq!((key_of(&t), face(&t)), (None, "No key".to_string()));
    run(&mut t, KeyChoice::Root(5));
    assert_eq!(key_of(&t), Some(SongKey::new(5, Scale::Major)));
    assert_eq!(face(&t), "F major");
    run(&mut t, KeyChoice::Scale(Scale::Minor));
    assert_eq!(face(&t), "F minor");
    run(&mut t, KeyChoice::None);
    assert_eq!(face(&t), "No key");
    act(&mut t, ActionId::Undo);
    assert_eq!(face(&t), "F minor");
    act(&mut t, ActionId::Undo);
    assert_eq!(face(&t), "F major");
}

#[test]
fn a_scale_alone_is_in_c() {
    let mut t = Test::new();
    run(&mut t, KeyChoice::Scale(Scale::Dorian));
    assert_eq!(face(&t), "C Dorian");
}

#[test]
fn choosing_from_the_menu_by_mouse_and_keys() {
    let mut t = Test::new();
    t.click_on(t.studio.ids.key);
    t.key(Key::Home);
    (0..6).for_each(|_| t.key(Key::Down));
    t.key(Key::Enter);
    assert_eq!(face(&t), "F major");
}

#[test]
fn move_to_the_key_takes_the_nearest_note_in_one_step() {
    let mut t = in_f(&[60, 61, 66, 71]);
    // With none chosen, all of them move.
    t.studio.roll().choose_none();
    act(&mut t, ActionId::Note(NoteAction::ToKey));
    assert_eq!(pitches(&t), [60, 60, 65, 70]);
    act(&mut t, ActionId::Undo);
    assert_eq!(pitches(&t), [60, 61, 66, 71]);
}

#[test]
fn move_to_the_key_has_nothing_to_do_without_one() {
    let mut t = Test::new();
    t.click(61, 0);
    assert!(
        t.studio
            .refusal(ActionId::Note(NoteAction::ToKey))
            .is_some()
    );
    run(&mut t, KeyChoice::Root(1));
    assert!(
        t.studio
            .refusal(ActionId::Note(NoteAction::ToKey))
            .is_some()
    );
    run(&mut t, KeyChoice::Root(0));
    assert!(
        t.studio
            .refusal(ActionId::Note(NoteAction::ToKey))
            .is_none()
    );
}

#[test]
fn notes_kept_in_key_are_added_and_dragged_on_to_it() {
    let mut t = in_f(&[]);
    run(&mut t, KeyChoice::Keep);
    // B is not in F major, and B flat is the lower of its neighbours.
    t.click(71, 0);
    assert_eq!(pitches(&t), [70]);
    // Dragged up to C sharp, it lands on the C below, unless Command is held.
    let drag = |t: &mut Test, modifiers: Modifiers| {
        let (from, to) = (t.point(70, 0, 0.5), t.point(73, 0, 0.5));
        t.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers,
        });
        t.send(Event::PointerMove { point: to });
        t.send(Event::PointerUp { point: to });
    };
    drag(&mut t, Modifiers::default());
    assert_eq!(pitches(&t), [72]);
    act(&mut t, ActionId::Undo);
    assert_eq!(pitches(&t), [70]);
    let command = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    drag(&mut t, command);
    assert_eq!(pitches(&t), [73]);
}

#[test]
fn a_painted_run_keeps_to_the_key() {
    let mut t = Test::with_notes(&[]);
    run(&mut t, KeyChoice::Root(5));
    run(&mut t, KeyChoice::Keep);
    // From B to C sharp over three steps, neither of which is in F major.
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    let (from, to) = (t.at(59, 100), t.at(61, 2 * TICKS_PER_SIXTEENTH + 100));
    t.drag_with(from, to, option);
    assert_eq!(pitches(&t), [58, 60, 60]);
}

#[test]
fn arrows_step_along_the_key_and_shift_still_moves_an_octave() {
    let mut t = in_f(&[69]);
    run(&mut t, KeyChoice::Keep);
    t.key(Key::Up);
    assert_eq!(pitches(&t), [70]);
    t.key(Key::Up);
    assert_eq!(pitches(&t), [72]);
    t.key(Key::Down);
    assert_eq!(pitches(&t), [70]);
    act(&mut t, ActionId::Note(NoteAction::OctaveUp));
    assert_eq!(pitches(&t), [82]);
}

#[test]
fn only_the_keys_rows_and_rows_with_notes_show() {
    let mut t = in_f(&[61]);
    let height = |t: &Test, low, high| t.cell(low, 0).y - t.cell(high, 0).y;
    let row = t.cell(60, 0).h;
    assert!((height(&t, 60, 65) - 5.0 * row).abs() < 0.01);
    run(&mut t, KeyChoice::Only);
    // C, C sharp with its note, D, E, F.
    assert!((height(&t, 60, 65) - 4.0 * row).abs() < 0.01);
    run(&mut t, KeyChoice::Only);
    assert!((height(&t, 60, 65) - 5.0 * row).abs() < 0.01);
}

#[test]
fn a_part_can_have_its_own_key() {
    let mut t = in_f(&[]);
    run(&mut t, KeyChoice::Part);
    run(&mut t, KeyChoice::Root(2));
    assert_eq!(key_of(&t), Some(SongKey::new(5, Scale::Major)));
    assert_eq!(face(&t), "D major");
    run(&mut t, KeyChoice::Part);
    assert_eq!(face(&t), "F major");
}

#[test]
fn a_narrow_window_has_the_key_as_one_icon() {
    let mut t = Test::new();
    let width = |t: &Test| t.studio.tree.rect(t.studio.ids.key).w;
    t.resize((1280.0, 800.0));
    assert!(width(&t) > 100.0);
    t.resize((640.0, 420.0));
    assert!(width(&t) < 30.0, "{}", width(&t));
    let tempo = t.studio.tree.rect(t.studio.ids.tempo);
    assert!(t.studio.tree.rect(t.studio.ids.key).x >= tempo.x + tempo.w);
    t.click_on(t.studio.ids.key);
    t.key(Key::Home);
    (0..6).for_each(|_| t.key(Key::Down));
    t.key(Key::Enter);
    assert_eq!(key_of(&t), Some(SongKey::new(5, Scale::Major)));
}

/// In C major, with a chord of these pitches chosen.
fn chord_in_c(pitches: &[u8]) -> Test {
    let mut t = Test::new();
    let clip = t
        .studio
        .song()
        .tracks()
        .next()
        .unwrap()
        .1
        .clips()
        .next()
        .unwrap()
        .0;
    for pitch in pitches {
        let note = Note {
            pitch: *pitch,
            start: 0,
            length: TICKS_PER_SIXTEENTH,
            velocity: 100,
        };
        t.studio
            .apply(Command::AddNote(clip, t.studio.song().new_note_id(), note));
    }
    run(&mut t, KeyChoice::Root(0));
    act(&mut t, ActionId::Note(NoteAction::ChooseAll));
    t
}

#[test]
fn move_to_the_key_never_loses_a_note() {
    for (chord, moved) in [
        (&[60, 61][..], &[60, 62][..]),
        (&[65, 66], &[65, 67]),
        // Both neighbours are taken, so it goes one further.
        (&[60, 61, 62], &[59, 60, 62]),
        (&[61, 63], &[60, 62]),
    ] {
        let mut t = chord_in_c(chord);
        act(&mut t, ActionId::Note(NoteAction::ToKey));
        assert_eq!(pitches(&t), moved, "{chord:?}");
        act(&mut t, ActionId::Undo);
        assert_eq!(pitches(&t), chord);
    }
}

#[test]
fn a_chord_that_steps_along_the_key_keeps_all_its_notes() {
    for (key, chord, moved) in [
        (Key::Up, [60, 61], [62, 64]),
        (Key::Down, [61, 62], [59, 60]),
        (Key::Up, [64, 65], [65, 67]),
    ] {
        let mut t = chord_in_c(&chord);
        run(&mut t, KeyChoice::Keep);
        t.key(key);
        assert_eq!(pitches(&t), moved, "{chord:?}");
    }
    // The highest has nowhere to go, so none does.
    let mut t = chord_in_c(&[125, 127]);
    run(&mut t, KeyChoice::Keep);
    t.key(Key::Up);
    assert_eq!(pitches(&t), [125, 127]);
}

#[test]
fn a_chord_that_is_dragged_along_the_key_keeps_all_its_notes() {
    let mut t = chord_in_c(&[59, 60]);
    run(&mut t, KeyChoice::Keep);
    let drag = |t: &mut Test, from: u8, to: u8| {
        let (from, to) = (t.point(from, 0, 0.5), t.point(to, 0, 0.5));
        t.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        t.send(Event::PointerMove { point: to });
        t.send(Event::PointerUp { point: to });
    };
    drag(&mut t, 59, 60);
    assert_eq!(pitches(&t), [60, 62]);
    drag(&mut t, 62, 61);
    assert_eq!(pitches(&t), [59, 60]);
}

#[test]
fn reshape_counts_steps_of_the_key() {
    let mut t = in_f(&[65, 69, 70]);
    act(&mut t, ActionId::Note(NoteAction::ChooseAll));
    act(&mut t, ActionId::Reshape(ToolKind::UpsideDown));
    t.studio.update();
    // F, A and B flat are 0, 2 and 3 steps up. By semitones, the middle one would be F sharp.
    assert_eq!(pitches(&t), [70, 67, 65]);
}
