//! Makes beats by clicking steps, as a person would.

use fq_model::{Note, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, grid::GridSize};
use fq_ui::{look::Theme, tree::Modifiers};

use super::{
    tests::{Test, drawn},
    *,
};
use crate::piano_roll::FULL;

const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLOSED: u8 = 42;
const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};
const HINT: &str =
    "Click or drag to add or remove hits. Drag a hit up or down to change how loud it is.";
const FIRST_HINT: &str = "Click a step to add a hit, then press Space to play.";

impl Test {
    /// The middle of a sixteenth.
    pub(super) fn step(&self, pitch: u8, step: i64) -> [f32; 2] {
        let cell = self.cell(pitch, step);
        [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0]
    }

    pub(super) fn click_step(&mut self, pitch: u8, step: i64) {
        let point = self.step(pitch, step);
        self.drag(point, point);
    }

    fn drag_steps(&mut self, pitch: u8, from: i64, to: i64) {
        self.drag(self.step(pitch, from), self.step(pitch, to));
    }

    fn let_go(&mut self, point: [f32; 2]) {
        self.send(Event::PointerUp { point });
    }

    fn right_click_at(&mut self, point: [f32; 2]) {
        self.send(Event::SecondaryDown {
            point,
            modifiers: Modifiers::default(),
        });
    }

    fn key_held(&mut self, key: Key, modifiers: Modifiers) {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }

    pub(super) fn act(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Adds hits as pitch, tick and velocity, wherever they are.
    fn with_hits(hits: &[(u8, i64, u8)]) -> Self {
        let mut t = Self::with_steps();
        for (pitch, start, velocity) in hits.iter().copied() {
            let song = t.studio.song();
            let clip = song.first_clip(t.studio.tracks.chosen).unwrap().0;
            let note = Note {
                pitch,
                start,
                length: 40,
                velocity,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            t.studio.apply(add);
        }
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t
    }

    /// Every hit as pitch, tick and velocity, in order of time.
    fn hits(&self) -> Vec<(u8, i64, u8)> {
        let notes = self.studio.song().notes();
        let mut hits: Vec<_> = notes
            .map(|(_, note)| (note.pitch, note.start, note.velocity))
            .collect();
        hits.sort_by_key(|(pitch, start, _)| (*start, *pitch));
        hits
    }

    fn shows_steps(&self) -> bool {
        let roll = self.studio.tree.get::<PianoRoll>(self.studio.ids.roll);
        roll.unwrap().shows_steps()
    }
}

#[test]
fn a_click_adds_a_hit_and_another_takes_it_away() {
    let mut t = Test::with_steps();
    t.click_step(KICK, 4);
    assert_eq!(t.notes(), [(KICK, 4, 1)]);
    assert_eq!(t.chosen(), [], "so that it has the track's colour");
    assert!(t.listen(4_000) > 0.0, "it plays");
    // Quick clicks are clicks too.
    let point = t.step(KICK, 4);
    for (clicks, left) in [(2, 0), (3, 1), (4, 0)] {
        t.send(Event::PointerDown {
            point,
            clicks,
            modifiers: Modifiers::default(),
        });
        t.let_go(point);
        assert_eq!(t.notes().len(), left);
    }
    assert!(t.undo());
    assert_eq!(t.notes(), [(KICK, 4, 1)]);
}

#[test]
fn a_drag_adds_a_hit_to_every_step_it_passes() {
    let mut t = Test::with_steps();
    t.drag_steps(CLOSED, 0, 3);
    assert_eq!(t.notes(), [0, 1, 2, 3].map(|step| (CLOSED, step, 1)));
    assert!(t.undo());
    assert_eq!(t.notes(), []);
}

#[test]
fn a_drag_leaves_lit_steps_alone_and_stays_in_its_row() {
    let before = [(KICK, 2 * STEP + 9, 33), (SNARE, 3 * STEP, 50)];
    let mut t = Test::with_hits(&before);
    t.drag(t.step(KICK, 1), t.step(SNARE, 4));
    let new = |step: i64| (KICK, step * STEP, 100);
    let expected = [new(1), before[0], new(3), before[1], new(4)];
    assert_eq!(t.hits(), expected);
}

#[test]
fn a_drag_from_a_lit_step_clears_each_it_passes() {
    let before = [0, 1, 3, 5].map(|step| (KICK, step * STEP, 100));
    let mut t = Test::with_hits(&before);
    t.drag_steps(KICK, 0, 4);
    assert_eq!(t.hits(), before[3..]);
    assert!(t.undo());
    assert_eq!(t.hits(), before);
}

#[test]
fn a_click_or_the_menu_clears_every_hit_in_the_step() {
    let before = [
        (KICK, 0, 100),
        (KICK, STEP / 4, 50),
        (KICK, STEP / 2, 70),
        (KICK, STEP, 100),
    ];
    for right in [false, true] {
        let mut t = Test::with_hits(&before);
        if right {
            t.right_click_at(t.step(KICK, 0));
            t.choose_context("Delete");
        } else {
            t.click_step(KICK, 0);
        }
        assert_eq!(t.hits(), before[3..]);
        assert!(t.undo());
        assert_eq!(t.hits(), before);
        // There is nothing to clear in an empty one.
        t.right_click_at(t.step(SNARE, 0));
        assert_eq!(t.hits(), before);
    }
}

#[test]
fn a_drag_up_or_down_changes_loudness() {
    let mut t = Test::with_hits(&[(KICK, 0, 60), (SNARE, 0, 90)]);
    let from = t.step(KICK, 0);
    t.down(from);
    t.move_to([from[0] + 1.0, from[1] - 33.0]);
    assert_eq!(t.status(), "Loudness 124");
    assert_eq!(t.hits()[0], (KICK, 0, 60), "not until the button is up");
    t.move_to([from[0] + 90.0, from[1] - 10.0]);
    assert_eq!(t.status(), "Loudness 79");
    while t.listen(4_800) > 0.0 {}
    t.let_go([from[0] + 90.0, from[1] - 10.0]);
    assert!(t.listen(4_000) > 0.0, "it plays once");
    assert_eq!(t.hits(), [(KICK, 0, 79), (SNARE, 0, 90)]);
    // The next one is as loud.
    t.click_step(KICK, 4);
    assert_eq!(t.hits()[2], (KICK, 4 * STEP, 79));
    assert!(t.undo() && t.undo());
    assert_eq!(t.hits(), [(KICK, 0, 60), (SNARE, 0, 90)]);
}

#[test]
fn going_back_to_the_same_loudness_changes_nothing() {
    let mut t = Test::with_hits(&[(KICK, 0, 60)]);
    let from = t.step(KICK, 0);
    t.down(from);
    t.move_to([from[0], from[1] - 20.0]);
    t.move_to(from);
    t.let_go(from);
    assert_eq!(t.hits(), [(KICK, 0, 60)]);
}

#[test]
fn chosen_hits_change_loudness_together() {
    let mut t = Test::with_hits(&[(KICK, 0, 60), (SNARE, 4 * STEP, 120), (CLOSED, 0, 50)]);
    for pitch_step in [(KICK, 0), (SNARE, 4)] {
        let point = t.step(pitch_step.0, pitch_step.1);
        t.drag_with(point, point, SHIFT);
    }
    assert_eq!(t.chosen().len(), 2);
    let from = t.step(KICK, 0);
    t.drag(from, [from[0], from[1] - 10.4]);
    let expected = [(KICK, 0, 80), (CLOSED, 0, 50), (SNARE, 4 * STEP, 127)];
    assert_eq!(t.hits(), expected);
    assert_eq!(t.chosen().len(), 2);
}

#[test]
fn shift_chooses_with_a_click_or_a_box() {
    let late = STEP / 2;
    let mut t = Test::with_hits(&[
        (KICK, late, 60),
        (KICK, late + 50, 60),
        (SNARE, 4 * STEP, 90),
    ]);
    let point = t.step(KICK, 0);
    t.drag_with(point, point, SHIFT);
    assert_eq!(t.chosen().len(), 2, "all in the step");
    t.drag_with(point, point, SHIFT);
    assert_eq!(t.chosen(), []);
    // The box touches the step of the late hits, but not where they are.
    let cell = t.cell(KICK, 0);
    let corner = [cell.x + 2.0, cell.y + 5.0];
    t.drag_with(t.step(SNARE, 5), corner, SHIFT);
    assert_eq!(t.chosen().len(), 3);
    assert_eq!(t.hits().len(), 3);
}

#[test]
fn a_beat_can_be_made_with_the_keyboard() {
    let mut t = Test::with_hits(&[(KICK, STEP + 9, 60), (KICK, STEP + 90, 60)]);
    t.focus(t.studio.ids.roll);
    t.key(Key::Enter);
    t.key(Key::Right);
    assert_eq!(t.chosen().len(), 0, "passing chooses nothing");
    t.key(Key::Enter);
    assert_eq!(t.hits(), [(KICK, 0, 100)], "Enter clears the whole step");
    t.shortcut('a');
    t.key(Key::Right);
    t.key(Key::Up);
    assert_eq!(t.hits(), [(SNARE, STEP, 100)]);
}

#[test]
fn opening_steps_never_changes_a_note() {
    let hits = [
        (KICK, 1, 1),
        (KICK, 7 * STEP - 1, 127),
        (SNARE, 3 * STEP + 77, 64),
        (CLOSED, 31 * STEP + 200, 90),
    ];
    let mut t = Test::with_hits(&hits);
    let before = t.studio.song().clone();
    for size in GridSize::ALL {
        t.act(ActionId::Grid(size));
        for shown in [false, true] {
            t.act(ActionId::Steps);
            assert_eq!(t.shows_steps(), shown);
            assert!(*t.studio.song() == before, "{}", size.name());
        }
    }
    assert!(t.undo());
    assert_eq!(t.hits().len(), 0, "it is not a step to undo");
}

#[test]
fn steps_are_as_long_as_the_grid() {
    let mut t = Test::with_steps();
    t.act(ActionId::Grid(GridSize::Eighth));
    t.drag_steps(CLOSED, 1, 7);
    let expected = [0, 2, 4, 6].map(|step| (CLOSED, step, 1));
    assert_eq!(t.notes(), expected);
    t.act(ActionId::Grid(GridSize::SixteenthTriplet));
    let third = GridSize::SixteenthTriplet.ticks();
    t.drag_steps(KICK, 0, 1);
    let kicks: Vec<_> = t.hits().into_iter().filter(|hit| hit.0 == KICK).collect();
    let steps = (STEP * 3 / 2) / third;
    let expected: Vec<_> = (0..=steps).map(|step| (KICK, step * third, 100)).collect();
    assert_eq!(kicks, expected);
}

#[test]
fn a_hit_added_to_a_step_that_has_passed_is_heard_the_next_time() {
    // At 120 beats per minute, the loop is four seconds long.
    const LOOP: usize = 192_000;
    let mut t = Test::with_steps();
    t.key(Key::Space);
    t.listen(96_000);
    t.click_step(KICK, 4);
    // Playing it once, for the click, ends well before the loop does.
    t.listen(LOOP / 2);
    assert!(t.listen(23_000) < 0.001, "nothing until the step");
    assert!(t.listen(8_000) > 0.01, "it plays where it was added");
}

#[test]
fn escape_puts_everything_back() {
    let hits = [(KICK, 0, 60), (KICK, STEP, 60), (SNARE, 0, 60)];
    for (from, to) in [
        // Adding, clearing and loudness.
        ((KICK, 3), [80.0, 0.0]),
        ((KICK, 0), [80.0, 0.0]),
        ((KICK, 0), [0.0, -30.0]),
    ] {
        let mut t = Test::with_hits(&hits);
        t.drag_with(t.step(SNARE, 0), t.step(SNARE, 0), SHIFT);
        let (before, chosen, place) = (t.on_screen(), t.chosen(), t.described());
        let from = t.step(from.0, from.1);
        let to = [from[0] + to[0], from[1] + to[1]];
        t.down(from);
        t.move_to(to);
        // Nor does undo touch the song below a drag.
        t.key(Key::Escape);
        let after = (t.on_screen(), t.chosen(), t.described());
        assert_eq!(after, (before, chosen, place));
        t.move_to(from);
        t.let_go(from);
        assert_eq!(t.hits().len(), 3);
        assert!(t.undo());
        assert_eq!(t.hits().len(), 0, "the drag was not a step to undo");
    }
}

#[test]
fn undo_during_a_drag_ends_only_the_drag() {
    let mut t = Test::with_hits(&[(KICK, 0, 60)]);
    let (from, to) = (t.step(SNARE, 0), t.step(SNARE, 3));
    t.down(from);
    t.move_to(to);
    t.undo();
    t.let_go(to);
    assert_eq!(t.hits(), [(KICK, 0, 60)]);
}

#[test]
fn a_full_song_takes_as_many_as_fit() {
    let mut t = Test::with_steps();
    let song = t.studio.song();
    let clip = song.first_clip(t.studio.tracks.chosen).unwrap().0;
    let first = song.new_note_id().number();
    let room = song.room_in(clip) as i64;
    let mut song = song.clone();
    // These are on pitches that no row shows.
    for i in 0..room - 2 {
        let note = Note {
            pitch: 60 + (i % 60) as u8,
            start: i / 60 * 4,
            length: 1,
            velocity: 1,
        };
        let id = fq_model::NoteId::new(first + i as u64);
        song.apply(Command::AddNote(clip, id, note)).unwrap();
    }
    t.studio.replace_song(Some(song), &mut t.text);
    let drums = t.studio.song().tracks().nth(1).unwrap().0;
    t.act(ActionId::ChooseTrack(drums));
    t.drag_steps(KICK, 4, 0);
    let kicks = |t: &Test| {
        let hits = t.hits().into_iter().filter(|hit| hit.0 == KICK);
        hits.map(|hit| hit.1 / STEP).collect::<Vec<_>>()
    };
    assert_eq!(kicks(&t), [3, 4], "in the order they were passed");
    assert_eq!(t.status(), FULL);
    t.click_step(SNARE, 0);
    assert_eq!(kicks(&t), [3, 4]);
    assert_eq!(t.status(), FULL);
    t.click_step(KICK, 3);
    assert_eq!(kicks(&t), [4]);
}

#[test]
fn a_drag_past_the_edge_stops_at_the_last_step() {
    let mut t = Test::with_steps().walled();
    let from = t.step(CLOSED, 29);
    t.drag(from, [from[0] + 2_000.0, from[1] + 300.0]);
    assert_eq!(t.notes(), [29, 30, 31].map(|step| (CLOSED, step, 1)));
    let from = t.step(KICK, 2);
    t.drag(from, [0.0, 0.0]);
    let kicks = t.notes().into_iter().filter(|note| note.0 == KICK);
    assert_eq!(kicks.count(), 3);
}

#[test]
fn hits_with_no_row_are_kept_and_counted() {
    let mut t = Test::with_hits(&[(60, 0, 100)]);
    assert!(t.status().starts_with("1 note on this track has no drum"));
    t.drag_steps(KICK, 0, 3);
    t.drag_steps(KICK, 0, 3);
    assert_eq!(t.hits(), [(60, 0, 100)]);
}

#[test]
fn changing_track_during_a_drag_lets_go() {
    let mut t = Test::with_steps();
    let (from, to) = (t.step(KICK, 0), t.step(KICK, 3));
    t.down(from);
    t.move_to(to);
    t.act(ActionId::ChooseTrack(TrackId::new(0)));
    t.let_go(to);
    assert_eq!(t.notes(), []);
}

#[test]
fn each_drum_track_keeps_its_own_choice() {
    let mut t = Test::with_steps();
    let Ids {
        steps: button,
        draw,
        ..
    } = t.studio.ids;
    assert!(t.shows_steps() && t.is_visible(button));
    t.click_on(button);
    assert!(!t.shows_steps());
    t.add_with(1);
    assert!(t.shows_steps(), "a new one opens with them");
    let tracks: Vec<_> = t.studio.song().tracks().map(|(id, _)| id).collect();
    for (track, is_drums, steps) in [
        (tracks[1], true, false),
        (tracks[0], false, false),
        (tracks[2], true, true),
        (tracks[1], true, false),
    ] {
        t.act(ActionId::ChooseTrack(track));
        assert_eq!(t.shows_steps(), steps);
        // A synth has them too, but in this window they are in More.
        assert_eq!(t.is_visible(button), is_drums);
        assert!(t.is_visible(draw));
    }
    let song = t.studio.song().clone();
    t.studio.replace_song(Some(song), &mut t.text);
    t.act(ActionId::ChooseTrack(tracks[1]));
    assert!(t.shows_steps(), "until another song opens");
}

#[test]
fn draw_and_snap_wait_while_steps_show() {
    let mut t = Test::with_steps();
    let Ids {
        steps, draw, snap, ..
    } = t.studio.ids;
    let switches = |t: &mut Test| (t.studio.roll().draws(), t.studio.roll().snap());
    let before = switches(&mut t);
    let place = t.studio.tree.rect(steps);
    t.click_on(draw);
    t.click_on(snap);
    t.shortcut('b');
    assert_eq!(switches(&mut t), before);
    for action in [ActionId::Draw, ActionId::Snap] {
        assert_eq!(t.studio.refusal(action), Some("Turn steps off first."));
    }
    t.click_on(steps);
    assert_eq!(t.studio.tree.rect(steps), place, "no button moves");
    assert_eq!(switches(&mut t), before);
    t.click_on(snap);
    t.click_on(draw);
    assert_eq!(switches(&mut t), (!before.0, !before.1));
    // A synth has steps too, and starts with notes.
    t.act(ActionId::ChooseTrack(TrackId::new(0)));
    assert_eq!(t.studio.refusal(ActionId::Steps), None);
    assert!(!t.shows_steps());
}

#[test]
fn the_button_is_lit_and_find_has_it() {
    let mut t = Test::with_steps();
    for (name, on) in [("Turn steps off", true), ("Turn steps on", false)] {
        assert_eq!(t.studio.name_of(ActionId::Steps), name);
        let button = t.studio.tree.rect(t.studio.ids.steps);
        let filled = drawn(&t, Theme::Charcoal.accent());
        assert_eq!(filled.iter().any(|rect| rect.y == button.y), on);
        t.act(ActionId::Steps);
    }
}

#[test]
fn the_status_line_says_what_to_do() {
    let mut t = Test::with_steps();
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        t.resize(size);
        assert_eq!(t.status(), FIRST_HINT);
        t.click_step(KICK, 0);
        t.move_to([0.0, 0.0]);
        assert_eq!(t.status(), HINT);
        let room = t.studio.tree.rect(t.studio.ids.status).w;
        let width = t.text.layout(HINT, fq_ui::look::SMALL_TEXT, None).width();
        assert!(width <= room, "{width} in {room}");
        assert!(t.undo());
    }
}

#[test]
fn everything_fits_at_every_size() {
    let small = crate::SMALLEST_WINDOW;
    let large = (1280.0, 800.0);
    for (size, expanded) in [(small, false), (large, false), (large, true)] {
        let mut t = Test::with_steps();
        t.expand(expanded);
        t.resize(size);
        let grid = t.areas()[0];
        let rows = fq_devices::drum_kit::PLACES.map(|place| t.cell(place.pitch, 0));
        for row in rows {
            assert!((18.0..=44.0).contains(&row.h), "{row:?}");
            assert!(row.y >= grid.y - 0.01 && row.y + row.h <= grid.y + grid.h + 0.01);
        }
        assert!(rows[0].h >= 44.0_f32.min(grid.h / 6.0) - 0.01);
        assert!(rows[0].w >= 14.0);
        let last = t.cell(KICK, 31);
        assert!(last.x + last.w <= grid.x + grid.w + 0.01, "the loop fits");
        let ids = &t.studio.ids;
        for tool in [ids.steps, ids.grid, ids.draw, ids.snap] {
            assert!(t.is_visible(tool), "at {size:?}");
        }
        // The smallest window has no room for it beside the tabs, so it is in "More".
        assert_eq!(t.is_visible(ids.quantise), size != small, "at {size:?}");
        for (pitch, step) in [(KICK, 0), (CLOSED, 31)] {
            t.click_step(pitch, step);
        }
        assert_eq!(t.notes().len(), 2);
    }
}

#[test]
fn narrow_steps_start_from_the_left_at_a_width_to_click() {
    let mut t = Test::with_steps();
    t.act(ActionId::Grid(GridSize::ThirtySecond));
    t.resize(crate::SMALLEST_WINDOW);
    let (grid, cell) = (t.areas()[0], t.cell(KICK, 0));
    assert!((cell.w - 28.0).abs() < 0.01, "{}", cell.w);
    assert!((cell.x - grid.x).abs() < 0.01);
}

#[test]
fn quantise_puts_a_late_hit_on_its_step() {
    let mut t = Test::with_hits(&[(KICK, STEP + 30, 60)]);
    t.act(ActionId::Note(NoteAction::Quantise));
    assert_eq!(t.hits(), [(KICK, STEP, 60)]);
}

#[test]
fn every_step_has_a_box_and_only_lit_ones_have_colour() {
    let theme = Theme::Charcoal;
    let mut t = Test::with_hits(&[
        (KICK, 0, 60),
        (SNARE, STEP, 127),
        (SNARE, 5 * STEP + 90, 80),
    ]);
    t.move_to([0.0, 0.0]);
    let color = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let place = color.info().color;
    let boxes = |t: &Test, color| {
        let [grid, _] = t.areas();
        let inside = |rect: &Rect| rect.w > 3.0 && rect.y >= grid.y && rect.y < grid.y + grid.h;
        drawn(t, color).into_iter().filter(inside).count()
    };
    assert_eq!(boxes(&t, theme.step()), 16 * 6 - 2);
    assert_eq!(boxes(&t, theme.step_between()), 16 * 6 - 1);
    assert_eq!(boxes(&t, theme.track_note(place, 127)), 3);
    // The step under the pointer shows that it can be clicked, if it is empty.
    for (step, pointed) in [(8, 1), (0, 0)] {
        t.move_to(t.step(KICK, step));
        assert_eq!(boxes(&t, theme.faint_track_note(place)), pointed);
    }
    let point = t.step(KICK, 0);
    t.drag_with(point, point, SHIFT);
    assert_eq!(boxes(&t, theme.chosen_note()), 1);
    // Far out, only the lit ones are left.
    t.act(ActionId::Grid(GridSize::ThirtySecond));
    t.resize((280.0, 420.0));
    let empty = |t: &Test| boxes(t, theme.step()) + boxes(t, theme.step_between());
    assert!(empty(&t) > 0);
    for _ in 0..10 {
        t.act(ActionId::ZoomOut);
    }
    assert!(t.cell(KICK, 0).w / 2.0 < 6.0);
    assert_eq!(empty(&t), 0);
    assert_eq!(drawn(&t, theme.chosen_note()).len(), 1);
}

#[test]
fn another_grid_during_a_drag_lets_go() {
    let mut t = Test::with_steps();
    let (from, to) = (t.step(KICK, 4), t.step(KICK, 8));
    t.down(from);
    t.act(ActionId::Grid(GridSize::Quarter));
    t.move_to(to);
    t.let_go(to);
    assert_eq!(t.notes(), []);
}

#[test]
fn shift_and_the_arrows_choose_and_each_edit_by_keyboard_is_undone() {
    let hits = [(KICK, 0, 60), (KICK, 2 * STEP, 60), (SNARE, STEP, 60)];
    let mut t = Test::with_hits(&hits);
    t.focus(t.studio.ids.roll);
    for key in [Key::Right, Key::Right, Key::Up] {
        t.key_held(key, SHIFT);
    }
    assert_eq!(t.chosen().len(), 3);
    let before = t.hits();
    t.key(Key::Escape);
    t.key(Key::Left);
    t.key(Key::Enter);
    assert_eq!(t.hits().len(), 2);
    assert!(t.undo());
    assert_eq!(t.hits(), before);
}

#[test]
fn a_late_hit_moves_to_a_step_even_if_snap_was_off() {
    let mut t = Test::with_hits(&[(KICK, STEP + STEP / 4, 60)]);
    t.studio.roll().set_snap(false);
    t.focus(t.studio.ids.roll);
    t.key(Key::Right);
    t.shortcut('a');
    t.key(Key::Right);
    assert_eq!(t.hits()[0].1 % STEP, 0, "{:?}", t.hits());
}

#[test]
fn resting_on_the_button_says_what_steps_are() {
    let mut t = Test::with_steps();
    let about = "Shows a box for every step, to click a beat together. The hits stay the same \
                 when you turn it off.";
    for name in ["Turn steps off", "Turn steps on"] {
        t.leave();
        t.move_to(t.middle(t.studio.ids.steps));
        t.rest();
        assert_eq!(t.help(), Some(format!("{name} {about}")));
        t.act(ActionId::Steps);
    }
}

#[test]
fn every_clip_of_a_track_shows_steps_or_none_does() {
    let mut t = Test::with_steps();
    t.studio.history.end_step();
    t.add_clip(1, 4, 2, KICK);
    let clips: Vec<_> = {
        let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
        track.clips().map(|(id, _)| id).collect()
    };
    let choose = |t: &mut Test, place: usize| {
        t.studio.tracks.clip = Some(clips[place]);
        t.studio.show_song();
        t.studio.layout(t.size, &mut t.text);
    };
    // Both have been seen with steps.
    choose(&mut t, 1);
    choose(&mut t, 0);
    let high = t.cell(KICK, 0).h;
    t.act(ActionId::Steps);
    let low = t.cell(KICK, 0).h;
    assert!(low <= high);
    choose(&mut t, 1);
    assert!(!t.shows_steps());
    assert_eq!(t.cell(KICK, 0).h, low);
    t.act(ActionId::Steps);
    choose(&mut t, 0);
    assert!(t.shows_steps());
    assert_eq!(t.cell(KICK, 0).h, high);
}

#[test]
fn hits_out_of_sight_stay_while_steps_change() {
    let hidden = (KICK, 16 * STEP, 90);
    let mut t = Test::with_hits(&[(KICK, 0, 60), hidden, (KICK, 20 * STEP, 70)]);
    let clip = t.studio.tracks.clip.unwrap();
    let track = t.studio.tracks.chosen;
    let times = fq_model::ClipTimes::new(0, fq_time::bar_start(1));
    t.studio.apply(Command::ChangeClip(clip, track, times));
    t.studio.history.end_step();
    t.studio.layout(t.size, &mut t.text);
    let after = |t: &Test| {
        let hits = t
            .hits()
            .into_iter()
            .filter(|(_, start, _)| *start >= 16 * STEP);
        hits.collect::<Vec<_>>()
    };
    let kept = after(&t);
    assert_eq!(kept.len(), 2);
    // Adds one to every step up to the end, makes the last louder, then clears them all.
    t.drag_steps(KICK, 1, 15);
    assert_eq!(t.hits().len(), 16 + 2);
    assert_eq!(after(&t), kept);
    let last = t.step(KICK, 15);
    t.drag(last, [last[0], last[1] - 20.0]);
    assert_eq!(after(&t), kept);
    t.drag_steps(KICK, 15, 0);
    assert_eq!(t.hits(), kept);
}

#[test]
fn undo_goes_back_to_the_clip_whose_steps_change() {
    let mut t = Test::with_steps();
    t.studio.history.end_step();
    t.add_clip(1, 4, 2, SNARE);
    let first = t.studio.tracks.clip;
    t.click_step(KICK, 4);
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let second = track
        .clips()
        .map(|(id, _)| id)
        .find(|id| Some(*id) != first);
    t.studio.tracks.clip = second;
    t.studio.show_song();
    assert!(t.undo());
    assert_eq!(t.studio.tracks.clip, first);
    assert!(t.shows_steps());
    // From a track without steps too.
    t.redo();
    t.click_clip(0);
    let button = t.studio.ids.steps;
    assert!(!t.shows_steps() && !t.is_visible(button));
    assert!(t.undo());
    assert_eq!(t.studio.tracks.clip, first);
    assert!(t.shows_steps() && t.is_visible(button));
}
