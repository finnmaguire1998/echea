//! The pedal and the wheels from the keyboard, as a person would change them.

use fq_model::MoveKind;
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::{look, tree::Modifiers};

use super::{tests::Test, *};
use crate::piano_roll::NoteAction;

const NONE: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: false,
    control: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const OPTION: Modifiers = Modifiers { word: true, ..NONE };
const COMMAND: Modifiers = Modifiers {
    command: true,
    ..NONE
};

impl Test {
    /// This lane, with the keyboard in it.
    fn in_keys(lane: Lane) -> Self {
        let mut t = Self::with_notes(&[(60, 0, STEP)]);
        t.studio.run(ActionId::ShowLane(lane), false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t.choose_action(NoteAction::EditLane);
        t
    }

    fn lane_moves(&self, kind: MoveKind) -> Vec<(i64, i16)> {
        let clip = self.studio.tracks.clip.unwrap();
        self.studio.song().clip(clip).unwrap().moves(kind).collect()
    }

    /// Where a control is away from rest, in sixteenths.
    fn stretches(&self, kind: MoveKind) -> Vec<(i64, i64)> {
        let points = self.lane_moves(kind);
        let parts = crate::move_lane::away(&points, 32 * STEP).into_iter();
        parts.map(|p| (p.start / STEP, p.end / STEP)).collect()
    }

    fn lane_place(&self) -> Option<i64> {
        let id = self.studio.ids.roll;
        self.studio.tree.get::<PianoRoll>(id).unwrap().lane_place()
    }
}

#[test]
fn a_late_pedal_can_be_put_right() {
    let mut t = Test::in_keys(Lane::Pedal);
    let pedal = MoveKind::Pedal;
    // Two steps along, and then one is added.
    t.key(Key::Right);
    t.key(Key::Right);
    t.key(Key::Enter);
    assert_eq!(t.stretches(pedal), [(2, 3)]);
    t.key_with(Key::Right, SHIFT);
    t.key_with(Key::Right, SHIFT);
    assert_eq!(t.stretches(pedal), [(2, 5)]);
    t.key(Key::Left);
    assert_eq!(t.stretches(pedal), [(1, 4)]);
    t.key_with(Key::Left, SHIFT);
    assert_eq!(t.stretches(pedal), [(1, 3)]);
    // Its start.
    let both = Modifiers {
        shift: true,
        ..OPTION
    };
    t.key_with(Key::Left, both);
    assert_eq!(t.stretches(pedal), [(0, 3)]);
    t.key_with(Key::Right, both);
    assert_eq!(t.stretches(pedal), [(1, 3)]);
    // By less than the grid.
    t.key_with(Key::Right, COMMAND);
    assert_eq!(t.lane_moves(pedal)[0], (STEP + STEP / 8, 1));
    assert!(t.undo());
    assert_eq!(t.stretches(pedal), [(1, 3)], "each change is one step");
    assert_eq!(t.lane_moves(pedal)[0], (STEP, 1));
    t.key(Key::Delete);
    assert_eq!(t.stretches(pedal), []);
    assert!(t.undo());
    t.key(Key::Enter);
    assert_eq!(t.stretches(pedal), [], "Enter removes it too");
}

#[test]
fn a_stretch_stops_at_its_neighbours() {
    let mut t = Test::in_keys(Lane::Pedal);
    let pedal = MoveKind::Pedal;
    t.key(Key::Enter);
    // Another, drawn with the pointer from the fourth step.
    t.drag_in_lane((4.1, 0.5), (5.9, 0.5));
    assert_eq!(t.stretches(pedal), [(0, 1), (4, 6)]);
    t.choose_action(NoteAction::EditLane);
    (0..2).for_each(|_| t.key_with(Key::Right, SHIFT));
    assert_eq!(t.stretches(pedal), [(0, 3), (4, 6)]);
    // Moved up against it, the two become one.
    t.key(Key::Right);
    assert_eq!(t.stretches(pedal), [(1, 6)]);
    assert!(t.undo());
    t.key_with(Key::Right, OPTION);
    (0..3).for_each(|_| t.key(Key::Left));
    assert_eq!(
        t.stretches(pedal),
        [(0, 5)],
        "it stops where the first ends"
    );
}

#[test]
fn option_goes_from_one_stretch_to_the_next() {
    let mut t = Test::in_keys(Lane::Pedal);
    let pedal = MoveKind::Pedal;
    t.key(Key::Enter);
    (0..4).for_each(|_| t.key(Key::Right));
    // It has moved on, so another goes where it was.
    assert_eq!(t.stretches(pedal), [(4, 5)]);
    t.key(Key::Escape);
    t.click(60, 0);
    t.choose_action(NoteAction::EditLane);
    assert_eq!(t.lane_place(), Some(4 * STEP));
    t.key_with(Key::Left, OPTION);
    assert_eq!(t.lane_place(), Some(4 * STEP), "there is none before it");
}

#[test]
fn the_mark_is_in_the_lane_and_fits_the_smallest_window_that_has_one() {
    for theme in [
        look::Theme::Charcoal,
        look::Theme::Black,
        look::Theme::Light,
    ] {
        let mut t = Test::in_keys(Lane::Pedal);
        t.studio.run(ActionId::Theme(theme), false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t.key(Key::Enter);
        assert_eq!(t.stretches(MoveKind::Pedal), [(0, 1)], "{theme:?}");
        assert!(t.lane_place().is_some());
    }
}

#[test]
fn a_wheel_movement_can_be_added_and_given_a_value() {
    for (lane, kind, first, small) in [
        (Lane::Wheel, MoveKind::Wheel, 16, 1),
        (Lane::Bend, MoveKind::Bend, 1_024, 64),
    ] {
        let mut t = Test::in_keys(lane);
        t.key(Key::Enter);
        assert_eq!(t.lane_moves(kind)[0], (0, first));
        t.key(Key::Up);
        assert_eq!(t.lane_moves(kind)[0], (0, first + small));
        t.key(Key::Down);
        t.key(Key::PageUp);
        let second = crate::move_lane::moved(kind, first, true);
        assert_eq!(t.lane_moves(kind)[0], (0, second));
        // As Louder and Quieter do in this lane.
        t.key_with(Key::Down, COMMAND);
        assert_eq!(t.lane_moves(kind)[0], (0, first));
        assert!(t.undo());
        assert_eq!(t.lane_moves(kind)[0], (0, second));
    }
}

#[test]
fn escape_and_the_pointer_give_the_keys_back_to_the_grid() {
    let mut t = Test::in_keys(Lane::Pedal);
    assert!(t.lane_place().is_some());
    t.key(Key::Escape);
    assert_eq!(t.lane_place(), None);
    t.key(Key::Enter);
    assert_eq!(t.stretches(MoveKind::Pedal), [], "Enter was for the grid");
    t.choose_action(NoteAction::EditLane);
    let point = t.point(60, 4, 0.5);
    t.drag(point, point);
    assert_eq!(t.lane_place(), None);
}

#[test]
fn there_is_no_lane_to_edit_without_the_pedal_or_a_wheel() {
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    assert!(!t.usable().contains(&NoteAction::EditLane));
    t.studio
        .run(ActionId::ShowLane(Lane::Loudness), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.usable().contains(&NoteAction::EditLane));
}
