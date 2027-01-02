//! Writes a melody by clicking steps, with only the rows that are used in sight.

use crate::actions::KeyChoice;
use fq_model::Note;
use fq_time::{TICKS_PER_SIXTEENTH as STEP, grid::GridSize};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};

const C3: u8 = 48;
const E3: u8 = 52;
const G3: u8 = 55;

impl Test {
    /// A synth track with these notes, as pitch, first step and number of steps.
    fn melody(notes: &[(u8, i64, i64)]) -> Self {
        let mut t = Self::new();
        t.add_notes(notes);
        t
    }

    fn add_notes(&mut self, notes: &[(u8, i64, i64)]) {
        for (pitch, start, length) in notes.iter().copied() {
            let song = self.studio.song();
            let clip = song.first_clip(self.studio.tracks.chosen).unwrap().0;
            let note = Note {
                pitch,
                start: start * STEP,
                length: length * STEP,
                velocity: 100,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            self.studio.apply(add);
        }
        self.settle_all();
    }

    fn add_ticks(&mut self, notes: &[(u8, i64, i64)]) {
        for (pitch, start, length) in notes.iter().copied() {
            let song = self.studio.song();
            let clip = song.first_clip(self.studio.tracks.chosen).unwrap().0;
            let note = Note {
                pitch,
                start,
                length,
                velocity: 100,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            self.studio.apply(add);
        }
        self.settle_all();
    }

    fn note_ticks(&self) -> Vec<(u8, i64, i64)> {
        let notes = self.note_ids().into_iter();
        notes.map(|(_, n)| (n.pitch, n.start, n.length)).collect()
    }

    fn note_ids(&self) -> Vec<(fq_model::NoteId, Note)> {
        let song = self.studio.song();
        let (_, clip) = song.first_clip(self.studio.tracks.chosen).unwrap();
        clip.notes().collect()
    }

    fn settle_all(&mut self) {
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn perform(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.settle_all();
    }

    fn steps_on(&mut self) {
        self.perform(ActionId::Steps);
        self.perform(ActionId::Grid(GridSize::Sixteenth));
    }

    fn rows_shown(&self) -> Vec<u8> {
        let roll = self.studio.tree.get::<PianoRoll>(self.studio.ids.roll);
        roll.unwrap().pitches_shown()
    }

    fn escape(&mut self) {
        self.key(Key::Escape);
    }

    fn choose_c_major_and_keep(&mut self) {
        self.perform(ActionId::Key(KeyChoice::Root(0)));
        self.perform(ActionId::Key(KeyChoice::Keep));
    }

    fn melody_notes(&self) -> Vec<(u8, i64, i64)> {
        let mut notes = self.notes();
        notes.sort_by_key(|(pitch, start, _)| (*start, *pitch));
        notes
    }

    fn box_middle(&self, pitch: u8, step: i64) -> [f32; 2] {
        let cell = self.cell(pitch, step);
        [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0]
    }

    fn tap_box(&mut self, pitch: u8, step: i64) {
        let point = self.box_middle(pitch, step);
        self.drag(point, point);
    }

    fn command_up(&mut self) {
        self.send(Event::KeyDown {
            key: Key::Up,
            modifiers: Modifiers::default(),
            repeat: false,
        });
    }

    fn command_down(&mut self) {
        self.send(Event::KeyDown {
            key: Key::Down,
            modifiers: Modifiers::default(),
            repeat: false,
        });
    }
}

#[test]
fn used_shows_only_the_rows_with_a_note_and_all_shows_the_rest_again() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 4, 2)]);
    assert_eq!(t.rows_shown().len(), 128);
    t.perform(ActionId::Rows(true));
    assert_eq!(t.rows_shown(), [G3, C3]);
    assert_eq!(t.melody_notes(), [(C3, 0, 1), (G3, 4, 2)]);
    t.perform(ActionId::Rows(false));
    assert_eq!(t.rows_shown().len(), 128);
}

#[test]
fn an_empty_part_shows_an_octave_from_c3() {
    let mut t = Test::new();
    t.perform(ActionId::Rows(true));
    assert_eq!(t.rows_shown(), (48..60).rev().collect::<Vec<_>>());
}

#[test]
fn rows_do_not_vanish_while_the_part_is_written() {
    let mut t = Test::new();
    t.perform(ActionId::Rows(true));
    t.steps_on();
    t.tap_box(E3, 0);
    assert_eq!(t.rows_shown().len(), 12);
    t.tap_box(E3, 0);
    assert_eq!(t.melody_notes(), []);
    assert_eq!(t.rows_shown().len(), 12);
}

#[test]
fn a_row_can_be_added_above_and_below() {
    let mut t = Test::melody(&[(E3, 0, 1)]);
    t.perform(ActionId::Rows(true));
    t.perform(ActionId::AddRow(true));
    t.perform(ActionId::AddRow(false));
    t.perform(ActionId::AddRow(false));
    assert_eq!(t.rows_shown(), [E3 + 1, E3, E3 - 1, E3 - 2]);
    assert_eq!(t.melody_notes(), [(E3, 0, 1)]);
}

#[test]
fn no_row_is_added_past_the_highest_or_lowest_pitch() {
    let mut t = Test::melody(&[(0, 0, 1), (127, 4, 1)]);
    t.perform(ActionId::Rows(true));
    assert_eq!(t.rows_shown(), [127, 0]);
    t.perform(ActionId::AddRow(true));
    assert_eq!(t.status(), "There are no more rows above.");
    t.perform(ActionId::AddRow(false));
    assert_eq!(t.status(), "There are no more rows below.");
    assert_eq!(t.rows_shown(), [127, 0]);
}

#[test]
fn a_note_moved_up_goes_to_the_next_row_in_sight_and_is_named() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 4, 1)]);
    t.perform(ActionId::Rows(true));
    let point = t.box_middle(C3, 0);
    t.drag(point, t.box_middle(G3, 0));
    assert_eq!(t.melody_notes(), [(G3, 0, 1), (G3, 4, 1)]);
    assert_eq!(t.status(), "Moved to G3.");
    // The rows stay until Used is chosen again.
    assert_eq!(t.rows_shown(), [G3, C3]);
}

#[test]
fn the_keys_move_a_note_to_the_next_row_in_sight() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 4, 1)]);
    t.perform(ActionId::Rows(true));
    t.tap_box(C3, 0);
    t.command_up();
    assert_eq!(t.melody_notes(), [(G3, 0, 1), (G3, 4, 1)]);
    assert_eq!(t.status(), "Moved to G3.");
}

#[test]
fn copy_and_paste_keep_notes_of_hidden_pitches() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 4, 1)]);
    t.perform(ActionId::Note(NoteAction::ChooseAll));
    t.perform(ActionId::Note(NoteAction::Copy));
    t.perform(ActionId::Note(NoteAction::Delete));
    t.add_notes(&[(E3, 8, 1)]);
    t.perform(ActionId::Rows(true));
    assert_eq!(t.rows_shown(), [E3]);
    t.perform(ActionId::Note(NoteAction::Paste));
    assert_eq!(t.melody_notes().len(), 3);
    assert_eq!(t.rows_shown(), [G3, E3, C3]);
}

#[test]
fn a_synth_track_has_steps_where_a_click_adds_and_removes_one_step() {
    let mut t = Test::new();
    t.perform(ActionId::Rows(true));
    t.steps_on();
    t.tap_box(C3, 0);
    t.tap_box(G3, 2);
    assert_eq!(t.melody_notes(), [(C3, 0, 1), (G3, 2, 1)]);
    t.tap_box(C3, 0);
    assert_eq!(t.melody_notes(), [(G3, 2, 1)]);
}

#[test]
fn a_longer_note_is_shown_in_full_and_left_as_it_is() {
    let mut t = Test::melody(&[(C3, 2, 4)]);
    t.perform(ActionId::Rows(true));
    t.steps_on();
    for step in [2, 3, 5] {
        t.tap_box(C3, step);
        assert_eq!(t.melody_notes(), [(C3, 2, 4)], "step {step}");
    }
    assert_eq!(
        t.status(),
        "This note is longer than a step. Turn steps off to change it."
    );
    // A drag across it adds notes beside it, and leaves it alone.
    let from = t.box_middle(C3, 0);
    t.drag(from, t.box_middle(C3, 7));
    assert_eq!(
        t.melody_notes(),
        [(C3, 0, 1), (C3, 1, 1), (C3, 2, 4), (C3, 6, 1), (C3, 7, 1)]
    );
}

#[test]
fn enter_in_steps_leaves_a_longer_note_alone() {
    let mut t = Test::melody(&[(C3, 0, 4)]);
    t.perform(ActionId::Rows(true));
    t.steps_on();
    t.tap_box(C3, 1);
    t.key(Key::Right);
    t.key(Key::Enter);
    assert_eq!(t.melody_notes(), [(C3, 0, 4)]);
}

#[test]
fn opening_either_view_changes_no_note_and_saves_nothing() {
    let mut t = Test::melody(&[(C3, 0, 3), (G3, 5, 1)]);
    let before = t.studio.song().clone();
    t.perform(ActionId::Rows(true));
    t.perform(ActionId::Steps);
    t.perform(ActionId::Steps);
    t.perform(ActionId::Rows(false));
    assert!(*t.studio.song() == before);
}

#[test]
fn drum_tracks_have_no_choice_of_rows() {
    let mut t = Test::with_steps();
    t.perform(ActionId::Rows(true));
    assert_eq!(t.rows_shown().len(), 6);
    let why = t.studio.refusal(ActionId::Rows(true));
    assert_eq!(why, Some("Drum tracks show every drum."));
}

#[test]
fn the_button_chooses_the_rows_and_adds_them() {
    let mut t = Test::melody(&[(E3, 0, 1)]);
    t.resize((1280.0, 800.0));
    let rows = t.studio.ids.rows;
    let choose = |t: &mut Test, item| {
        t.click_on(t.studio.ids.rows);
        t.key(Key::Home);
        for _ in 0..item {
            t.key(Key::Down);
        }
        t.key(Key::Enter);
    };
    choose(&mut t, 1);
    assert_eq!(t.rows_shown(), [E3]);
    assert_eq!(
        t.studio.tree.get::<MenuButton>(rows).unwrap().face_text(),
        "Rows: Used"
    );
    choose(&mut t, 2);
    assert_eq!(t.rows_shown(), [E3 + 1, E3]);
    choose(&mut t, 0);
    assert_eq!(t.rows_shown().len(), 128);
}

#[test]
fn the_smallest_window_has_steps_and_rows_in_more() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    t.studio.update();
    t.resize((640.0, 420.0));
    let (rows, steps, more) = (
        t.studio.ids.rows,
        t.studio.ids.steps,
        t.studio.ids.note_menu,
    );
    assert!(t.is_visible(more) && !t.is_visible(steps) && !t.is_visible(rows));
    let items = t
        .studio
        .tree
        .get::<MenuButton>(more)
        .unwrap()
        .items()
        .to_vec();
    let means = |t: &mut Test, label| {
        let place = items.iter().position(|item| item.label() == label);
        t.studio.meaning(more, &Action::Chosen(place.expect(label)))
    };
    assert_eq!(means(&mut t, "Turn steps on"), Some(ActionId::Steps));
    assert_eq!(
        means(&mut t, "Show only used rows"),
        Some(ActionId::Rows(true))
    );
}

#[test]
fn a_window_of_the_first_size_shows_the_button() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let ids = &t.studio.ids;
    for id in [ids.steps, ids.rows, ids.quantise, ids.reshape] {
        assert!(t.is_visible(id));
    }
}

#[test]
fn the_hint_under_a_melody_speaks_of_notes() {
    let mut t = Test::new();
    t.steps_on();
    assert_eq!(
        t.status(),
        "Click a step to add a note, then press Space to play."
    );
    t.add_notes(&[(E3, 0, 1)]);
    t.perform(ActionId::Rows(true));
    t.tap_box(E3, 2);
    assert!(t.status().contains("add or remove notes"), "{}", t.status());
}

#[test]
fn enter_switches_a_long_note_back_on_and_never_cuts_it() {
    let mut t = Test::melody(&[(C3, 0, 4)]);
    t.perform(ActionId::Rows(true));
    t.steps_on();
    t.perform(ActionId::Note(NoteAction::ChooseAll));
    t.perform(ActionId::Note(NoteAction::SwitchOff));
    t.escape();
    // To the third step of the note, on the only row.
    for key in [Key::Home, Key::Right, Key::Right, Key::Enter] {
        t.key(key);
    }
    assert_eq!(t.melody_notes(), [(C3, 0, 4)]);
}

#[test]
fn enter_on_a_row_outside_the_key_cuts_no_long_note() {
    // C sharp is not in C major, so a note asked for on its row lands beside it.
    let notes = [(C3, 0, 4), (C3 + 2, 0, 4), (C3 + 1, 8, 1)];
    let mut t = Test::melody(&notes);
    t.choose_c_major_and_keep();
    t.perform(ActionId::Rows(true));
    t.steps_on();
    // To the second step of the lowest row but one.
    for key in [
        Key::Home,
        Key::Right,
        Key::Down,
        Key::Down,
        Key::Up,
        Key::Enter,
    ] {
        t.key(key);
    }
    let mut now = t.melody_notes();
    now.sort_unstable();
    let mut before = notes;
    before.sort_unstable();
    assert_eq!(now, before);
}

#[test]
fn up_goes_to_the_next_row_in_sight_when_notes_are_kept_in_key() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 4, 1)]);
    t.choose_c_major_and_keep();
    t.perform(ActionId::Rows(true));
    t.tap_box(C3, 0);
    t.command_up();
    assert_eq!(t.melody_notes(), [(G3, 0, 1), (G3, 4, 1)]);
}

#[test]
fn a_copy_that_is_dragged_is_not_said_to_have_moved() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 4, 1)]);
    t.perform(ActionId::Rows(true));
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    let (from, to) = (t.box_middle(C3, 0), t.box_middle(G3, 0));
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: option,
    });
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.melody_notes().len(), 3);
    assert!(!t.status().starts_with("Moved"), "{}", t.status());
}

#[test]
fn a_note_past_the_end_of_the_part_has_no_row() {
    let mut t = Test::melody(&[(C3, 0, 1), (G3, 40, 1)]);
    t.perform(ActionId::Rows(true));
    assert_eq!(t.rows_shown(), [C3]);
}

#[test]
fn a_click_on_a_row_outside_the_key_cuts_no_long_note() {
    let notes = [(C3, 0, 4), (C3 + 2, 0, 4), (C3 + 1, 8, 1)];
    let mut t = Test::melody(&notes);
    t.choose_c_major_and_keep();
    t.perform(ActionId::Rows(true));
    t.steps_on();
    t.tap_box(C3 + 1, 1);
    let mut now = t.melody_notes();
    now.sort_unstable();
    let mut before = notes;
    before.sort_unstable();
    assert_eq!(now, before);
    assert!(t.status().contains("longer than a step"), "{}", t.status());
}

#[test]
fn enter_on_a_short_note_leaves_the_longer_note_that_ends_in_its_step() {
    let mut t = Test::melody(&[]);
    let step = STEP;
    t.add_ticks(&[
        (C3, 0, 2 * step + step / 2),
        (C3, 2 * step + step / 2, step / 2),
    ]);
    t.perform(ActionId::Rows(true));
    t.steps_on();
    for key in [Key::Home, Key::Right, Key::Right, Key::Enter] {
        t.key(key);
    }
    assert_eq!(t.note_ticks(), [(C3, 0, 2 * step + step / 2)]);
}

#[test]
fn up_passes_a_row_outside_the_key() {
    let mut t = Test::melody(&[(C3, 0, 1), (C3 + 1, 8, 1), (G3, 4, 1)]);
    t.choose_c_major_and_keep();
    t.perform(ActionId::Rows(true));
    t.tap_box(C3, 0);
    t.command_up();
    assert!(
        t.melody_notes().contains(&(G3, 0, 1)),
        "{:?}",
        t.melody_notes()
    );
    t.command_down();
    assert!(
        t.melody_notes().contains(&(C3, 0, 1)),
        "{:?}",
        t.melody_notes()
    );
}

#[test]
fn enter_on_a_row_outside_the_key_replaces_no_note() {
    let notes = [(C3, 1, 1), (C3 + 2, 1, 1), (C3 + 1, 8, 1)];
    let mut t = Test::melody(&notes);
    t.choose_c_major_and_keep();
    t.perform(ActionId::Rows(true));
    t.steps_on();
    let before = t.note_ids();
    for key in [
        Key::Home,
        Key::Right,
        Key::Down,
        Key::Down,
        Key::Up,
        Key::Enter,
    ] {
        t.key(key);
    }
    assert_eq!(t.note_ids(), before);
}

#[test]
fn a_step_cut_short_by_a_dotted_grid_takes_a_note_that_fills_it() {
    let mut t = Test::new();
    t.steps_on();
    t.perform(ActionId::Grid(GridSize::QuarterDotted));
    // The third step of the bar is the short one before the bar line.
    t.click(C3, 12);
    assert_eq!(t.note_ticks(), [(C3, 12 * STEP, 4 * STEP)]);
    // It is no long note, so the same click takes it away again.
    t.click(C3, 12);
    assert_eq!(t.note_ticks(), []);
}
