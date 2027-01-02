//! The Reshape panel, used as a person would.

use fq_model::{Note, NoteId, NoteMoveKind};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::{slider::Slider, tree::Modifiers};

use super::{tests::Test, *};
use crate::{
    actions::{ActionId, KeyChoice},
    piano_roll::NoteAction,
    reshape::{Tool, ToolKind},
    reshape_panel::WIDTH,
};

/// A song with these notes, given as pitch, start and end in sixteenths' hundredths.
pub(super) fn with(notes: &[(u8, i64, i64)]) -> Test {
    let mut t = Test::new();
    let mut song = Song::default();
    for &(pitch, start, end) in notes {
        let note = Note {
            pitch,
            start: start * STEP / 100,
            length: (end - start) * STEP / 100,
            velocity: 80,
        };
        let command = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
        song.apply(command).unwrap();
    }
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    // Wide enough for Reshape to have its own button beside the three tabs.
    t.resize((1280.0, 700.0));
    t
}

/// Two notes that are off the grid.
fn played() -> Test {
    with(&[(60, 40, 240), (64, 380, 480)])
}

const PLAYED: [(u8, i64, i64); 2] = [(60, 40, 240), (64, 380, 480)];
const HALF_LINED_UP: [(u8, i64, i64); 2] = [(60, 20, 220), (64, 390, 490)];

impl Test {
    /// Every note as pitch, start and end in hundredths of a sixteenth.
    pub(super) fn hundredths(&self) -> Vec<(u8, i64, i64)> {
        let part = |ticks| ticks * 100 / STEP;
        let notes = self.studio.song().notes().map(|(_, note)| note);
        let mut notes: Vec<_> = notes
            .map(|note| (note.pitch, part(note.start), part(note.end())))
            .collect();
        notes.sort_by_key(|note| (note.1, note.0));
        notes
    }

    pub(super) fn roll_of(&self) -> &PianoRoll {
        self.studio.tree.get(self.studio.ids.roll).unwrap()
    }

    fn open_reshape(&mut self) {
        // With drums in a window of the usual test size, it is in "More".
        if self.is_visible(self.studio.ids.reshape) {
            self.click_on(self.studio.ids.reshape);
        } else {
            self.choose_action(NoteAction::Reshape);
        }
        assert!(self.studio.reshaping.open);
    }

    /// Chooses from a menu with the keyboard, which passes over what is faint.
    pub(super) fn pick_item(&mut self, menu: WidgetId, item: usize) {
        self.click_on(menu);
        self.key(Key::Home);
        let items = self.studio.tree.get::<MenuButton>(menu).unwrap().items();
        let downs = items[..item].iter().filter(|item| !is_faint(item)).count();
        (0..downs).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    fn tool(&mut self, kind: ToolKind) {
        let place = ToolKind::ALL.iter().position(|other| *other == kind);
        self.pick_item(self.studio.reshape.tools, place.unwrap());
    }

    pub(super) fn turn_dial(&mut self, slider: WidgetId, key: Key) {
        self.focus(slider);
        self.key(key);
    }
}

/// Menus keep this to themselves.
fn is_faint(item: &MenuItem) -> bool {
    *item == item.clone().disabled()
}

#[test]
fn the_panel_takes_200_points_from_the_grid() {
    let mut t = played();
    let roll = t.studio.ids.roll;
    let before = t.studio.tree.rect(roll);
    t.open_reshape();
    let after = t.studio.tree.rect(roll);
    assert_eq!(after.w, before.w - WIDTH);
    let panel = t.studio.tree.rect(t.studio.reshape.panel);
    assert_eq!(
        (panel.x, panel.w, panel.h),
        (after.x + after.w, WIDTH, after.h)
    );
    // Opening changes nothing.
    assert_eq!(t.hundredths(), PLAYED);
    t.open_reshape_again();
    assert_eq!(t.studio.tree.rect(roll), before);
}

impl Test {
    fn open_reshape_again(&mut self) {
        self.click_on(self.studio.ids.reshape);
        assert!(!self.studio.reshaping.open);
    }
}

#[test]
fn choosing_a_tool_acts_at_once_and_is_one_step_to_undo() {
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    assert_eq!(t.hundredths(), HALF_LINED_UP);
    assert!(t.status().starts_with("Not kept yet."), "{}", t.status());
    assert_eq!(t.roll_of().ghosts().len(), 2);
    assert!(t.undo());
    assert_eq!(t.hundredths(), PLAYED);
    // The panel stays, with the tool not yet used.
    assert!(t.studio.reshaping.open && !t.studio.is_reshaping());
    assert!(t.roll_of().ghosts().is_empty());
    assert!(!t.undo());
}

#[test]
fn turning_a_control_changes_the_notes_and_reset_goes_back() {
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    let how_far = t.studio.reshape.how_far;
    t.turn_dial(how_far, Key::End);
    assert_eq!(t.hundredths(), [(60, 0, 200), (64, 400, 500)]);
    t.turn_dial(how_far, Key::Home);
    assert_eq!(t.hundredths(), PLAYED);
    t.turn_dial(how_far, Key::End);
    t.click_on(t.studio.reshape.reset);
    assert_eq!(t.hundredths(), HALF_LINED_UP);
    assert!(t.undo());
    assert_eq!(t.hundredths(), PLAYED);
    assert!(!t.undo());
}

#[test]
fn keep_is_one_step_and_the_same_notes_stay_chosen() {
    for by_key in [false, true] {
        let mut t = played();
        t.shortcut('a');
        t.open_reshape();
        t.tool(ToolKind::LineUp);
        if by_key {
            t.focus(t.studio.ids.roll);
            t.key(Key::Enter);
        } else {
            t.click_on(t.studio.reshape.keep);
        }
        assert_eq!(t.status(), "Kept. Undo takes it back.");
        assert!(t.studio.reshaping.open && !t.studio.is_reshaping());
        assert_eq!(t.roll_of().chosen().len(), 2);
        assert_eq!(t.hundredths(), HALF_LINED_UP);
        // Another tool follows, as a step of its own.
        t.tool(ToolKind::Backwards);
        assert_ne!(t.hundredths(), HALF_LINED_UP);
        assert!(t.undo());
        assert_eq!(t.hundredths(), HALF_LINED_UP);
        assert!(t.undo());
        assert_eq!(t.hundredths(), PLAYED);
    }
}

#[test]
fn cancel_puts_back_the_exact_song() {
    for by_key in [false, true] {
        for kind in ToolKind::ALL {
            let mut t = with(&[(60, 0, 200), (60, 201, 300), (67, 100, 700)]);
            let before = t.studio.song().clone();
            t.open_reshape();
            t.tool(kind);
            if by_key {
                t.focus(t.studio.ids.roll);
                t.key(Key::Escape);
            } else {
                t.click_on(t.studio.reshape.cancel);
            }
            assert!(*t.studio.song() == before, "{kind:?}");
            assert!(!t.studio.reshaping.open);
            assert!(!t.undo(), "{kind:?}");
        }
    }
}

#[test]
fn escape_closes_a_panel_with_nothing_to_put_back() {
    let mut t = played();
    t.open_reshape();
    t.key(Key::Escape);
    assert!(!t.studio.reshaping.open);
}

#[test]
fn choosing_other_notes_or_editing_one_keeps_the_result_first() {
    // Choosing all.
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    t.shortcut('a');
    assert!(!t.studio.is_reshaping());
    assert_eq!(t.hundredths(), HALF_LINED_UP);
    // Editing: another step, after the one that was kept.
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    t.click(72, 20);
    assert!(!t.studio.is_reshaping());
    assert_eq!(t.hundredths().len(), 3);
    assert!(t.undo());
    assert_eq!(t.hundredths(), HALF_LINED_UP);
    assert!(t.undo());
    assert_eq!(t.hundredths(), PLAYED);
    // Another track.
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    t.add_track();
    assert!(!t.studio.is_reshaping());
    assert!(t.undo());
    assert!(t.undo());
    assert_eq!(t.hundredths(), PLAYED);
    // Another tool.
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    t.tool(ToolKind::Backwards);
    assert!(t.undo());
    assert_eq!(t.hundredths(), HALF_LINED_UP);
}

#[test]
fn a_change_from_elsewhere_keeps_the_result() {
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    // As a note that was just recorded would.
    let id = t.studio.song().new_note_id();
    let note = Note {
        pitch: 72,
        start: 20 * STEP,
        length: STEP,
        velocity: 80,
    };
    t.studio.apply(Command::AddNote(ClipId::new(0), id, note));
    t.studio.follow_reshape(crate::reshape_panel::Asked::Dice);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.hundredths().len(), 3);
    assert!(t.undo() && t.undo() && t.undo());
    assert_eq!(t.hundredths(), PLAYED);
}

#[test]
fn only_the_chosen_notes_change_and_the_others_give_way() {
    let mut t = with(&[(60, 0, 100), (60, 400, 500), (62, 800, 900)]);
    t.click(60, 4);
    t.open_reshape();
    t.tool(ToolKind::Speed);
    // Alone, it stays where it is and halves.
    let expected = [(60, 0, 100), (60, 400, 450), (62, 800, 900)];
    assert_eq!(t.hundredths(), expected);
}

#[test]
fn notes_that_meet_are_told_of_and_cancel_brings_them_back() {
    // A tick apart, so that they land on one when they are four times as close.
    let mut song = Song::default();
    for (start, length) in [(0, 1), (1, STEP)] {
        let note = Note {
            pitch: 60,
            start,
            length,
            velocity: 80,
        };
        let command = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
        song.apply(command).unwrap();
    }
    let mut t = Test::new();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let before = t.studio.song().clone();
    t.open_reshape();
    t.tool(ToolKind::Speed);
    let speed = t.studio.reshape.speed;
    t.pick_item(speed, 3);
    assert_eq!(t.status(), "2 notes met and became 1.");
    assert_eq!(t.hundredths().len(), 1);
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);
}

#[test]
fn a_note_that_met_another_comes_back_and_is_still_changed() {
    // A tick apart, so that they are one when they are four times as close.
    let mut t = with(&[(60, 0, 1), (60, 1, 100), (62, 800, 900)]);
    t.studio.history = History::new({
        let mut song = Song::default();
        for (pitch, start, length) in [(60, 0, 1), (60, 1, STEP), (62, 8 * STEP, STEP)] {
            let note = Note {
                pitch,
                start,
                length,
                velocity: 80,
            };
            let command = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
            song.apply(command).unwrap();
        }
        song
    });
    t.studio.show_song();
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.open_reshape();
    t.tool(ToolKind::Speed);
    let speed = t.studio.reshape.speed;
    t.pick_item(speed, 3);
    assert_eq!(t.hundredths().len(), 2);
    t.pick_item(speed, 1);
    let starts: Vec<_> = t.studio.song().notes().map(|(_, n)| n.start).collect();
    assert_eq!(starts.len(), 3);
    assert!(starts.contains(&2), "{starts:?}");
}

#[test]
fn dice_gives_another_version() {
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::Loosen);
    let first = t.studio.song().clone();
    t.click_on(t.studio.reshape.dice);
    assert!(*t.studio.song() != first);
    assert!(t.undo());
    assert_eq!(t.hundredths(), PLAYED);
}

#[test]
fn ten_thousand_turns_are_still_one_step() {
    let mut t = played();
    let before = t.studio.song().clone();
    t.send(Event::KeyDown {
        key: Key::Space,
        modifiers: Modifiers::default(),
        repeat: false,
    });
    assert!(t.studio.is_playing());
    t.open_reshape();
    t.tool(ToolKind::LineUp);
    let how_far = t.studio.reshape.how_far;
    t.focus(how_far);
    for turn in 0..10_000 {
        t.key(if turn % 200 < 100 {
            Key::Right
        } else {
            Key::Left
        });
        if turn % 100 == 0 {
            t.listen(2_048);
        }
    }
    assert!(t.undo());
    assert!(*t.studio.song() == before);
    assert!(!t.studio.history.can_undo());
    // No note is left sounding.
    t.send(Event::KeyDown {
        key: Key::Space,
        modifiers: Modifiers::default(),
        repeat: false,
    });
    t.studio.update();
    for _ in 0..200 {
        t.listen(4_800);
        t.studio.update();
    }
    assert!(t.listen(4_800) < 1e-4);
}

#[test]
fn the_keyboard_alone_is_enough() {
    let mut t = played();
    t.focus(t.studio.ids.reshape);
    t.key(Key::Enter);
    let tools = t.studio.reshape.tools;
    assert_eq!(t.focused(), Some(tools));
    // Line up is first.
    t.key(Key::Enter);
    t.key(Key::Enter);
    assert_eq!(t.hundredths(), HALF_LINED_UP);
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.studio.reshape.what));
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.studio.reshape.how_far));
    t.key(Key::End);
    for button in [
        t.studio.reshape.reset,
        t.studio.reshape.cancel,
        t.studio.reshape.keep,
    ] {
        t.key(Key::Tab);
        assert_eq!(t.focused(), Some(button));
    }
    t.key(Key::Enter);
    assert!(!t.studio.is_reshaping());
    assert_eq!(t.hundredths(), [(60, 0, 200), (64, 400, 500)]);
}

#[test]
fn every_tool_is_found_by_both_names() {
    let mut t = played();
    let entries = t.studio.entries();
    for kind in ToolKind::ALL {
        let action = ActionId::Reshape(kind);
        let entry = entries.iter().find(|entry| entry.action == action).unwrap();
        assert_eq!(entry.name, format!("Reshape: {}", kind.name()));
        // These two notes do not start together.
        // And the song has no key.
        let reason = match kind {
            ToolKind::Strum => Some("No chosen notes start together."),
            ToolKind::NewMelody | ToolKind::FollowShape => Some("Choose a key first."),
            ToolKind::Spread => Some("Only drum tracks have rows to spread."),
            ToolKind::Vary => Some("Only drum tracks have beats to vary."),
            ToolKind::DrumFill => Some("Only drum tracks have fills."),
            _ => None,
        };
        assert_eq!(entry.reason, reason);
    }
    assert_eq!(
        ActionId::Reshape(ToolKind::Backwards).search_words(),
        "reverse retrograde"
    );
    t.studio
        .run(ActionId::Reshape(ToolKind::LineUp), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.reshaping.open);
    assert_eq!(t.hundredths(), HALF_LINED_UP);
}

#[test]
fn drums_have_no_lengths_or_opposites() {
    let mut t = Test::new();
    t.close_instruments();
    t.add_with(1);
    t.click(36, 0);
    t.open_reshape();
    let items = t
        .studio
        .tree
        .get::<MenuButton>(t.studio.reshape.tools)
        .unwrap();
    let faint: Vec<_> = items.items().iter().map(is_faint).collect();
    let expected = [
        false, true, false, false, false, true, true, false, false, true, false, false, false,
        false, true, true, true, false, false, true, false, true,
    ];
    assert_eq!(faint, expected);
    t.tool(ToolKind::LineUp);
    let items = t
        .studio
        .tree
        .get::<MenuButton>(t.studio.reshape.what)
        .unwrap();
    let faint: Vec<_> = items.items().iter().map(is_faint).collect();
    assert_eq!(faint, [false, true, true]);
    let lengths = ActionId::Reshape(ToolKind::Lengths);
    assert!(t.studio.refusal(lengths).is_some());
}

/// A chord on the second beat.
fn chord() -> Test {
    with(&[(60, 400, 800), (64, 400, 800), (67, 400, 800)])
}

#[test]
fn strum_is_faint_until_notes_start_together() {
    let place = ToolKind::ALL
        .iter()
        .position(|k| *k == ToolKind::Strum)
        .unwrap();
    for (mut t, faint) in [(played(), true), (chord(), false)] {
        t.open_reshape();
        let menu = t.studio.tree.get::<MenuButton>(t.studio.reshape.tools);
        assert_eq!(is_faint(&menu.unwrap().items()[place]), faint);
    }
    // It stays usable while it pulls the chord apart.
    let mut t = chord();
    t.open_reshape();
    t.tool(ToolKind::Strum);
    let high = t.studio.reshape.curves.high;
    t.turn_dial(high, Key::End);
    assert_eq!(t.hundredths()[2], (67, 500, 800));
    let menu = t.studio.tree.get::<MenuButton>(t.studio.reshape.tools);
    assert!(!is_faint(&menu.unwrap().items()[place]));
    assert!(t.undo());
    assert_eq!(
        t.hundredths(),
        [(60, 400, 800), (64, 400, 800), (67, 400, 800)]
    );
}

/// Sixteen notes of 1/16.
fn run_of_notes() -> Test {
    let notes: Vec<_> = (0..16).map(|i| (60, i * 100, i * 100 + 100)).collect();
    with(&notes)
}

impl Test {
    /// Where a height and a place across a picture are on the screen. The words are below.
    fn in_picture(&self, picture: WidgetId, x: f32, y: f32) -> [f32; 2] {
        let area = self.studio.tree.rect(picture);
        let edge = 5.0;
        [
            area.x + edge + x * (area.w - 2.0 * edge),
            area.y + edge + (1.0 - y) * (area.h - 20.0 - 2.0 * edge),
        ]
    }

    fn press_at(&mut self, point: [f32; 2], clicks: u32) {
        self.send(Event::PointerMove { point });
        self.send(Event::PointerDown {
            point,
            clicks,
            modifiers: Modifiers::default(),
        });
    }

    fn drag_at(&mut self, point: [f32; 2]) {
        self.send(Event::PointerMove { point });
    }

    fn release(&mut self, point: [f32; 2]) {
        self.send(Event::PointerUp { point });
    }

    fn bend_points(&self) -> usize {
        match self.studio.reshaping.tool {
            Some(Tool::Bend(bend)) => bend.points.places().len(),
            Some(Tool::Shape(shape)) => shape.points.places().len(),
            _ => panic!("no picture"),
        }
    }
}

#[test]
fn a_point_is_dragged_added_and_taken_away_by_mouse() {
    let mut t = run_of_notes();
    t.open_reshape();
    t.tool(ToolKind::BendTime);
    let picture = t.studio.reshape.curves.speeds;
    let started = t.hundredths();
    assert_ne!(started[1].1, 100);
    // Down to 1 times, which changes nothing.
    let from = t.in_picture(picture, 1.0, 0.75);
    let to = t.in_picture(picture, 1.0, 0.5);
    t.press_at(from, 1);
    t.drag_at(to);
    t.release(to);
    assert_eq!(t.hundredths()[1], (60, 100, 200));
    let new = t.in_picture(picture, 0.5, 0.9);
    t.press_at(new, 2);
    t.release(new);
    assert_eq!(t.bend_points(), 2);
    assert_ne!(t.hundredths()[1], (60, 100, 200));
    t.press_at(new, 2);
    t.release(new);
    assert_eq!(t.bend_points(), 1);
    // The last one stays.
    t.press_at(to, 2);
    t.release(to);
    assert_eq!(t.bend_points(), 1);
    assert!(t.undo());
    assert!(!t.undo());
}

#[test]
fn a_picture_works_by_keyboard_alone() {
    let mut t = run_of_notes();
    t.open_reshape();
    t.tool(ToolKind::ShapeLoudness);
    let picture = t.studio.reshape.curves.loudnesses;
    t.focus(picture);
    let loudness = |t: &Test| {
        let notes = t.studio.song().notes().map(|(_, note)| note);
        let mut notes: Vec<_> = notes.collect();
        notes.sort_by_key(|note| note.start);
        notes.iter().map(|note| note.velocity).collect::<Vec<_>>()
    };
    assert_eq!((loudness(&t)[0], loudness(&t)[15]), (40, 110));
    // The first point goes to the top.
    (0..25).for_each(|_| t.key(Key::Up));
    assert_eq!((loudness(&t)[0], loudness(&t)[15]), (110, 110));
    t.key(Key::Character('+'));
    assert_eq!(t.bend_points(), 3);
    // The new one, halfway, goes to the bottom.
    (0..25).for_each(|_| t.key(Key::Down));
    assert!(loudness(&t)[8] < 60, "{:?}", loudness(&t));
    t.key(Key::Delete);
    assert_eq!(t.bend_points(), 2);
    assert_eq!(t.studio.song().notes().count(), 16);
    // Enter keeps it.
    t.key(Key::Enter);
    assert!(!t.studio.is_reshaping());
}

#[test]
fn the_switches_of_bend_time_turn_on_and_off() {
    let mut t = run_of_notes();
    t.open_reshape();
    t.tool(ToolKind::BendTime);
    let fitted = t.hundredths();
    t.click_on(t.studio.reshape.curves.fit);
    // Without Fit it ends early.
    assert!(t.hundredths()[15].2 < fitted[15].2);
    t.click_on(t.studio.reshape.curves.to_grid);
    assert!(t.hundredths().iter().all(|note| note.1 % 100 == 0));
    t.click_on(t.studio.reshape.curves.to_grid);
    t.click_on(t.studio.reshape.curves.fit);
    assert_eq!(t.hundredths(), fitted);
}

#[test]
fn a_pattern_is_chosen_after_it_and_cancel_brings_back_the_chord() {
    let mut t = with(&[
        (60, 0, 1600),
        (64, 0, 1600),
        (67, 0, 1600),
        (72, 1600, 1700),
    ]);
    let before = t.studio.song().clone();
    // Only the chord.
    t.studio
        .roll()
        .set_chosen(&(0..3).map(NoteId::new).collect());
    t.open_reshape();
    t.tool(ToolKind::Pattern);
    assert_eq!(t.studio.song().notes().count(), 17);
    assert_eq!(t.roll_of().chosen().len(), 16);
    let order = t.studio.reshape.patterns.order;
    t.pick_item(order, 1);
    assert_eq!(t.hundredths()[0], (67, 0, 100));
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);
    assert_eq!(t.roll_of().chosen().len(), 3);
}

#[test]
fn boxes_work_by_mouse_and_by_keyboard() {
    let mut t = with(&[(60, 0, 400)]);
    t.open_reshape();
    t.tool(ToolKind::Split);
    assert_eq!(t.hundredths().len(), 4);
    let boxes = t.studio.reshape.patterns.boxes;
    let area = t.studio.tree.rect(boxes);
    // The first box.
    let point = [area.x + 5.0, area.y + 10.0];
    t.press_at(point, 1);
    t.release(point);
    assert_eq!(t.hundredths()[0], (60, 100, 200));
    // As Tab would, so that Space presses rather than plays.
    t.focus_by_key(boxes);
    t.key(Key::Space);
    assert_eq!(t.hundredths().len(), 4);
    assert!(!t.studio.is_playing());
    // The second box, made long.
    t.key(Key::Right);
    t.key(Key::Up);
    let second = t.hundredths()[1];
    assert_eq!(second.2 - second.1, 160);
    t.key(Key::Down);
    assert_eq!(t.hundredths()[1], (60, 100, 200));
    t.click_on(t.studio.reshape.patterns.every_other);
    assert_eq!(t.hundredths().len(), 2);
    t.click_on(t.studio.reshape.patterns.not_fourth);
    assert_eq!(t.hundredths().len(), 3);
    t.click_on(t.studio.reshape.patterns.all);
    assert_eq!(t.hundredths().len(), 4);
}

#[test]
fn a_split_that_does_not_fit_the_song_is_refused_and_changes_nothing() {
    let mut song = Song::default();
    let clip = ClipId::new(0);
    for pitch in 0..128 {
        for place in 0..4 {
            let note = Note {
                pitch,
                start: place * 4 * STEP,
                length: 4 * STEP,
                velocity: 80,
            };
            let command = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(command).unwrap();
        }
    }
    let mut t = Test::new();
    t.studio.replace_song(Some(song.clone()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.studio.choose_tool(ToolKind::Split);
    t.studio.layout(t.size, &mut t.text);
    let fitted = t.studio.song().clone();
    assert_eq!(fitted.notes().count(), 2048);
    // 512 notes into 64 parts each is more than a song can have.
    let parts = t.studio.reshape.patterns.parts;
    t.turn_dial(parts, Key::End);
    assert_eq!(t.status(), "The song has no room for more notes.");
    assert!(*t.studio.song() == fitted);
    assert!(t.undo());
    assert!(*t.studio.song() == song);
}

#[test]
fn join_is_one_step_and_needs_two_notes_of_a_pitch() {
    let mut t = with(&[(60, 0, 100), (60, 200, 300), (64, 0, 100)]);
    let join = ActionId::Note(NoteAction::Join);
    assert!(t.studio.refusal(join).is_some());
    t.shortcut('a');
    t.studio.run(join, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.hundredths(), [(60, 0, 300), (64, 0, 100)]);
    assert!(t.undo());
    assert_eq!(t.hundredths().len(), 3);
}

#[test]
fn only_the_main_notes_are_chosen_after_grace_notes() {
    let mut t = with(&[(60, 400, 500), (64, 800, 900)]);
    t.open_reshape();
    t.tool(ToolKind::GraceNotes);
    assert_eq!(t.studio.song().notes().count(), 4);
    let chosen = t.roll_of().chosen();
    assert_eq!(chosen.len(), 2);
    assert!(chosen.iter().all(|note| note.start % (4 * STEP) == 0));
    // Turning a dial still starts from the two notes alone.
    let count = t.studio.reshape.ornaments.count;
    t.turn_dial(count, Key::Right);
    assert_eq!(t.studio.song().notes().count(), 6);
    t.click_on(t.studio.reshape.keep);
    assert_eq!(t.roll_of().chosen().len(), 2);
    t.tool(ToolKind::GraceNotes);
    // The first ones are replaced, not piled up on.
    assert_eq!(t.studio.song().notes().count(), 4);
    assert!(t.undo() && t.undo());
    assert_eq!(t.hundredths(), [(60, 400, 500), (64, 800, 900)]);
}

#[test]
fn the_dice_can_be_pressed_while_it_plays_and_one_undo_takes_it_back() {
    for kind in [ToolKind::FillGaps, ToolKind::SwapRound, ToolKind::Pattern] {
        let mut t = with(&[
            (60, 0, 400),
            (67, 0, 400),
            (64, 1600, 2000),
            (72, 2800, 2900),
        ]);
        let before = t.studio.song().clone();
        t.send(Event::KeyDown {
            key: Key::Space,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        t.open_reshape();
        t.tool(kind);
        if kind == ToolKind::Pattern {
            let order = t.studio.reshape.patterns.order;
            t.pick_item(order, 15);
        }
        for _ in 0..100 {
            t.click_on(t.studio.reshape.dice);
            t.listen(2_048);
        }
        assert!(t.studio.is_playing());
        assert!(t.undo());
        assert!(*t.studio.song() == before, "{kind:?}");
        assert!(!t.studio.history.can_undo());
        t.send(Event::KeyDown {
            key: Key::Space,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        for _ in 0..200 {
            t.listen(4_800);
            t.studio.update();
        }
        assert!(t.listen(4_800) < 1e-4, "{kind:?}");
    }
}

#[test]
fn swap_round_switches_by_mouse_and_offers_no_lengths_on_drums() {
    let mut t = with(&[(60, 0, 100), (62, 200, 300), (64, 400, 500)]);
    t.close_instruments();
    t.open_reshape();
    t.tool(ToolKind::SwapRound);
    let swap = |t: &Test| t.studio.reshape.ornaments.shuffle;
    let shuffle = swap(&t);
    t.click_on(shuffle);
    assert_eq!(t.hundredths().len(), 3);
    let mirror = t.studio.reshape.ornaments.mirror;
    t.click_on(mirror);
    assert_eq!(t.hundredths()[0].0, 64);
    let mut t = Test::new();
    t.close_instruments();
    t.add_with(1);
    t.click(36, 0);
    t.open_reshape();
    t.tool(ToolKind::SwapRound);
    let what = t.studio.reshape.ornaments.what;
    let menu = t.studio.tree.get::<MenuButton>(what).unwrap();
    let faint: Vec<_> = menu.items().iter().map(is_faint).collect();
    assert_eq!(faint, [false, false, true, false]);
}

#[test]
fn with_no_hits_a_drum_track_can_still_be_given_a_rhythm() {
    let mut t = Test::new();
    // Reshape opens on an empty synth part, for New melody.
    assert!(t.studio.roll().can(NoteAction::Reshape));
    t.close_instruments();
    t.add_with(1);
    assert!(t.studio.roll().can(NoteAction::Reshape));
    let spread = ActionId::Reshape(ToolKind::Spread);
    assert_eq!(t.studio.refusal(spread), None);
    // The others change the hits there are.
    for kind in [ToolKind::LineUp, ToolKind::Vary] {
        let refusal = t.studio.refusal(ActionId::Reshape(kind));
        assert_eq!(refusal, Some("There are no notes."), "{kind:?}");
    }
}

#[test]
fn one_note_and_notes_at_both_ends_stay_in_the_part() {
    for notes in [vec![(60, 0, 100)], vec![(60, 0, 100), (72, 3100, 3200)]] {
        for kind in ToolKind::ALL {
            let mut t = with(&notes);
            t.open_reshape();
            t.tool(kind);
            for (_, start, end) in t.hundredths() {
                assert!(start >= 0 && end <= 3200 && start < end, "{kind:?}");
            }
        }
    }
}

#[test]
fn a_full_part_can_be_reshaped() {
    let mut song = Song::default();
    let clip = ClipId::new(0);
    for pitch in 0..128 {
        for place in 0..128 {
            let note = Note {
                pitch,
                start: place * 5_040,
                length: 4_000,
                velocity: 80,
            };
            let command = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(command).unwrap();
        }
    }
    assert_eq!(song.room_in(clip), 0);
    let mut t = Test::new();
    t.studio.replace_song(Some(song.clone()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    for kind in [ToolKind::Backwards, ToolKind::Loosen] {
        t.studio.choose_tool(kind);
        assert!(*t.studio.song() != song, "{kind:?}");
        t.studio.cancel_reshape();
        assert!(*t.studio.song() == song, "{kind:?}");
    }
}

/// Run with `cargo test --release -p fq-app reshaping_a_full_part -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn how_long_reshaping_a_full_part_takes() {
    let mut song = Song::default();
    for pitch in 0..128 {
        for place in 0..128 {
            let note = Note {
                pitch,
                start: place * 5_040,
                length: 4_000,
                velocity: 80,
            };
            let command = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
            song.apply(command).unwrap();
        }
    }
    let mut t = Test::new();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    for kind in ToolKind::ALL {
        let mut took = [Duration::ZERO; 3];
        for (run, took) in took.iter_mut().enumerate() {
            let began = Instant::now();
            t.studio.choose_tool(kind);
            *took = began.elapsed();
            let began = Instant::now();
            // As a turned control does, over what is already there.
            t.studio.reshaping.roll_again(run as u64);
            t.studio.apply_reshape();
            *took = (*took).max(began.elapsed());
            t.studio.cancel_reshape();
        }
        println!("{}: slowest {took:?}", kind.name());
    }
}

/// A drum track with a kick on every beat.
fn drummed() -> Test {
    let mut t = Test::new();
    // Room for every tool beside the drums' names.
    t.close_instruments();
    t.add_with(1);
    for step in [0, 4, 8, 12] {
        t.click(36, step);
    }
    t.open_reshape();
    t
}

#[test]
fn every_tool_that_takes_drums_runs_and_cancels_on_them() {
    for kind in ToolKind::ALL {
        let mut t = drummed();
        let before = t.hundredths();
        let menu = t.studio.tree.get::<MenuButton>(t.studio.reshape.tools);
        let place = ToolKind::ALL.iter().position(|other| *other == kind);
        if is_faint(&menu.unwrap().items()[place.unwrap()]) {
            continue;
        }
        t.tool(kind);
        assert!(t.studio.reshaping.open, "{kind:?}");
        if t.studio.is_reshaping() {
            t.click_on(t.studio.reshape.cancel);
        }
        assert_eq!(t.hundredths(), before, "{kind:?}");
    }
}

#[test]
fn on_drums_grace_notes_and_fill_gaps_add_hits_and_wander_is_faint() {
    for kind in [ToolKind::GraceNotes, ToolKind::FillGaps] {
        let mut t = drummed();
        t.tool(kind);
        assert!(t.hundredths().len() > 4, "{kind:?}");
        assert!(t.hundredths().iter().all(|note| note.0 == 36), "{kind:?}");
    }
    let mut t = drummed();
    t.tool(ToolKind::FillGaps);
    let wander = t.studio.reshape.ornaments.wander;
    // It is there to see, and does not take the keyboard.
    assert!(t.studio.tree.rect(wander).h > 0.0);
    let before = t.studio.song().clone();
    t.click_on(wander);
    assert_ne!(t.studio.tree.focused(), Some(wander));
    assert!(*t.studio.song() == before);
}

#[test]
fn turn_goes_as_far_as_the_notes_do_and_can_be_dragged() {
    let notes: Vec<_> = (0..70)
        .map(|i| (60 + (i % 12) as u8, i * 40, i * 40 + 40))
        .collect();
    let mut t = with(&notes);
    t.studio
        .run(ActionId::Reshape(ToolKind::SwapRound), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let turn = t.studio.reshape.ornaments.turn;
    let value = |t: &Test| t.studio.tree.get::<Slider>(turn).unwrap().value();
    t.turn_dial(turn, Key::End);
    assert_eq!(value(&t), 69.0);
    t.reach(turn);
    let rect = t.studio.tree.rect(turn);
    let at = |part: f32| [rect.x + rect.w * part, rect.y + rect.h * 0.75];
    t.press_at(at(0.5), 1);
    t.drag_at(at(0.0));
    t.release(at(0.0));
    assert_eq!(value(&t), -69.0);
}

#[test]
fn a_result_on_drums_is_turned_reset_kept_and_undone() {
    let mut t = drummed();
    t.close_instruments();
    let before = t.hundredths();
    let count = t.studio.reshape.ornaments.count;
    t.tool(ToolKind::GraceNotes);
    let one = t.hundredths();
    assert!(one.len() > before.len());
    t.turn_dial(count, Key::Right);
    assert!(t.hundredths().len() > one.len());
    t.click_on(t.studio.reshape.reset);
    assert_eq!(t.hundredths(), one);
    // Escape puts everything back.
    t.key(Key::Escape);
    assert_eq!(t.hundredths(), before);
    t.open_reshape();
    t.tool(ToolKind::FillGaps);
    t.click_on(t.studio.reshape.dice);
    let filled = t.hundredths();
    t.click_on(t.studio.reshape.keep);
    assert!(!t.studio.is_reshaping());
    assert_eq!(t.hundredths(), filled);
    assert!(t.undo());
    assert_eq!(t.hundredths(), before);
    // Choosing other notes keeps the result first.
    t.tool(ToolKind::FillGaps);
    let filled = t.hundredths();
    t.click(38, 2);
    assert!(!t.studio.is_reshaping());
    assert!(t.hundredths().len() > filled.len());
}

// Slide and Wobble.

impl Test {
    fn moves(&self, id: u64, kind: NoteMoveKind) -> Vec<(i64, i16)> {
        let moves = self.studio.song().note_moves(NoteId::new(id));
        moves.map_or_else(Vec::new, |moves| moves.points(kind).to_vec())
    }

    fn choose_note(&mut self, id: u64) {
        let ids = [NoteId::new(id)].into();
        self.studio.roll().set_chosen(&ids);
        self.studio.refresh();
    }

    fn marks(&self) -> [usize; 2] {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        self.roll_of().marks_in(roll).map(|marks| marks.len())
    }
}

#[test]
fn wobble_moves_one_note_of_a_chord_and_one_undo_takes_it_back() {
    let mut t = chord();
    let before = t.studio.song().clone();
    t.choose_note(2);
    t.open_reshape();
    t.tool(ToolKind::Wobble);
    assert!(!t.moves(2, NoteMoveKind::Pitch).is_empty());
    assert!(t.moves(0, NoteMoveKind::Pitch).is_empty());
    let slider = t.studio.reshape.movements.semitones;
    t.turn_dial(slider, Key::End);
    let most = t.moves(2, NoteMoveKind::Pitch);
    assert!(most.iter().any(|(_, cents)| *cents > 1_000), "{most:?}");
    assert!(t.undo());
    assert!(*t.studio.song() == before);
    assert!(!t.undo());
}

#[test]
fn changing_what_wobbles_puts_the_other_kind_back() {
    let mut t = chord();
    t.open_reshape();
    t.tool(ToolKind::Wobble);
    let what = t.studio.reshape.movements.what;
    t.pick_item(what, 2);
    assert!(t.moves(0, NoteMoveKind::Pitch).is_empty());
    assert!(!t.moves(0, NoteMoveKind::Loudness).is_empty());
    assert!(t.studio.tree.rect(t.studio.reshape.movements.amount).h > 0.0);
}

#[test]
fn slide_is_faint_until_notes_start_apart_and_one_undo_takes_it_back() {
    let place = ToolKind::ALL.iter().position(|k| *k == ToolKind::Slide);
    for (mut t, faint) in [(chord(), true), (played(), false)] {
        t.open_reshape();
        let menu = t.studio.tree.get::<MenuButton>(t.studio.reshape.tools);
        assert_eq!(is_faint(&menu.unwrap().items()[place.unwrap()]), faint);
    }
    let mut t = played();
    let before = t.studio.song().clone();
    t.open_reshape();
    t.tool(ToolKind::Slide);
    assert_eq!(t.moves(0, NoteMoveKind::Pitch).last().unwrap().1, 400);
    let begins = t.studio.reshape.movements.begins;
    t.turn_dial(begins, Key::Home);
    assert_eq!(t.moves(0, NoteMoveKind::Pitch)[0], (0, 0));
    assert!(t.undo());
    assert!(*t.studio.song() == before);
}

#[test]
fn clear_movements_gives_back_the_notes_as_they_were() {
    let mut t = chord();
    let before = t.studio.song().clone();
    let clear = ActionId::Note(NoteAction::ClearMoves);
    t.choose_note(2);
    assert_eq!(t.studio.refusal(clear), Some("These notes do not move."));
    t.open_reshape();
    t.tool(ToolKind::Wobble);
    t.click_on(t.studio.reshape.keep);
    assert_eq!(t.studio.refusal(clear), None);
    t.studio.run(clear, false, &mut t.text);
    t.studio.refresh();
    assert!(*t.studio.song() == before);
    assert!(t.undo());
    assert!(!t.moves(2, NoteMoveKind::Pitch).is_empty());
}

#[test]
fn a_note_that_moves_shows_it_in_the_grid() {
    let mut t = chord();
    assert_eq!(t.marks(), [0, 0]);
    t.choose_note(2);
    t.open_reshape();
    t.tool(ToolKind::Wobble);
    let [line, dots] = t.marks();
    assert!(line > 4 && dots == 0, "{line} {dots}");
    let what = t.studio.reshape.movements.what;
    t.pick_item(what, 2);
    assert_eq!(t.marks(), [0, 1]);
}

/// A synth part with no notes, Reshape open beside it.
fn empty_part() -> Test {
    let mut t = with(&[]);
    t.open_reshape();
    t
}

pub(super) fn in_c(t: &mut Test) {
    t.do_and_lay_out(ActionId::Key(KeyChoice::Root(0)));
}

impl Test {
    fn do_and_lay_out(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    fn slider_value(&self, id: WidgetId) -> f64 {
        self.studio.tree.get::<Slider>(id).unwrap().value()
    }
}

#[test]
fn new_melody_says_to_choose_a_key_first() {
    let mut t = empty_part();
    t.tool(ToolKind::NewMelody);
    assert_eq!(t.status(), "Choose a key first.");
    assert!(t.hundredths().is_empty() && !t.studio.is_reshaping());
    assert!(t.is_visible(t.studio.reshape.melody.no_key));
    assert!(!t.is_visible(t.studio.reshape.melody.lowest));
    assert_eq!(
        t.studio.refusal(ActionId::Reshape(ToolKind::NewMelody)),
        Some("Choose a key first.")
    );
    // Once there is a key, the controls show, and Dice writes one.
    in_c(&mut t);
    assert!(!t.is_visible(t.studio.reshape.melody.no_key));
    assert!(t.is_visible(t.studio.reshape.melody.lowest));
    t.click_on(t.studio.reshape.melody.dice);
    assert!(!t.hundredths().is_empty());
}

#[test]
fn a_melody_for_an_empty_part_is_kept_as_one_step() {
    let mut t = empty_part();
    in_c(&mut t);
    t.tool(ToolKind::NewMelody);
    let made = t.hundredths();
    assert!(!made.is_empty());
    assert!(t.status().starts_with("Not kept yet."), "{}", t.status());
    t.click_on(t.studio.reshape.melody.dice);
    assert_ne!(t.hundredths(), made);
    let made = t.hundredths();
    t.click_on(t.studio.reshape.keep);
    assert_eq!(t.hundredths(), made);
    assert!(t.undo());
    assert!(t.hundredths().is_empty());
}

#[test]
fn old_notes_show_faintly_behind_a_melody_and_cancel_brings_them_back() {
    let mut t = played();
    in_c(&mut t);
    let before = t.studio.song().clone();
    t.open_reshape();
    t.tool(ToolKind::NewMelody);
    assert_eq!(t.roll_of().ghosts().len(), 2);
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);
}

#[test]
fn the_ends_of_a_melody_push_each_other() {
    let mut t = empty_part();
    in_c(&mut t);
    t.tool(ToolKind::NewMelody);
    let melody = &t.studio.reshape.melody;
    let (lowest, highest) = (melody.lowest, melody.highest);
    let (softest, loudest) = (melody.softest, melody.loudest);
    t.turn_dial(lowest, Key::End);
    assert_eq!(t.slider_value(highest), 127.0);
    t.turn_dial(highest, Key::Home);
    assert_eq!(t.slider_value(lowest), 0.0);
    t.turn_dial(loudest, Key::Home);
    assert_eq!(t.slider_value(softest), 1.0);
    let (shortest, longest) = (
        t.studio.reshape.melody.shortest,
        t.studio.reshape.melody.longest,
    );
    t.pick_item(shortest, 5);
    let face = |t: &Test, id| {
        t.studio
            .tree
            .get::<MenuButton>(id)
            .unwrap()
            .face_text()
            .to_string()
    };
    assert_eq!(face(&t, longest), "1 bar");
}

#[test]
fn new_melody_works_by_keyboard_in_the_smallest_window() {
    let mut t = empty_part();
    in_c(&mut t);
    t.resize((640.0, 420.0));
    t.do_and_lay_out(ActionId::Reshape(ToolKind::NewMelody));
    assert!(!t.hundredths().is_empty());
    let melody = &t.studio.reshape.melody;
    let ids = [
        melody.dice,
        melody.lowest,
        melody.highest,
        melody.shortest,
        melody.longest,
        melody.softest,
        melody.loudest,
        melody.full,
        t.studio.reshape.keep,
    ];
    t.focus(t.studio.reshape.tools);
    for id in ids {
        for _ in 0..4 {
            if t.focused() == Some(id) {
                break;
            }
            t.key(Key::Tab);
        }
        assert_eq!(t.focused(), Some(id));
        // It scrolls into view.
        let rect = t.studio.tree.rect(id);
        assert!(rect.y >= 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
        assert!(rect.x + rect.w <= 640.0, "{rect:?}");
    }
}

const HAT: u8 = 42;

/// A drum track with an empty part, and Reshape open.
fn empty_drums() -> Test {
    let mut t = Test::new();
    t.close_instruments();
    t.add_with(1);
    t.open_reshape();
    t
}

impl Test {
    /// The steps that have a hit of this drum, in the first bar.
    fn drum_steps(&self, pitch: u8) -> Vec<i64> {
        let notes = self.studio.song().notes().map(|(_, note)| note);
        let mut steps: Vec<_> = notes
            .filter(|note| note.pitch == pitch && note.start < 16 * STEP)
            .map(|note| note.start / STEP)
            .collect();
        steps.sort_unstable();
        steps
    }

    fn drum_menu(&mut self) -> (Vec<String>, Option<u8>) {
        let menu = self.studio.reshape.rhythms.drum;
        let menu = self.studio.tree.get::<MenuButton>(menu).unwrap();
        let names = menu.items().iter().map(|item| item.label().to_owned());
        let Some(Tool::Spread(_)) = self.studio.reshaping.tool else {
            panic!("not Spread");
        };
        let names = names.collect();
        (names, self.studio.spread_drum())
    }

    fn choose_drum(&mut self, name: &str) {
        let menu = self.studio.reshape.rhythms.drum;
        let (names, _) = self.drum_menu();
        let place = names.iter().position(|other| other == name).unwrap();
        self.pick_item(menu, place);
    }

    fn set_hits(&mut self, hits: u32) {
        let slider = self.studio.reshape.rhythms.hits;
        self.turn_dial(slider, Key::Home);
        (1..hits).for_each(|_| self.key(Key::Right));
    }
}

#[test]
fn spread_writes_five_hats_on_an_empty_part_as_one_undo_step() {
    let mut t = empty_drums();
    t.tool(ToolKind::Spread);
    t.choose_drum("Closed hat");
    t.set_hits(5);
    assert_eq!(t.drum_steps(HAT), [0, 3, 6, 9, 12]);
    let after = t.studio.song().clone();
    assert!(after.notes().all(|(_, note)| note.pitch == HAT));
    t.click_on(t.studio.reshape.keep);
    assert!(*t.studio.song() == after);
    assert!(t.undo());
    assert_eq!(t.studio.song().notes().count(), 0);
}

#[test]
fn spread_starts_on_the_drum_of_the_chosen_hits() {
    let mut t = drummed();
    // The keyboard is then on the snare, while a kick is what is chosen.
    t.click(38, 2);
    let (kick, _) = t
        .studio
        .song()
        .notes()
        .find(|(_, n)| n.pitch == 36)
        .unwrap();
    t.studio.roll().set_chosen(&[kick].into());
    t.studio.choose_tool(ToolKind::Spread);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.drum_menu().1, Some(36));
    assert_eq!(t.drum_steps(36), [0, 4, 8, 12]);
    t.choose_drum("Closed hat");
    t.set_hits(2);
    assert_eq!(t.drum_steps(HAT), [0, 8]);
    assert_eq!(t.drum_steps(36), [0, 4, 8, 12]);
}

#[test]
fn the_drum_stays_after_keep() {
    let mut t = drummed();
    t.tool(ToolKind::Spread);
    t.choose_drum("Closed hat");
    t.set_hits(2);
    t.click_on(t.studio.reshape.keep);
    t.set_hits(4);
    assert_eq!(t.drum_steps(HAT), [0, 4, 8, 12]);
    assert_eq!(t.drum_steps(36), [0, 4, 8, 12]);
}

#[test]
fn vary_changes_the_beat_and_dice_gives_another() {
    let mut t = drummed();
    let before = t.studio.song().clone();
    t.tool(ToolKind::Vary);
    let first = t.studio.song().clone();
    assert!(first != before);
    let dice = t.studio.reshape.dice;
    let mut versions = vec![first];
    for _ in 0..4 {
        t.click_on(dice);
        versions.push(t.studio.song().clone());
    }
    assert!(versions.iter().any(|version| *version != versions[0]));
    assert_eq!(t.drum_steps(36).first(), Some(&0));
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);
}

#[test]
fn spread_and_vary_are_faint_on_a_part_that_is_not_for_drums() {
    let mut t = played();
    t.open_reshape();
    let items = t
        .studio
        .tree
        .get::<MenuButton>(t.studio.reshape.tools)
        .unwrap();
    for kind in [ToolKind::Spread, ToolKind::Vary] {
        let place = ToolKind::ALL.iter().position(|other| *other == kind);
        assert!(is_faint(&items.items()[place.unwrap()]), "{kind:?}");
    }
}

#[test]
fn the_controls_of_both_fit_in_the_smallest_window_and_work_by_keyboard() {
    for kind in [ToolKind::Spread, ToolKind::Vary] {
        let mut t = drummed();
        t.resize((640.0, 420.0));
        t.studio.choose_tool(kind);
        t.studio.layout(t.size, &mut t.text);
        let rhythms = &t.studio.reshape.rhythms;
        let controls = match kind {
            ToolKind::Spread => vec![rhythms.drum, rhythms.hits, rhythms.steps, rhythms.turn],
            _ => vec![rhythms.amount, t.studio.reshape.dice],
        };
        for id in controls {
            t.focus(id);
            let rect = t.studio.tree.rect(id);
            assert!(
                rect.w > 0.0 && rect.x + rect.w <= 640.0,
                "{kind:?} {rect:?}"
            );
            assert!(
                rect.y >= 0.0 && rect.y + rect.h <= 420.0,
                "{kind:?} {rect:?}"
            );
        }
        let rhythms = &t.studio.reshape.rhythms;
        let turned = match kind {
            ToolKind::Spread => rhythms.hits,
            _ => rhythms.amount,
        };
        let before = t.studio.reshaping.tool;
        t.turn_dial(turned, Key::Right);
        assert!(t.studio.reshaping.tool != before, "{kind:?}");
        t.key(Key::Enter);
        assert!(!t.studio.is_reshaping(), "{kind:?}");
    }
}

#[test]
fn follow_a_shape_asks_for_a_key_then_writes_notes_to_keep_or_cancel() {
    let mut t = played();
    t.open_reshape();
    t.tool(ToolKind::FollowShape);
    assert_eq!(t.status(), "Choose a key first.");
    assert_eq!(t.hundredths(), PLAYED);
    assert!(t.is_visible(t.studio.reshape.follow.no_key));
    t.click_on(t.studio.reshape.cancel);

    in_c(&mut t);
    let before = t.studio.song().clone();
    t.open_reshape();
    t.tool(ToolKind::FollowShape);
    assert_ne!(t.hundredths(), PLAYED);
    assert_eq!(t.roll_of().ghosts().len(), 2);
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);

    t.open_reshape();
    t.tool(ToolKind::FollowShape);
    let made = t.hundredths();
    t.click_on(t.studio.reshape.keep);
    assert_eq!(t.hundredths(), made);
    assert!(t.undo());
    assert!(*t.studio.song() == before);
}

#[test]
fn a_shape_drawn_on_the_grid_is_followed() {
    let mut t = empty_part();
    in_c(&mut t);
    t.tool(ToolKind::FollowShape);
    let follow = &t.studio.reshape.follow;
    let (outline, drawn) = (follow.outline, follow.drawn);
    assert!(!t.is_visible(drawn));
    t.pick_item(outline, 5);
    assert!(t.is_visible(drawn));
    // Down across the grid.
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    let from = [roll.x + 100.0, roll.y + 80.0];
    let to = [roll.x + roll.w - 100.0, roll.y + 200.0];
    t.drag(from, to);
    let notes = t.hundredths();
    assert!(notes.len() > 4, "{notes:?}");
    assert!(
        notes.first().unwrap().0 > notes.last().unwrap().0,
        "{notes:?}"
    );
    assert!(t.studio.is_reshaping());
}

#[test]
fn follow_a_shape_works_by_keyboard_in_the_smallest_window() {
    let mut t = empty_part();
    in_c(&mut t);
    t.resize((640.0, 420.0));
    t.do_and_lay_out(ActionId::Reshape(ToolKind::FollowShape));
    assert!(!t.hundredths().is_empty());
    t.pick_item(t.studio.reshape.follow.outline, 5);
    let follow = &t.studio.reshape.follow;
    let ids = [
        follow.outline,
        follow.drawn,
        follow.lowest,
        follow.highest,
        follow.each,
        follow.join,
        follow.full,
        follow.stray,
    ];
    t.focus(t.studio.reshape.tools);
    for id in ids {
        for _ in 0..4 {
            if t.focused() == Some(id) {
                break;
            }
            t.key(Key::Tab);
        }
        assert_eq!(t.focused(), Some(id));
        // It scrolls into view.
        let rect = t.studio.tree.rect(id);
        assert!(rect.y >= 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
        assert!(rect.x + rect.w <= 640.0, "{rect:?}");
    }
}
