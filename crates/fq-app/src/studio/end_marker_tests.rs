//! Dragging the end of the part in the bar numbers above the notes.

use std::time::{Duration, Instant};

use fq_model::{Clip, ClipTimes};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};
use fq_ui::tree::{Modifiers, PointerShape};

use super::{tests::Test, *};

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};

/// A point of the bar numbers at a tick.
fn numbers(t: &Test, tick: i64) -> [f32; 2] {
    let id = t.studio.ids.roll;
    let roll = t.studio.tree.get::<PianoRoll>(id).unwrap();
    roll.number_point(t.studio.tree.rect(id), tick)
}

/// The end marker is just left of the end of the part.
fn marker(t: &Test) -> [f32; 2] {
    let [x, y] = numbers(t, times(t).loop_length);
    [x - 3.0, y]
}

fn times(t: &Test) -> ClipTimes {
    let id = t.studio.tracks.clip.unwrap();
    t.studio.song().clip(id).unwrap().times()
}

/// Drags the marker to where the pointer is at `tick`.
fn drag_to(t: &mut Test, tick: i64, modifiers: Modifiers) {
    let (from, to) = (marker(t), numbers(t, tick));
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers,
    });
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
}

fn set_times(t: &mut Test, times: ClipTimes) {
    let id = t.studio.tracks.clip.unwrap();
    let track = t.studio.song().track_of(id).unwrap();
    t.studio.apply(Command::ChangeClip(id, track, times));
}

#[test]
fn dragging_the_marker_makes_a_clip_that_plays_once_longer_and_shorter() {
    let mut t = Test::new();
    t.click(60, 20);
    let notes = t.notes();
    let before = t.studio.song().clone();
    drag_to(&mut t, bar_start(4) + 100, NONE);
    assert_eq!(
        (times(&t).loop_length, times(&t).length),
        (bar_start(4), bar_start(4))
    );
    assert_eq!(t.studio.song().loop_length(), bar_start(4));
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
    // Shorter, past the note, which is hidden and kept.
    drag_to(&mut t, bar_start(1), NONE);
    assert_eq!(times(&t).loop_length, bar_start(1));
    assert_eq!(t.notes(), notes, "they are hidden, and kept");
    drag_to(&mut t, bar_start(2), NONE);
    assert_eq!(t.notes(), notes);
}

#[test]
fn a_clip_that_repeats_keeps_its_place_on_the_timeline() {
    let mut t = Test::new();
    let new = ClipTimes {
        length: bar_start(8),
        ..times(&t)
    };
    set_times(&mut t, new);
    drag_to(&mut t, bar_start(4), NONE);
    assert_eq!(
        (times(&t).loop_length, times(&t).length),
        (bar_start(4), bar_start(8))
    );
}

#[test]
fn it_stops_at_the_next_clip() {
    let mut t = Test::new();
    let id = t.studio.tracks.clip.unwrap();
    let track = t.studio.song().track_of(id).unwrap();
    let next = t.studio.song().new_clip_id();
    let after = Clip::new(ClipTimes::new(bar_start(3), bar_start(1)));
    t.studio
        .apply(Command::AddClip(track, next, Box::new(after)));
    drag_to(&mut t, bar_start(5), NONE);
    assert_eq!(
        (times(&t).loop_length, times(&t).length),
        (bar_start(5), bar_start(3))
    );
    let next = t.studio.song().clip(next).unwrap().times();
    assert_eq!(next, ClipTimes::new(bar_start(3), bar_start(1)));
}

#[test]
fn command_ignores_the_grid() {
    let mut t = Test::new();
    let free = Modifiers {
        command: true,
        ..NONE
    };
    drag_to(&mut t, bar_start(2) + 3 * TICKS_PER_SIXTEENTH + 7, free);
    assert_eq!(
        times(&t).loop_length,
        bar_start(2) + 3 * TICKS_PER_SIXTEENTH
    );
}

#[test]
fn escape_during_the_drag_leaves_everything_as_it_was() {
    let mut t = Test::new();
    let before = t.studio.song().clone();
    let (from, to) = (marker(&t), numbers(&t, bar_start(4)));
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: NONE,
    });
    t.send(Event::PointerMove { point: to });
    assert_eq!(*t.studio.song(), before, "nothing changes until release");
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_part_that_starts_elsewhere_has_a_marker_too() {
    let mut t = Test::new();
    let new = ClipTimes {
        offset: TICKS_PER_SIXTEENTH,
        ..times(&t)
    };
    set_times(&mut t, new);
    drag_to(&mut t, bar_start(4), NONE);
    assert_eq!(times(&t).loop_length, bar_start(4));
    assert_eq!(times(&t).offset, TICKS_PER_SIXTEENTH);
}

#[test]
fn the_view_scrolls_when_the_end_is_held_near_the_right_side() {
    let mut t = Test::new();
    let (from, grid) = (marker(&t), t.grid());
    let to = [grid.x + grid.w + 6.0, from[1]];
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: NONE,
    });
    t.send(Event::PointerMove { point: to });
    let id = t.studio.ids.roll;
    let size = t.studio.tree.rect(id);
    let size = Size::new(size.w, size.h);
    let mut now = Instant::now();
    for _ in 0..200 {
        now += Duration::from_millis(16);
        let roll = t.studio.tree.get_mut::<PianoRoll>(id).unwrap();
        roll.auto_scroll(size, now);
    }
    t.send(Event::PointerUp { point: to });
    assert!(times(&t).loop_length >= bar_start(4), "{:?}", times(&t));
}

#[test]
fn taking_the_end_a_little_to_the_left_does_not_scroll_on() {
    let mut t = Test::new();
    let from = marker(&t);
    t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: NONE,
    });
    let to = [from[0] - 6.0, from[1]];
    t.send(Event::PointerMove { point: to });
    let roll = t.studio.tree.get::<PianoRoll>(t.studio.ids.roll).unwrap();
    assert!(!roll.is_auto_scrolling());
    t.send(Event::PointerUp { point: to });
    assert_eq!(times(&t).loop_length, bar_start(2));
}

/// The side of the grid at the end of the part, beside a row.
fn side(t: &Test, pitch: u8) -> [f32; 2] {
    let [x, _] = numbers(t, times(t).loop_length);
    let row = t.cell(pitch, 0);
    [x - 3.0, row.y + row.h / 2.0]
}

fn drag_side(t: &mut Test, pitch: u8, tick: i64) {
    let from = side(t, pitch);
    let to = [numbers(t, tick)[0], from[1]];
    t.drag(from, to);
}

#[test]
fn the_side_of_the_grid_drags_the_end_too() {
    let mut t = Test::new();
    drag_side(&mut t, 60, bar_start(4));
    assert_eq!(times(&t).loop_length, bar_start(4));
    assert_eq!(t.notes(), [], "it drew nothing");
    drag_side(&mut t, 64, bar_start(1));
    assert_eq!(times(&t).loop_length, bar_start(1));
    assert!(t.undo());
    assert_eq!(times(&t).loop_length, bar_start(4));
}

#[test]
fn a_click_on_the_side_of_the_grid_does_nothing() {
    let mut t = Test::new();
    let before = t.studio.song().clone();
    let point = side(&t, 60);
    t.drag(point, point);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_pointer_and_a_line_show_that_the_side_can_be_dragged() {
    let mut t = Test::new();
    let point = side(&t, 60);
    t.send(Event::PointerMove { point });
    assert_eq!(t.studio.tree.pointer_shape(), PointerShape::Sideways);
}

#[test]
fn a_note_at_the_end_of_the_part_comes_before_the_side_of_the_grid() {
    let mut t = Test::new();
    t.click(60, 31);
    let from = side(&t, 60);
    t.drag(from, [from[0] - 80.0, from[1]]);
    assert_eq!(times(&t).loop_length, bar_start(2), "the note was taken");
    // Another row of the same edge is free.
    drag_side(&mut t, 64, bar_start(3));
    assert_eq!(times(&t).loop_length, bar_start(3));
}

#[test]
fn the_side_drags_the_end_in_steps_too() {
    let mut t = Test::new();
    t.studio.run(
        ActionId::AddTrack(fq_devices::drum_kit::ID),
        false,
        &mut t.text,
    );
    t.studio.run(ActionId::Steps, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let length = times(&t).loop_length;
    drag_side(&mut t, 36, length + bar_start(2));
    assert_eq!(times(&t).loop_length, length + bar_start(2));
}

#[test]
fn with_a_later_repeat_the_end_goes_where_it_is_dragged() {
    let mut t = Test::new();
    // A bar that plays once, then a bar that repeats.
    let new = ClipTimes {
        length: bar_start(6),
        loop_start: bar_start(1),
        loop_length: bar_start(1),
        ..times(&t)
    };
    set_times(&mut t, new);
    let drag_end = |t: &mut Test, tick: i64| {
        let [x, y] = numbers(t, times(t).content_end());
        let (from, to) = ([x - 3.0, y], numbers(t, tick));
        t.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers: NONE,
        });
        t.send(Event::PointerMove { point: to });
        t.send(Event::PointerUp { point: to });
    };
    drag_end(&mut t, bar_start(3));
    assert_eq!(times(&t).content_end(), bar_start(3));
    assert_eq!(times(&t).loop_start, bar_start(1));
    // Never to where the repeat starts, or before it.
    drag_end(&mut t, 0);
    assert_eq!(times(&t).content_end(), bar_start(2));
    assert_eq!(times(&t).length, bar_start(6));
}
