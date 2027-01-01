//! Switching notes off and on, as a person would.

use fq_model::{Note, NoteId};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::{actions::Keys, piano_roll::NoteAction};

const OFF: ActionId = ActionId::Note(NoteAction::SwitchOff);

impl Test {
    /// Whether each note is on, in order of time and then pitch.
    fn on(&self) -> Vec<bool> {
        let song = self.studio.song();
        let mut notes: Vec<_> = song.notes().collect();
        notes.sort_by_key(|(_, note)| (note.start, note.pitch));
        notes.into_iter().map(|(id, _)| song.is_on(id)).collect()
    }

    fn do_now(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    pub(super) fn command_shift_d(&mut self) {
        self.send(Event::KeyDown {
            key: Key::Character('d'),
            modifiers: Modifiers {
                command: true,
                shift: true,
                ..Modifiers::default()
            },
            repeat: false,
        });
    }
}

fn two() -> Test {
    let mut t = Test::with_notes(&[(60, 0, 4 * STEP), (64, 4 * STEP, 8 * STEP)]);
    t.do_now(ActionId::Note(NoteAction::ChooseAll));
    t
}

#[test]
fn the_keys_switch_the_chosen_notes_off_and_on_in_one_step_each() {
    let mut t = two();
    t.command_shift_d();
    assert_eq!(t.on(), [false, false]);
    assert_eq!(
        t.notes(),
        [(60, 0, 4), (64, 4, 4)],
        "they stay where they were"
    );
    t.command_shift_d();
    assert_eq!(t.on(), [true, true]);
    assert!(t.undo());
    assert_eq!(t.on(), [false, false]);
    assert!(t.undo());
    assert_eq!(t.on(), [true, true]);
}

#[test]
fn some_on_and_some_off_are_all_switched_off() {
    let mut t = two();
    let first = t.studio.song().notes().next().unwrap().0;
    t.studio.apply(Command::SwitchNote(first, false));
    t.studio.refresh();
    t.do_now(OFF);
    assert_eq!(t.on(), [false, false]);
}

#[test]
fn a_copy_of_an_off_note_is_off_and_it_moves_and_goes_as_any_note() {
    let mut t = two();
    t.do_now(OFF);
    t.do_now(ActionId::Note(NoteAction::Duplicate));
    assert_eq!(t.on(), [false; 4]);
    t.do_now(ActionId::Note(NoteAction::OctaveUp));
    assert_eq!(t.on(), [false; 4]);
    t.do_now(ActionId::Note(NoteAction::Copy));
    t.do_now(ActionId::Note(NoteAction::Delete));
    assert_eq!(t.on(), [false; 2]);
    t.do_now(ActionId::Note(NoteAction::Paste));
    assert_eq!(t.on(), [false; 4]);
}

#[test]
fn an_off_note_is_not_heard() {
    let mut t = two();
    t.do_now(OFF);
    t.do_now(ActionId::Play);
    assert_eq!(t.listen(96_000), 0.0);
}

#[test]
fn find_and_the_edit_menu_have_it() {
    let mut t = two();
    assert!(t.can(OFF));
    assert!(t.choose_menu(OFF));
    assert_eq!(t.on(), [false, false]);
    let entries = t.studio.entries();
    let entry = entries.iter().find(|entry| entry.action == OFF).unwrap();
    assert_eq!((entry.name.as_str(), entry.reason), ("Switch off", None));
    assert!(matches!(
        OFF.default_keys(),
        Some(Keys::Command { shift: true, .. })
    ));
}

#[test]
fn with_no_note_chosen_it_is_faint_and_says_why() {
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    assert!(!t.can(OFF));
    let entries = t.studio.entries();
    let entry = entries.iter().find(|entry| entry.action == OFF).unwrap();
    assert_eq!(entry.reason, Some("Choose a note first."));
}

#[test]
fn an_off_note_is_drawn_hollow() {
    let mut t = two();
    let roll = |t: &Test| t.studio.tree.rect(t.studio.ids.roll);
    let hollow = |t: &mut Test| {
        let area = roll(t);
        let piano = t.studio.tree.get::<PianoRoll>(t.studio.ids.roll).unwrap();
        piano.hollow_in(area).len()
    };
    assert_eq!(hollow(&mut t), 0);
    t.do_now(OFF);
    assert_eq!(hollow(&mut t), 2);
}

#[test]
fn a_click_on_the_box_of_an_off_step_switches_it_back_on_as_it_was() {
    let mut t = Test::with_steps();
    let clip = t
        .studio
        .song()
        .first_clip(t.studio.tracks.chosen)
        .unwrap()
        .0;
    let hit = Note {
        pitch: 36,
        start: 4 * STEP + 9,
        length: 40,
        velocity: 33,
    };
    let id: NoteId = t.studio.song().new_note_id();
    t.studio.apply(Command::AddNote(clip, id, hit));
    t.studio.apply(Command::SwitchNote(id, false));
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let cell = t.cell(36, 4);
    let point = [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0];
    t.drag(point, point);
    assert_eq!(t.studio.song().note(id), Some(hit));
    assert!(t.studio.song().is_on(id));
    // The next click takes it away, as for any hit.
    t.drag(point, point);
    assert_eq!(t.studio.song().note(id), None);
    assert!(t.undo());
    assert!(t.undo());
    assert!(!t.studio.song().is_on(id));
}
