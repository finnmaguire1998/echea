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
    // Over the empty place between them, and on to the second.
    t.key_with(Key::Right, OPTION);
    t.key_with(Key::Right, OPTION);
    (0..3).for_each(|_| t.key(Key::Left));
    assert_eq!(
        t.stretches(pedal),
        [(0, 5)],
        "it stops where the first ends"
    );
}

#[test]
fn a_second_stretch_can_be_added_and_option_goes_between_them() {
    for (lane, kind) in [
        (Lane::Pedal, MoveKind::Pedal),
        (Lane::Wheel, MoveKind::Wheel),
        (Lane::Bend, MoveKind::Bend),
    ] {
        let mut t = Test::in_keys(lane);
        t.key(Key::Enter);
        // Off it, to the third step, and along two more.
        t.key_with(Key::Right, OPTION);
        assert_eq!(t.lane_place(), Some(2 * STEP));
        t.key(Key::Right);
        t.key(Key::Right);
        t.key(Key::Enter);
        assert_eq!(t.stretches(kind), [(0, 1), (4, 5)], "{kind:?}");
        // Back to the empty place before it, then to the first.
        t.key_with(Key::Left, OPTION);
        assert_eq!(t.lane_place(), Some(2 * STEP));
        t.key_with(Key::Left, OPTION);
        assert_eq!(t.lane_place(), Some(0));
        t.key_with(Key::Right, OPTION);
        t.key(Key::Left);
        assert_eq!(t.lane_place(), Some(STEP));
        t.key(Key::Left);
        assert_eq!(t.lane_place(), Some(STEP), "it does not go on to a stretch");
        assert_eq!(t.stretches(kind), [(0, 1), (4, 5)]);
    }
}

#[test]
fn one_step_of_a_wheel_movement_can_have_its_own_value() {
    let mut t = Test::in_keys(Lane::Wheel);
    let wheel = MoveKind::Wheel;
    t.key(Key::Enter);
    (0..2).for_each(|_| t.key_with(Key::Right, SHIFT));
    assert_eq!(t.stretches(wheel), [(0, 3)]);
    // Inside it, and on to its second step.
    t.key(Key::Enter);
    t.key(Key::Right);
    t.key(Key::PageUp);
    let values = [(0, 16), (STEP, 32), (2 * STEP, 16), (3 * STEP, 0)];
    assert_eq!(t.lane_moves(wheel), values);
    // Out again, the whole of it changes.
    t.key(Key::Escape);
    assert!(t.lane_place().is_some());
    t.key(Key::Up);
    let values = [(0, 17), (STEP, 33), (2 * STEP, 17), (3 * STEP, 0)];
    assert_eq!(t.lane_moves(wheel), values);
    t.key(Key::Delete);
    assert_eq!(t.stretches(wheel), []);
}

#[test]
fn the_keys_carry_on_when_the_movement_that_they_were_inside_goes() {
    let wheel = MoveKind::Wheel;
    for undone in [false, true] {
        let mut t = Test::in_keys(Lane::Wheel);
        t.key(Key::Enter);
        t.key(Key::Enter);
        if undone {
            assert!(t.undo());
        } else {
            t.key(Key::Delete);
        }
        assert_eq!(t.stretches(wheel), []);
        t.key(Key::Right);
        t.key(Key::Enter);
        assert_eq!(t.stretches(wheel), [(1, 2)], "undone: {undone}");
    }
    // Home leaves the movement too, so that Right moves the one that it goes to.
    let mut t = Test::in_keys(Lane::Wheel);
    t.key(Key::Enter);
    t.key_with(Key::Right, OPTION);
    (0..2).for_each(|_| t.key(Key::Right));
    t.key(Key::Enter);
    assert_eq!(t.stretches(wheel), [(0, 1), (4, 5)]);
    t.key(Key::Enter);
    t.key(Key::Home);
    t.key(Key::Right);
    assert_eq!(t.stretches(wheel), [(1, 2), (4, 5)]);
}

#[test]
fn choosing_all_notes_gives_the_keys_back_to_them() {
    let mut t = Test::in_keys(Lane::Pedal);
    t.key(Key::Enter);
    t.shortcut('a');
    assert_eq!(t.lane_place(), None);
    t.key(Key::Delete);
    assert_eq!(t.stretches(MoveKind::Pedal), [(0, 1)]);
    assert_eq!(t.studio.song().notes().count(), 0);
}

#[test]
fn the_keys_work_in_the_smallest_window_in_every_theme() {
    for theme in [
        look::Theme::Charcoal,
        look::Theme::Black,
        look::Theme::Light,
    ] {
        let mut t = Test::in_keys(Lane::Pedal);
        t.studio.run(ActionId::Theme(theme), false, &mut t.text);
        t.resize(crate::SMALLEST_WINDOW);
        t.key(Key::Enter);
        // Where the lane does not fit, neither the keys nor the pointer have it.
        let shows = t.areas()[1].h > 0.0;
        assert_eq!(t.lane_place().is_some(), shows, "{theme:?}");
    }
}

#[test]
fn a_wheel_movement_can_be_added_and_given_a_value() {
    for (lane, kind, first, small) in [
        (Lane::Wheel, MoveKind::Wheel, 16, 1),
        (Lane::Bend, MoveKind::Bend, 1_024, 64),
        (Lane::Pressure, MoveKind::Pressure, 16, 1),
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
fn a_swell_can_be_added_and_given_a_value_with_the_keyboard() {
    let mut t = Test::in_keys(Lane::Swell);
    t.key(Key::Enter);
    let first = t.lane_moves(MoveKind::Swell)[0].1;
    assert!((1..MoveKind::FULL_SWELL).contains(&first), "{first}");
    t.key(Key::Down);
    let lower = t.lane_moves(MoveKind::Swell)[0].1;
    assert!(lower < first);
    t.key(Key::Up);
    assert_eq!(t.lane_moves(MoveKind::Swell)[0].1, first);
    t.key(Key::PageDown);
    assert!(t.lane_moves(MoveKind::Swell)[0].1 < lower);
    for _ in 0..20 {
        t.key(Key::PageDown);
    }
    assert_eq!(t.lane_moves(MoveKind::Swell)[0].1, 0, "silent");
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
