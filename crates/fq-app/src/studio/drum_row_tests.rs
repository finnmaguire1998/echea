//! Turning, filling and clearing a drum row, as a person would.

use fq_model::Note;
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::{Event, Key, Modifiers};

use super::tests::Test;
use crate::{
    actions::ActionId,
    piano_roll::{NoteAction, RowChoice},
};

const KICK: u8 = 36;

fn drums(steps: &[i64]) -> Test {
    let mut t = Test::new();
    t.close_instruments();
    t.add_with(1);
    for step in steps {
        t.click(KICK, *step);
    }
    t
}

fn run(t: &mut Test, choice: RowChoice) {
    // As a press of a key or button does.
    t.studio.history.end_step();
    t.studio.note_step = None;
    let action = ActionId::Note(NoteAction::Row(choice));
    t.studio.run(action, false, &mut t.text);
    t.studio.edit_notes();
    t.studio.layout(t.size, &mut t.text);
}

fn row(t: &Test, pitch: u8) -> Vec<Note> {
    let notes = t.studio.song().notes().map(|(_, note)| note);
    let mut notes: Vec<_> = notes.filter(|note| note.pitch == pitch).collect();
    notes.sort_by_key(|note| note.start);
    notes
}

fn starts(t: &Test) -> Vec<i64> {
    row(t, KICK).iter().map(|note| note.start / STEP).collect()
}

/// The loop is two bars.
const STEPS: i64 = 32;

#[test]
fn a_row_turns_both_ways_and_the_ends_meet() {
    let mut t = drums(&[0, 4, STEPS - 1]);
    run(&mut t, RowChoice::Later);
    assert_eq!(starts(&t), [0, 1, 5]);
    run(&mut t, RowChoice::Earlier);
    assert_eq!(starts(&t), [0, 4, STEPS - 1]);
    run(&mut t, RowChoice::Earlier);
    assert_eq!(starts(&t), [3, STEPS - 2, STEPS - 1]);
}

#[test]
fn turning_all_the_way_round_gives_back_the_same_hits() {
    let mut t = drums(&[0, 3, 4, 13, STEPS - 1]);
    let before = row(&t, KICK);
    for _ in 0..STEPS {
        run(&mut t, RowChoice::Later);
    }
    assert_eq!(row(&t, KICK), before);
}

#[test]
fn fill_keeps_the_hits_that_are_there_and_takes_the_others() {
    let mut t = drums(&[1, 4]);
    let quiet = t.studio.song().notes().find(|(_, n)| n.start == 4 * STEP);
    let (id, note) = quiet.unwrap();
    let softer = Note {
        velocity: 40,
        ..note
    };
    let change = fq_model::Command::ChangeNote(id, softer);
    t.studio.history.apply(change).unwrap();
    t.studio.show_song();
    run(&mut t, RowChoice::Fill(4));
    assert_eq!(starts(&t), [0, 4, 8, 12, 16, 20, 24, 28]);
    let loud: Vec<_> = row(&t, KICK).iter().map(|note| note.velocity).collect();
    assert_eq!(loud, [100, 40, 100, 100, 100, 100, 100, 100]);
    assert!(t.undo());
    assert_eq!(starts(&t), [1, 4]);
}

#[test]
fn clear_takes_only_this_row() {
    let mut t = drums(&[0, 4]);
    t.click(38, 2);
    // The keyboard is where the last click was.
    t.click(KICK, 8);
    run(&mut t, RowChoice::Clear);
    assert_eq!(starts(&t), [] as [i64; 0]);
    assert_eq!(row(&t, 38).len(), 1);
    assert!(t.undo());
    assert_eq!(starts(&t), [0, 4, 8]);
}

#[test]
fn a_hit_that_is_off_stays_off_when_the_row_turns() {
    let mut t = drums(&[0]);
    let (id, _) = t.studio.song().notes().next().unwrap();
    let off = fq_model::Command::SwitchNote(id, false);
    t.studio.history.apply(off).unwrap();
    t.studio.show_song();
    run(&mut t, RowChoice::Later);
    let clips = t
        .studio
        .song()
        .tracks()
        .flat_map(|(_, track)| track.clips());
    let moving: Vec<_> = clips.flat_map(|(_, clip)| clip.moving_notes()).collect();
    assert_eq!(moving.len(), 1);
    assert!(!moving[0].1.is_on());
}

#[test]
fn a_hit_between_two_lines_keeps_its_distance() {
    let mut t = drums(&[0]);
    let (id, note) = t.studio.song().notes().next().unwrap();
    let late = Note {
        start: note.start + 7,
        ..note
    };
    let change = fq_model::Command::ChangeNote(id, late);
    t.studio.history.apply(change).unwrap();
    t.studio.show_song();
    run(&mut t, RowChoice::Earlier);
    assert_eq!(row(&t, KICK)[0].start, (STEPS - 1) * STEP + 7);
}

fn menu_is_open(t: &Test) -> bool {
    t.studio.tree.popup().is_some()
}

#[test]
fn the_name_of_a_row_has_a_menu_by_mouse_and_by_keyboard() {
    let mut t = drums(&[0]);
    let cell = t.cell(KICK, 0);
    let name = [t.grid().x - 20.0, cell.y + cell.h / 2.0];
    t.send(Event::SecondaryDown {
        point: name,
        modifiers: Modifiers::default(),
    });
    assert!(menu_is_open(&t));
    t.key(Key::Escape);
    assert!(!menu_is_open(&t));
    t.send(Event::KeyDown {
        key: Key::F10,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert!(menu_is_open(&t));
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(starts(&t), [STEPS - 1]);
}

#[test]
fn a_dotted_grid_is_filled_and_turned_line_by_line() {
    let mut t = drums(&[]);
    let grid = ActionId::Grid(fq_time::grid::GridSize::QuarterDotted);
    t.studio.run(grid, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    run(&mut t, RowChoice::Fill(1));
    // Each bar of sixteen sixteenths starts its lines again.
    assert_eq!(starts(&t), [0, 6, 12, 16, 22, 28]);
    run(&mut t, RowChoice::Later);
    assert_eq!(starts(&t), [0, 6, 12, 16, 22, 28]);
}
