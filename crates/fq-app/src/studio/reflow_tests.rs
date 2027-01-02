//! Rows, cards and the Instruments panel slide to make room.

use std::time::{Duration, Instant};

use fq_ui::tree::Motion;

use super::{
    file_tests::Folder,
    tests::{Test, draw_at},
    *,
};
use crate::track_list::Choice;

const TIME: Duration = Duration::from_millis(220);

/// A window that lets things move, drawn at a time from which to count.
fn moving(mut t: Test) -> (Test, Instant) {
    let start = Instant::now();
    t.studio.set_motion(Motion::Full);
    draw_at(&mut t, start);
    (t, start)
}

/// How far from its place each track's part of the timeline is drawn.
fn rows(t: &Test) -> Vec<f32> {
    let count = t.studio.song().tracks().count();
    let offset = |place| t.studio.tree.drawn_offset(t.row(place)[4])[1];
    (0..count).map(offset).collect()
}

/// From the top of one row to the top of the next.
fn row_height(t: &Test) -> f32 {
    t.studio.tree.rect(t.row(1)[4]).y - t.studio.tree.rect(t.row(0)[4]).y
}

#[test]
fn tracks_that_change_places_slide_past_each_other() {
    let (mut t, start) = moving(Test::with_three());
    let h = row_height(&t);
    t.use_menu(0, Choice::Down);
    draw_at(&mut t, start);
    assert_eq!(rows(&t), [h, -h, 0.0]);
    // Every part of a row goes together.
    for id in t.row(1) {
        assert_eq!(t.studio.tree.drawn_offset(id), [0.0, -h]);
    }
    assert_eq!(t.studio.wake_at(start), Wake::NextFrame);
    draw_at(&mut t, start + TIME);
    assert_eq!(rows(&t), [0.0; 3]);
}

/// Where each track's part of the timeline is on the screen.
fn drawn_tops(t: &Test) -> Vec<f32> {
    let offsets = rows(t).into_iter().enumerate();
    offsets
        .map(|(place, offset)| t.studio.tree.rect(t.row(place)[4]).y + offset)
        .collect()
}

#[test]
fn the_tracks_below_a_deleted_one_slide_up() {
    let (mut t, start) = moving(Test::with_three());
    let before = drawn_tops(&t);
    t.use_menu(0, Choice::Delete);
    draw_at(&mut t, start);
    // Both set out from where they were.
    assert_eq!(drawn_tops(&t), before[1..]);
    assert!(rows(&t).iter().all(|offset| *offset > 0.0));
    draw_at(&mut t, start + TIME);
    assert_eq!(rows(&t), [0.0; 2]);
    let before = drawn_tops(&t);
    t.undo();
    draw_at(&mut t, start + TIME);
    assert_eq!(drawn_tops(&t)[1..], before);
}

#[test]
fn a_change_during_a_slide_starts_from_what_is_drawn() {
    let (mut t, start) = moving(Test::with_three());
    let h = row_height(&t);
    t.use_menu(0, Choice::Down);
    draw_at(&mut t, start);
    let halfway = start + TIME / 2;
    draw_at(&mut t, halfway);
    // The track that was second is on its way up from below.
    let drawn = rows(&t)[0];
    assert!(drawn > 0.0 && drawn < h);
    t.use_menu(0, Choice::Down);
    draw_at(&mut t, halfway);
    assert_eq!(rows(&t)[1], drawn - h);
}

#[test]
fn folding_a_row_moves_nothing() {
    let (mut t, start) = moving(Test::with_three());
    let [_, _, _, _, clips] = t.row(1);
    let h = t.studio.tree.rect(clips).h;
    t.click_on(t.studio.tracks.list.arrow(1));
    draw_at(&mut t, start);
    assert_ne!(t.studio.tree.rect(clips).h, h, "its height changed");
    assert_eq!(rows(&t), [0.0; 3]);
}

#[test]
fn another_song_moves_nothing() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.add_track();
    t.save_as(folder.join("One.echea"));
    // The same two tracks the other way round.
    t.use_menu(1, Choice::Up);
    t.save_as(folder.join("Two.echea"));
    let (mut t, start) = moving(t);
    t.open(folder.join("One.echea"));
    draw_at(&mut t, start);
    assert_eq!(rows(&t), [0.0; 2]);
}

#[test]
fn a_new_or_duplicated_track_fades_in_and_the_rest_make_room() {
    let (mut t, start) = moving(Test::with_three());
    t.add_track();
    draw_at(&mut t, start);
    assert_eq!(t.studio.tree.drawn_opacity(t.row(3)[4]), 0.0);
    assert_eq!(t.studio.tree.drawn_opacity(t.row(2)[4]), 1.0);
    draw_at(&mut t, start + TIME);
    assert_eq!(t.studio.tree.drawn_opacity(t.row(3)[4]), 1.0);
    t.use_menu(3, Choice::Duplicate);
    draw_at(&mut t, start + TIME);
    assert_eq!(t.studio.tree.drawn_opacity(t.row(4)[4]), 0.0);
}

#[test]
fn it_stops_drawing_once_everything_has_arrived() {
    let (mut t, start) = moving(Test::with_three());
    t.use_menu(0, Choice::Down);
    draw_at(&mut t, start);
    // Well after the click and the menu have faded too.
    draw_at(&mut t, start + TIME * 10);
    assert_ne!(t.studio.wake_at(start + TIME * 10), Wake::NextFrame);
}

#[test]
fn reduced_motion_slides_no_rows() {
    let (mut t, start) = moving(Test::with_three());
    t.studio.set_motion(Motion::FadesOnly);
    draw_at(&mut t, start);
    t.use_menu(0, Choice::Down);
    draw_at(&mut t, start);
    assert_eq!(rows(&t), [0.0; 3]);
}

#[test]
fn the_instruments_panel_slides_from_the_side() {
    let (mut t, start) = moving(Test::new());
    let song = t.studio.tracks.list.id();
    let open = t.studio.tree.rect(song).x;
    t.studio.toggle_instruments();
    draw_at(&mut t, start);
    assert_eq!(t.studio.tree.rect(song).x, open);
    assert_eq!(t.studio.wake_at(start), Wake::NextFrame);
    draw_at(&mut t, start + TIME / 2);
    let halfway = t.studio.tree.rect(song).x;
    draw_at(&mut t, start + TIME);
    let shut = t.studio.tree.rect(song).x;
    assert!(shut < halfway && halfway < open);
    t.studio.toggle_instruments();
    draw_at(&mut t, start + TIME * 2);
    assert_eq!(t.studio.tree.rect(song).x, shut);
    draw_at(&mut t, start + TIME * 3);
    assert_eq!(t.studio.tree.rect(song).x, open);
}

#[test]
fn without_full_motion_the_panel_is_there_at_once() {
    let (mut t, start) = moving(Test::new());
    t.studio.set_motion(Motion::FadesOnly);
    let song = t.studio.tracks.list.id();
    let open = t.studio.tree.rect(song).x;
    t.studio.toggle_instruments();
    draw_at(&mut t, start);
    assert!(t.studio.tree.rect(song).x < open);
}

#[test]
fn opening_a_copy_of_the_song_slides_no_rows() {
    let (mut t, start) = moving(Test::with_three());
    let copy = t.studio.song().clone();
    t.use_menu(0, Choice::Down);
    draw_at(&mut t, start);
    draw_at(&mut t, start + TIME);
    assert!(t.studio.replace_song(Some(copy), &mut t.text));
    draw_at(&mut t, start + TIME);
    assert_eq!(rows(&t), [0.0; 3]);
}
