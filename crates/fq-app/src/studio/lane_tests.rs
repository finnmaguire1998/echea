//! The pedal and the wheels below the notes, as a person would see and change them.

use fq_devices::drum_kit;
use fq_model::{ControlId, DeviceId, MoveKind, Track};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};

const NONE: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: false,
    control: false,
};
const COMMAND: Modifiers = Modifiers {
    command: true,
    ..NONE
};

/// Every lane but loudness.
const MOVING: [Lane; 5] = [
    Lane::Pedal,
    Lane::Bend,
    Lane::Wheel,
    Lane::Pressure,
    Lane::Swell,
];

impl Test {
    /// A song with notes, and this lane showing.
    fn with_lane(lane: Lane) -> Self {
        let mut t = Self::with_notes(&[(60, 0, 2 * STEP), (64, 4 * STEP, 6 * STEP)]);
        t.show_lane(lane);
        t
    }

    fn show_lane(&mut self, lane: Lane) {
        self.studio
            .run(ActionId::ShowLane(lane), false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
        assert_eq!(self.areas()[1].h, 72.0);
    }

    fn choose_track(&mut self, place: usize) {
        let choose = ActionId::ChooseTrack(self.studio.track_at(place).unwrap());
        self.studio.run(choose, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn control_moves(&self, kind: MoveKind) -> Vec<(i64, i16)> {
        let clip = self.studio.tracks.clip.unwrap();
        self.studio.song().clip(clip).unwrap().moves(kind).collect()
    }

    /// Where the pedal is down, in sixteenths.
    fn pedal(&self) -> Vec<(i64, i64)> {
        let points = self.control_moves(MoveKind::Pedal);
        let presses = crate::move_lane::away(&points, 32 * STEP).into_iter();
        presses.map(|p| (p.start / STEP, p.end / STEP)).collect()
    }

    /// A point in the lane, this many sixteenths along, and this far down as a share.
    fn in_lane(&self, steps: f32, down: f32) -> [f32; 2] {
        let area = self.areas()[1];
        let cell = self.cell(60, 0);
        [cell.x + steps * cell.w, area.y + down * area.h]
    }

    pub(super) fn drag_in_lane(&mut self, from: (f32, f32), to: (f32, f32)) {
        let (from, to) = (self.in_lane(from.0, from.1), self.in_lane(to.0, to.1));
        self.drag(from, to);
    }

    fn lane_menu(&self) -> &MenuButton {
        self.studio.tree.get(self.studio.ids.lane).unwrap()
    }

    fn lanes(&self) -> Vec<MenuItem> {
        self.lane_menu().items().to_vec()
    }

    fn choose_from_menu(&mut self, lane: Lane) {
        self.click_on(self.studio.ids.lane);
        self.key(Key::Home);
        let lanes = self.studio.roll().lanes();
        let place = lanes.iter().position(|other| *other == lane).unwrap();
        (0..place).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }
}

fn values(points: &[(i64, i16)]) -> Vec<i16> {
    points.iter().map(|(_, value)| *value).collect()
}

#[test]
fn the_menu_chooses_the_lane_and_says_what_is_in_use() {
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    assert!(!t.is_visible(t.studio.ids.lane), "there is no lane yet");
    t.click_on(t.studio.ids.expand);
    assert!(t.is_visible(t.studio.ids.lane));
    assert_eq!(t.lane_menu().chosen(), Some(0));
    let names = ["Loudness", "Pedal", "Bend", "Wheel", "Swell"].map(MenuItem::new);
    assert_eq!(t.lanes(), names);
    t.choose_from_menu(Lane::Pedal);
    assert_eq!(t.lane_menu().chosen(), Some(1));
    t.drag_in_lane((2.1, 0.5), (3.9, 0.5));
    assert_eq!(t.pedal(), [(2, 4)]);
    assert_eq!(t.lanes()[1], MenuItem::new("Pedal, in use"));
    t.choose_from_menu(Lane::Wheel);
    t.drag_in_lane((2.1, 0.5), (3.9, 0.5));
    assert_eq!(t.lanes()[3], MenuItem::new("Wheel, in use"));
    assert_eq!(t.pedal(), [(2, 4)]);
    assert!(t.undo() && t.undo());
    assert_eq!(t.lanes(), names);
    // It comes and goes with the panel's size.
    t.click_on(t.studio.ids.expand);
    assert!(!t.is_visible(t.studio.ids.lane));
}

#[test]
fn every_tool_still_fits_with_the_menu() {
    for size in [crate::SMALLEST_WINDOW, (1000.0, 700.0), (1280.0, 800.0)] {
        let mut t = Test::with_lane(Lane::Pedal);
        t.resize(size);
        for id in [
            t.studio.ids.length,
            t.studio.ids.grid,
            t.studio.ids.snap,
            t.studio.ids.lane,
            t.studio.ids.note_menu,
        ] {
            assert!(t.is_visible(id), "{size:?}");
        }
    }
}

#[test]
fn find_shows_each_lane_and_expands_the_panel() {
    for (lane, name) in [
        (Lane::Loudness, "Show loudness"),
        (Lane::Pedal, "Show pedal"),
        (Lane::Bend, "Show bend"),
        (Lane::Wheel, "Show wheel"),
        (Lane::Pressure, "Show pressure"),
        (Lane::Swell, "Show swell"),
    ] {
        let mut t = Test::with_notes(&[(60, 0, STEP)]);
        t.studio.run(ActionId::ShowSound, false, &mut t.text);
        assert_eq!(t.studio.name_of(ActionId::ShowLane(lane)), name);
        assert!(t.choose_in_box(ActionId::ShowLane(lane)));
        assert!(t.studio.shell().is_expanded() && t.studio.shows_notes());
        assert_eq!(t.studio.roll().lane(), lane);
    }
}

#[test]
fn drums_only_have_loudness_and_swells() {
    let mut t = Test::with_lane(Lane::Bend);
    t.studio.add_track(drum_kit::ID, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.roll().lane(), Lane::Loudness);
    assert_eq!(t.lanes(), ["Loudness", "Swell"].map(MenuItem::new));
    assert_eq!(t.studio.name_of(ActionId::Louder), "Louder");
    for lane in [Lane::Pedal, Lane::Bend, Lane::Wheel, Lane::Pressure] {
        let refused = t.reason(ActionId::ShowLane(lane));
        assert_eq!(refused, Some("Drums have only loudness and swells."));
    }
    assert_eq!(t.reason(ActionId::ShowLane(Lane::Loudness)), None);
    // The other track still shows its own.
    t.choose_track(0);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.roll().lane(), Lane::Bend);
    assert!(t.is_visible(t.studio.ids.lane));

    // Its list gives way to the other buttons in a narrow window, where Find still has it.
    t.choose_track(1);
    for size in [crate::SMALLEST_WINDOW, (1_280.0, 800.0)] {
        t.resize(size);
        for lane in [Lane::Loudness, Lane::Swell] {
            if size == crate::SMALLEST_WINDOW {
                assert!(t.choose_in_box(ActionId::ShowLane(lane)));
            } else {
                t.choose_from_menu(lane);
            }
            assert_eq!(t.studio.roll().lane(), lane, "{size:?}");
        }
        t.studio.layout(t.size, &mut t.text);
        let Rect { x, y, h, .. } = t.areas()[1];
        t.drag([x + 40.0, y + 1.0], [x + 200.0, y + h - 1.0]);
        assert!(!t.control_moves(MoveKind::Swell).is_empty());
        assert!(t.undo());
    }
}

#[test]
fn the_pointer_adds_moves_changes_and_removes_presses() {
    let mut t = Test::with_lane(Lane::Pedal);
    let before = t.studio.song().clone();
    // A click does nothing, with either button.
    t.drag_in_lane((2.5, 0.5), (2.5, 0.5));
    t.right_click(t.in_lane(2.5, 0.5));
    assert_eq!(*t.studio.song(), before);
    t.drag_in_lane((2.1, 0.5), (5.9, 0.5));
    assert_eq!(t.pedal(), [(2, 6)]);
    t.drag_in_lane((4.0, 0.5), (7.0, 0.5));
    assert_eq!(t.pedal(), [(5, 9)]);
    t.drag_in_lane((8.95, 0.5), (12.0, 0.5));
    assert_eq!(t.pedal(), [(5, 12)]);
    t.drag_in_lane((5.05, 0.5), (3.0, 0.5));
    assert_eq!(t.pedal(), [(3, 12)]);
    // Without the grid while Command is held.
    let (from, to) = (t.in_lane(20.02, 0.5), t.in_lane(21.5, 0.5));
    t.drag_with(from, to, COMMAND);
    let points = t.control_moves(MoveKind::Pedal);
    let last = points[3].0 as f64 / STEP as f64;
    assert!((last - 21.5).abs() < 0.05, "{last}");
    t.right_click(t.in_lane(7.0, 0.2));
    assert_eq!(t.pedal(), [(20, 21)]);
    // Each was one step.
    for _ in 0..6 {
        assert!(t.undo());
    }
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo());
}

#[test]
fn a_line_is_drawn_under_the_pointer_and_removed_whole() {
    let mut t = Test::with_lane(Lane::Bend);
    let before = t.studio.song().clone();
    t.drag_in_lane((2.0, 0.5), (4.0, 1.0));
    assert_eq!(t.status(), "Bend: down 2 semitones");
    let points = t.control_moves(MoveKind::Bend);
    let (first, last) = (points[0], *points.last().unwrap());
    // At 120 beats a minute, a sixteenth is 125 ms.
    let most = STEP / 25;
    assert!(points.windows(2).all(|two| two[1].0 - two[0].0 <= most));
    assert!(points.len() >= 45, "{}", points.len());
    assert!((first.0 - 2 * STEP).abs() <= 2 * most, "{first:?}");
    assert!((last.0 - 4 * STEP).abs() <= most && last.1 == 0, "{last:?}");
    assert!(points.is_sorted_by(|a, b| a.0 < b.0));
    // The keyboard and what is chosen stay where they were, and one undo takes it back.
    t.right_click(t.in_lane(3.0, 0.1));
    assert_eq!(t.control_moves(MoveKind::Bend), []);
    assert!(t.undo() && t.undo());
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo());
    // The sound's own range counts.
    let range = ControlId(fq_devices::controls::BEND_RANGE.0);
    let set = Command::SetControl(DeviceId::new(0), range, Some(12.0));
    t.studio.apply(set);
    t.drag_in_lane((2.0, 0.5), (4.0, 0.0));
    assert_eq!(t.status(), "Bend: up 12 semitones");
    t.drag_in_lane((6.0, 0.9), (7.0, 0.52));
    assert_eq!(t.status(), "Bend: centre");
    t.show_lane(Lane::Wheel);
    t.drag_in_lane((2.0, 0.5), (4.0, 0.0));
    assert_eq!(t.status(), "Wheel: 100%");
}

#[test]
fn escape_or_another_track_puts_everything_back() {
    for lane in MOVING {
        for by_key in [true, false] {
            let mut t = Test::with_lane(lane);
            t.studio.add_track(Track::SYNTH, &mut t.text);
            t.choose_track(0);
            let before = t.studio.song().clone();
            let undos = t.studio.history.can_undo();
            let (from, to) = (t.in_lane(2.0, 0.3), t.in_lane(6.0, 0.8));
            t.down(from);
            t.send(Event::PointerMove { point: to });
            assert_eq!(*t.studio.song(), before, "not until the button comes up");
            let shown = t.shapes();
            if by_key {
                t.key(Key::Escape);
            } else {
                t.choose_track(1);
                t.choose_track(0);
            }
            t.send(Event::PointerMove { point: from });
            t.send(Event::PointerUp { point: from });
            assert_eq!(*t.studio.song(), before);
            assert_eq!(t.studio.history.can_undo(), undos);
            assert_ne!(t.shapes(), shown, "{lane:?} showed the change");
        }
    }
}

impl Test {
    /// How many things are drawn in the first track's colour in the lane.
    fn shapes(&self) -> Vec<fq_gfx::Rect> {
        let area = self.areas()[1];
        let color = self.studio.theme().track_note(0, 127);
        let mut all = super::tests::drawn(self, color);
        all.retain(|rect| rect.y >= area.y && rect.y + rect.h <= area.y + area.h);
        all
    }
}

#[test]
fn a_drag_shows_what_the_song_then_gets() {
    for lane in MOVING {
        let mut t = Test::with_lane(lane);
        for (from, to) in [((1.0, 0.2), (9.0, 0.9)), ((4.0, 0.8), (12.5, 0.1))] {
            let (from, to) = (t.in_lane(from.0, from.1), t.in_lane(to.0, to.1));
            t.down(from);
            t.send(Event::PointerMove { point: to });
            let shown = t.shapes();
            t.send(Event::PointerUp { point: to });
            assert_eq!(t.shapes(), shown, "{lane:?}");
        }
    }
}

#[test]
fn louder_and_quieter_work_on_the_lane_that_shows() {
    let mut t = Test::with_lane(Lane::Loudness);
    let names = |t: &mut Test| [ActionId::Louder, ActionId::Quieter].map(|it| t.studio.name_of(it));
    assert_eq!(names(&mut t), ["Louder", "Quieter"]);
    t.show_lane(Lane::Pedal);
    assert_eq!(names(&mut t), ["Hold the pedal", "Lift the pedal"]);
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.control_moves(MoveKind::Pedal), [], "no note is chosen");
    t.shortcut('a');
    t.key_with(Key::Up, COMMAND);
    // Just after the first note starts, until the last one ends.
    let down = [(STEP / 2, 1), (6 * STEP, 0)];
    assert_eq!(t.control_moves(MoveKind::Pedal), down);
    t.key_with(Key::Down, COMMAND);
    assert_eq!(t.control_moves(MoveKind::Pedal), []);
    assert!(t.undo());
    assert_eq!(t.control_moves(MoveKind::Pedal), down);
    t.undo();

    t.show_lane(Lane::Bend);
    assert_eq!(names(&mut t), ["Bend up", "Bend down"]);
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.status(), "Bend: up 0.3 semitones");
    let under = [(0, 1_024), (2 * STEP, 0), (4 * STEP, 1_024), (6 * STEP, 0)];
    assert_eq!(t.control_moves(MoveKind::Bend), under);
    t.key_with(Key::Down, COMMAND);
    assert_eq!(t.control_moves(MoveKind::Bend), []);
    // It keeps the shape of what is there, and what comes after.
    let clip = t.studio.tracks.clip.unwrap();
    let old = vec![(STEP, 100), (5 * STEP, 8_000), (7 * STEP, -5)];
    let set = Command::SetMoves(clip, MoveKind::Bend, 0..8 * STEP, old);
    t.studio.apply(set);
    t.key_with(Key::Up, COMMAND);
    let expected = [1_024, 1_124, 100, 1_124, 8_191, 8_000, -5, 0];
    assert_eq!(values(&t.control_moves(MoveKind::Bend)), expected);

    t.show_lane(Lane::Wheel);
    assert_eq!(names(&mut t), ["More wheel", "Less wheel"]);
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Up,
            modifiers: COMMAND,
            repeat,
        });
    }
    assert_eq!(values(&t.control_moves(MoveKind::Wheel)), [48, 0, 48, 0]);
    assert_eq!(t.status(), "Wheel: 38%");
    assert!(t.undo(), "a held key is one step");
    assert_eq!(t.control_moves(MoveKind::Wheel), []);
    // Loudness never changed.
    assert_eq!(t.velocities(), [80, 80]);

    // With the lane hidden, they change loudness.
    t.click_on(t.studio.ids.expand);
    assert_eq!(names(&mut t), ["Louder", "Quieter"]);
    t.shortcut('a');
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.velocities(), [85, 85]);
    assert_eq!(t.control_moves(MoveKind::Wheel), []);
}

#[test]
fn a_short_note_gets_the_pedal_from_its_middle() {
    let mut t = Test::with_notes(&[(60, STEP, STEP + STEP / 4)]);
    t.show_lane(Lane::Pedal);
    t.shortcut('a');
    t.key_with(Key::Up, COMMAND);
    let expected = [(STEP + STEP / 8, 1), (STEP + STEP / 4, 0)];
    assert_eq!(t.control_moves(MoveKind::Pedal), expected);
}

#[test]
fn a_full_song_says_so_and_does_not_change() {
    let mut t = Test::with_lane(Lane::Pedal);
    let clip = t.studio.tracks.clip.unwrap();
    let many = (0..Song::MOST_MOVES as i64 - 1).map(|i| (i, 1 + (i % 2) as i16));
    let all = 0..32 * STEP;
    let fill = Command::SetMoves(clip, MoveKind::Bend, all, many.collect());
    t.studio.apply(fill);
    let before = t.studio.song().clone();
    t.drag_in_lane((2.1, 0.5), (3.9, 0.5));
    assert_eq!(t.status(), live::NO_ROOM_FOR_MOVES);
    assert_eq!(*t.studio.song(), before);
    t.show_lane(Lane::Wheel);
    t.drag_in_lane((2.1, 0.1), (3.9, 0.5));
    assert_eq!(t.status(), live::NO_ROOM_FOR_MOVES);
    t.shortcut('a');
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.status(), live::NO_ROOM_FOR_MOVES);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_clip_that_starts_in_the_middle_of_its_content_shows_the_right_part() {
    let mut t = Test::with_lane(Lane::Pedal);
    let clip = t.studio.tracks.clip.unwrap();
    let times = ClipTimes {
        offset: 8 * STEP,
        ..t.studio.song().clip(clip).unwrap().times()
    };
    let track = t.studio.tracks.chosen;
    t.studio.apply(Command::ChangeClip(clip, track, times));
    t.studio.layout(t.size, &mut t.text);
    t.drag_in_lane((10.1, 0.5), (11.9, 0.5));
    // Where it is in the content, as for the notes above it.
    assert_eq!(t.pedal(), [(10, 12)]);
    let [x, _] = t.in_lane(10.0, 0.5);
    assert!((t.shapes()[0].x - x).abs() < 1.0);
}

#[test]
fn the_ends_of_a_press_show_that_they_can_be_dragged() {
    let mut t = Test::with_lane(Lane::Pedal);
    t.drag_in_lane((2.1, 0.5), (5.9, 0.5));
    for (steps, shape) in [
        (2.05, PointerShape::Sideways),
        (4.0, PointerShape::Cross),
        (5.95, PointerShape::Sideways),
        (9.0, PointerShape::Cross),
    ] {
        let point = t.in_lane(steps, 0.5);
        t.send(Event::PointerMove { point });
        assert_eq!(t.studio.tree.pointer_shape(), shape, "{steps}");
    }
}

#[test]
fn another_song_keeps_the_lane_and_shows_its_own_movements() {
    let mut t = Test::with_lane(Lane::Pedal);
    t.drag_in_lane((2.1, 0.5), (5.9, 0.5));
    assert_eq!(t.shapes().len(), 1);
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.roll().lane(), Lane::Pedal);
    assert_eq!(t.shapes().len(), 0);
}

#[test]
fn pressure_is_out_of_the_way_until_something_is_in_it() {
    let mut t = Test::with_lane(Lane::Loudness);
    let without = ["Loudness", "Pedal", "Bend", "Wheel", "Swell"].map(MenuItem::new);
    assert_eq!(t.lanes(), without);
    // Find brings it up, to draw in.
    t.show_lane(Lane::Pressure);
    assert_eq!(t.lanes()[4], MenuItem::new("Pressure"));
    t.drag_in_lane((2.0, 0.5), (4.0, 0.0));
    assert_eq!(t.status(), "Pressure: 100%");
    assert!(t.control_moves(MoveKind::Pressure).len() > 10);
    assert_eq!(
        t.lane_menu().face_text(),
        "Pressure",
        "the rest is too wide"
    );
    t.choose_from_menu(Lane::Loudness);
    assert_eq!(t.lanes()[4], MenuItem::new("Pressure, in use"));
    // The one below it is still the one that the menu means.
    t.choose_from_menu(Lane::Swell);
    assert_eq!(t.studio.roll().lane(), Lane::Swell);
    t.choose_from_menu(Lane::Pressure);
    assert_eq!(t.studio.roll().lane(), Lane::Pressure);
    assert!(t.undo());
    t.choose_from_menu(Lane::Loudness);
    assert_eq!(t.lanes(), without);
}

#[test]
fn a_swell_is_drawn_down_from_full() {
    let mut t = Test::with_lane(Lane::Swell);
    let volume = t
        .studio
        .song()
        .track(t.studio.tracks.chosen)
        .unwrap()
        .info()
        .volume_db;
    let before = t.studio.song().clone();
    // Louder from silence to its full level.
    t.drag_in_lane((2.0, 0.99), (6.0, 0.01));
    assert_eq!(t.status(), "Swell: 100%");
    let points = t.control_moves(MoveKind::Swell);
    assert!(points[0].1 < 800, "{points:?}");
    assert!(points.is_sorted_by(|a, b| a.0 < b.0 && a.1 <= b.1));
    assert_eq!(points.last().unwrap().1, MoveKind::FULL_SWELL);
    let now = t
        .studio
        .song()
        .track(t.studio.tracks.chosen)
        .unwrap()
        .info()
        .volume_db;
    assert_eq!(now, volume, "the slider stays");
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);

    // By keyboard, under the chosen notes.
    let names = |t: &mut Test| [ActionId::Louder, ActionId::Quieter].map(|it| t.studio.name_of(it));
    assert_eq!(names(&mut t), ["Swell up", "Swell down"]);
    t.shortcut('a');
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.control_moves(MoveKind::Swell), [], "it is full already");
    t.key_with(Key::Down, COMMAND);
    let points = t.control_moves(MoveKind::Swell);
    assert_eq!(points.len(), 4);
    assert!(points[0].1 < MoveKind::FULL_SWELL);
    assert_eq!(points[1], (2 * STEP, MoveKind::FULL_SWELL));
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.control_moves(MoveKind::Swell), []);
}

#[test]
fn the_smallest_window_has_every_lane_from_the_start() {
    for lane in MOVING {
        let mut t = Test::with_notes(&[(60, 0, STEP)]);
        t.resize(crate::SMALLEST_WINDOW);
        t.show_keys(true);
        let refused = t.reason(ActionId::ShowLane(lane));
        assert_eq!(refused, Some("Hide the piano keys first."));
        t.show_keys(false);
        assert!(t.choose_in_box(ActionId::ShowLane(lane)));
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(t.studio.roll().lane(), lane);
        assert!(t.areas()[1].h > 0.0, "{lane:?}");
    }
}
