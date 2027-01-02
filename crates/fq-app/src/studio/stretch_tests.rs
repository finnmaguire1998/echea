//! Stretching the chosen notes by their ends, as a person would.

use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::piano_roll::NoteAction;

const COMMAND: Modifiers = Modifiers {
    shift: false,
    command: true,
    word: false,
    control: false,
};

/// A phrase of two notes, from the start of the second step to the end of the fifth.
const PHRASE: [(u8, i64, i64); 2] = [(60, STEP, 2 * STEP), (64, 4 * STEP, 5 * STEP)];

impl Test {
    /// A song with the phrase, all of it chosen.
    fn with_phrase() -> Self {
        let mut t = Self::with_notes(&PHRASE);
        t.shortcut('a');
        t
    }

    fn bar(&self) -> Option<[Rect; 3]> {
        let id = self.studio.ids.roll;
        let roll = self.studio.tree.get::<PianoRoll>(id).unwrap();
        roll.stretch_bar(self.studio.tree.rect(id))
    }

    /// The middle of the left or right handle.
    fn handle(&self, right: bool) -> [f32; 2] {
        let [_, start, end] = self.bar().expect("there is a bar");
        let handle = if right { end } else { start };
        [handle.x + handle.w / 2.0, handle.y + handle.h / 2.0]
    }

    /// A point as far from a handle as this many ticks take up.
    fn along(&self, right: bool, ticks: i64) -> [f32; 2] {
        let [x, y] = self.handle(right);
        let step = self.cell(60, 0).w;
        [x + ticks as f32 / STEP as f32 * step, y]
    }

    fn stretch(&mut self, right: bool, ticks: i64) {
        let (from, to) = (self.handle(right), self.along(right, ticks));
        self.drag(from, to);
    }

    fn stretch_said(&self) -> Option<String> {
        self.studio.note_message.clone()
    }
}

#[test]
fn a_bar_shows_over_notes_that_start_apart() {
    let mut t = Test::with_notes(&PHRASE);
    assert_eq!(t.bar(), None);
    t.click(60, 1);
    assert_eq!(t.bar(), None, "one note has no spacing");
    t.shortcut('a');
    let [line, left, right] = t.bar().unwrap();
    let cell = t.cell(60, 0);
    assert_eq!(
        (line.x, line.x + line.w),
        (cell.x + cell.w, cell.x + 5.0 * cell.w)
    );
    assert_eq!((left.x, right.x + right.w), (line.x, line.x + line.w));
    let mut together = Test::with_notes(&[(60, 0, STEP), (64, 0, 2 * STEP)]);
    together.shortcut('a');
    assert_eq!(together.bar(), None, "they start at the same time");
}

#[test]
fn the_bar_covers_no_note_and_no_mark_at_the_smallest_size() {
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        let mut t = Test::with_phrase();
        t.resize(size);
        let grid = t.grid();
        let roll = t.studio.tree.rect(t.studio.ids.roll);
        for rect in t.bar().unwrap() {
            assert!(rect.y + rect.h <= grid.y, "{size:?}");
            // The bar numbers are above it.
            assert!(rect.y >= roll.y + 14.0, "{size:?}");
        }
    }
}

#[test]
fn a_handle_stretches_from_the_other_end() {
    let mut t = Test::with_phrase();
    // Twice as long as the four steps.
    t.stretch(true, 4 * STEP);
    let doubled = [(60, STEP, 3 * STEP), (64, 7 * STEP, 9 * STEP)];
    assert_eq!(t.ticks(), doubled);
    assert_eq!(t.stretch_said().as_deref(), Some("200%"));
    assert_eq!(t.chosen(), doubled);
    assert!(t.undo());
    assert_eq!(t.ticks(), PHRASE, "one drag is one step");
    assert!(!t.studio.history.can_undo());

    let mut t = Test::with_phrase();
    t.stretch(false, 2 * STEP);
    let half = [
        (60, 3 * STEP, 3 * STEP + STEP / 2),
        (64, 9 * STEP / 2, 5 * STEP),
    ];
    assert_eq!(t.ticks(), half);
    assert_eq!(t.stretch_said().as_deref(), Some("50%"));
}

#[test]
fn stretching_to_twice_and_back_gives_the_first_notes() {
    let mut t = Test::with_notes(&[(60, STEP, STEP + 1_000), (64, 4 * STEP + 7, 5 * STEP)]);
    t.shortcut('a');
    let before = t.ticks();
    let from = t.handle(true);
    let [far, back] = [t.along(true, 4 * STEP), from];
    t.down(from);
    t.send(Event::PointerMove { point: far });
    assert_ne!(t.on_screen(), before);
    t.send(Event::PointerMove { point: back });
    assert_eq!(t.on_screen(), before);
    t.send(Event::PointerUp { point: back });
    assert_eq!(t.ticks(), before);
    assert!(!t.studio.history.can_undo(), "nothing changed");
}

#[test]
fn stretching_past_the_end_says_how_long_the_part_grows() {
    let mut t = Test::with_notes(&[(60, 24 * STEP, 26 * STEP), (64, 28 * STEP, 30 * STEP)]);
    t.shortcut('a');
    let (from, to) = (t.handle(true), t.along(true, 4 * STEP));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    assert_eq!(t.stretch_said().as_deref(), Some("Part grows to 3 bars."));
    t.send(Event::PointerUp { point: to });
}

#[test]
fn it_moves_by_the_grid_and_freely_with_command() {
    let mut t = Test::with_phrase();
    t.stretch(true, STEP * 13 / 10);
    assert_eq!(t.ticks()[1].2, 6 * STEP, "the nearest line");
    let mut t = Test::with_phrase();
    let (from, to) = (t.handle(true), t.along(true, STEP * 13 / 10));
    t.drag_with(from, to, COMMAND);
    let end = t.ticks()[1].2;
    assert!(
        (end - (5 * STEP + STEP * 13 / 10)).abs() < STEP / 10,
        "{end}"
    );
}

#[test]
fn escape_during_the_drag_puts_the_notes_back() {
    let mut t = Test::with_phrase();
    let (from, to) = (t.handle(true), t.along(true, 4 * STEP));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    assert_eq!(t.on_screen(), PHRASE);
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.ticks(), PHRASE);
    assert_eq!(t.chosen(), PHRASE);
}

#[test]
fn the_drag_stops_at_the_ends_of_the_loop() {
    let mut t = Test::with_phrase().walled();
    t.stretch(false, -100 * STEP);
    assert_eq!(t.ticks()[0].1, 0);
    assert_eq!(t.ticks()[1].2, 5 * STEP);
    let mut t = Test::with_phrase().walled();
    let far = [t.grid().x + t.grid().w + 400.0, t.handle(true)[1]];
    t.drag(t.handle(true), far);
    assert_eq!(t.ticks()[1].2, t.studio.song().loop_length());
    assert_eq!(t.ticks()[0].1, STEP);
}

#[test]
fn a_click_on_a_handle_changes_nothing() {
    let mut t = Test::with_phrase();
    let handle = t.handle(true);
    t.drag(handle, handle);
    assert_eq!(t.ticks(), PHRASE);
    assert_eq!(t.chosen(), PHRASE);
    assert!(!t.studio.history.can_undo());
}

#[test]
fn a_stretched_note_wins_over_what_is_beneath() {
    let mut t = Test::with_notes(&[PHRASE[0], PHRASE[1], (64, 7 * STEP, 12 * STEP)]);
    t.click(60, 1);
    let choose_second = |t: &mut Test| {
        let point = t.point(64, 4, 0.5);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        t.drag_with(point, point, shift);
    };
    choose_second(&mut t);
    t.stretch(true, 4 * STEP);
    let expected = [(60, STEP, 3 * STEP), (64, 7 * STEP, 9 * STEP)];
    assert_eq!(t.ticks(), expected);
}

#[test]
fn the_menu_stretches_a_step_at_a_time() {
    let mut t = Test::with_phrase();
    t.choose_action(NoteAction::StretchLonger);
    // Five steps where there were four.
    let longer = [
        (60, STEP, STEP + STEP * 5 / 4),
        (64, STEP + STEP * 15 / 4, 6 * STEP),
    ];
    assert_eq!(t.ticks(), longer);
    assert_eq!(t.stretch_said().as_deref(), Some("125%"));
    t.choose_action(NoteAction::StretchShorter);
    assert_eq!(t.ticks(), PHRASE);
    assert!(t.undo());
    assert_eq!(t.ticks(), longer);
}
