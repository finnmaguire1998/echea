//! Painting a run of notes with Option and Draw.

use fq_model::{ClipTimes, Command};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start, grid::GridSize};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::piano_roll::FULL;

const OPTION: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: true,
    control: false,
};

/// Draw is on as the app starts.
fn drawing(notes: &[(u8, i64, i64)]) -> Test {
    Test::with_notes(notes)
}

/// A run of sixteenths on one pitch, from the step `from` to the step `to`.
fn run(pitch: u8, steps: std::ops::RangeInclusive<i64>) -> Vec<(u8, i64, i64)> {
    steps
        .map(|step| (pitch, step * STEP, (step + 1) * STEP))
        .collect()
}

#[test]
fn option_and_a_drag_put_a_note_on_every_line_and_choose_them() {
    let mut t = drawing(&[]);
    t.drag_with(t.at(60, 4 * STEP + 100), t.at(60, 7 * STEP + 100), OPTION);
    assert_eq!(t.ticks(), run(60, 4..=7));
    assert_eq!(t.chosen(), run(60, 4..=7));
    assert!(t.undo());
    assert_eq!(t.ticks(), [], "the whole run is one step");
    assert!(!t.undo());
}

#[test]
fn a_jump_of_32_steps_leaves_no_gaps() {
    let mut t = drawing(&[]);
    t.drag_with(t.at(60, 100), t.at(60, 32 * STEP - 100), OPTION);
    assert_eq!(t.ticks(), run(60, 0..=31));
}

#[test]
fn the_notes_follow_the_pointer_up_and_down() {
    let mut t = drawing(&[]);
    t.drag_with(t.at(60, 100), t.at(63, 3 * STEP + 100), OPTION);
    let pitches: Vec<_> = t.ticks().iter().map(|note| note.0).collect();
    assert_eq!(pitches, [60, 61, 62, 63]);
}

#[test]
fn dragging_back_takes_the_notes_past_the_pointer_away() {
    let mut t = drawing(&[]);
    t.down_with(t.at(60, 4 * STEP + 100), OPTION);
    t.to(t.at(60, 12 * STEP + 100));
    assert_eq!(t.on_screen(), run(60, 4..=12));
    t.to(t.at(60, 6 * STEP + 100));
    assert_eq!(t.on_screen(), run(60, 4..=6));
    // And the other way from where it began.
    t.to(t.at(60, 2 * STEP + 100));
    assert_eq!(t.on_screen(), run(60, 2..=4));
    t.up(t.at(60, 2 * STEP + 100));
    assert_eq!(t.ticks(), run(60, 2..=4));
}

#[test]
fn a_note_in_the_way_stays_as_it_was() {
    let long = (60, 2 * STEP, 4 * STEP + 100);
    let mut t = drawing(&[long]);
    t.drag_with(t.at(60, 100), t.at(60, 6 * STEP + 100), OPTION);
    let mut expected = run(60, 0..=1);
    expected.push(long);
    expected.extend(run(60, 5..=6));
    assert_eq!(t.ticks(), expected);
}

#[test]
fn a_run_past_the_end_keeps_a_note_that_was_not_shown() {
    let hidden = (60, 20 * STEP, 21 * STEP + 100);
    let mut t = drawing(&[hidden]);
    let id = t.studio.tracks.clip.unwrap();
    let times = ClipTimes::new(0, bar_start(1));
    t.studio
        .apply(Command::ChangeClip(id, TrackId::new(0), times));
    t.studio.history.end_step();
    t.studio.layout(t.size, &mut t.text);
    // Zooming out shows the bar past the end.
    for _ in 0..4 {
        t.shortcut('[');
    }
    t.drag_with(t.at(60, 14 * STEP + 100), t.at(60, 24 * STEP + 100), OPTION);
    let mut expected = run(60, 14..=19);
    expected.push(hidden);
    expected.extend(run(60, 22..=24));
    assert_eq!(t.ticks(), expected);
}

#[test]
fn escape_adds_nothing() {
    let mut t = drawing(&[]);
    t.down_with(t.at(60, 100), OPTION);
    t.to(t.at(60, 9 * STEP));
    t.key(Key::Escape);
    t.up(t.at(60, 9 * STEP));
    assert_eq!(t.ticks(), []);
}

#[test]
fn a_run_follows_every_grid_with_and_without_snap() {
    for size in GridSize::ALL {
        for snap in [true, false] {
            let mut t = drawing(&[]).walled();
            t.studio.roll().set_grid(size);
            t.studio.roll().set_snap(snap);
            t.studio.refresh();
            t.studio.layout(t.size, &mut t.text);
            // A part of two bars has room for two of the longest.
            let (first, last) = if size == GridSize::Bar {
                (0, 1)
            } else {
                (1, 4)
            };
            let to = size.line(last) + 200;
            t.drag_with(t.at(60, size.line(first) + 100), t.at(60, to), OPTION);
            let notes = t.ticks();
            let mut expected = if snap { size.line(first) } else { notes[0].1 };
            assert!(
                (notes[0].1 - size.line(first)).abs() <= 400,
                "{}",
                size.name()
            );
            for (_, start, end) in &notes {
                assert_eq!(*start, expected, "{}", size.name());
                let next = if snap {
                    size.after(*start)
                } else {
                    start + size.ticks()
                };
                assert_eq!(*end, next.min(32 * STEP), "{}", size.name());
                expected = next;
            }
            // Without Snap, the last step may not fit in the part.
            let count = last - first + i64::from(snap);
            // Nor do those past the part's end count.
            let count = count.min(size.index(32 * STEP - 1) - first + 1);
            assert!(notes.len() as i64 >= count, "{}", size.name());
        }
    }
}

#[test]
fn a_full_song_takes_only_what_there_is_room_for() {
    let most: Vec<_> = (0..Song::MOST_NOTES as i64 - 3)
        .map(|i| (i, i % 256 * (STEP / 8)))
        .map(|(i, start)| {
            // Pitch 30 is left free, in the middle of what is in sight.
            let pitch = (i / 256) as u8;
            let pitch = if pitch < 30 { pitch } else { pitch + 1 };
            (pitch, start, start + 100)
        })
        .collect();
    let mut t = drawing(&most);
    t.drag_with(t.at(30, STEP / 8), t.at(30, 9 * STEP), OPTION);
    assert_eq!(t.ticks().len(), Song::MOST_NOTES);
    assert!(t.studio.note_message.as_deref() == Some(FULL));
}

#[test]
fn without_draw_option_and_a_drag_draw_a_box_as_before() {
    let mut t = Test::new();
    t.act(ActionId::Draw);
    t.drag_with(t.at(60, 100), t.at(60, 5 * STEP), OPTION);
    assert_eq!(t.ticks(), []);
}

#[test]
fn only_the_note_under_the_pointer_is_heard() {
    let mut t = drawing(&[]);
    t.down_with(t.at(60, 100), OPTION);
    t.listen(48_000);
    t.to(t.at(60, 30 * STEP));
    assert!(t.listen(4_800) > 0.01, "the last note is heard");
    assert!(t.listen(96_000) >= 0.0);
    t.to(t.at(60, 30 * STEP + 10));
    assert_eq!(t.listen(4_800), 0.0, "the same note is not heard again");
}
