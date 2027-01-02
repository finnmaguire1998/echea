//! Records over old notes, as a person would.

use super::{
    live_tests::{LOOP, STEP},
    tests::Test,
    *,
};

/// The note in the song before recording. Its pitch is not one that the letters play here.
const OLD: u8 = 60;

impl Test {
    fn pitches_and_steps(&self) -> Vec<(u8, i64, i64)> {
        let mut notes = self.notes();
        notes.sort_by_key(|(_, start, _)| *start);
        notes
    }
}

/// With a short note at each of these steps of the loop.
fn with_notes(steps: &[i64]) -> Test {
    let mut t = Test::with_keys();
    for step in steps {
        t.click(OLD, *step);
    }
    t
}

fn replacing(steps: &[i64]) -> Test {
    let mut t = with_notes(steps);
    t.act(ActionId::NewNotes(true));
    t
}

#[test]
fn nothing_goes_until_a_note_is_played() {
    let mut t = replacing(&[2, 8, 20]);
    let before = t.pitches_and_steps();
    t.shortcut('r');
    t.wait(LOOP + 4 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.pitches_and_steps(), before);
}

#[test]
fn old_notes_go_as_the_playhead_passes_them_from_the_first_note_on() {
    let mut t = replacing(&[2, 8, 20]);
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(4 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(
        t.pitches_and_steps(),
        [(OLD, 2, 1), (48, 6, 1), (OLD, 20, 1)]
    );
}

#[test]
fn adding_to_the_old_notes_is_as_before() {
    let mut t = with_notes(&[8]);
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(4 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.pitches_and_steps(), [(48, 6, 1), (OLD, 8, 1)]);
}

#[test]
fn the_second_time_round_keeps_the_new_notes_and_adds_more() {
    let mut t = replacing(&[2, 20]);
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(LOOP - 2 * STEP);
    // Now 12 steps into the second time round.
    t.wait(4 * STEP);
    t.tap('s');
    t.wait(LOOP);
    t.shortcut('r');
    t.wait(STEP);
    let pitches: Vec<u8> = t.pitches_and_steps().iter().map(|note| note.0).collect();
    assert_eq!(pitches, [48, 50]);
}

#[test]
fn a_long_old_note_ends_where_the_new_playing_starts() {
    let mut t = replacing(&[]);
    let track = t.studio.tracks.chosen;
    t.click(OLD, 2);
    let (id, note) = t.studio.song().notes().next().unwrap();
    let length = 10 * fq_time::TICKS_PER_SIXTEENTH;
    t.studio
        .apply(Command::ChangeNote(id, fq_model::Note { length, ..note }));
    assert_eq!(t.studio.tracks.chosen, track);
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(8 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.pitches_and_steps(), [(OLD, 2, 4), (48, 6, 1)]);
}

#[test]
fn a_new_note_of_the_same_pitch_in_the_same_place_takes_the_old_ones_place() {
    let mut t = replacing(&[]);
    t.click(48, 6);
    let before = t.studio.song().notes().next().unwrap().0;
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(4 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert_eq!(t.pitches_and_steps(), [(48, 6, 1)]);
    assert_ne!(t.studio.song().notes().next().unwrap().0, before);
}

#[test]
fn one_undo_gives_back_exactly_the_old_notes_of_one_time_round() {
    let mut t = replacing(&[2, 8, 20]);
    let before: Vec<_> = t.studio.song().notes().collect();
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(8 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert!(t.undo());
    assert_eq!(t.studio.song().notes().collect::<Vec<_>>(), before);
}

#[test]
fn a_take_of_one_bar_replaces_only_that_bar() {
    let mut t = replacing(&[2, 12, 20]);
    t.act(ActionId::RecordFor(1));
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(LOOP);
    assert!(!t.is_recording());
    assert_eq!(
        t.pitches_and_steps(),
        [(OLD, 2, 1), (48, 6, 1), (OLD, 20, 1)]
    );
}

#[test]
fn the_choice_is_in_the_menu_beside_record_and_is_remembered() {
    let folder = super::file_tests::Folder::new();
    let mut t = folder.start();
    t.act(ActionId::NewNotes(true));
    let t = folder.start();
    assert!(t.studio.record_replaces);
}

#[test]
fn the_menu_beside_record_chooses_what_happens_to_old_notes() {
    let mut t = Test::new();
    let lengths = crate::record_file::BARS.len();
    let menu = t.studio.ids.record_menu;
    t.choose(menu, lengths + 1);
    assert!(t.studio.record_replaces);
    t.choose(menu, lengths);
    assert!(!t.studio.record_replaces);
}

#[test]
fn a_note_held_across_the_loop_end_still_leaves_one_undo_for_each_time_round() {
    let mut t = replacing(&[2, 8, 29]);
    let before: Vec<_> = t.studio.song().notes().collect();
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(22 * STEP);
    // Down at step 30, and up again 4 steps later, in the second time round.
    t.play('s');
    t.wait(4 * STEP);
    t.lift('s');
    t.wait(4 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    assert!(t.undo());
    assert!(t.undo());
    assert_eq!(t.studio.song().notes().collect::<Vec<_>>(), before);
}

/// Plays over old notes, then holds a key from step 30 for this many steps, and stops with
/// the key down or after letting it go. Returns the pitches that are left.
fn held_over_the_loop_end(steps: usize, lifted: bool) -> Vec<u8> {
    let mut t = replacing(&[2, 8, 29]);
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(22 * STEP);
    t.play('s');
    t.wait(steps * STEP);
    if lifted {
        t.lift('s');
        t.wait(2 * STEP);
    }
    t.shortcut('r');
    t.wait(STEP);
    t.lift('s');
    t.wait(STEP);
    let mut pitches: Vec<u8> = t.pitches_and_steps().iter().map(|note| note.0).collect();
    pitches.sort_unstable();
    pitches
}

#[test]
fn old_notes_go_when_recording_stops_with_a_key_held_over_the_loop_end() {
    assert_eq!(held_over_the_loop_end(12, false), [48, 50]);
}

#[test]
fn old_notes_go_after_a_key_held_for_more_than_half_the_loop() {
    assert_eq!(held_over_the_loop_end(22, true), [48, 50]);
}

#[test]
fn old_notes_go_when_a_click_stops_recording_with_a_key_held() {
    for stop in [|t: &Test| t.studio.ids.record, |t: &Test| t.studio.ids.play] {
        let mut t = replacing(&[2, 8, 29]);
        t.shortcut('r');
        t.wait(6 * STEP);
        t.tap('a');
        t.wait(22 * STEP);
        t.play('s');
        t.wait(12 * STEP);
        let button = stop(&t);
        t.click_on(button);
        t.wait(STEP);
        t.lift('s');
        t.wait(STEP);
        assert!(
            !t.notes().iter().any(|note| note.0 == OLD),
            "{:?}",
            t.notes()
        );
    }
}

#[test]
fn stopping_with_a_key_held_over_the_loop_end_leaves_one_undo_for_each_time_round() {
    let mut t = replacing(&[2, 8, 29]);
    let before: Vec<_> = t.studio.song().notes().collect();
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(22 * STEP);
    t.play('s');
    t.wait(12 * STEP);
    t.shortcut('r');
    t.wait(STEP);
    t.lift('s');
    t.wait(STEP);
    assert!(
        !t.notes().iter().any(|note| note.0 == OLD),
        "{:?}",
        t.notes()
    );
    assert!(t.undo());
    assert!(t.undo());
    assert_eq!(t.studio.song().notes().collect::<Vec<_>>(), before);
}

#[test]
fn stopping_the_song_with_a_key_held_leaves_one_undo_for_each_time_round() {
    let mut t = replacing(&[2, 8, 29]);
    let before: Vec<_> = t.studio.song().notes().collect();
    t.shortcut('r');
    t.wait(6 * STEP);
    t.tap('a');
    t.wait(22 * STEP);
    t.play('s');
    t.wait(12 * STEP);
    t.key(Key::Space);
    t.wait(STEP);
    t.lift('s');
    t.wait(STEP);
    assert!(
        !t.notes().iter().any(|note| note.0 == OLD),
        "{:?}",
        t.notes()
    );
    assert!(t.undo());
    assert!(t.undo());
    assert_eq!(t.studio.song().notes().collect::<Vec<_>>(), before);
}

#[test]
fn nothing_more_goes_when_the_song_stops_after_recording_has() {
    let mut t = replacing(&[2, 12, 24]);
    t.shortcut('r');
    t.wait(20 * STEP);
    t.tap('a');
    t.wait(7 * STEP);
    t.play('s');
    t.wait(8 * STEP);
    // Recording stops early in the second time round, and the song plays on past step 12.
    t.shortcut('r');
    t.wait(13 * STEP);
    t.key(Key::Space);
    t.wait(STEP);
    t.lift('s');
    t.wait(STEP);
    let old: Vec<i64> = t
        .pitches_and_steps()
        .iter()
        .filter(|note| note.0 == OLD)
        .map(|note| note.1)
        .collect();
    assert_eq!(old, [12]);
}
