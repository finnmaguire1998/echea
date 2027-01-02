//! Add notes, used as a person would.

use fq_model::{NoteId, NoteMoves};
use fq_ui::slider::Slider;

use super::{
    reshape_tests::{in_c, with},
    tests::Test,
    *,
};
use crate::{
    actions::ActionId,
    label::Label,
    reshape::{ToolKind, intervals::name},
    reshape_panel::WIDTH,
};

const LINE: [(u8, i64, i64); 2] = [(60, 0, 200), (64, 400, 500)];
const OCTAVES: [(u8, i64, i64); 4] = [(60, 0, 200), (72, 0, 200), (64, 400, 500), (76, 400, 500)];

impl Test {
    /// The usual name beside the distance.
    fn said(&self) -> String {
        let id = self.studio.reshape.intervals.name;
        let label = self.studio.tree.get::<Label>(id).unwrap();
        label.text().into()
    }
}

fn add_notes(t: &mut Test) {
    t.studio
        .run(ActionId::Reshape(ToolKind::AddNotes), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn it_shows_at_once_and_follows_the_distance() {
    let mut t = with(&LINE);
    add_notes(&mut t);
    assert_eq!(t.hundredths(), OCTAVES);
    let distance = t.studio.reshape.intervals.semitones;
    assert_eq!(t.said(), "An octave up");
    t.turn_dial(distance, Key::Home);
    assert_eq!(t.said(), "2 octaves down");
    assert_eq!(t.hundredths().len(), 4);
    assert_eq!(t.hundredths()[0].0, 36);
    // The first notes never change.
    assert!(LINE.iter().all(|note| t.hundredths().contains(note)));
    t.click_on(t.studio.reshape.reset);
    assert_eq!(t.hundredths(), OCTAVES);
}

#[test]
fn keep_is_one_step_and_chooses_every_note_so_a_chord_can_be_built() {
    // With all picked out, and with none.
    for pick in [true, false] {
        let mut t = with(&LINE);
        if pick {
            t.shortcut('a');
        }
        add_notes(&mut t);
        t.focus(t.studio.ids.roll);
        t.key(Key::Enter);
        assert!(!t.studio.is_reshaping());
        assert_eq!(t.roll_of().chosen().len(), 4);
        add_notes(&mut t);
        // Every note an octave up again, where the upper ones of the first go are free.
        assert_eq!(t.hundredths().len(), 6);
        assert_eq!(t.status(), "2 notes did not fit.");
        assert!(t.undo());
        assert_eq!(t.hundredths(), OCTAVES);
        assert!(t.undo());
        assert_eq!(t.hundredths(), LINE);
        assert!(!t.undo());
    }
}

#[test]
fn cancel_puts_back_the_exact_song() {
    let mut t = with(&LINE);
    let before = t.studio.song().clone();
    add_notes(&mut t);
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);
    assert!(!t.undo());
}

#[test]
fn with_a_key_the_distance_is_in_its_steps() {
    let mut t = with(&LINE);
    in_c(&mut t);
    add_notes(&mut t);
    assert_eq!(t.hundredths(), OCTAVES);
    let steps = t.studio.reshape.intervals.steps;
    let value = t.studio.tree.get::<Slider>(steps).unwrap().value();
    assert_eq!((value, t.said().as_str()), (7.0, "An octave up"));
    assert_eq!(
        t.studio.tree.rect(t.studio.reshape.intervals.semitones).h,
        0.0
    );
}

#[test]
fn with_a_key_the_distance_stops_at_two_octaves() {
    let mut t = with(&LINE);
    in_c(&mut t);
    add_notes(&mut t);
    let steps = t.studio.reshape.intervals.steps;
    t.turn_dial(steps, Key::End);
    assert_eq!(t.said(), "2 octaves up");
    t.turn_dial(steps, Key::Home);
    assert_eq!(t.said(), "2 octaves down");
}

#[test]
fn a_copy_of_a_switched_off_note_is_switched_off_too() {
    let mut t = with(&LINE);
    let command = Command::SwitchNote(NoteId::new(0), false);
    t.studio.apply(command);
    t.studio.refresh();
    add_notes(&mut t);
    let song = t.studio.song();
    let heard: Vec<_> = song
        .notes()
        .map(|(id, note)| (note.pitch, song.note_moves(id).is_none_or(NoteMoves::is_on)))
        .collect();
    for (pitch, on) in [(60, false), (72, false), (64, true), (76, true)] {
        assert!(heard.contains(&(pitch, on)), "{heard:?}");
    }
}

#[test]
fn it_fits_the_smallest_window_and_works_by_keyboard() {
    let mut t = with(&LINE);
    t.resize((640.0, 420.0));
    add_notes(&mut t);
    let widgets = &t.studio.reshape;
    let last = widgets.intervals.loudness;
    for id in [widgets.intervals.semitones, last] {
        t.reach(id);
        let rect = t.studio.tree.rect(id);
        assert!(rect.h > 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
    }
    t.turn_dial(last, Key::Home);
    // The longest names are not cut off.
    for (distance, octave) in (-24..=24).flat_map(|d| [12, 7, 6, 5].map(|o| (d, o))) {
        let text = name(distance, octave);
        let width = t.text.layout(&text, fq_ui::look::SMALL_TEXT, None).width();
        assert!(width <= WIDTH - 24.0, "{text}: {width}");
    }
}
