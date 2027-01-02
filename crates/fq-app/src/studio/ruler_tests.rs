//! The ruler above the notes: the bar over what repeats, the flag where the clip starts, and
//! a stretch of time chosen along the bar numbers.

use fq_model::{ClipTimes, TimeEdit};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};
use fq_ui::tree::{Key, Modifiers};

use super::{context_tests::names, tests::Test, *};
use crate::actions::PartEdit;

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};

fn times(t: &Test) -> ClipTimes {
    let id = t.studio.tracks.clip.unwrap();
    t.studio.song().clip(id).unwrap().times()
}

/// A point of the ruler at a tick: in the strip of the bar and flag, or on the bar numbers.
fn ruler(t: &Test, tick: i64, numbers: bool, beside: f32) -> [f32; 2] {
    let id = t.studio.ids.roll;
    let rect = t.studio.tree.rect(id);
    let roll = t.studio.tree.get::<PianoRoll>(id).unwrap();
    let [x, y] = roll.number_point(rect, tick);
    [x + beside, if numbers { y } else { rect.y + 3.0 }]
}

fn down(t: &mut Test, point: [f32; 2]) {
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: NONE,
    });
}

fn drag(t: &mut Test, from: [f32; 2], to: [f32; 2]) {
    down(t, from);
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
}

/// A note in bar 1 and one in bar 2.
fn two_notes() -> Test {
    let mut t = Test::new();
    t.click(60, 2);
    t.click(62, 20);
    t
}

#[test]
fn the_left_end_of_the_bar_sets_where_the_repeat_starts() {
    let mut t = two_notes();
    let (before, notes) = (t.studio.song().clone(), t.notes());
    let from = ruler(&t, 0, false, -2.0);
    let to = ruler(&t, bar_start(1), false, -2.0);
    drag(&mut t, from, to);
    let now = times(&t);
    assert_eq!(
        (now.loop_start, now.content_end()),
        (bar_start(1), bar_start(2))
    );
    assert_eq!(
        (now.offset, now.length),
        (0, bar_start(2)),
        "the lead-in still plays"
    );
    assert_eq!(t.notes(), notes);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_whole_bar_can_be_dragged() {
    let mut t = two_notes();
    let from = ruler(&t, bar_start(1) / 2, false, 0.0);
    let to = ruler(&t, bar_start(3) / 2, false, 0.0);
    drag(&mut t, from, to);
    let now = times(&t);
    assert_eq!(
        (now.loop_start, now.loop_length),
        (bar_start(1), bar_start(2))
    );
    assert_eq!(now.length, bar_start(2));
}

#[test]
fn the_flag_sets_where_the_clip_starts() {
    let mut t = two_notes();
    let notes = t.notes();
    let from = ruler(&t, 0, false, 5.0);
    let to = ruler(&t, 4 * STEP, false, 5.0);
    drag(&mut t, from, to);
    assert_eq!(times(&t).offset, 4 * STEP);
    assert_eq!((times(&t).loop_start, times(&t).length), (0, bar_start(2)));
    assert_eq!(t.notes(), notes);
}

#[test]
fn the_ghost_copies_follow_the_drag_and_escape_puts_it_back() {
    let mut t = two_notes();
    let before = t.studio.song().clone();
    let from = ruler(&t, 0, false, 5.0);
    let to = ruler(&t, 4 * STEP, false, 5.0);
    down(&mut t, from);
    t.send(Event::PointerMove { point: to });
    let (clip, shown) = t.studio.tracks.list.timeline().preview().unwrap();
    assert_eq!((Some(clip), shown.offset), (t.studio.tracks.clip, 4 * STEP));
    assert_eq!(*t.studio.song(), before, "the song changes on release");
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.studio.tracks.list.timeline().preview(), None);
}

#[test]
fn a_drag_along_the_bar_numbers_chooses_time_and_the_menu_changes_it() {
    let mut t = two_notes();
    let from = ruler(&t, bar_start(1) + STEP / 2, true, 0.0);
    let to = ruler(&t, bar_start(2) - STEP / 2, true, 0.0);
    drag(&mut t, from, to);
    assert_eq!(
        t.studio.roll().chosen_time(),
        Some(bar_start(1)..bar_start(2))
    );
    let point = ruler(&t, bar_start(1) + 4 * STEP, true, 0.0);
    t.secondary(point);
    assert_eq!(
        names(&t),
        [
            "Add empty space here",
            "Take out this time",
            "Repeat this time",
            "Keep only this",
        ]
    );
    let before = t.studio.song().clone();
    t.choose_context("Repeat this time");
    assert_eq!(times(&t).loop_length, bar_start(3));
    assert_eq!(t.notes().len(), 3);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_right_click_takes_the_bar_under_it() {
    let mut t = two_notes();
    let point = ruler(&t, bar_start(1) + 4 * STEP, true, 0.0);
    t.secondary(point);
    t.choose_context("Take out this time");
    assert_eq!(times(&t).loop_length, bar_start(1));
    assert_eq!(t.notes().len(), 1);
}

#[test]
fn escape_lets_the_chosen_time_go() {
    let mut t = two_notes();
    let from = ruler(&t, STEP, true, 0.0);
    let to = ruler(&t, bar_start(1), true, 0.0);
    drag(&mut t, from, to);
    assert!(t.studio.roll().chosen_time().is_some());
    t.key(Key::Escape);
    assert_eq!(t.studio.roll().chosen_time(), None);
}

#[test]
fn the_actions_work_without_the_pointer() {
    let mut t = two_notes();
    let run = |t: &mut Test, edit| {
        t.studio.run(ActionId::Part(edit), false, &mut t.text);
        t.studio.refresh();
    };
    // The note that was added last is chosen, in bar 2.
    run(&mut t, PartEdit::RepeatNotes);
    assert_eq!(
        (times(&t).loop_start, times(&t).loop_length),
        (bar_start(1), bar_start(1))
    );
    let step = t.studio.roll().grid_size().ticks();
    run(&mut t, PartEdit::StartLater);
    assert_eq!(times(&t).offset, step);
    run(&mut t, PartEdit::StartEarlier);
    assert_eq!(times(&t).offset, 0);
    run(&mut t, PartEdit::RepeatEarlier);
    assert_eq!(times(&t).loop_start, bar_start(1) - step);
    run(&mut t, PartEdit::RepeatLater);
    assert_eq!(times(&t).loop_start, bar_start(1));
    run(&mut t, PartEdit::Time(TimeEdit::Keep));
    assert_eq!(
        (times(&t).loop_start, times(&t).loop_length),
        (0, bar_start(1))
    );
    assert_eq!(t.notes().len(), 1);
    run(&mut t, PartEdit::Time(TimeEdit::Insert));
    assert_eq!(times(&t).loop_length, bar_start(2));
}

#[test]
fn option_shift_drag_slides_the_notes_inside_the_clip() {
    let mut t = two_notes();
    let (before, notes, old) = (t.studio.song().clone(), t.notes(), times(&t));
    let from = t.row_point(0, bar_start(1) / 2);
    let to = t.row_point(0, bar_start(3) / 2);
    let held = Modifiers {
        shift: true,
        word: true,
        ..NONE
    };
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: held,
    });
    t.send(Event::PointerMove { point: to });
    assert_eq!(*t.studio.song(), before);
    t.send(Event::PointerUp { point: to });
    let now = times(&t);
    assert_eq!((now.start, now.length), (old.start, old.length));
    // A bar later, so the clip begins with its second bar.
    assert_eq!(now.offset, bar_start(1));
    assert_eq!(t.notes(), notes);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn option_shift_drag_slides_the_notes_earlier_in_a_clip_at_the_start_of_the_song() {
    let mut t = two_notes();
    let old = times(&t);
    assert_eq!(old.start, 0);
    let from = t.row_point(0, bar_start(1));
    let to = t.row_point(0, bar_start(1) / 2);
    let held = Modifiers {
        shift: true,
        word: true,
        ..NONE
    };
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: held,
    });
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    let now = times(&t);
    assert_eq!((now.start, now.length), (old.start, old.length));
    // Half a bar earlier, so the clip begins half a bar into its notes.
    assert_eq!(now.offset, bar_start(1) / 2);
}

/// Drags the flag a bar later, and chooses the first bar along the numbers.
fn drag_the_flag_and_choose_a_bar(t: &mut Test) {
    let from = ruler(t, 0, false, 3.0);
    let to = ruler(t, bar_start(1), false, 3.0);
    drag(t, from, to);
    assert_eq!(times(t).offset, bar_start(1));
    let from = ruler(t, 0, true, 2.0);
    let to = ruler(t, bar_start(1), true, -2.0);
    drag(t, from, to);
}

fn add_space(t: &mut Test) {
    let action = ActionId::Part(PartEdit::Time(TimeEdit::Insert));
    t.studio.run(action, false, &mut t.text);
    t.studio.refresh();
}

#[test]
fn the_ruler_works_above_the_drum_steps() {
    let mut t = Test::with_steps();
    let old = times(&t);
    drag_the_flag_and_choose_a_bar(&mut t);
    add_space(&mut t);
    assert_eq!(times(&t).loop_length, old.loop_length + bar_start(1));
}

#[test]
fn the_ruler_works_in_the_smallest_window() {
    let mut t = two_notes();
    t.resize((640.0, 420.0));
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    assert!(roll.x >= 0.0 && roll.x + roll.w <= 640.0);
    assert!(roll.y >= 0.0 && roll.y + roll.h <= 420.0);
    // The flag, and the end of the first bar, are in sight.
    for tick in [0, bar_start(1)] {
        let point = ruler(&t, tick, false, 3.0);
        assert!(roll.contains(point), "{point:?} {roll:?}");
    }
    let old = times(&t);
    drag_the_flag_and_choose_a_bar(&mut t);
    add_space(&mut t);
    assert_eq!(times(&t).loop_length, old.loop_length + bar_start(1));
}
