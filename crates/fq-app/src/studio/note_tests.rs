//! Editing notes with the pointer and the keyboard, on every grid.

use fq_model::{Clip, ClipId, ClipTimes, Note, NoteId, Timing, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, grid::GridSize};
use fq_ui::tree::Modifiers;

use super::{
    actions::{TIMINGS, note_actions, timing_items},
    file_tests::Folder,
    tests::{Test, drawn},
    *,
};
use crate::piano_roll::{FULL, NONE_CAN_MOVE, ON_GRID};
use crate::touch::Touch;

const LOOP: i64 = 32 * STEP;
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
const OPTION: Modifiers = Modifiers { word: true, ..NONE };
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const OPTION_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..OPTION
};

impl Test {
    /// A song with these notes, given as pitch, start and end in ticks.
    pub fn with_notes(notes: &[(u8, i64, i64)]) -> Self {
        let mut t = Self::new();
        let mut song = Song::default();
        for &(pitch, start, end) in notes {
            let note = Note {
                pitch,
                start,
                length: end - start,
                velocity: 80,
            };
            let command = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
            song.apply(command).unwrap();
        }
        t.studio.replace_song(Some(song), &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t
    }

    /// Every note as pitch, start and end in ticks, from left to right.
    pub(super) fn ticks(&self) -> Vec<(u8, i64, i64)> {
        sorted(self.studio.song().notes().map(|(_, note)| note))
    }

    /// The same for what the roll draws, which can be the result of a drag.
    pub fn on_screen(&self) -> Vec<(u8, i64, i64)> {
        sorted(self.roll().result())
    }

    fn roll(&self) -> &PianoRoll {
        self.studio.tree.get(self.studio.ids.roll).unwrap()
    }

    /// The middle of a row, at a tick.
    pub(super) fn at(&self, pitch: u8, tick: i64) -> [f32; 2] {
        let cell = self.cell(pitch, 0);
        let x = cell.x + tick as f32 / STEP as f32 * cell.w;
        [x, cell.y + cell.h / 2.0]
    }

    pub(super) fn to(&mut self, point: [f32; 2]) -> bool {
        self.send(Event::PointerMove { point })
    }

    pub(super) fn down_with(&mut self, point: [f32; 2], modifiers: Modifiers) {
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers,
        });
    }

    pub fn drag_with(&mut self, from: [f32; 2], to: [f32; 2], modifiers: Modifiers) {
        self.down_with(from, modifiers);
        self.to(to);
        self.up(to);
    }

    /// The chosen notes, as [`Self::ticks`].
    pub fn chosen(&self) -> Vec<(u8, i64, i64)> {
        sorted(self.roll().chosen())
    }

    /// What can be chosen from "More" now.
    pub fn usable(&self) -> Vec<NoteAction> {
        let menu = self
            .studio
            .tree
            .get::<MenuButton>(self.studio.ids.note_menu);
        let tools = [self.studio.ids.quantise, self.studio.ids.reshape];
        let folded = tools.map(|tool| !self.is_visible(tool));
        let expected = note_items(
            folded,
            [
                self.roll().marks_crowded(),
                self.roll().pitches_from_keys(),
                self.roll().shows_others(),
            ],
            (self.roll().places_chords(), self.roll().chord_shape().2),
            |action| self.roll().can(action),
            &Shortcuts::default(),
        );
        let (notes, rest) = menu.unwrap().items().split_at(expected.len());
        assert_eq!(notes, expected);
        // A small window has Steps and the rows here too, before the four for Timing and
        // the four for a MIDI keyboard's touch and four for its knobs and buttons.
        let always = 4 + Touch::ALL.len() + 4;
        assert!([always, always + 5].contains(&rest.len()), "{rest:?}");
        let mut actions = note_actions(folded);
        actions.retain(|action| self.roll().can(*action));
        actions
    }

    /// Chooses from "More" with the keyboard, which passes over what is faint.
    pub fn choose_action(&mut self, action: NoteAction) {
        let index = self.usable().iter().position(|other| *other == action);
        self.click_on(self.studio.ids.note_menu);
        self.key(Key::Home);
        (0..index.unwrap()).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    /// The grid and the bars for loudness.
    pub fn areas(&self) -> [Rect; 2] {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        self.roll().areas(roll)
    }

    /// Shows the bars.
    pub fn expanded(mut self) -> Self {
        self.click_on(self.studio.ids.expand);
        assert_eq!(self.areas()[1].h, 72.0);
        self
    }

    /// The bars from left to right.
    fn bars(&self) -> Vec<Rect> {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        self.roll().bars(roll)
    }

    /// A point on a note's bar, or above it, at the height of a velocity.
    pub fn on_bar(&self, index: usize, velocity: u8) -> [f32; 2] {
        let [_, area] = self.areas();
        let height = f32::from(velocity) / 127.0 * 66.0;
        [self.bars()[index].x + 2.5, area.y + area.h - height]
    }

    /// How loud each note is, from left to right and then upwards.
    pub fn velocities(&self) -> Vec<u8> {
        let mut notes: Vec<_> = self.studio.song().notes().map(|(_, note)| note).collect();
        notes.sort_by_key(|note| (note.start, note.pitch));
        notes.iter().map(|note| note.velocity).collect()
    }

    pub(super) fn up(&mut self, point: [f32; 2]) {
        self.send(Event::PointerUp { point });
    }

    fn hold(&mut self, modifiers: Modifiers) {
        self.send(Event::ModifiersChanged(modifiers));
    }

    pub fn right_click(&mut self, point: [f32; 2]) {
        self.send(Event::SecondaryDown {
            point,
            modifiers: NONE,
        });
    }

    pub fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }

    /// Chooses from the menu, as the pointer or keyboard would.
    fn choose_grid(&mut self, size: GridSize) {
        let index = GridSize::ALL.iter().position(|other| *other == size);
        let index = index.unwrap();
        let menu = self.studio.tree.get::<MenuButton>(self.studio.ids.grid);
        let lists: Vec<_> = menu.unwrap().items().iter().map(MenuItem::list).collect();
        // Each list is one row until it is opened.
        let starts = |at: usize| at == 0 || lists[at].is_none() || lists[at - 1] != lists[at];
        let row = (0..index).filter(|at| starts(*at)).count();
        let first = lists.iter().position(|list| *list == lists[index]);
        let first = first.unwrap();
        self.click_on(self.studio.ids.grid);
        self.key(Key::Home);
        if lists[index].is_none() {
            (0..row).for_each(|_| self.key(Key::Down));
        } else {
            let row = (0..first).filter(|at| starts(*at)).count();
            (0..row).for_each(|_| self.key(Key::Down));
            self.key(Key::Right);
            self.key(Key::Home);
            // The first row goes back.
            (0..=index - first).for_each(|_| self.key(Key::Down));
        }
        self.key(Key::Enter);
        // The grid gets the keyboard back.
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut *self.studio.clipboard,
        };
        self.studio.tree.focus(self.studio.ids.roll, &mut services);
    }

    /// The areas of the outlines and of notes that a drop would change.
    fn faint(&self) -> Vec<Rect> {
        drawn(self, Theme::Charcoal.faint_track_note(0))
    }

    /// Checks that there was one step to undo, which gives back these notes.
    fn undoes_to(&mut self, before: &[(u8, i64, i64)]) {
        let after = self.ticks();
        assert!(self.undo());
        assert_eq!(self.ticks(), before);
        self.redo();
        assert_eq!(self.ticks(), after);
        self.undo();
        assert!(!self.undo(), "it was one step");
    }
}

fn sorted(notes: impl IntoIterator<Item = Note>) -> Vec<(u8, i64, i64)> {
    let mut notes: Vec<_> = notes
        .into_iter()
        .map(|note| (note.pitch, note.start, note.end()))
        .collect();
    notes.sort_by_key(|(pitch, start, _)| (*start, *pitch));
    notes
}

// The pointer.

#[test]
fn a_click_adds_a_note_as_long_as_the_last_one() {
    let mut t = Test::new();
    t.drag(t.at(60, 4 * STEP + 100), t.at(60, 7 * STEP - 100));
    assert_eq!(t.ticks(), [(60, 4 * STEP, 7 * STEP)]);
    t.click(62, 10);
    assert_eq!(t.ticks()[1], (62, 10 * STEP, 13 * STEP));
    // Choosing another note counts, and so does choosing a grid size.
    let mut t = Test::with_notes(&[(60, 0, 5 * STEP)]);
    t.click(60, 2);
    t.click(64, 8);
    assert_eq!(t.ticks()[1], (64, 8 * STEP, 13 * STEP));
    t.choose_grid(GridSize::Eighth);
    t.click(65, 9);
    assert!(t.ticks().contains(&(65, 8 * STEP, 10 * STEP)));
}

#[test]
fn a_new_note_is_as_loud_as_the_last_one() {
    let loudness = |t: &Test| {
        let last = t.studio.song().notes().last();
        last.map(|(_, note)| note.velocity)
    };
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    t.click(64, 4);
    assert_eq!(loudness(&t), Some(100));
    t.click(60, 0);
    t.click(64, 8);
    assert_eq!(loudness(&t), Some(80));
}

#[test]
fn a_new_note_is_cut_at_the_next_one_or_the_end() {
    let mut t = Test::with_notes(&[(60, 0, 8 * STEP), (62, 6 * STEP, 7 * STEP)]).walled();
    t.click(60, 2);
    t.click(62, 3);
    t.click(64, 30);
    let notes = t.ticks();
    assert!(notes.contains(&(62, 3 * STEP, 6 * STEP)));
    assert!(notes.contains(&(64, 30 * STEP, LOOP)));
}

#[test]
fn drawing_sets_the_length_and_is_heard_at_the_press() {
    let mut t = Test::new();
    t.down(t.at(60, 4 * STEP + 100));
    assert!(t.listen(4_800) > 0.05, "it plays before the button is up");
    assert_eq!(t.ticks(), [], "nothing has changed yet");
    for (tick, end) in [(9, 10), (20, 21), (6, 7)] {
        t.to(t.at(60, tick * STEP + 100));
        assert_eq!(t.on_screen(), [(60, 4 * STEP, end * STEP)]);
    }
    // Back to the left it stays one step long.
    t.to(t.at(60, 100));
    assert_eq!(t.on_screen(), [(60, 4 * STEP, 5 * STEP)]);
    let point = t.at(62, 8 * STEP + 100);
    t.to(point);
    t.up(point);
    assert_eq!(t.ticks(), [(60, 4 * STEP, 9 * STEP)]);
    t.undoes_to(&[]);
}

#[test]
fn a_dragged_note_wins_over_what_it_lands_on() {
    let before = [
        (60, 0, 4 * STEP),
        (60, 4 * STEP, 5 * STEP),
        (60, 10 * STEP, 14 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, 12 * STEP));
    let point = t.at(60, 4 * STEP);
    t.to(point);
    let after = [(60, 0, 2 * STEP), (60, 2 * STEP, 6 * STEP)];
    assert_eq!(t.on_screen(), after);
    assert_eq!(t.ticks(), before, "nothing has changed yet");
    assert_eq!(t.faint().len(), 2, "both that will change are faint");
    // Moving on gives them back.
    t.to(t.at(62, 4 * STEP));
    assert_eq!(t.on_screen().len(), 3);
    assert_eq!(t.faint().len(), 0);
    t.to(point);
    t.up(point);
    assert_eq!(t.ticks(), after);
    t.undoes_to(&before);
}

#[test]
fn either_edge_can_be_dragged() {
    let before = [(60, 8 * STEP, 16 * STEP)];
    let mut t = Test::with_notes(&before).walled();
    let drag = |t: &mut Test, from: i64, inside: f32, to: i64| {
        let [x, y] = t.at(60, from);
        t.drag([x + inside, y], t.at(60, to));
        t.ticks()[0]
    };
    let start = drag(&mut t, 8 * STEP, 5.0, 4 * STEP);
    assert_eq!(start, (60, 4 * STEP, 16 * STEP));
    t.undoes_to(&before);
    let end = drag(&mut t, 16 * STEP, -5.0, 20 * STEP);
    assert_eq!(end, (60, 8 * STEP, 20 * STEP));
    t.undoes_to(&before);
    // Each leaves at least one step.
    let start = drag(&mut t, 8 * STEP, 5.0, 30 * STEP);
    assert_eq!(start, (60, 15 * STEP, 16 * STEP));
    t.undo();
    let end = drag(&mut t, 16 * STEP, -5.0, 0);
    assert_eq!(end, (60, 8 * STEP, 9 * STEP));
    t.undo();
    // They stop at the ends of the loop.
    assert_eq!(drag(&mut t, 8 * STEP, 5.0, -9 * STEP).1, 0);
    assert_eq!(drag(&mut t, 16 * STEP, -5.0, 60 * STEP).2, LOOP);
}

#[test]
fn shrinking_a_note_that_is_under_a_step_leaves_it() {
    let before = [(60, 10 * STEP, 10 * STEP + STEP / 2)];
    let mut t = Test::with_notes(&before);
    let ([start, y], [end, _]) = (t.at(60, before[0].1), t.at(60, before[0].2));
    t.drag([start + 1.0, y], [start + 7.0, y]);
    t.drag([end - 1.0, y], [end - 7.0, y]);
    assert_eq!(t.ticks(), before);
    // It can still grow.
    t.drag([end - 1.0, y], [end + 5.0, y]);
    assert_eq!(t.ticks(), [(60, 10 * STEP, 11 * STEP)]);
}

#[test]
fn edges_stop_at_the_notes_beside_them() {
    let before = [
        (60, 0, 3 * STEP + 7),
        (60, 8 * STEP, 16 * STEP),
        (60, 20 * STEP + 9, 24 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    let [x, y] = t.at(60, 8 * STEP);
    t.drag([x + 5.0, y], t.at(60, 0));
    let [x, y] = t.at(60, 16 * STEP);
    t.drag([x - 5.0, y], t.at(60, LOOP - 1));
    let middle = (60, 3 * STEP + 7, 20 * STEP + 9);
    assert_eq!(t.ticks(), [before[0], middle, before[2]]);
}

#[test]
fn the_menu_of_a_note_removes_it() {
    let before = [(60, 4 * STEP, 8 * STEP), (62, 4 * STEP, 8 * STEP)];
    let mut t = Test::with_notes(&before);
    t.right_click(t.at(60, 4 * STEP + 10));
    assert_eq!(t.ticks(), before);
    t.choose_context("Delete");
    assert_eq!(t.ticks(), before[1..]);
    // Not beside a note, where its edge could still be held, or off the grid.
    let [x, y] = t.at(62, 8 * STEP);
    t.right_click([x + 1.0, y]);
    t.right_click(t.at(64, STEP));
    t.right_click([2.0, y]);
    assert_eq!(t.ticks(), before[1..]);
    t.undoes_to(&before);
    // Nor through the names, when a note has scrolled behind them.
    let point = [t.cell(60, 0).x, t.cell(60, 0).y];
    let amount = [4.0, 1.0];
    t.send(Event::Zoom { point, amount });
    let delta = [t.cell(60, 0).w * 5.0, 0.0];
    t.send(Event::Scroll { point, delta });
    t.right_click([
        t.studio.tree.rect(t.studio.ids.roll).x + 40.0,
        t.at(60, 0)[1],
    ]);
    assert_eq!(t.ticks(), before);
}

#[test]
fn a_right_click_during_a_drag_does_nothing() {
    let before = [(60, 4 * STEP, 8 * STEP), (62, 4 * STEP, 8 * STEP)];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, 6 * STEP));
    let point = t.at(60, 10 * STEP);
    t.to(point);
    t.right_click(t.at(62, 6 * STEP));
    t.up(point);
    assert_eq!(t.ticks(), [before[1], (60, 8 * STEP, 12 * STEP)]);
}

#[test]
fn command_ignores_the_grid_and_can_change_midway() {
    let before = [(60, 4 * STEP, 8 * STEP)];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, 6 * STEP));
    let point = t.at(60, 8 * STEP + STEP / 4);
    t.to(point);
    assert_eq!(t.on_screen(), [(60, 6 * STEP, 10 * STEP)]);
    let near = |t: &Test| {
        let [(_, start, end)] = t.on_screen()[..] else {
            panic!()
        };
        assert_eq!(end - start, 4 * STEP);
        (start - 6 * STEP - STEP / 4).abs() < 100
    };
    // The pointer stays still.
    t.hold(COMMAND);
    assert!(near(&t));
    t.hold(NONE);
    assert_eq!(t.on_screen(), [(60, 6 * STEP, 10 * STEP)]);
    t.hold(COMMAND);
    t.up(point);
    assert!(near(&t));
    t.undoes_to(&before);
    // The keys that are held when it starts count too, for one drag.
    let [x, y] = t.at(60, 8 * STEP);
    t.send(Event::PointerDown {
        point: [x - 5.0, y],
        clicks: 1,
        modifiers: COMMAND,
    });
    let point = t.at(60, 2 * STEP);
    t.to(point);
    t.up(point);
    assert_eq!(t.ticks(), [(60, 4 * STEP, 4 * STEP + 2_520)], "1/128");
    t.undo();
    t.drag(t.at(60, 6 * STEP), t.at(60, 8 * STEP + STEP / 4));
    assert_eq!(t.ticks(), [(60, 6 * STEP, 10 * STEP)]);
}

#[test]
fn without_snap_everything_goes_where_the_pointer_is() {
    let mut t = Test::new();
    let near = |tick: i64, wanted: i64| (tick - wanted).abs() < 100;
    t.click_on(t.studio.ids.snap);
    let (from, to) = (4 * STEP + 5_000, 7 * STEP + 9_000);
    t.drag(t.at(60, from), t.at(60, to));
    let (_, start, end) = t.ticks()[0];
    assert!(near(start, from) && near(end, to));
    t.click(62, 8);
    let (_, start, _) = t.ticks()[1];
    assert!(near(start, 8 * STEP + STEP / 2));
    t.click_on(t.studio.ids.snap);
    t.click(64, 12);
    assert_eq!(t.ticks()[2].1, 12 * STEP);
}

#[test]
fn escape_puts_everything_back() {
    let before = [(60, 4 * STEP, 8 * STEP), (60, 12 * STEP, 13 * STEP)];
    let mut t = Test::with_notes(&before);
    let empty = t.at(64, 20 * STEP);
    let edge = t.at(60, 4 * STEP);
    for from in [t.at(60, 6 * STEP), [edge[0] + 2.0, edge[1]], empty] {
        t.studio.set_expanded(true);
        t.studio.layout(t.size, &mut t.text);
        t.down(from);
        t.to(t.at(62, 14 * STEP));
        t.key(Key::Escape);
        assert_eq!(t.on_screen(), before);
        assert!(t.studio.shell().is_expanded(), "escape did one thing");
        // The button is still down.
        let point = t.at(61, 25 * STEP);
        t.to(point);
        assert_eq!(t.on_screen(), before);
        assert_eq!(t.faint(), [], "no outline either");
        t.up(point);
        assert_eq!(t.ticks(), before);
        assert!(!t.undo(), "there is nothing to undo");
        assert_eq!(t.described(), "C4, bar 1, step 1, empty");
    }
    // The next note is not affected by what was cancelled.
    t.click(65, 4);
    assert_eq!(t.ticks()[1], (65, 4 * STEP, 5 * STEP));
}

#[test]
fn a_cancelled_press_changes_nothing() {
    let before = [(60, 4 * STEP, 8 * STEP)];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, 6 * STEP));
    t.to(t.at(62, 14 * STEP));
    t.send(Event::PointerCancel);
    t.down(t.at(64, 6 * STEP));
    t.send(Event::PointerCancel);
    assert_eq!(t.ticks(), before);
    assert_eq!(t.on_screen(), before);
    assert!(!t.undo());
}

#[test]
fn a_drag_that_ends_where_it_began_changes_nothing() {
    // One on the grid and one that was played.
    let before = [(60, 4 * STEP, 8 * STEP), (62, 9_000, 3 * STEP + 333)];
    let mut t = Test::with_notes(&before);
    let before = t.ticks();
    for (pitch, start, end) in before.clone() {
        let ([left, y], [right, _]) = (t.at(pitch, start), t.at(pitch, end));
        for x in [left + 2.0, (left + right) / 2.0, right - 2.0] {
            t.down([x, y]);
            t.to([x + 70.0, y]);
            t.to([x + 1.0, y]);
            t.up([x + 1.0, y]);
            assert_eq!(t.ticks(), before);
            assert!(!t.undo());
        }
    }
}

#[test]
fn without_the_grid_a_note_can_come_back_by_a_little() {
    let mut t = Test::with_notes(&[(60, 4 * STEP, 8 * STEP)]);
    let [x, y] = t.at(60, 6 * STEP);
    t.down([x, y]);
    t.hold(COMMAND);
    t.to([x + 2.0, y]);
    assert_eq!(t.on_screen(), t.ticks(), "not far enough yet");
    t.to([x + 50.0, y]);
    t.to([x + 2.0, y]);
    let by = (2.0 / t.cell(60, 0).w * STEP as f32) as i64;
    assert!((t.on_screen()[0].1 - 4 * STEP - by).abs() < 100);
}

#[test]
fn a_drag_ends_if_the_notes_change_beneath_it() {
    let before = [(60, 4 * STEP, 8 * STEP), (62, 0, STEP)];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, 6 * STEP));
    let point = t.at(62, 2 * STEP);
    t.to(point);
    let id = t.studio.song().notes().nth(1).unwrap().0;
    t.studio.apply(Command::RemoveNote(id));
    t.up(point);
    assert_eq!(t.ticks(), before[..1]);
}

// Notes that are off the grid.

#[test]
fn a_played_note_keeps_its_timing_until_it_moves_sideways() {
    let (start, end) = (4 * STEP + 1_234, 7 * STEP + 777);
    let before = [(60, start, end)];
    let mut t = Test::with_notes(&before);
    let [x, y] = t.at(60, 6 * STEP);
    let row = t.cell(60, 0).h;
    t.drag([x, y], [x + 3.0, y - 2.0 * row]);
    assert_eq!(t.ticks(), [(62, start, end)]);
    t.undoes_to(&before);
    // A little further, and it lands on the grid with the same length.
    t.drag([x, y], [x + 5.0, y]);
    assert_eq!(t.ticks(), [(60, 4 * STEP, 4 * STEP + end - start)]);
    t.undoes_to(&before);
    // An edge lands on a line, and the other stays.
    let [x, y] = t.at(60, end);
    t.drag([x - 3.0, y], [x, y]);
    assert_eq!(t.ticks(), before, "less than 4 points");
    t.drag([x - 3.0, y], t.at(60, 10 * STEP));
    assert_eq!(t.ticks(), [(60, start, 10 * STEP)]);
    t.undo();
    let [x, y] = t.at(60, start);
    t.drag([x + 3.0, y], t.at(60, 2 * STEP));
    assert_eq!(t.ticks(), [(60, 2 * STEP, end)]);
}

#[test]
fn a_note_that_does_not_fit_the_last_line_stays_on_the_grid() {
    let mut t = Test::with_notes(&[(60, 0, 3 * STEP + 100)]).walled();
    t.drag(t.at(60, STEP), t.at(60, LOOP + 5 * STEP));
    assert_eq!(t.ticks(), [(60, 28 * STEP, 31 * STEP + 100)]);
}

#[test]
fn a_new_note_starts_after_one_that_ends_in_its_step() {
    let short = (60, 4 * STEP, 4 * STEP + STEP / 3);
    let mut t = Test::with_notes(&[short]);
    let point = t.at(60, 5 * STEP - 1_000);
    t.drag(point, point);
    assert_eq!(t.ticks(), [short, (60, short.2, short.2 + STEP)]);
}

// Every size.

#[test]
fn notes_line_up_with_every_grid() {
    // Dotted lines are not evenly spaced, so they have a test of their own.
    for size in GridSize::ALL.into_iter().filter(|size| !is_dotted(*size)) {
        let mut t = Test::new();
        t.choose_grid(size);
        let grid = size.ticks();
        // Near enough to see, and far enough to have room.
        let point = t.at(60, 0);
        if size == GridSize::Bar {
            t.click(60, 20);
            assert_eq!(t.ticks(), [(60, grid, 2 * grid)]);
            continue;
        }
        t.drag(t.at(60, grid + 500), t.at(60, 3 * grid - 500));
        assert_eq!(t.ticks(), [(60, grid, 3 * grid)], "{}", size.name());
        t.drag(t.at(60, 2 * grid), t.at(62, grid));
        assert_eq!(t.ticks(), [(62, 0, 2 * grid)], "{}", size.name());
        let [x, y] = t.at(62, 2 * grid);
        t.drag([x - 1.0, y], [t.at(62, 3 * grid)[0] - 1.0, y]);
        assert_eq!(t.ticks(), [(62, 0, 3 * grid)], "{}", size.name());
        t.drag([point[0] + 1.0, y], [t.at(62, grid)[0] + 1.0, y]);
        assert_eq!(t.ticks(), [(62, grid, 3 * grid)], "{}", size.name());
        // The keyboard uses the same lines.
        t.key(Key::Home);
        t.key(Key::Right);
        t.key(Key::Up);
        t.key(Key::Enter);
        assert!(t.ticks().iter().all(|(_, start, _)| *start == grid));
        assert_eq!(t.ticks().len(), 2);
    }
}

fn is_dotted(size: GridSize) -> bool {
    matches!(
        size,
        GridSize::QuarterDotted | GridSize::EighthDotted | GridSize::SixteenthDotted
    )
}

#[test]
fn notes_line_up_with_dotted_grids_on_both_sides_of_a_bar() {
    for size in GridSize::ALL.into_iter().filter(|size| is_dotted(*size)) {
        let mut t = Test::new();
        t.choose_grid(size);
        // The last whole line of the first bar, and the first two of the second.
        let bar = size.index(16 * STEP);
        let [last, first, second] = [bar - 1, bar, bar + 1].map(|line| size.line(line));
        assert_eq!(first, 16 * STEP, "{}", size.name());
        t.drag(t.at(60, last + 500), t.at(60, second - 500));
        assert_eq!(t.ticks(), [(60, last, second)], "{}", size.name());
        // The keyboard walks the same lines.
        t.key(Key::Home);
        (0..bar).for_each(|_| t.key(Key::Right));
        t.key(Key::Up);
        t.key(Key::Enter);
        assert!(t.ticks().iter().any(|(_, start, _)| *start == first));
    }
}

#[test]
fn a_double_click_on_a_short_dotted_step_adds_a_note_that_long() {
    let mut t = Test::new();
    t.choose_grid(GridSize::QuarterDotted);
    let end = 32 * STEP;
    t.double_click_at(t.at(60, end - 3 * STEP));
    assert_eq!(t.ticks()[0].2, end);
    let (_, track) = t.studio.song().tracks().next().unwrap();
    assert_eq!(track.clips().next().unwrap().1.times().length, end);
}

#[test]
fn the_arrow_keys_stop_on_the_bar_line_of_a_dotted_grid() {
    for size in GridSize::ALL.into_iter().filter(|size| is_dotted(*size)) {
        let mut t = Test::new();
        t.choose_grid(size);
        let bar = size.index(16 * STEP);
        let [last, first] = [bar - 1, bar].map(|line| size.line(line));
        t.drag(t.at(60, last + 100), t.at(60, first - 100));
        t.shortcut('a');
        t.key(Key::Right);
        assert_eq!(t.ticks()[0].1, first, "{}", size.name());
        t.key(Key::Left);
        assert_eq!(t.ticks()[0].1, last, "{}", size.name());
    }
}

#[test]
fn the_lines_follow_the_grid() {
    let mut t = Test::new();
    let lines = |t: &Test| {
        let colors = [
            Theme::Charcoal.step_line(),
            Theme::Charcoal.beat_line(),
            Theme::Charcoal.bar_line(),
        ];
        let left = t.cell(60, 0).x;
        let lines = colors.iter().flat_map(|color| drawn(t, *color));
        let top = t.grid().y;
        let lines = lines.filter(|line| line.w <= 1.0 && line.h > 100.0 && line.y >= top);
        let places = lines.map(|line| (line.x + 0.5 - left) as f64);
        places.filter(|x| *x > 1.0).fold(f64::INFINITY, f64::min)
    };
    let bar = f64::from(t.cell(60, 0).w) * 16.0;
    for size in GridSize::ALL {
        t.choose_grid(size);
        let mut expected = bar * size.ticks() as f64 / (16 * STEP) as f64;
        // Lines this close are left out, and only the beats are drawn.
        if expected < 6.0 {
            expected = bar / 4.0;
        }
        assert!((lines(&t) - expected).abs() < 0.1, "{}", size.name());
    }
}

#[test]
fn a_note_9_points_wide_can_be_moved_and_stretched() {
    let width = Test::new().cell(60, 0).w;
    let ticks = (9.0 / width * STEP as f32) as i64;
    let start = 8 * STEP;
    let mut t = Test::with_notes(&[(60, start, start + ticks)]);
    let [x, y] = t.at(60, start);
    let moves = [
        (4.5, start + 2 * STEP, start + 2 * STEP + ticks),
        (1.0, 0, start + ticks),
        (-2.5, 0, start + ticks),
        (8.0, start, start + 10 * STEP),
        (11.5, start, start + 10 * STEP),
    ];
    for (at, new_start, new_end) in moves {
        let to = match at {
            4.5 => x + 4.5 + 2.0 * width,
            at if at < 4.5 => x - 8.0 * width,
            _ => x + 10.0 * width,
        };
        t.drag([x + at, y], [to, y]);
        assert_eq!(t.ticks(), [(60, new_start, new_end)], "held at {at}");
        t.undo();
    }
    // Further out is empty.
    t.drag([x + 12.5, y], [x + 12.5, y]);
    assert_eq!(t.ticks().len(), 2);
}

#[test]
fn inside_a_note_wins_over_the_edge_of_another() {
    let width = Test::new().cell(60, 0).w;
    // Both are about 6 points wide, side by side.
    let ticks = (6.0 / width * STEP as f32) as i64;
    let before = [
        (60, STEP, STEP + ticks),
        (60, STEP + ticks, STEP + 2 * ticks),
    ];
    let mut t = Test::with_notes(&before);
    let [x, y] = t.at(60, STEP + ticks);
    t.drag([x + 1.0, y], [x + 1.0 + 0.6 * width, y]);
    assert_eq!(t.ticks()[0], before[0], "the second one's start was held");
}

// Seeing and hearing.

#[test]
fn an_outline_shows_what_a_click_would_add() {
    let mut t = Test::with_notes(&[(60, 4 * STEP, 8 * STEP)]);
    t.click(60, 5);
    assert!(t.to(t.at(64, 9 * STEP + 100)), "it is drawn");
    let [outline] = t.faint()[..] else {
        panic!("there is one outline")
    };
    let cell = t.cell(64, 9);
    assert!((outline.x - cell.x).abs() < 2.0 && (outline.w - 4.0 * cell.w).abs() < 4.0);
    assert!(outline.y >= cell.y && outline.y + outline.h <= cell.y + cell.h);
    // Within the same step nothing changes, so nothing is drawn.
    assert!(!t.to(t.at(64, 10 * STEP - 1_000)));
    assert!(t.to(t.at(64, 10 * STEP + 100)));
    // Not over a note, on an edge beside it, off the grid or while pressing.
    let [x, y] = t.at(60, 6 * STEP);
    assert!(t.to([x, y]));
    assert_eq!(t.faint(), []);
    assert!(!t.to([x + 1.0, y]));
    let empty = t.at(64, 9 * STEP);
    t.to([2.0, empty[1]]);
    assert_eq!(t.faint(), []);
    t.to(empty);
    assert_eq!(t.faint().len(), 1);
    t.to([empty[0], 20.0]);
    assert_eq!(t.faint(), [], "over the top bar");
    t.to(empty);
    t.send(Event::PointerLeave);
    assert_eq!(t.faint(), []);
    t.to(empty);
    t.down(empty);
    assert_eq!(t.faint(), []);
    assert_eq!(drawn(&t, Theme::Charcoal.chosen_note_at(80)).len(), 1);
    t.up(empty);
}

#[test]
fn each_new_pitch_is_heard_once_while_dragging() {
    let mut t = Test::with_notes(&[(60, 4 * STEP, 8 * STEP)]);
    t.down(t.at(60, 6 * STEP));
    // The note is heard for as long as it is held.
    assert!(t.listen(4_800) > 0.05);
    let up = t.at(64, 6 * STEP);
    t.to(up);
    assert!(t.listen(4_800) > 0.05);
    t.listen(20_000);
    t.to([up[0] + 60.0, up[1]]);
    t.up([up[0] + 60.0, up[1]]);
    // It fades, and is not played again.
    t.listen(20_000);
    assert_eq!(t.listen(4_800), 0.0, "letting go does not play it again");
}

// The arrow keys.

const TICK: i64 = STEP / 8;
const COMMAND_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..COMMAND
};

#[test]
fn arrows_move_the_chosen_note_and_not_one_they_pass() {
    let before = [(60, 4 * STEP, 6 * STEP)];
    let mut t = Test::with_notes(&before);
    t.click(60, 4);
    t.key(Key::Right);
    assert_eq!(t.ticks(), [(60, 5 * STEP, 7 * STEP)]);
    t.undoes_to(&before);
    // With nothing chosen, they only move the keyboard's place.
    t.key(Key::Escape);
    t.key(Key::Home);
    (0..8).for_each(|_| t.key(Key::Right));
    assert_eq!(t.ticks(), before);
    assert_eq!(t.chosen(), []);
}

#[test]
fn each_key_edits_the_chosen_note_in_one_undo_step() {
    let before = [(60, 4 * STEP, 6 * STEP)];
    let (start, end) = (4 * STEP, 6 * STEP);
    for (key, held, after) in [
        (Key::Left, NONE, (60, start - STEP, end - STEP)),
        (Key::Right, NONE, (60, start + STEP, end + STEP)),
        (Key::Up, NONE, (61, start, end)),
        (Key::Down, NONE, (59, start, end)),
        (Key::Up, SHIFT, (72, start, end)),
        (Key::Down, SHIFT, (48, start, end)),
        (Key::PageUp, NONE, (72, start, end)),
        (Key::PageDown, NONE, (48, start, end)),
        (Key::Left, SHIFT, (60, start, end - STEP)),
        (Key::Right, SHIFT, (60, start, end + STEP)),
        (Key::Left, COMMAND, (60, start - TICK, end - TICK)),
        (Key::Right, COMMAND, (60, start + TICK, end + TICK)),
        (Key::Left, COMMAND_SHIFT, (60, start, end - TICK)),
        (Key::Right, COMMAND_SHIFT, (60, start, end + TICK)),
    ] {
        let mut t = Test::with_notes(&before);
        t.click(60, 4);
        t.key_with(key, held);
        assert_eq!(t.ticks(), [after], "{key:?} {held:?}");
        t.undoes_to(&before);
    }
}

#[test]
fn command_moves_go_off_the_grid_and_a_note_never_gets_shorter_than_1_128() {
    let before = [(60, 4 * STEP, 5 * STEP)];
    let mut t = Test::with_notes(&before);
    t.click(60, 4);
    (0..20).for_each(|_| t.key_with(Key::Left, COMMAND_SHIFT));
    assert_eq!(t.ticks(), [(60, 4 * STEP, 4 * STEP + TICK)]);
    assert_eq!(TICK, 2_520);
}

#[test]
fn a_command_shortcut_of_ones_own_wins() {
    let before = [(60, 4 * STEP, 6 * STEP)];
    let mut t = Test::with_notes(&before);
    let keys = crate::actions::Keys::Command {
        key: Key::Left,
        shift: false,
    };
    t.studio.shortcuts.set(ActionId::Loop, Some(keys));
    t.click(60, 4);
    let loops = t.studio.song().loop_range().on;
    t.key_with(Key::Left, COMMAND);
    assert_eq!(t.ticks(), before);
    assert_ne!(t.studio.song().loop_range().on, loops);
}

#[test]
fn a_melody_can_be_written_with_only_the_arrows_and_enter() {
    let mut t = Test::new();
    t.focus(t.studio.ids.roll);
    for keys in [
        &[][..],
        &[Key::Up, Key::Up],
        &[Key::Up, Key::Up],
        &[Key::Down],
    ] {
        keys.iter().for_each(|key| t.key(*key));
        t.key(Key::Enter);
        assert_eq!(t.chosen(), []);
        t.key(Key::Right);
        t.key(Key::Right);
    }
    let pitches: Vec<_> = t
        .ticks()
        .iter()
        .map(|note| (note.0, note.1 / STEP))
        .collect();
    assert_eq!(pitches, [(60, 0), (62, 2), (64, 4), (63, 6)]);
}

#[test]
fn option_and_arrows_choose_the_nearest_note() {
    let before = [
        (60, 0, 4 * STEP),
        (64, 0, 4 * STEP),
        (67, 0, STEP),
        (62, 8 * STEP, 9 * STEP),
        (65, 12 * STEP, 13 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.click(64, 0);
    for (key, chosen) in [
        (Key::Up, before[2]),
        (Key::Up, before[2]),
        (Key::Down, before[1]),
        (Key::Down, before[0]),
        (Key::Right, before[3]),
        (Key::Right, before[4]),
        (Key::Right, before[4]),
        (Key::Left, before[3]),
    ] {
        t.key_with(key, OPTION);
        assert_eq!(t.chosen(), [chosen], "{key:?}");
    }
    assert_eq!(t.ticks().len(), 5);
    assert!(!t.undo());
}

#[test]
fn home_and_end_choose_nothing() {
    let before = [(60, 0, STEP)];
    let mut t = Test::with_notes(&before);
    t.click(60, 0);
    t.key(Key::End);
    assert_eq!(t.chosen(), []);
    t.key(Key::Home);
    assert_eq!(t.chosen(), []);
    assert_eq!(t.ticks(), before);
}

#[test]
fn choosing_with_shift_carries_on_until_another_key() {
    let before = [(60, 0, STEP), (60, 2 * STEP, 3 * STEP)];
    let mut t = Test::with_notes(&before);
    t.focus(t.studio.ids.roll);
    (0..2).for_each(|_| t.key_with(Key::Right, SHIFT));
    assert_eq!(t.chosen(), before);
    // Still choosing after Shift is let go and pressed again.
    t.key_with(Key::Left, SHIFT);
    assert_eq!(t.chosen(), before[..1]);
    assert_eq!(t.ticks(), before);
    // A plain arrow moves them, and ends it, so Shift now changes their length.
    t.key(Key::Up);
    assert_eq!(t.ticks()[0].0, 61);
    t.key_with(Key::Right, SHIFT);
    assert_eq!(t.ticks()[0], (61, 0, 2 * STEP));
}

#[test]
fn edits_with_nothing_chosen_need_a_place_that_a_key_chose() {
    let before = [(60, 0, STEP), (62, 0, STEP)];
    let mut t = Test::with_notes(&before);
    // A click on empty space, beside a note.
    t.studio.roll().set_draws(false);
    t.drag(t.at(61, STEP / 2), t.at(61, STEP / 2));
    for key in [Key::Delete, Key::Backspace] {
        t.key(key);
    }
    for letter in ['c', 'x', 'd'] {
        t.shortcut(letter);
    }
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.ticks(), before);
    assert!(!t.undo());
    // Now a key puts it on a note.
    t.key(Key::Down);
    assert_eq!(t.chosen(), []);
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.velocities(), [85, 80]);
    t.undo();
    t.shortcut('d');
    assert_eq!(t.ticks().len(), 3);
    t.undo();
    t.key(Key::Home);
    t.key(Key::Delete);
    assert_eq!(t.ticks(), before[1..]);
    t.undoes_to(&before);
}

#[test]
fn escape_clears_one_chosen_note_before_shrinking_the_panel() {
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    t.studio.set_expanded(true);
    t.studio.layout(t.size, &mut t.text);
    t.click(60, 0);
    t.key(Key::Escape);
    assert_eq!(t.chosen(), []);
    assert!(t.studio.shell().is_expanded());
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_expanded());
}

#[test]
fn a_held_command_arrow_is_one_step() {
    let before = [(60, 4 * STEP, 6 * STEP)];
    let mut t = Test::with_notes(&before);
    t.click(60, 4);
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Right,
            modifiers: COMMAND,
            repeat,
        });
    }
    assert_eq!(t.ticks()[0].1, 4 * STEP + 3 * TICK);
    t.undoes_to(&before);
}

#[test]
fn the_status_line_says_what_the_arrows_do_to_chosen_notes() {
    let hint = "Arrows move the chosen notes. Hold Shift to change their length or octave.";
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    assert_ne!(t.status(), hint);
    t.click(60, 0);
    assert_eq!(t.status(), hint);
    // A message comes first.
    t.studio.clipboard_error = Some("A problem".into());
    t.studio.refresh();
    assert_eq!(t.status(), "A problem");
    t.key(Key::Escape);
    assert_ne!(t.status(), hint);
    let mut t = Test::with_drums();
    t.click(36, 0);
    t.choose_action(NoteAction::ChooseAll);
    assert_eq!(t.status(), "Arrows move the chosen hits.");
}

#[test]
fn the_pointer_shows_which_edges_can_be_dragged() {
    use fq_ui::tree::PointerShape::{self, Cross, Grab, Grabbing, Hand, Sideways};
    let mut t = Test::with_notes(&[(60, 4 * STEP, 8 * STEP)]);
    let shape = |t: &mut Test, point: [f32; 2]| -> PointerShape {
        t.to(point);
        t.studio.tree.pointer_shape()
    };
    let nudged = |t: &Test, tick: i64, by: f32| {
        let [x, y] = t.at(60, tick);
        [x + by, y]
    };
    for (tick, by, expected) in [
        (6 * STEP, 0.0, Grab),
        (4 * STEP, 2.0, Sideways),
        (8 * STEP, -2.0, Sideways),
        // Beside a long note, a press would add a new one.
        (8 * STEP, 2.0, Cross),
        (12 * STEP, 0.0, Cross),
    ] {
        let point = nudged(&t, tick, by);
        assert_eq!(shape(&mut t, point), expected, "{tick} {by}");
    }
    // It is told only when it changes.
    let body = t.at(60, 6 * STEP);
    t.to(body);
    t.studio.take_pointer_shape();
    t.to(nudged(&t, 6 * STEP, 3.0));
    assert_eq!(t.studio.take_pointer_shape(), None);
    let edge = nudged(&t, 8 * STEP, -2.0);
    t.to(edge);
    assert_eq!(t.studio.take_pointer_shape(), Some(Sideways));
    t.to(nudged(&t, 8 * STEP, -3.0));
    assert_eq!(t.studio.take_pointer_shape(), None);
    // For as long as the edge is dragged, even off the grid.
    t.down(edge);
    assert_eq!(shape(&mut t, [-50.0, -50.0]), Sideways);
    t.up([-50.0, -50.0]);
    t.undo();
    // A moved note keeps the closed hand, and a button has the pointing one.
    t.down(body);
    assert_eq!(shape(&mut t, edge), Grabbing);
    t.send(Event::PointerCancel);
    assert_eq!(shape(&mut t, edge), Sideways);
    let play = t.middle(t.studio.ids.play);
    assert_eq!(shape(&mut t, play), Hand);
}

#[test]
fn just_outside_a_short_note_its_edge_can_still_be_dragged() {
    let mut t = Test::with_notes(&[(60, 4 * STEP, 4 * STEP + 5_040)]);
    let [x, y] = t.at(60, 4 * STEP + 5_040);
    t.to([x + 0.5, y]);
    let shape = t.studio.tree.pointer_shape();
    assert_eq!(shape, fq_ui::tree::PointerShape::Sideways);
}

#[test]
fn a_hit_has_no_edges() {
    use fq_ui::tree::PointerShape::Grab;
    let mut t = Test::with_drums();
    t.click(36, 0);
    let cell = t.cell(36, 0);
    t.to([cell.x + 1.0, cell.y + cell.h / 2.0]);
    assert_eq!(t.studio.tree.pointer_shape(), Grab);
}

// The keyboard.

#[test]
fn enter_adds_the_last_length_and_removes() {
    let before = [(62, STEP, 5 * STEP)];
    let mut t = Test::with_notes(&before);
    // Choosing the long note makes the next one as long.
    t.click(62, 1);
    t.key(Key::Escape);
    t.key(Key::Down);
    t.key(Key::Enter);
    let both = [(61, STEP, 5 * STEP), before[0]];
    assert_eq!(t.ticks(), both);
    t.key(Key::Enter);
    assert_eq!(t.ticks(), before);
    t.undo();
    t.undoes_to(&before);
}

#[test]
fn the_keyboard_means_the_first_note_in_its_step() {
    let before = [(60, 100, 4_000), (60, 5_000, 9_000)];
    let mut t = Test::with_notes(&before);
    t.key(Key::Enter);
    assert_eq!(t.ticks(), before[1..]);
    t.key(Key::Enter);
    assert_eq!(t.ticks(), []);
}

#[test]
fn a_new_grid_keeps_the_keyboard_on_its_lines() {
    let mut t = Test::new();
    (0..7).for_each(|_| t.key(Key::Right));
    t.choose_grid(GridSize::Quarter);
    assert_eq!(t.described(), "C4, bar 1, step 2, empty");
    t.key(Key::Enter);
    assert_eq!(t.ticks(), [(60, 4 * STEP, 8 * STEP)]);
    t.key(Key::End);
    t.key(Key::Enter);
    assert_eq!(t.ticks()[1], (60, 28 * STEP, LOOP));
    // The place moves back to a line, so it means whatever is in the whole step.
    let before = [(60, 4 * STEP, 5 * STEP)];
    let mut t = Test::with_notes(&before);
    (0..7).for_each(|_| t.key(Key::Right));
    t.choose_grid(GridSize::Quarter);
    t.key(Key::Enter);
    assert_eq!(t.ticks(), []);
}

#[test]
fn arrows_move_the_chosen_note_and_it_is_heard() {
    let before = [(60, 4 * STEP, 6 * STEP), (61, 5 * STEP, 9 * STEP)];
    let mut t = Test::with_notes(&before);
    t.key_with(Key::Left, NONE);
    assert_eq!(t.ticks(), before, "nothing is chosen");
    t.click(60, 4);
    for (key, note) in [
        (Key::Left, (60, 3 * STEP, 5 * STEP)),
        (Key::Right, (60, 5 * STEP, 7 * STEP)),
        (Key::Down, (59, 4 * STEP, 6 * STEP)),
    ] {
        t.key_with(key, NONE);
        assert!(t.ticks().contains(&note), "{key:?}");
        assert_eq!(t.ticks().len(), 2);
        t.undoes_to(&before);
        t.click(60, 4);
    }
    t.listen(20_000);
    // It wins over what it lands on, and is heard.
    t.key_with(Key::Up, NONE);
    assert_eq!(t.ticks(), [(61, 4 * STEP, 6 * STEP)]);
    assert!(t.listen(4_800) > 0.05);
    t.undoes_to(&before);
}

#[test]
fn arrows_stop_at_the_ends() {
    let mut t = Test::with_notes(&[(127, 0, 2 * STEP), (0, 30 * STEP, LOOP)]).walled();
    let before = t.ticks();
    t.click(127, 0);
    t.key_with(Key::Left, NONE);
    t.key_with(Key::Up, NONE);
    t.click(0, 31);
    t.key_with(Key::Right, NONE);
    t.key_with(Key::Down, NONE);
    t.key_with(Key::Right, SHIFT);
    assert_eq!(t.ticks(), before);
    assert!(!t.undo());
}

#[test]
fn with_snap_off_an_arrow_still_moves_by_one_grid_step() {
    let mut t = Test::with_notes(&[(60, 4 * STEP, 6 * STEP)]);
    t.studio.run(ActionId::Snap, false, &mut t.text);
    t.studio.refresh();
    t.click(60, 4);
    t.key(Key::Right);
    assert_eq!(t.ticks(), [(60, 5 * STEP, 7 * STEP)]);
}

#[test]
fn option_shift_and_arrows_move_the_end() {
    let before = [(60, 4 * STEP, 6 * STEP), (60, 8 * STEP, 9 * STEP)];
    let mut t = Test::with_notes(&before);
    t.click(60, 4);
    t.key_with(Key::Right, OPTION_SHIFT);
    assert_eq!(t.ticks()[0], (60, 4 * STEP, 7 * STEP));
    t.undoes_to(&before);
    t.click(60, 4);
    // It stops at the next note, and at one step.
    (0..5).for_each(|_| t.key_with(Key::Right, OPTION_SHIFT));
    assert_eq!(t.ticks(), [(60, 4 * STEP, 8 * STEP), before[1]]);
    (0..9).for_each(|_| t.key_with(Key::Left, OPTION_SHIFT));
    assert_eq!(t.ticks(), [(60, 4 * STEP, 5 * STEP), before[1]]);
    // The next note is as long.
    t.click(64, 0);
    assert_eq!(t.ticks()[0], (64, 0, STEP));
}

#[test]
fn shortening_never_makes_a_note_longer() {
    let before = [(60, 4 * STEP, 4 * STEP + STEP / 2)];
    let mut t = Test::with_notes(&before);
    t.shortcut('a');
    t.key_with(Key::Left, OPTION_SHIFT);
    assert_eq!(t.ticks(), before);
    t.key_with(Key::Right, OPTION_SHIFT);
    assert_eq!(t.ticks(), [(60, 4 * STEP, 6 * STEP)]);
}

#[test]
fn a_modifier_key_does_not_split_a_held_key_into_steps() {
    let before = [(60, 4 * STEP, 8 * STEP)];
    let mut t = Test::with_notes(&before);
    t.click(60, 4);
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Right,
            modifiers: NONE,
            repeat,
        });
        t.hold(SHIFT);
        t.hold(NONE);
    }
    assert_eq!(t.ticks(), [(60, 7 * STEP, 11 * STEP)]);
    t.undoes_to(&before);
}

#[test]
fn keys_do_not_edit_during_a_drag() {
    let before = [(60, 4 * STEP, 8 * STEP)];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, 6 * STEP));
    let point = t.at(60, 10 * STEP);
    t.to(point);
    for key in [Key::Delete, Key::Enter, Key::Right] {
        t.key(key);
    }
    t.key_with(Key::Right, OPTION);
    assert_eq!(t.ticks(), before);
    t.up(point);
    assert_eq!(t.ticks(), [(60, 8 * STEP, 12 * STEP)]);
    t.undoes_to(&before);
}

// Several notes.

/// Three notes that were played, so none is on the grid, and one that is not chosen.
const PLAYED: [(u8, i64, i64); 4] = [
    (60, 4 * STEP + 100, 5 * STEP),
    (64, 6 * STEP - 300, 8 * STEP),
    (67, 8 * STEP + 700, 9 * STEP),
    (72, 0, STEP),
];

/// Those notes, with the first three chosen.
fn played() -> Test {
    let mut t = Test::with_notes(&PLAYED);
    for (pitch, start, end) in &PLAYED[..3] {
        let point = t.at(*pitch, (start + end) / 2);
        t.drag_with(point, point, SHIFT);
    }
    assert_eq!(t.chosen(), PLAYED[..3]);
    t
}

/// The three chosen notes, moved.
fn shifted(semitones: i8, ticks: i64) -> Vec<(u8, i64, i64)> {
    let moved = PLAYED[..3].iter().map(|(pitch, start, end)| {
        let pitch = pitch.checked_add_signed(semitones).unwrap();
        (pitch, start + ticks, end + ticks)
    });
    moved.collect()
}

/// All four, in the order of [`Test::ticks`].
fn all_played() -> [(u8, i64, i64); 4] {
    let [a, b, c, other] = PLAYED;
    [other, a, b, c]
}

#[test]
fn a_bar_can_be_repeated() {
    let mut t = Test::new();
    t.click(60, 0);
    t.click(64, 6);
    t.shortcut('a');
    t.shortcut('d');
    // They end in the second beat, so the copy starts two beats later.
    assert_eq!(t.notes(), [(60, 0, 1), (64, 6, 1), (60, 8, 1), (64, 14, 1)]);
    assert!(t.undo());
    assert_eq!(t.notes(), [(60, 0, 1), (64, 6, 1)]);
}

#[test]
fn a_click_chooses_only_that_note() {
    let mut t = played();
    let point = t.at(64, 7 * STEP);
    t.down(point);
    assert_eq!(t.chosen().len(), 3, "this may become a drag");
    t.up(point);
    assert_eq!(t.chosen(), PLAYED[1..2]);
    assert!(!t.undo());
}

#[test]
fn shift_and_click_adds_or_takes_out_a_note() {
    let mut t = played();
    let point = t.at(64, 7 * STEP);
    t.drag_with(point, point, SHIFT);
    assert_eq!(t.chosen(), [PLAYED[0], PLAYED[2]]);
    t.drag_with(point, point, SHIFT);
    assert_eq!(t.chosen(), PLAYED[..3]);
    // It does not drag, even if the pointer slips.
    t.drag_with(point, t.at(70, 20 * STEP), SHIFT);
    assert_eq!(t.ticks(), all_played());
    assert!(!t.undo());
}

#[test]
fn shift_and_drag_chooses_every_note_that_the_box_touches() {
    let mut t = Test::with_notes(&PLAYED);
    let boxes = |t: &Test| drawn(t, Theme::Charcoal.accent().with_opacity(0.15)).len();
    let corner = t.at(68, 2 * STEP);
    t.down_with(corner, SHIFT);
    // It only just reaches the second one.
    t.to(t.at(64, 6 * STEP));
    assert_eq!(t.chosen(), PLAYED[1..2]);
    assert_eq!(boxes(&t), 1);
    t.to(t.at(60, 9 * STEP));
    assert_eq!(t.chosen(), PLAYED[..3]);
    // Smaller again.
    let point = t.at(67, 9 * STEP);
    t.to(point);
    assert_eq!(t.chosen(), PLAYED[2..3]);
    t.up(point);
    assert_eq!(boxes(&t), 0);
    // Another box adds to it, from any corner.
    t.drag_with(t.at(59, 6 * STEP), t.at(61, 3 * STEP), SHIFT);
    let two = [PLAYED[0], PLAYED[2]];
    assert_eq!(t.chosen(), two);
    // Escape takes back only the box, and so does undo.
    let end: [fn(&mut Test); 2] = [|t| t.key(Key::Escape), |t| assert!(t.undo())];
    for end in end {
        t.down_with(corner, SHIFT);
        t.to(t.at(60, 9 * STEP));
        end(&mut t);
        assert_eq!(t.chosen(), two);
        t.up(point);
    }
    // An empty box changes nothing.
    t.drag_with(corner, corner, SHIFT);
    assert_eq!(t.chosen(), two);
    assert_eq!(t.ticks(), all_played());
    assert!(!t.undo());
}

#[test]
fn a_box_reaches_what_is_out_of_sight() {
    let mut t = Test::with_notes(&[(60, 0, STEP), (20, 0, STEP), (64, 31 * STEP, LOOP)]);
    t.scroll([0.0, -360.0]);
    let point = t.at(61, STEP / 2);
    let amount = [4.0, 1.0];
    t.send(Event::Zoom { point, amount });
    t.down_with(t.at(61, STEP / 2), SHIFT);
    t.to([t.at(60, 0)[0], 9_000.0]);
    assert_eq!(t.chosen().len(), 2);
    // Up and to the right of where it began.
    t.to([9_000.0, -9_000.0]);
    t.up([9_000.0, -9_000.0]);
    assert_eq!(t.chosen(), [(64, 31 * STEP, LOOP)]);
}

#[test]
fn dragging_a_chosen_note_moves_them_all() {
    let mut t = played();
    t.down(t.at(64, 7 * STEP));
    let point = t.at(66, 9 * STEP + 100);
    t.to(point);
    // The one that is held lands on a line, and the others keep their distance.
    let after = shifted(2, 2 * STEP + 300);
    assert_eq!(t.on_screen()[1..], after);
    assert_eq!(t.ticks(), all_played(), "nothing has changed yet");
    t.up(point);
    assert_eq!(t.ticks()[1..], after);
    assert_eq!(t.chosen(), after);
    t.undoes_to(&all_played());
}

#[test]
fn a_group_dragged_away_and_back_stays_chosen() {
    let mut t = played();
    let point = t.at(64, 7 * STEP);
    t.down(point);
    t.to(t.at(66, 9 * STEP));
    t.to(point);
    t.up(point);
    assert_eq!(t.chosen(), PLAYED[..3]);
    assert!(!t.undo());
}

#[test]
fn a_group_stops_together_at_each_end() {
    let far = [(-9_000.0, 60), (9_000.0, -60)];
    // The held note stops on the last line that it can reach.
    let on_lines = [-4 * STEP + 300, 22 * STEP + 300];
    // Without the grid, they go right up to the ends.
    let free = [-4 * STEP - 100, 23 * STEP];
    for (held, ticks) in [(NONE, on_lines), (COMMAND, free)] {
        for ((to, semitones), ticks) in far.into_iter().zip(ticks) {
            let mut t = played().walled();
            t.drag_with(t.at(64, 7 * STEP), [to, to], held);
            assert_eq!(t.chosen(), shifted(semitones, ticks));
        }
    }
}

#[test]
fn a_group_wins_over_the_others_but_not_over_itself() {
    let before = [
        (60, 0, 2 * STEP),
        (60, 2 * STEP, 4 * STEP),
        (60, 5 * STEP, 9 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.click(60, 0);
    t.drag_with(t.at(60, 3 * STEP), t.at(60, 3 * STEP), SHIFT);
    t.down(t.at(60, STEP));
    let point = t.at(60, 3 * STEP);
    t.to(point);
    assert_eq!(t.faint().len(), 1, "only the third would go");
    t.up(point);
    let after = [(60, 2 * STEP, 4 * STEP), (60, 4 * STEP, 6 * STEP)];
    assert_eq!(t.ticks(), after);
    t.undoes_to(&before);
}

#[test]
fn dragging_an_edge_stretches_them_all() {
    let before = [
        (60, 0, 2 * STEP),
        (60, 3 * STEP, 5 * STEP),
        (64, 8 * STEP, 16 * STEP),
        (67, 8 * STEP, 9 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.shortcut('a');
    let [x, y] = t.at(64, 16 * STEP);
    t.drag([x - 3.0, y], [t.at(64, 20 * STEP)[0], y]);
    let after = [
        (60, 0, 3 * STEP),
        (60, 3 * STEP, 9 * STEP),
        (64, 8 * STEP, 20 * STEP),
        (67, 8 * STEP, 13 * STEP),
    ];
    assert_eq!(t.ticks(), after);
    assert_eq!(t.chosen(), after);
    t.undoes_to(&before);
    // The start too, and each leaves one step.
    t.shortcut('a');
    let [x, y] = t.at(64, 8 * STEP);
    t.drag([x + 3.0, y], [t.at(64, 11 * STEP)[0], y]);
    let after = [
        (60, STEP, 2 * STEP),
        (60, 4 * STEP, 5 * STEP),
        (67, 8 * STEP, 9 * STEP),
        (64, 11 * STEP, 16 * STEP),
    ];
    assert_eq!(t.ticks(), after);
    t.undoes_to(&before);
}

#[test]
fn option_and_drag_moves_a_copy() {
    let mut t = played();
    t.down_with(t.at(64, 7 * STEP), OPTION);
    let point = t.at(65, 13 * STEP);
    t.to(point);
    let copies = shifted(1, 6 * STEP + 300);
    assert_eq!(t.on_screen()[..4], all_played());
    assert_eq!(t.on_screen()[4..], copies);
    t.up(point);
    assert_eq!(t.ticks()[4..], copies);
    assert_eq!(t.chosen(), copies, "the copy is chosen");
    t.undoes_to(&all_played());
    assert_eq!(t.chosen(), []);
}

#[test]
fn option_can_change_midway() {
    let before = [(60, 0, 4 * STEP)];
    let mut t = Test::with_notes(&before);
    t.down(t.at(60, STEP));
    let point = t.at(60, 3 * STEP);
    t.to(point);
    assert_eq!(t.on_screen(), [(60, 2 * STEP, 6 * STEP)]);
    t.hold(OPTION);
    // The copy wins over the note that it came from.
    let copied = [(60, 0, 2 * STEP), (60, 2 * STEP, 6 * STEP)];
    assert_eq!(t.on_screen(), copied);
    t.hold(NONE);
    assert_eq!(t.on_screen().len(), 1);
    t.hold(OPTION);
    t.up(point);
    assert_eq!(t.ticks(), copied);
    t.undoes_to(&before);
}

#[test]
fn option_and_a_click_copies_nothing() {
    let mut t = played();
    let [x, y] = t.at(64, PLAYED[1].1);
    let edge = [x + 1.0, y];
    t.drag_with(edge, edge, OPTION);
    assert_eq!(t.ticks(), all_played());
    assert!(!t.undo());
    assert_eq!(t.chosen(), PLAYED[1..2]);
    // An edge moves the copy too, and does not stretch it.
    t.drag_with(edge, t.at(70, 6 * STEP), OPTION);
    assert_eq!(t.ticks().len(), 5);
    assert_eq!(t.chosen()[0].0, 70);
}

#[test]
fn shift_and_arrows_choose_a_range() {
    let before = [
        (60, 0, STEP),
        (61, 2 * STEP, 3 * STEP),
        (62, 5 * STEP, 6 * STEP),
        (58, 0, STEP),
    ];
    let mut t = Test::with_notes(&before);
    for key in [Key::Right, Key::Right, Key::Up] {
        t.key_with(key, SHIFT);
    }
    assert_eq!(t.chosen(), before[..2]);
    // It can shrink, and turn round past where it started.
    (0..2).for_each(|_| t.key_with(Key::Left, SHIFT));
    assert_eq!(t.chosen(), before[..1]);
    (0..3).for_each(|_| t.key_with(Key::Down, SHIFT));
    assert_eq!(t.chosen(), [before[3], before[0]]);
    // Without Shift it starts again.
    t.key(Key::Escape);
    t.key(Key::Up);
    assert_eq!(t.chosen(), []);
    t.key_with(Key::Up, SHIFT);
    assert_eq!(t.chosen(), before[..1]);
    t.key_with(Key::PageUp, SHIFT);
    t.key_with(Key::End, SHIFT);
    assert_eq!(t.chosen(), before[..3]);
    assert!(!t.undo());
}

#[test]
fn keys_move_them_all() {
    // The earliest lands on a line.
    for (key, semitones, ticks) in [
        (Key::Right, 0, STEP - 100),
        (Key::Left, 0, -STEP - 100),
        (Key::Up, 1, 0),
        (Key::Down, -1, 0),
        (Key::PageUp, 12, 0),
        (Key::PageDown, -12, 0),
    ] {
        let mut t = played();
        t.key_with(key, NONE);
        assert_eq!(t.chosen(), shifted(semitones, ticks), "{key:?}");
        assert_eq!(t.listen(4_800) > 0.05, semitones != 0, "{key:?}");
        assert!(t.ticks().contains(&PLAYED[3]));
        t.undoes_to(&all_played());
    }
}

#[test]
fn keys_stop_together() {
    let before = [(120, 0, STEP), (3, 31 * STEP, LOOP)];
    let mut t = Test::with_notes(&before).walled();
    t.shortcut('a');
    for key in [Key::Left, Key::Right] {
        t.key_with(key, NONE);
        assert_eq!(t.ticks(), before);
    }
    t.key_with(Key::PageUp, NONE);
    assert_eq!(t.ticks(), [(127, 0, STEP), (10, 31 * STEP, LOOP)]);
    t.key_with(Key::Up, NONE);
    t.undoes_to(&before);
}

#[test]
fn right_never_moves_a_group_left() {
    // It ends with the loop, so the only line that the first can reach is behind it.
    let before = [(60, 28 * STEP + 100, 29 * STEP), (64, 30 * STEP, LOOP)];
    let mut t = Test::with_notes(&before).walled();
    t.shortcut('a');
    t.key_with(Key::Right, NONE);
    assert_eq!(t.ticks(), before);
    assert!(!t.undo());
    t.key_with(Key::Left, NONE);
    assert_eq!(t.ticks()[0].1, 27 * STEP);
}

#[test]
fn option_shift_and_arrows_stretch_them_all() {
    let before = [
        (60, 0, 2 * STEP),
        (64, 0, 4 * STEP),
        (60, 3 * STEP, 4 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.shortcut('a');
    t.key_with(Key::Right, OPTION_SHIFT);
    // The first one now touches the last, which does not hold the others back.
    t.key_with(Key::Right, OPTION_SHIFT);
    let after = [
        (60, 0, 3 * STEP),
        (64, 0, 6 * STEP),
        (60, 3 * STEP, 6 * STEP),
    ];
    assert_eq!(t.ticks(), after);
    t.undo();
    t.undo();
    t.key_with(Key::Left, OPTION_SHIFT);
    let after = [(60, 0, STEP), (64, 0, 3 * STEP), before[2]];
    assert_eq!(t.ticks(), after);
    t.undoes_to(&before);
}

#[test]
fn a_note_at_the_end_does_not_hold_the_others_back() {
    let before = [(40, 0, LOOP), (64, 8 * STEP, 9 * STEP)];
    let after = [(40, 0, LOOP), (64, 8 * STEP, 10 * STEP)];
    let mut t = Test::with_notes(&before).walled();
    t.shortcut('a');
    t.key_with(Key::Right, OPTION_SHIFT);
    assert_eq!(t.ticks(), after);
    t.undoes_to(&before);
    // By the pointer, with the grid and without, and at the start too.
    for held in [NONE, COMMAND] {
        let before = [(60, 0, LOOP), (64, 8 * STEP, 9 * STEP)];
        for (edge, to, after) in [
            (LOOP, LOOP + STEP, (64, 8 * STEP, 10 * STEP)),
            (0, -STEP, (64, 7 * STEP, 9 * STEP)),
        ] {
            let mut t = Test::with_notes(&before).walled();
            t.shortcut('a');
            let inside = if edge == 0 { 2.0 } else { -2.0 };
            let [x, y] = t.at(60, edge);
            let to = t.at(60, to)[0] + inside;
            t.drag_with([x + inside, y], [to, y], held);
            let got = t.ticks();
            assert!(got.contains(&before[0]), "{got:?}");
            let near = |a: i64, b: i64| (a - b).abs() < STEP / 20;
            let fits = |n: &(u8, i64, i64)| near(n.1, after.1) && near(n.2, after.2);
            assert!(got.iter().any(|n| n.0 == 64 && fits(n)), "{got:?}");
            t.undoes_to(&before);
        }
    }
}

#[test]
fn a_held_key_moves_a_group_in_one_step() {
    let mut t = played();
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Up,
            modifiers: NONE,
            repeat,
        });
    }
    assert_eq!(t.chosen(), shifted(3, 0));
    t.undoes_to(&all_played());
}

#[test]
fn copy_and_paste_carry_on_from_the_keyboard() {
    let mut t = played();
    assert!(t.shortcut('c'));
    assert_eq!(t.ticks(), all_played());
    t.key(Key::Home);
    (0..12).for_each(|_| t.key(Key::Right));
    t.shortcut('v');
    assert_eq!(t.listen(4_800), 0.0, "pasting plays nothing");
    let first = shifted(0, 8 * STEP - 100);
    assert_eq!(t.chosen(), first);
    assert_eq!(t.ticks()[4..], first);
    // They end during a step, and the next ones start after it.
    t.shortcut('v');
    assert_eq!(t.chosen(), shifted(0, 13 * STEP - 100));
    assert_eq!(t.ticks().len(), 10);
    assert!(!t.status().contains("fit"));
    // Copying is not an edit, and each paste is one step.
    assert!(t.undo() && t.undo());
    assert_eq!(t.ticks(), all_played());
    assert!(!t.undo());
}

#[test]
fn cut_removes_what_it_copies() {
    let mut t = played();
    t.shortcut('x');
    assert_eq!(t.ticks(), PLAYED[3..]);
    t.undoes_to(&all_played());
    t.key(Key::Home);
    t.key(Key::Right);
    t.shortcut('v');
    assert_eq!(t.chosen(), shifted(0, -3 * STEP - 100));
}

#[test]
fn delete_removes_them_all() {
    for key in [Key::Delete, Key::Backspace] {
        let mut t = played();
        t.key(key);
        assert_eq!(t.ticks(), PLAYED[3..]);
        assert_eq!(t.chosen(), []);
        t.undoes_to(&all_played());
    }
}

#[test]
fn what_does_not_fit_is_left_out_or_cut() {
    let before = [
        (60, 0, 3 * STEP),
        (62, STEP, 2 * STEP),
        (64, 2 * STEP, 3 * STEP),
    ];
    let mut t = Test::with_notes(&before).walled();
    t.shortcut('a');
    t.shortcut('c');
    t.key(Key::End);
    t.shortcut('v');
    assert_eq!(t.chosen(), [(60, 31 * STEP, LOOP)]);
    assert_eq!(t.status(), "2 notes did not fit.");
    assert_eq!(t.described(), "C4, bar 2, step 16, note");
    t.key(Key::Escape);
    t.key(Key::Left);
    assert!(!t.status().contains("fit"), "until the next key");
    t.shortcut('v');
    assert_eq!(t.status(), "1 note did not fit.");
    t.undo();
    t.undoes_to(&before);
}

#[test]
fn pasting_again_at_the_end_leaves_what_was_pasted_alone() {
    let before = [(60, 0, STEP), (60, 8 * STEP, 16 * STEP)];
    let mut t = Test::with_notes(&before).walled();
    t.shortcut('a');
    t.shortcut('c');
    t.key(Key::Home);
    (0..16).for_each(|_| t.key(Key::Right));
    t.shortcut('v');
    let pasted = t.ticks();
    assert_eq!(pasted.len(), 4);
    t.shortcut('v');
    assert_eq!(t.ticks(), pasted);
    assert_eq!(t.status(), "2 notes did not fit.");
    // After choosing a place, it pastes there again.
    t.key(Key::End);
    t.shortcut('v');
    assert_eq!(t.status(), "1 note did not fit.");
    assert_ne!(t.ticks(), pasted);
    t.undo();
    t.undoes_to(&before);
    // Nothing is there any more, so it is an ordinary place.
    t.shortcut('v');
    assert_eq!(t.ticks().len(), 3);
}

#[test]
fn control_and_command_edit_nothing() {
    let mut t = played();
    t.shortcut('c');
    for letter in ['x', 'v', 'd'] {
        let control = Modifiers {
            control: true,
            ..COMMAND
        };
        t.key_with(Key::Character(letter), control);
    }
    assert_eq!(t.ticks(), all_played());
}

#[test]
fn duplicating_what_fills_the_loop_adds_nothing() {
    let before = [(60, 0, STEP), (62, 30 * STEP, 31 * STEP)];
    let mut t = Test::with_notes(&before).walled();
    t.shortcut('a');
    t.shortcut('d');
    assert_eq!(t.ticks(), before);
    assert_eq!(t.chosen(), before, "they are still chosen");
    assert_eq!(t.status(), "2 notes did not fit.");
    t.key(Key::Home);
    assert!(!t.undo());
}

#[test]
fn holding_a_shortcut_does_it_once() {
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    t.shortcut('a');
    for letter in ['d', 'c', 'v', 'x'] {
        t.send(Event::KeyDown {
            key: Key::Character(letter),
            modifiers: COMMAND,
            repeat: true,
        });
    }
    assert_eq!(t.ticks().len(), 1);
}

#[test]
fn copied_notes_can_go_to_another_song() {
    let mut t = played();
    t.shortcut('c');
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.shortcut('v');
    assert_eq!(t.ticks(), shifted(0, -4 * STEP - 100));
    t.undoes_to(&[]);
}

#[test]
fn copying_text_keeps_the_copied_notes() {
    let mut t = played();
    t.shortcut('c');
    t.click_on(t.studio.ids.tempo);
    t.shortcut('a');
    t.shortcut('c');
    assert!(t.usable().contains(&NoteAction::Paste));
    t.shortcut('v');
    assert_eq!(t.ticks(), all_played(), "the text field pastes text");
}

#[test]
fn shortcuts_still_work_after_a_click_on_snap() {
    let mut t = played();
    t.click_on(t.studio.ids.snap);
    assert!(t.shortcut('d'));
    assert_eq!(t.ticks().len(), 7);
    t.undoes_to(&all_played());
    // They leave hidden notes alone.
    t.shortcut('a');
    t.show_sound_tab();
    t.shortcut('x');
    assert_eq!(t.ticks(), all_played());
}

#[test]
fn a_song_without_room_adds_nothing_and_says_so() {
    // Each lasts for half of its step, and only one step is free.
    let many: Vec<_> = (0..32 * 128 - 1)
        .map(|i| ((i / 32) as u8, i % 32 * STEP, i % 32 * STEP + STEP / 2))
        .collect();
    let mut t = Test::with_notes(&many);
    // The rest are in another clip, except for one.
    let notes = (many.len()..Song::MOST_NOTES - 1).map(|i| {
        let note = Note {
            pitch: (i % 128) as u8,
            start: (i / 128) as i64,
            length: 1,
            velocity: 80,
        };
        (NoteId::new(i as u64), note)
    });
    let song = t.studio.song();
    let (track, clip) = (song.tracks().next().unwrap().0, song.new_clip_id());
    let hidden = Clip::new(ClipTimes::new(LOOP, LOOP)).with_notes(notes);
    t.studio
        .apply(Command::AddClip(track, clip, Box::new(hidden)));
    t.studio.history.end_step();
    let before = t.ticks();
    t.key_with(Key::Right, SHIFT);
    assert_eq!(t.chosen().len(), 2);
    t.shortcut('c');
    // Copies that take the places of others fit.
    t.shortcut('d');
    assert!(!t.status().contains("room"));
    assert_eq!(t.ticks(), before);
    t.choose_grid(GridSize::ThirtySecond);
    t.key(Key::Home);
    t.key(Key::Right);
    let place = t.described();
    t.shortcut('v');
    assert_eq!(t.status(), FULL);
    assert_eq!((t.ticks(), t.described()), (before.clone(), place));
    t.key(Key::Left);
    assert!(!t.status().contains("room"));
    // Option and drag as well, after one that fits.
    let from = t.at(60, STEP / 4);
    t.drag_with(from, t.at(60, 3 * STEP / 4), OPTION);
    assert_eq!(t.ticks().len(), Song::MOST_NOTES);
    t.drag_with(from, t.at(61, 3 * STEP / 4), OPTION);
    assert_eq!(t.status(), FULL);
    assert_eq!(t.ticks().len(), Song::MOST_NOTES);
    assert_eq!(t.chosen(), [(60, STEP / 2, STEP)], "as before the drag");
    // Moving still works.
    t.drag(from, t.at(61, 3 * STEP / 4));
    assert!(t.ticks().contains(&(61, STEP / 2, STEP)));
}

#[test]
fn escape_goes_one_step_at_a_time() {
    let mut t = played();
    let expand = |t: &mut Test| {
        t.studio.set_expanded(true);
        t.studio.layout(t.size, &mut t.text);
    };
    expand(&mut t);
    t.down(t.at(64, 7 * STEP));
    let point = t.at(66, 9 * STEP);
    t.to(point);
    t.key(Key::Escape);
    assert_eq!(t.chosen(), PLAYED[..3]);
    t.up(point);
    t.key(Key::Escape);
    assert_eq!(t.chosen(), []);
    assert!(t.studio.shell().is_expanded());
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_expanded());
    // One chosen note is cleared first too.
    expand(&mut t);
    t.click(64, 7);
    t.key(Key::Escape);
    assert_eq!(t.chosen(), []);
    assert!(t.studio.shell().is_expanded());
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_expanded());
}

#[test]
fn only_the_note_under_the_pointer_is_heard() {
    let listen = |mut t: Test| {
        t.down(t.at(64, 7 * STEP));
        t.to(t.at(65, 7 * STEP));
        t.device.record(4_800)
    };
    let alone = listen(Test::with_notes(&PLAYED[1..2]));
    assert!(alone.0.iter().any(|sample| *sample != 0.0));
    assert!(listen(played()) == alone);
}

#[test]
fn what_was_pasted_is_shown() {
    let mut t = Test::with_notes(&[(110, 0, STEP)]);
    t.shortcut('a');
    t.shortcut('c');
    t.key(Key::PageDown);
    t.key(Key::PageDown);
    t.key(Key::PageDown);
    let grid = t.studio.tree.rect(t.studio.ids.roll);
    assert!(t.cell(110, 1).y < grid.y);
    t.shortcut('v');
    assert!(t.cell(110, 1).y >= grid.y);
}

#[test]
fn nothing_else_edits_during_a_group_drag() {
    let mut t = played();
    t.shortcut('c');
    t.down(t.at(64, 7 * STEP));
    let point = t.at(66, 9 * STEP);
    t.to(point);
    for letter in ['v', 'd', 'x', 'a'] {
        t.shortcut(letter);
    }
    t.key(Key::Delete);
    assert_eq!(t.ticks(), all_played());
    t.up(point);
    assert_eq!(t.chosen(), shifted(2, 2 * STEP + 300));
    t.undoes_to(&all_played());
}

// "More".

#[test]
fn more_shows_what_can_be_used() {
    use NoteAction::*;
    let mut t = Test::new();
    // Wide enough for Reshape to have its own button, so More does not list it.
    t.resize((1280.0, 700.0));
    assert_eq!(
        t.usable(),
        [ShowOthers, PitchFromKeys, MarkCrowded, Chords, Fit]
    );
    t.click(127, 0);
    let mut expected = NoteAction::ALL.to_vec();
    // Join needs two notes of one pitch, and this one does not move.
    let faint = [
        SwitchPart,
        Paste,
        OctaveUp,
        Join,
        ToKey,
        ClearMoves,
        OpenUp,
        // No lane shows.
        EditLane,
        // One note has no spacing to stretch.
        StretchLonger,
        StretchShorter,
        // Chords are not being placed, and one note is no chord.
        ChordSize,
        ChordTurn,
        ChordSpread,
        ChordTry,
        ChangeChord,
    ];
    expected.retain(|action| !faint.contains(action));
    assert_eq!(t.usable(), expected);
    t.shortcut('c');
    t.key(Key::Escape);
    assert_eq!(
        t.usable(),
        [
            ChooseAll,
            Choose,
            ChooseRow,
            AddRow,
            Paste,
            ShowOthers,
            PitchFromKeys,
            MarkCrowded,
            Tidy,
            Chords,
            Fit
        ]
    );
    t.click(0, 4);
    assert!(t.usable().contains(&OctaveUp) && !t.usable().contains(&OctaveDown));
    t.shortcut('a');
    assert!(!t.usable().contains(&OctaveUp) && !t.usable().contains(&OctaveDown));
}

#[test]
fn every_item_in_more_works_like_its_keys() {
    let press = |t: &mut Test, action| {
        let letter = match action {
            NoteAction::ChooseAll => 'a',
            NoteAction::Cut => 'x',
            NoteAction::Copy => 'c',
            NoteAction::Paste => 'v',
            NoteAction::Duplicate => 'd',
            NoteAction::Fit => '9',
            NoteAction::Quantise => 'u',
            NoteAction::Reshape | NoteAction::Row(_) => unreachable!("it has no keys of its own"),
            NoteAction::Tidy => unreachable!("it is passed over below"),
            NoteAction::Join
            | NoteAction::ToKey
            | NoteAction::ClearMoves
            | NoteAction::StretchLonger
            | NoteAction::StretchShorter
            | NoteAction::EditLane
            | NoteAction::OpenUp
            | NoteAction::MarkCrowded
            | NoteAction::Choose
            | NoteAction::ChooseRow
            | NoteAction::AddRow
            | NoteAction::PlayChosen
            | NoteAction::ShowOthers
            | NoteAction::SwitchPart
            | NoteAction::PitchFromKeys
            | NoteAction::Chords
            | NoteAction::ChordSize
            | NoteAction::ChordTurn
            | NoteAction::ChordSpread
            | NoteAction::ChordTry
            | NoteAction::ChangeChord => unreachable!("it is passed over below"),
            NoteAction::Delete => return t.key(Key::Delete),
            NoteAction::OctaveUp => return t.key(Key::PageUp),
            NoteAction::OctaveDown => return t.key(Key::PageDown),
            NoteAction::SwitchOff => return t.command_shift_d(),
        };
        t.shortcut(letter);
    };
    for action in note_actions([true, false]) {
        // Faint here, as no two of these notes share a pitch or crowd, and none of them
        // moves. The marks have no keys, and no effect on the notes.
        if matches!(
            action,
            NoteAction::Join
                | NoteAction::StretchLonger
                | NoteAction::StretchShorter
                | NoteAction::EditLane
                | NoteAction::ToKey
                | NoteAction::ClearMoves
                | NoteAction::OpenUp
                | NoteAction::Choose
                | NoteAction::ChooseRow
                | NoteAction::AddRow
                | NoteAction::PlayChosen
                | NoteAction::ShowOthers
                | NoteAction::SwitchPart
                | NoteAction::PitchFromKeys
                | NoteAction::MarkCrowded
                | NoteAction::Tidy
                | NoteAction::Chords
                | NoteAction::ChordSize
                | NoteAction::ChordTurn
                | NoteAction::ChordSpread
                | NoteAction::ChordTry
                | NoteAction::ChangeChord
        ) {
            continue;
        }
        let [by_key, by_menu] = [false, true].map(|menu| {
            let mut t = played();
            if action == NoteAction::Quantise {
                // So narrow that its button does not fit.
                t.resize((620.0, 600.0));
            }
            t.shortcut('c');
            t.shortcut('=');
            if menu {
                t.choose_action(action);
                let roll = t.studio.ids.roll;
                assert_eq!(t.studio.tree.focused(), Some(roll), "{action:?}");
            } else {
                press(&mut t, action);
            }
            let looks = [NoteAction::ChooseAll, NoteAction::Copy, NoteAction::Fit];
            let edits = !looks.contains(&action);
            // It leaves every note where it is.
            let moves = edits && action != NoteAction::SwitchOff;
            assert_eq!(t.ticks() != all_played(), moves, "{action:?}");
            let result = (t.ticks(), t.chosen(), t.described(), t.cell(60, 0));
            assert_eq!(t.undo(), edits);
            assert_eq!(t.ticks(), all_played(), "{action:?}");
            assert!(!t.undo());
            result
        });
        assert_eq!(by_key, by_menu, "{action:?}");
    }
}

// Loudness.

/// Three notes on the first beats, of which the last two make a chord.
fn shaped() -> Test {
    Test::with_notes(&[
        (60, 0, STEP),
        (62, 8 * STEP, 9 * STEP),
        (64, 8 * STEP, 9 * STEP),
    ])
}

#[test]
fn a_bar_can_be_dragged() {
    let mut t = shaped().expanded();
    assert_eq!(t.bars().len(), 3);
    let (from, to) = (t.on_bar(0, 80), t.on_bar(0, 40));
    t.down(from);
    t.to(to);
    assert_eq!(t.velocities(), [80; 3], "nothing has changed yet");
    assert_eq!(t.status(), "Loudness 40");
    assert_eq!(t.bars()[0].h, 40.0 / 127.0 * 66.0);
    assert_eq!(
        drawn(&t, Theme::Charcoal.chosen_note_at(40)).len(),
        1,
        "it is fainter too"
    );
    assert_eq!(t.listen(4_800), 0.0, "it is silent until the end");
    t.up(to);
    assert_eq!(t.velocities(), [40, 80, 80]);
    assert_eq!(t.status(), "Loudness 40");
    assert!(t.listen(4_800) > 0.01);
    assert_eq!(t.chosen(), [(60, 0, STEP)]);
    assert!(t.undo());
    assert_eq!(t.velocities(), [80; 3]);
    assert!(t.redo());
    t.undo();
    assert!(!t.undo(), "it was one step");
    // The ends.
    for (height, velocity) in [(-90.0, 127), (900.0, 1)] {
        let from = t.on_bar(0, 80);
        t.drag(from, [from[0], from[1] + height]);
        assert_eq!(t.velocities()[0], velocity);
        t.undo();
    }
}

#[test]
fn chosen_notes_change_by_the_same_amount() {
    let mut t = shaped().expanded();
    t.drag(t.on_bar(0, 80), t.on_bar(0, 20));
    t.shortcut('a');
    let from = t.on_bar(0, 20);
    t.down(from);
    // Too far, and back.
    t.to([from[0], from[1] - 500.0]);
    t.to([from[0], from[1] + 500.0]);
    let to = t.on_bar(0, 20 + 1);
    t.to([from[0], t.areas()[1].y + 72.0 - 66.0 * 50.0 / 127.0]);
    t.up(to);
    assert_eq!(t.velocities(), [50, 110, 110], "the differences came back");
    assert_eq!(t.chosen().len(), 3);
    t.undo();
    assert_eq!(t.velocities(), [20, 80, 80]);
    // One that is not chosen changes alone.
    t.click(60, 0);
    t.drag(t.on_bar(1, 80), t.on_bar(1, 100));
    assert_eq!(t.velocities().iter().filter(|v| **v == 100).count(), 1);
    assert_eq!(t.velocities()[0], 20);
}

#[test]
fn a_click_on_a_bar_only_chooses_its_note() {
    let mut t = shaped().expanded();
    t.shortcut('a');
    let point = t.on_bar(0, 60);
    t.drag(point, point);
    assert_eq!(t.chosen(), [(60, 0, STEP)]);
    assert_eq!(t.listen(4_800), 0.0);
    assert!(!t.undo(), "nothing has changed");
}

#[test]
fn a_drag_beside_the_bars_sets_each_one_it_passes() {
    let mut t = shaped().expanded();
    let [_, area] = t.areas();
    let left = t.on_bar(0, 30)[0] + 60.0;
    let height = |velocity: u8| area.y + area.h - f32::from(velocity) / 127.0 * 66.0;
    t.down([left, height(30)]);
    assert_eq!(
        t.status(),
        "Drag a note or its edge. Right-click for more, or Option-right-click to cut it."
    );
    let right = area.x + area.w - 5.0;
    t.to([right, height(30)]);
    assert_eq!((t.velocities(), t.status()), (vec![80; 3], "Loudness 30"));
    t.to([area.x - 90.0, height(120)]);
    t.up([area.x - 90.0, height(120)]);
    let after = t.velocities();
    assert!((115..=120).contains(&after[0]), "{after:?}");
    assert!(
        after[1] == after[2] && (90..105).contains(&after[1]),
        "{after:?}"
    );
    assert_eq!(t.chosen(), [], "what is chosen stays");
    assert!(t.listen(4_800) > 0.05);
    assert!(t.undo());
    assert_eq!(t.velocities(), [80; 3]);
    assert!(!t.undo());
}

#[test]
fn escape_and_undo_only_cancel_a_change_of_loudness() {
    for undo in [false, true] {
        let mut t = shaped().expanded();
        t.click(64, 8);
        t.down(t.on_bar(0, 80));
        t.to(t.on_bar(0, 10));
        // Editing waits for the drag.
        t.key_with(Key::Up, COMMAND);
        t.shortcut('u');
        if undo {
            assert!(t.undo());
        } else {
            t.key(Key::Escape);
        }
        assert!(!t.status().starts_with("Loudness"));
        assert_eq!(t.bars()[0].h, 80.0 / 127.0 * 66.0);
        assert_eq!(t.chosen(), [(64, 8 * STEP, 9 * STEP)]);
        t.up(t.on_bar(0, 10));
        assert_eq!(t.velocities(), [80; 3]);
        assert_eq!(t.areas()[1].h, 72.0, "the panel is still expanded");
        assert!(!t.undo());
    }
}

#[test]
fn a_cancelled_change_of_loudness_leaves_no_message() {
    let mut t = shaped().expanded();
    t.down(t.on_bar(0, 80));
    t.to(t.on_bar(0, 10));
    assert_eq!(t.status(), "Loudness 10");
    t.send(Event::PointerCancel);
    assert!(!t.status().starts_with("Loudness"));
    assert_eq!(t.velocities(), [80; 3]);
}

#[test]
fn command_and_arrows_change_loudness() {
    let mut t = shaped();
    t.key_with(Key::Up, COMMAND);
    assert!(!t.undo(), "none is chosen");
    t.click(60, 0);
    t.key_with(Key::Down, COMMAND);
    assert_eq!(
        (t.velocities(), t.status()),
        (vec![75, 80, 80], "Loudness 75")
    );
    assert!(t.listen(4_800) > 0.05, "it is played once");
    t.shortcut('a');
    t.key_with(Key::Up, COMMAND);
    assert_eq!(t.velocities(), [80, 85, 85]);
    assert!(t.undo());
    assert_eq!(t.velocities(), [75, 80, 80]);
    // A held key is one step, and stops at the end.
    t.shortcut('a');
    for repeat in [false].into_iter().chain([true; 30]) {
        t.send(Event::KeyDown {
            key: Key::Up,
            modifiers: COMMAND,
            repeat,
        });
    }
    assert_eq!((t.velocities(), t.status()), (vec![127; 3], "Loudness 127"));
    assert!(t.undo());
    assert_eq!(t.velocities(), [75, 80, 80]);
    for _ in 0..30 {
        t.key_with(Key::Down, COMMAND);
    }
    assert_eq!(t.velocities(), [1; 3]);
}

#[test]
fn the_next_note_is_as_loud_as_was_last_set() {
    let last = |t: &Test| t.velocities().last().copied();
    let mut t = shaped().expanded();
    t.click(60, 0);
    t.key_with(Key::Down, COMMAND);
    t.click(60, 20);
    assert_eq!(last(&t), Some(75));
    t.drag(t.on_bar(0, 75), t.on_bar(0, 33));
    t.click(60, 24);
    assert_eq!(last(&t), Some(33));
    let [x, y] = t.on_bar(0, 90);
    t.drag([x + 30.0, y], [x, y]);
    t.click(60, 28);
    assert_eq!(last(&t), Some(90));
}

#[test]
fn bars_line_up_with_their_notes() {
    let mut t = shaped().expanded();
    let line_up = |t: &Test, count: usize| {
        let [grid, area] = t.areas();
        let cells = [0, 8, 8].map(|step| t.cell(60, step).x + 1.5);
        let mut cells = cells.to_vec();
        cells.retain(|x| x + 5.0 > grid.x && *x < grid.x + grid.w);
        assert_eq!(cells.len(), count);
        let bars = t.bars();
        assert_eq!(bars.iter().map(|bar| bar.x).collect::<Vec<_>>(), cells);
        assert!(
            bars.iter()
                .all(|bar| bar.w == 5.0 && bar.y + bar.h == area.y + area.h)
        );
    };
    line_up(&t, 3);
    let point = t.point(60, 8, 0.5);
    let amount = [3.0, 1.0];
    t.send(Event::Zoom { point, amount });
    line_up(&t, 2);
    t.scroll([-900.0, 0.0]);
    line_up(
        &t,
        if t.cell(60, 8).x < t.areas()[0].x + t.areas()[0].w {
            3
        } else {
            1
        },
    );
    // The scroll bar is still below them.
    let [grid, area] = t.areas();
    let before = t.cell(60, 0).x;
    let y = area.y + area.h + 4.0;
    t.drag([grid.x + 20.0, y], [grid.x + 120.0, y]);
    assert!(t.cell(60, 0).x < before);
    assert_eq!(t.velocities(), [80; 3]);
}

#[test]
fn notes_are_as_faint_as_they_are_soft() {
    let mut t = shaped();
    let [note] = drawn(&t, Theme::Charcoal.track_note(0, 80))[..1] else {
        unreachable!()
    };
    assert!(note.w > 5.0);
    t.click(60, 0);
    t.key_with(Key::Up, COMMAND);
    assert_eq!(drawn(&t, Theme::Charcoal.chosen_note_at(85)).len(), 1);
    t.key(Key::Escape);
    assert_eq!(drawn(&t, Theme::Charcoal.track_note(0, 85)).len(), 1);
}

#[test]
fn notes_have_the_colour_of_their_track() {
    let mut t = Test::with_three();
    let color = |t: &Test, place: usize| t.infos()[place].color;
    let own = |t: &Test, place: usize| {
        let theme = Theme::Charcoal;
        let notes = |t: &Test, color| {
            let note = drawn(t, theme.track_note(color, 100));
            note.iter().filter(|note| note.y > t.grid().y).count()
        };
        let own = color(t, place);
        assert_eq!(notes(t, own), 1, "track {place}");
        let others = (0..fq_ui::look::TRACKS).filter(|other| *other != own);
        assert_eq!(others.map(|other| notes(t, other)).sum::<usize>(), 0);
    };
    for place in [0, 2, 1] {
        t.click_clip(place);
        own(&t, place);
    }
    // The outline of a new note too.
    let point = t.at(65, 4 * STEP + 10);
    t.to(point);
    let outline = Theme::Charcoal.faint_track_note(color(&t, 1));
    assert_eq!(drawn(&t, outline).len(), 1);
    // The colour can change without the notes, and undo brings it back.
    let id = t.ids()[1];
    let old = color(&t, 1);
    let mut info = t.infos()[1].clone();
    info.color = 6;
    t.studio.apply(Command::ChangeTrack(id, info));
    t.studio.refresh();
    own(&t, 1);
    assert_eq!(color(&t, 1), 6);
    assert!(t.undo());
    assert_eq!(color(&t, 1), old);
    own(&t, 1);
}

#[test]
fn another_song_still_shows_loudness() {
    let mut t = shaped().expanded();
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.areas()[1].h, 72.0);
    t.key(Key::Escape);
    assert_eq!(t.areas()[1].h, 0.0);
}

// Quantise.

#[test]
fn quantise_tidies_every_note_or_the_chosen_ones() {
    let before = [
        (60, 100, STEP),
        (62, 4 * STEP - 900, 5 * STEP),
        (64, 9 * STEP + 300, 10 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.click_on(t.studio.ids.quantise);
    let tidy = |i: usize, line: i64| {
        let (pitch, start, end) = before[i];
        (pitch, line * STEP, line * STEP + end - start)
    };
    assert_eq!(t.ticks(), [tidy(0, 0), tidy(1, 4), tidy(2, 9)]);
    assert_eq!(t.listen(4_800), 0.0);
    // The button does not keep the keyboard, so Space plays.
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.undoes_to(&before);
    // Without Snap too, and only what is chosen.
    t.click_on(t.studio.ids.snap);
    t.click(62, 4);
    t.shortcut('u');
    assert_eq!(t.ticks(), [before[0], tidy(1, 4), before[2]]);
    assert_eq!(t.chosen(), [tidy(1, 4)]);
    assert!(t.described().ends_with("note"), "the keyboard follows it");
    t.undoes_to(&before);
    // Another grid.
    t.key(Key::Home);
    t.choose_grid(GridSize::Quarter);
    t.key(Key::Right);
    t.key(Key::Left);
    t.key(Key::Down);
    t.shortcut('u');
    let starts: Vec<_> = t.ticks().iter().map(|(_, start, _)| *start).collect();
    assert_eq!(starts, [0, 4 * STEP, 8 * STEP]);
}

#[test]
fn quantise_says_how_many_notes_moved() {
    let before = [
        (60, 100, STEP),
        (62, 4 * STEP - 900, 5 * STEP),
        (64, 9 * STEP, 10 * STEP),
    ];
    let mut t = Test::with_notes(&before);
    t.resize((1280.0, 800.0));
    let said = |t: &Test, text: &str| {
        assert_eq!((t.help().as_deref(), t.status()), (Some(text), text));
    };
    t.click_on(t.studio.ids.quantise);
    said(&t, "Moved 2 notes to the 1/16 grid.");
    assert!(matches!(t.studio.wake(), Wake::After(_)));
    t.leave();
    said(&t, "Moved 2 notes to the 1/16 grid.");
    t.rest();
    assert_eq!(t.help(), None);
    t.undo();
    // Only what is chosen, by keys.
    t.click(62, 4);
    t.shortcut('u');
    said(&t, "Moved 1 note to the 1/16 grid.");
    t.key(Key::Escape);
    assert_eq!(t.help(), None);
    // From "More", when the button does not fit.
    t.undo();
    let tabs = t.studio.tree.rect(t.studio.ids.tabs).w;
    t.resize((tabs + 24.0 + 16.0 + 316.0, 420.0));
    assert!(!t.is_visible(t.studio.ids.quantise));
    t.choose_action(NoteAction::Quantise);
    said(&t, "Moved 2 notes to the 1/16 grid.");
    // A note that was only made shorter did not move.
    let mut t = Test::with_notes(&[(60, 0, STEP + 200), (60, STEP + 300, 2 * STEP)]);
    t.shortcut('u');
    said(&t, "Moved 1 note to the 1/16 grid.");
    assert_eq!(t.ticks()[0], (60, 0, STEP));
}

#[test]
fn quantise_says_when_there_is_nothing_to_do() {
    let mut t = Test::new();
    let quantise = t.studio.ids.quantise;
    t.shortcut('u');
    assert!(t.status().starts_with("Click the grid"), "an empty song");
    t.click_on(quantise);
    assert!(t.status().starts_with("Click the grid"));
    t.click(60, 0);
    t.click_on(quantise);
    assert_eq!(t.status(), ON_GRID);
    assert_eq!(t.help().as_deref(), Some(ON_GRID));
    // The window sends this whenever another app comes to the front.
    t.send(Event::PointerCancel);
    assert_eq!(t.status(), ON_GRID);
    t.undoes_to(&[]);
    // Two that share a line, of which one has it.
    let mut t = Test::with_notes(&[(60, 0, 100), (60, 200, 300)]);
    t.shortcut('u');
    assert_eq!(t.status(), NONE_CAN_MOVE);
    assert_eq!(t.help().as_deref(), Some(NONE_CAN_MOVE));
    let before = t.ticks();
    t.undo();
    assert_eq!(t.ticks(), before);
}

// Everything together.

#[test]
fn another_song_keeps_the_grid_and_snap() {
    let mut t = Test::new();
    t.choose_grid(GridSize::EighthTriplet);
    t.click_on(t.studio.ids.snap);
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let point = t.at(60, STEP);
    t.drag(point, point);
    let (_, start, end) = t.ticks()[0];
    assert!((start - STEP).abs() < 100, "snap is still off");
    assert_eq!(end - start, GridSize::EighthTriplet.ticks());
}

/// As many as a song can have, with four in each step of each row.
fn most_notes() -> Vec<(u8, i64, i64)> {
    (0..Song::MOST_NOTES as i64)
        .map(|i| (i, i % 128 * (STEP / 4)))
        .map(|(i, start)| ((i / 128) as u8, start, start + 100))
        .collect()
}

#[test]
fn a_full_song_takes_no_more_notes() {
    let mut t = Test::with_notes(&most_notes());
    t.to(t.at(64, STEP / 8));
    assert_eq!(t.faint(), [], "no outline promises one");
    let point = t.at(64, STEP / 8);
    t.down(point);
    t.up(point);
    assert_eq!(t.listen(4_800), 0.0);
    assert_eq!(t.ticks().len(), Song::MOST_NOTES);
}

#[test]
fn random_gestures_keep_the_screen_and_the_song_together() {
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = move |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as usize
    };
    let mut t = Test::new().walled();
    // The grid keeps the height that these gestures were written for.
    t.resize((1000.0, 732.0));
    let grid = t.studio.tree.rect(t.studio.ids.roll);
    for turn in 0..400 {
        if turn % 40 == 0 {
            t.choose_grid(GridSize::ALL[random(GridSize::ALL.len())]);
            t.click_on(t.studio.ids.snap);
        }
        // A few rows near the middle, so that notes meet.
        let mut point = || {
            let x = grid.x + random(grid.w as usize) as f32;
            [x, grid.y + grid.h / 2.0 + random(70) as f32]
        };
        let [from, middle, to] = [point(), point(), point()];
        let before = t.ticks();
        match random(13) {
            0 => t.right_click(from),
            1 => {
                let keys = [Key::Left, Key::Right, Key::Up, Key::Down];
                let held = [NONE, SHIFT, OPTION, OPTION_SHIFT][random(4)];
                t.key_with(keys[random(4)], held);
            }
            8 => t.drag_with(from, to, SHIFT),
            9 => {
                t.shortcut(['a', 'c', 'v', 'x', 'd', 'u'][random(6)]);
            }
            10 => {
                // Loudness, which leaves every note where it is.
                t.key_with([Key::Up, Key::Down][random(2)], COMMAND);
                assert_eq!(t.ticks(), before, "turn {turn}");
            }
            what => {
                t.down(from);
                t.to(middle);
                t.hold([NONE, COMMAND, OPTION][random(3)]);
                t.to(to);
                assert_eq!(t.ticks(), before, "turn {turn}");
                if what == 2 {
                    t.key(Key::Escape);
                    assert_eq!(t.on_screen(), before, "turn {turn}");
                }
                let promised = t.on_screen();
                t.up(to);
                assert_eq!(t.ticks(), promised, "turn {turn}");
            }
        }
        let after = t.ticks();
        assert_eq!(t.on_screen(), after, "turn {turn}");
        if after != before {
            assert!(t.undo());
            assert_eq!(t.ticks(), before, "turn {turn}");
            assert!(t.redo());
            assert_eq!(t.ticks(), after, "turn {turn}");
        }
    }
    assert!(t.ticks().len() > 5);
}

/// A song whose only clip repeats half a bar so often that it has room for one more note.
fn nearly_too_much_to_play() -> Test {
    let mut song = Song::default();
    let (track, _) = song.tracks().next().unwrap();
    song.apply(Command::RemoveClip(ClipId::new(0))).unwrap();
    let times = ClipTimes::new(0, 8 * STEP)
        .with_edges(0, 8_000 * STEP)
        .unwrap();
    let notes = (0..130).map(|i| {
        let note = Note {
            pitch: (i % 65) as u8,
            start: (i / 65) as i64 * STEP / 2,
            length: STEP / 2,
            velocity: 80,
        };
        (NoteId::new(i), note)
    });
    let clip = Box::new(Clip::new(times).with_notes(notes));
    song.apply(Command::AddClip(track, ClipId::new(1), clip))
        .unwrap();
    assert_eq!(song.room_in(ClipId::new(1)), 1);
    let mut t = Test::new();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t
}

#[test]
fn repeats_can_leave_no_room_for_copies() {
    let mut t = nearly_too_much_to_play();
    let before = t.ticks();
    t.shortcut('a');
    assert_eq!(t.chosen().len(), 130);
    t.shortcut('d');
    assert_eq!(t.status(), FULL);
    assert_eq!((t.ticks(), t.chosen().len()), (before.clone(), 130));
    t.shortcut('c');
    t.key(Key::Home);
    t.key(Key::Right);
    t.key(Key::Right);
    t.shortcut('v');
    assert_eq!(t.status(), FULL);
    assert_eq!(t.ticks(), before);
    // One more still fits, and then none.
    t.click(64, 1);
    assert_eq!(t.ticks().len(), 131);
    t.to(t.at(63, STEP));
    assert_eq!(t.faint(), [], "no outline promises one");
    t.click(63, 1);
    assert_eq!(t.ticks().len(), 131);
}

/// A clip can have notes after the loop, but nobody can see those.
#[test]
fn choosing_all_leaves_out_notes_after_the_loop() {
    let seen = [(60, 0, STEP), (62, LOOP - STEP, LOOP + 3 * STEP)];
    let after = [
        (60, LOOP, LOOP + STEP),
        (64, LOOP + 9 * STEP, LOOP + 12 * STEP),
    ];
    let both = |seen: &[(u8, i64, i64)]| {
        let mut all = [seen, &after[..]].concat();
        all.sort_by_key(|(pitch, start, _)| (*start, *pitch));
        all
    };
    let mut t = Test::with_notes(&both(&seen));
    let before = t.ticks();
    t.shortcut('a');
    assert_eq!(t.chosen(), seen);
    t.key(Key::Delete);
    let left = t.ticks();
    assert_eq!(left.len(), 2);
    assert!(after.iter().all(|note| left.contains(note)));
    // Now there is nothing to choose.
    assert!(!t.usable().contains(&NoteAction::ChooseAll));
    t.shortcut('a');
    t.key(Key::Delete);
    assert_eq!(t.ticks(), left);
    t.undo();
    assert_eq!(t.ticks(), before);
    // Nor do the arrow keys reach them.
    t.choose_grid(GridSize::Bar);
    t.key(Key::Home);
    for _ in 0..4 {
        t.key_with(Key::Right, SHIFT);
        assert!(t.chosen().iter().all(|note| seen.contains(note)));
    }
}

#[test]
fn a_track_without_a_clip_takes_no_copies() {
    let mut t = played();
    t.shortcut('c');
    t.studio.apply(Command::RemoveClip(ClipId::new(0)));
    let empty = t.studio.song().clone();
    t.key(Key::Home);
    for letter in ['v', 'd', 'a', 'x', 'v'] {
        t.shortcut(letter);
    }
    t.key(Key::Enter);
    t.key(Key::Delete);
    t.click(60, 3);
    assert_eq!(*t.studio.song(), empty);
}

#[test]
fn quantise_leaves_out_notes_after_the_loop() {
    // The clip ends just after a line, so the line nearest to the second note is inside it.
    let length = 31 * STEP + 200;
    let hidden = (62, 31 * STEP + 300, 33 * STEP);
    let mut t = Test::with_notes(&[(60, 100, STEP), hidden]);
    let times = ClipTimes::new(0, length);
    t.studio
        .apply(Command::ChangeClip(ClipId::new(0), TrackId::new(0), times));
    t.studio.history.end_step();
    t.click_on(t.studio.ids.quantise);
    assert_eq!(t.ticks(), [(60, 0, STEP - 100), hidden]);
    // Nor does the keyboard reach it.
    t.key(Key::Home);
    t.key(Key::End);
    t.key(Key::Up);
    t.key(Key::Up);
    t.key(Key::Delete);
    assert!(t.ticks().contains(&hidden));
    // With only that one left, there is nothing to tidy.
    t.studio.apply(Command::RemoveNote(NoteId::new(0)));
    t.key(Key::Left);
    assert!(!t.usable().contains(&NoteAction::Quantise));
}

/// In a very short clip, the grid also shows what is after it.
#[test]
fn nothing_after_a_short_loop_can_be_changed() {
    let seen = (60, 0, STEP);
    // The edges of a very narrow note can also be held from beside it.
    let hidden = [(60, STEP, 2 * STEP), (64, STEP, STEP + STEP / 32)];
    let mut t = Test::with_notes(&[seen, hidden[0], hidden[1]]).expanded();
    let times = ClipTimes::new(0, STEP);
    t.studio
        .apply(Command::ChangeClip(ClipId::new(0), TrackId::new(0), times));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    let after = |t: &Test| hidden.iter().all(|note| t.ticks().contains(note));

    // They are in sight, but a right click leaves them alone.
    let point = t.at(60, STEP + STEP / 2);
    let grid = t.grid();
    assert!(point[0] < grid.x + grid.w);
    t.right_click(point);
    assert_eq!(*t.studio.song(), before);
    // Only the note in the loop has a bar for its loudness.
    assert_eq!(t.bars().len(), 1);
    // A drag from the end of the loop draws, instead of holding the note after it.
    t.drag(t.at(64, STEP - STEP / 64), t.at(64, STEP / 8));
    assert!(after(&t), "{:?}", t.ticks());
    // The note in the loop still changes.
    t.right_click(t.at(60, STEP / 2));
    t.choose_context("Delete");
    assert!(after(&t) && !t.ticks().contains(&seen));
}

// Draw off, which is how the app opens. The tests above are for Draw on.

impl Test {
    /// These notes, with Draw off.
    fn opened_with(notes: &[(u8, i64, i64)]) -> Self {
        let mut t = Self::with_notes(notes);
        t.run(ActionId::Draw);
        assert!(!t.roll().draws());
        t
    }

    /// The same on a drum track.
    pub(super) fn opened_drums_with(notes: &[(u8, i64, i64)]) -> Self {
        let mut t = Self::as_opened(None);
        t.run(ActionId::AddTrack(drum_kit::ID));
        t.run(ActionId::Steps);
        for &(pitch, start, _) in notes {
            t.double_click_at(t.at(pitch, start + STEP / 2));
        }
        assert_eq!(t.drum_hits().len(), notes.len());
        t
    }

    fn drum_hits(&self) -> Vec<(u8, i64)> {
        let notes = self.on_screen().into_iter();
        notes.map(|(pitch, start, _)| (pitch, start)).collect()
    }

    fn run(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// A press that is one of several quick ones.
    fn down_again(&mut self, point: [f32; 2], clicks: u32) {
        self.send(Event::PointerDown {
            point,
            clicks,
            modifiers: NONE,
        });
    }

    pub fn double_click_at(&mut self, point: [f32; 2]) {
        for clicks in [1, 2] {
            self.down_again(point, clicks);
            self.up(point);
        }
    }

    /// How many boxes for choosing notes are drawn.
    fn boxes(&self) -> usize {
        drawn(self, Theme::Charcoal.accent().with_opacity(0.15)).len()
    }
}

#[test]
fn one_click_adds_nothing_and_two_add_a_note() {
    let mut t = Test::as_opened(None);
    let point = t.at(60, 4 * STEP + STEP / 2);
    t.drag(point, point);
    assert_eq!(t.notes(), []);
    t.double_click_at(point);
    assert_eq!(t.notes(), [(60, 4, 1)]);
    assert_eq!(t.chosen(), [(60, 4 * STEP, 5 * STEP)]);
    assert!(t.undo());
    assert_eq!(t.notes(), []);
}

#[test]
fn a_double_click_and_a_drag_set_the_length() {
    let mut t = Test::as_opened(None);
    let [from, to] = [4, 7].map(|step| t.at(60, step * STEP + STEP / 2));
    t.drag(from, from);
    t.down_again(from, 2);
    t.to(to);
    t.up(to);
    assert_eq!(t.notes(), [(60, 4, 4)]);
    assert!(t.undo());
    assert_eq!(t.notes(), []);
}

#[test]
fn a_double_click_removes_a_note() {
    let notes = [(60, 0, 4 * STEP), (64, 0, 4 * STEP)];
    let mut t = Test::opened_with(&notes);
    t.shortcut('a');
    t.double_click_at(t.at(60, 2 * STEP));
    assert_eq!(t.ticks(), notes[1..]);
    assert!(t.undo());
    assert_eq!(t.ticks(), notes);
    // Its edge is part of it.
    t.double_click_at(t.at(60, 4 * STEP - STEP / 8));
    assert_eq!(t.ticks(), notes[1..]);
}

#[test]
fn a_double_click_beside_a_note_leaves_it() {
    // So short that its edges reach outside it.
    let notes = [(60, STEP, STEP + STEP / 16)];
    let mut t = Test::opened_with(&notes);
    let [x, y] = t.at(60, STEP + STEP / 16);
    t.double_click_at([x + 1.0, y]);
    assert_eq!(t.ticks(), notes);
}

#[test]
fn a_quick_second_press_can_still_move_a_note() {
    let mut t = Test::opened_with(&[(60, 0, 4 * STEP)]);
    // High enough for the pitches that it drags to, below the line over the grid.
    t.resize((1000.0, 732.0));
    let [from, to] = [(60, 2), (62, 6)].map(|(pitch, step)| t.at(pitch, step * STEP));
    t.drag(from, from);
    t.down_again(from, 2);
    t.to(to);
    t.up(to);
    assert_eq!(t.ticks(), [(62, 4 * STEP, 8 * STEP)]);
    // Coming back to where it began is not a double click either.
    let away = t.at(70, 6 * STEP);
    t.drag(to, to);
    t.down_again(to, 2);
    t.to(away);
    t.to(to);
    t.up(to);
    assert_eq!(t.ticks(), [(62, 4 * STEP, 8 * STEP)]);
}

#[test]
fn more_quick_clicks_keep_the_new_note() {
    let mut t = Test::as_opened(None);
    let point = t.at(60, 4 * STEP + STEP / 2);
    for clicks in 1..=5 {
        t.down_again(point, clicks);
        t.up(point);
    }
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn a_drag_from_empty_space_chooses_only_what_it_touches() {
    let notes = [
        (60, 4 * STEP, 5 * STEP),
        (62, 6 * STEP, 7 * STEP),
        (64, 12 * STEP, 13 * STEP),
    ];
    let mut t = Test::opened_with(&notes);
    let last = t.at(64, 12 * STEP + STEP / 2);
    t.drag(last, last);
    assert_eq!(t.chosen(), notes[2..]);
    let [from, to] = [t.at(63, 2 * STEP), t.at(59, 8 * STEP)];
    t.down(from);
    assert_eq!((t.chosen(), t.boxes()), (vec![], 0));
    t.to(to);
    assert_eq!((t.chosen(), t.boxes()), (notes[..2].to_vec(), 1));
    t.up(to);
    assert_eq!((t.chosen(), t.boxes()), (notes[..2].to_vec(), 0));
    assert_eq!(t.ticks(), notes);
    // With Shift, the others stay chosen.
    t.drag(last, last);
    t.drag_with(from, to, SHIFT);
    assert_eq!(t.chosen(), notes);
}

#[test]
fn a_shaky_click_is_not_a_box() {
    let notes = [(60, 4 * STEP, 5 * STEP)];
    let mut t = Test::opened_with(&notes);
    let [x, y] = t.at(60, 4 * STEP);
    let from = [x - 7.0, y];
    t.down(from);
    // Near where it began, even over the note.
    t.to([from[0] + 2.0, y + 2.0]);
    assert_eq!((t.chosen(), t.boxes()), (vec![], 0));
    t.to([x + 1.0, y + 2.0]);
    assert_eq!((t.chosen(), t.boxes()), (notes.to_vec(), 1));
    // It stays a box, even back where it began.
    t.to([from[0] + 1.0, y + 1.0]);
    assert_eq!((t.chosen(), t.boxes()), (vec![], 1));
}

#[test]
fn escape_during_a_box_brings_back_what_was_chosen() {
    let notes = [(60, 4 * STEP, 5 * STEP), (64, 12 * STEP, 13 * STEP)];
    let mut t = Test::opened_with(&notes);
    let last = t.at(64, 12 * STEP + STEP / 2);
    t.drag(last, last);
    t.down(t.at(61, 2 * STEP));
    t.to(t.at(59, 8 * STEP));
    assert_eq!(t.chosen(), notes[..1]);
    t.key(Key::Escape);
    assert_eq!((t.chosen(), t.boxes()), (notes[1..].to_vec(), 0));
    t.to(t.at(59, 14 * STEP));
    assert_eq!((t.chosen(), t.boxes()), (notes[1..].to_vec(), 0));
}

#[test]
fn a_box_can_reach_past_what_is_in_sight() {
    let notes = [(60, 4 * STEP, 5 * STEP), (60, 31 * STEP, LOOP)];
    let mut t = Test::opened_with(&notes);
    (0..4).for_each(|_| {
        t.shortcut('=');
    });
    t.scroll([-5000.0, 0.0]);
    let grid = t.grid();
    let from = t.at(61, 2 * STEP);
    let outside = [grid.x + grid.w + 30.0, t.at(59, 0)[1]];
    t.down(from);
    for _ in 0..400 {
        t.to(outside);
    }
    t.up(outside);
    assert_eq!(t.chosen(), notes);
}

#[test]
fn paste_goes_where_you_click() {
    let note = (60, 0, STEP);
    let mut t = Test::opened_with(&[note]);
    t.shortcut('a');
    t.shortcut('c');
    let point = t.at(64, 8 * STEP + STEP / 2);
    t.drag(point, point);
    assert_eq!(t.chosen(), []);
    t.shortcut('v');
    assert_eq!(t.ticks(), [note, (60, 8 * STEP, 9 * STEP)]);
    assert!(t.undo());
    // A box leaves that place alone. Pasting moved it on by a step.
    t.drag(t.at(70, 16 * STEP), t.at(68, 20 * STEP));
    t.shortcut('v');
    assert_eq!(t.ticks(), [note, (60, 9 * STEP, 10 * STEP)]);
}

#[test]
fn only_draw_shows_where_a_click_would_add_a_note() {
    let mut t = Test::as_opened(None);
    let point = t.at(60, 4 * STEP + STEP / 2);
    t.to(point);
    assert_eq!(t.faint(), []);
    t.shortcut('b');
    assert_eq!(t.faint().len(), 1);
}

#[test]
fn drums_work_the_same_with_draw_off() {
    let mut t = Test::opened_drums_with(&[(36, 0, 0), (38, 4 * STEP, 0)]);
    let [kick, snare] = [t.at(36, STEP / 2), t.at(38, 4 * STEP + STEP / 2)];
    let empty = t.at(36, 8 * STEP + STEP / 2);
    t.drag(empty, empty);
    assert_eq!(t.drum_hits(), [(36, 0), (38, 4 * STEP)]);
    assert_eq!(t.chosen().len(), 0);
    t.drag(empty, [kick[0], snare[1]]);
    assert_eq!(t.chosen().len(), 2);
    t.double_click_at(t.at(36, STEP / 4));
    assert_eq!(t.drum_hits(), [(38, 4 * STEP)]);
    assert!(t.undo());
    t.double_click_at(empty);
    assert_eq!(t.drum_hits().len(), 3);
    assert!(t.undo());
    assert_eq!(t.drum_hits(), [(36, 0), (38, 4 * STEP)]);
}

#[test]
fn shift_and_a_box_add_to_the_chosen_drum_hits() {
    let mut t = Test::opened_drums_with(&[(36, 0, 0), (38, 4 * STEP, 0)]);
    let kick = t.at(36, STEP / 4);
    t.drag(kick, kick);
    assert_eq!(t.chosen().len(), 1);
    let [from, to] = [t.at(38, 3 * STEP), t.at(38, 6 * STEP)];
    t.drag_with(from, to, SHIFT);
    assert_eq!(t.chosen().len(), 2);
    // Without Shift, only what is in the box is chosen.
    t.drag(from, to);
    let chosen: Vec<_> = t.chosen().iter().map(|note| note.0).collect();
    assert_eq!(chosen, [38]);
    assert_eq!(t.drum_hits(), [(36, 0), (38, 4 * STEP)]);
}

#[test]
fn paste_goes_where_you_click_in_the_drums() {
    let mut t = Test::opened_drums_with(&[(36, 0, 0)]);
    t.shortcut('a');
    t.shortcut('c');
    let point = t.at(38, 8 * STEP + STEP / 2);
    t.drag(point, point);
    assert_eq!(t.chosen(), []);
    t.shortcut('v');
    assert_eq!(t.drum_hits(), [(36, 0), (36, 8 * STEP)]);
    assert!(t.undo());
    assert_eq!(t.drum_hits(), [(36, 0)]);
}

#[test]
fn a_full_song_takes_no_double_click_either() {
    let mut t = Test::opened_with(&most_notes());
    let before = t.ticks();
    t.double_click_at(t.at(64, STEP / 8));
    assert_eq!(t.ticks(), before);
}

#[test]
fn draw_stays_as_it_is_until_the_app_closes() {
    let mut t = Test::as_opened(None);
    assert!(!t.roll().draws());
    t.shortcut('b');
    assert!(t.roll().draws());
    t.click_on(t.studio.ids.draw);
    assert!(!t.roll().draws());
    t.click_on(t.studio.ids.draw);
    t.run(ActionId::AddTrack(drum_kit::ID));
    assert!(t.roll().draws(), "on another track");
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    assert!(t.roll().draws(), "in another song");
    // With it on, a double click adds one note and removes none.
    t.studio.layout(t.size, &mut t.text);
    let point = t.at(60, 4 * STEP + STEP / 2);
    t.double_click_at(point);
    t.double_click_at(point);
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn the_status_line_says_how_to_add_notes() {
    let mut t = Test::as_opened(None);
    let start = "to add a note, then press Space to play.";
    assert_eq!(t.status(), format!("Double-click the grid {start}"));
    t.shortcut('b');
    assert_eq!(t.status(), format!("Click the grid {start}"));
    t.click(60, 4);
    t.shortcut('b');
    t.key(Key::Escape);
    let off = "Double-click to add or remove a note. Drag across empty space to choose several.";
    assert_eq!(t.status(), off);
    t.run(ActionId::AddTrack(drum_kit::ID));
    t.run(ActionId::Steps);
    assert_eq!(t.status(), off);
    t.shortcut('b');
    assert_eq!(t.status(), "Drag a hit to move it. Right-click for more.");
}

#[test]
fn two_quick_clicks_must_hit_the_same_thing() {
    let note = (60, 4 * STEP, 5 * STEP);
    let mut t = Test::opened_with(&[note]);
    let [x, y] = t.at(60, 4 * STEP);
    // These are close enough together to count as a double click.
    let [beside, on] = [[x - 1.0, y], [x + 2.0, y]];
    t.drag(beside, beside);
    t.down_again(on, 2);
    t.up(on);
    assert_eq!((t.ticks(), t.chosen()), (vec![note], vec![note]));
    // And the other way.
    t.drag(on, on);
    t.down_again(beside, 2);
    t.up(beside);
    assert_eq!(t.ticks(), [note]);
    // Shift and a click, and then a click.
    t.down_with(on, SHIFT);
    t.up(on);
    t.down_again(on, 2);
    t.up(on);
    assert_eq!(t.ticks(), [note]);
}

#[test]
fn a_box_does_not_make_room_after_pasting_to_the_end() {
    let mut t = Test::opened_with(&[(60, 0, 16 * STEP)]).walled();
    t.shortcut('a');
    t.shortcut('c');
    let point = t.at(60, 16 * STEP + STEP / 2);
    t.drag(point, point);
    t.shortcut('v');
    let full = t.ticks();
    assert_eq!(full, [(60, 0, 16 * STEP), (60, 16 * STEP, LOOP)]);
    t.drag(t.at(62, 2 * STEP), t.at(59, 20 * STEP));
    assert_eq!(t.chosen(), full);
    t.shortcut('v');
    assert_eq!(t.ticks(), full);
}

#[test]
fn space_still_plays_after_a_click_on_draw() {
    let mut t = Test::as_opened(None);
    t.click_on(t.studio.ids.draw);
    t.key(Key::Space);
    assert!(t.studio.is_playing() && t.roll().draws());
}

// Cut here.

impl Test {
    fn cut_at(&mut self, point: [f32; 2]) {
        self.send(Event::SecondaryDown {
            point,
            modifiers: OPTION,
        });
    }
}

#[test]
fn option_right_click_cuts_a_note_at_the_nearest_grid_line() {
    let mut t = Test::with_notes(&[(60, 0, 4 * STEP)]);
    t.cut_at(t.at(60, 2 * STEP + STEP / 4));
    let cut = [(60, 0, 2 * STEP), (60, 2 * STEP, 4 * STEP)];
    assert_eq!(t.ticks(), cut);
    t.undoes_to(&[(60, 0, 4 * STEP)]);
}

#[test]
fn close_to_an_end_it_is_cut_at_the_first_or_last_line_inside() {
    for (pointer, line) in [(STEP / 4, STEP), (4 * STEP - STEP / 4, 3 * STEP)] {
        let mut t = Test::with_notes(&[(60, 0, 4 * STEP)]);
        t.cut_at(t.at(60, pointer));
        assert_eq!(t.ticks(), [(60, 0, line), (60, line, 4 * STEP)]);
    }
}

#[test]
fn without_snap_it_is_cut_where_the_pointer_is() {
    let mut t = Test::with_notes(&[(60, 0, 4 * STEP)]);
    t.studio.run(ActionId::Snap, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.cut_at(t.at(60, STEP + STEP / 2));
    let ticks = t.ticks();
    assert_eq!(ticks.len(), 2);
    assert_eq!(ticks[0].2, ticks[1].1);
    assert!((ticks[0].2 - STEP * 3 / 2).abs() < STEP / 8, "{ticks:?}");
}

#[test]
fn a_note_within_one_step_is_still_cut_and_a_tiny_one_is_not() {
    // No grid line crosses it, so it is cut at the pointer.
    let mut t = Test::with_notes(&[(60, 0, STEP)]);
    t.cut_at(t.at(60, STEP / 2));
    assert_eq!(t.ticks().len(), 2);
    // Both halves would be shorter than 1/128.
    let mut t = Test::with_notes(&[(60, 0, STEP / 8 + 1)]);
    t.cut_at(t.at(60, STEP / 16));
    assert_eq!(t.ticks(), [(60, 0, STEP / 8 + 1)]);
}

#[test]
fn both_halves_of_a_chosen_note_stay_chosen_and_keep_its_loudness() {
    let mut t = Test::with_notes(&[(60, 0, 4 * STEP)]);
    t.shortcut('a');
    t.cut_at(t.at(60, 2 * STEP));
    assert_eq!(t.chosen(), t.ticks());
    let loud = t.velocities();
    assert_eq!(loud.len(), 2);
    assert_eq!(loud[0], loud[1]);
}

#[test]
fn a_hit_is_not_cut() {
    let mut t = Test::new();
    t.add_with(1);
    // Notes, not steps.
    t.studio.run(ActionId::Steps, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.click(36, 0);
    let before = t.ticks();
    assert_eq!(before.len(), 1);
    t.cut_at(t.at(36, STEP / 2));
    assert_eq!(t.ticks(), before);
}

#[test]
fn each_half_of_a_cut_note_moves_as_it_did_there() {
    let mut t = Test::with_notes(&[(60, 0, 4 * STEP)]);
    let id = t.studio.song().notes().next().unwrap().0;
    let slide = vec![(0, 0), (4 * STEP, 400)];
    let set = Command::SetNoteMoves(id, fq_model::NoteMoveKind::Pitch, slide.clone());
    t.studio.apply(set);
    t.studio.refresh();
    let before = t.studio.song().clone();
    t.cut_at(t.at(60, 2 * STEP));
    let song = t.studio.song();
    let halves: Vec<_> = song
        .notes()
        .map(|(id, note)| {
            let moves = song.note_moves(id).expect("both halves move");
            (
                note.start,
                moves.points(fq_model::NoteMoveKind::Pitch).to_vec(),
            )
        })
        .collect();
    let first = (0, vec![(0, 0), (2 * STEP, 200)]);
    let second = (2 * STEP, vec![(0, 200), (2 * STEP, 400)]);
    assert!(
        halves.contains(&first) && halves.contains(&second),
        "{halves:?}"
    );
    assert!(t.undo());
    assert!(*t.studio.song() == before);
}

// Timing, which can be changed later.

/// Chooses a Timing in one of the ways that there are.
#[derive(Clone, Copy, Debug)]
enum By {
    Mouse,
    Keyboard,
    Find,
}

const WAYS: [By; 3] = [By::Mouse, By::Keyboard, By::Find];

/// Notes that were played near lines of the grid of 1/16, but not on them.
const NEAR: [(u8, i64, i64); 3] = [
    (60, 4_000, 9_000),
    (64, 2 * STEP - 4_000, 3 * STEP),
    (67, 4 * STEP, 6 * STEP),
];

impl Test {
    fn timing(&self) -> Option<Timing> {
        let clip = self.studio.tracks.clip.unwrap();
        self.studio.song().clip(clip).unwrap().timing()
    }

    /// What "More" has for Timing.
    fn timing_menu(&self) -> Vec<MenuItem> {
        let menu = self.studio.ids.note_menu;
        let items = self.studio.tree.get::<MenuButton>(menu).unwrap().items();
        // Those for a MIDI keyboard come after them: its touch, and its knobs and buttons.
        let end = items.len() - Touch::ALL.len() - 4;
        items[end - TIMINGS.len()..end].to_vec()
    }

    fn choose_timing(&mut self, strength: Option<u8>, by: By) {
        let up = TIMINGS.iter().rev().position(|other| *other == strength);
        let up = up.unwrap() + Touch::ALL.len() + 4;
        match by {
            By::Mouse => {
                self.click_on(self.studio.ids.note_menu);
                let (_, popup) = self.studio.tree.popup().expect("the menu is open");
                let bottom = popup.y + popup.h - 4.0;
                // The last items are out of sight if the window is low.
                self.send(Event::Scroll {
                    point: [popup.x + 30.0, popup.y + 30.0],
                    delta: [0.0, 1_000.0],
                });
                // Two lines that divide the groups are below these.
                let point = [popup.x + 30.0, bottom - 18.0 - 26.0 * (up as f32 + 0.5)];
                self.drag(point, point);
            }
            By::Keyboard => {
                self.click_on(self.studio.ids.note_menu);
                self.key(Key::End);
                (0..up).for_each(|_| self.key(Key::Up));
                self.key(Key::Enter);
            }
            By::Find => assert!(self.choose_in_box(ActionId::Timing(strength))),
        }
        self.studio.refresh();
    }

    /// The lines that show where notes are heard, as ticks from the start of the clip.
    fn heard_ticks(&self) -> Vec<i64> {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        let cell = self.cell(60, 0);
        let lines = self.roll().heard_lines_in(roll);
        let ticks = lines.iter().map(|line| {
            assert_eq!(line.w, 2.0);
            let steps = (line.x + 1.0 - cell.x) / cell.w;
            (steps * STEP as f32).round() as i64
        });
        let mut ticks: Vec<_> = ticks.collect();
        ticks.sort_unstable();
        ticks
    }
}

fn sixteenths(strength: u8) -> Option<Timing> {
    Some(Timing {
        grid: GridSize::Sixteenth,
        strength,
    })
}

#[test]
fn each_timing_can_be_chosen_in_every_way() {
    // Quantise has a button of its own, or is in the menu.
    for (width, folded) in [(1280.0, false), (560.0, true)] {
        for by in WAYS {
            let mut t = Test::with_notes(&NEAR);
            t.resize((width, 700.0));
            assert_eq!(!t.is_visible(t.studio.ids.quantise), folded);
            // As played is chosen already, so it comes last.
            for strength in [Some(50), Some(75), Some(100), None] {
                let before = t.studio.song().clone();
                t.choose_timing(strength, by);
                let timing = strength.and_then(sixteenths);
                assert_eq!(t.timing(), timing, "{by:?} {width}");
                let items = timing_items(Some(timing), true, &Shortcuts::default());
                assert_eq!(t.timing_menu(), items);
                let says = match strength {
                    None => "You now hear the notes as you played them.".into(),
                    Some(strength) => format!(
                        "Timing: {strength}% to the 1/16 grid. \
                         Your notes are kept as you played them."
                    ),
                };
                assert_eq!(t.status(), says);
                assert_eq!(t.ticks(), NEAR);
                let after = t.studio.song().clone();
                assert!(t.undo());
                assert!(*t.studio.song() == before, "it is one step");
                t.redo();
                assert!(*t.studio.song() == after);
            }
        }
    }
}

#[test]
fn the_timing_chosen_already_adds_no_step() {
    let mut t = Test::with_notes(&NEAR);
    t.run(ActionId::Timing(None));
    assert!(!t.studio.history.can_undo());
    t.run(ActionId::Timing(Some(75)));
    t.run(ActionId::Timing(Some(75)));
    assert!(t.undo());
    assert!(!t.studio.history.can_undo());
}

#[test]
fn a_timing_uses_the_grid_as_it_was_when_it_was_chosen() {
    let mut t = Test::with_notes(&NEAR);
    t.choose_grid(GridSize::EighthTriplet);
    t.run(ActionId::Timing(Some(100)));
    let first = Timing {
        grid: GridSize::EighthTriplet,
        strength: 100,
    };
    assert!(
        t.status()
            .starts_with("Timing: 100% to the 1/8 triplet grid.")
    );
    t.choose_grid(GridSize::Sixteenth);
    assert_eq!(t.timing(), Some(first));
    // The same strength again takes the grid as it is now.
    t.run(ActionId::Timing(Some(100)));
    assert_eq!(t.timing(), sixteenths(100));
    assert!(t.undo());
    assert_eq!(t.timing(), Some(first));
}

#[test]
fn a_strength_that_the_menu_does_not_have_has_no_tick() {
    let mut t = Test::with_notes(&NEAR);
    let clip = t.studio.tracks.clip.unwrap();
    t.studio.apply(Command::SetTiming(clip, sixteenths(60)));
    t.studio.refresh();
    let items = timing_items(None, true, &Shortcuts::default());
    assert_eq!(t.timing_menu(), items);
    assert_eq!(t.heard_ticks(), [1_600, 2 * STEP - 1_600]);
}

#[test]
fn a_timing_needs_a_clip_and_no_recording() {
    let action = ActionId::Timing(Some(50));
    let faint = |chosen| timing_items(chosen, false, &Shortcuts::default());
    let mut t = Test::new();
    // An empty clip can have one.
    assert_eq!(t.studio.refusal(action), None);
    t.run(action);
    assert_eq!(t.timing(), sixteenths(50));
    t.studio.toggle_recording();
    t.studio.refresh();
    assert_eq!(t.studio.refusal(action), Some("Stop recording first."));
    assert_eq!(t.timing_menu(), faint(Some(sixteenths(50))));
    t.run(ActionId::Timing(None));
    assert_eq!(t.timing(), sixteenths(50));
    t.studio.toggle_recording();
    t.studio.refresh();
    let id = t.studio.tracks.clip.unwrap();
    t.studio.apply(Command::RemoveClip(id));
    t.studio.refresh();
    assert_eq!(t.studio.refusal(action), Some("Choose a clip first."));
    assert_eq!(t.timing_menu(), faint(None));
    t.run(action);
}

#[test]
fn a_line_shows_where_each_note_is_heard() {
    let mut t = Test::with_notes(&NEAR);
    t.resize((1280.0, 800.0));
    let lines = |t: &Test| {
        let roll = t.studio.tree.rect(t.studio.ids.roll);
        t.roll().heard_lines_in(roll)
    };
    assert!(t.heard_ticks().is_empty());
    t.run(ActionId::Timing(Some(50)));
    // The last note is on the grid already.
    assert_eq!(t.heard_ticks(), [2_000, 2 * STEP - 2_000]);
    assert_eq!(t.on_screen(), NEAR, "notes stay where they were played");
    let note = drawn(&t, Theme::Charcoal.track_note(0, 80))[0];
    assert!(lines(&t).iter().all(|line| line.h == note.h));
    let shown = drawn(&t, Theme::Charcoal.text());
    assert!(lines(&t).iter().all(|line| shown.contains(line)));
    t.run(ActionId::Timing(Some(100)));
    assert_eq!(t.heard_ticks(), [0, 2 * STEP]);
    t.run(ActionId::Timing(None));
    assert!(t.heard_ticks().is_empty());
}

#[test]
fn a_line_closer_than_a_point_is_left_out() {
    // A point is this many ticks.
    let point = (STEP as f32 / Test::new().cell(60, 0).w) as i64;
    let mut t = Test::with_notes(&[(60, point - 10, STEP), (64, point + 10, STEP)]);
    t.run(ActionId::Timing(Some(100)));
    assert_eq!(t.heard_ticks().len(), 1);
}

#[test]
fn a_dragged_note_has_no_line_until_it_is_let_go() {
    let mut t = Test::with_notes(&NEAR);
    t.run(ActionId::Timing(Some(100)));
    assert_eq!(t.heard_ticks(), [0, 2 * STEP]);
    let from = t.at(60, 6_500);
    let to = t.at(62, 6_500);
    t.down_with(from, NONE);
    t.to(to);
    assert_eq!(t.heard_ticks(), [2 * STEP]);
    t.up(to);
    assert_eq!(t.heard_ticks(), [0, 2 * STEP]);
}

#[test]
fn steps_have_no_lines() {
    let mut t = Test::opened_drums_with(&[(36, 0, STEP)]);
    let (id, note) = t.studio.song().notes().next().unwrap();
    let late = Note {
        start: note.start + 2_000,
        ..note
    };
    t.studio.apply(Command::ChangeNote(id, late));
    t.run(ActionId::Timing(Some(100)));
    assert!(t.roll().is_drums() && !t.roll().shows_steps());
    assert_eq!(t.heard_ticks().len(), 1);
    t.run(ActionId::Steps);
    assert!(t.roll().shows_steps());
    assert!(t.heard_ticks().is_empty());
}

#[test]
fn a_timing_can_change_while_the_song_plays() {
    let mut t = Test::with_notes(&NEAR);
    t.key(Key::Space);
    for i in 0..200 {
        t.run(ActionId::Timing(TIMINGS[i % 4]));
        t.listen(1_024);
        t.studio.update();
        assert!(t.studio.is_playing());
    }
    t.key(Key::Space);
    assert!(t.is_silent());
}

#[test]
fn what_is_recorded_is_stored_as_it_was_played() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.command_shift_k();
    t.run(ActionId::Timing(Some(100)));
    t.shortcut('r');
    for letter in ['a', 's', 'd'] {
        t.wait(24_700);
        t.tap(letter);
    }
    t.shortcut('r');
    t.key(Key::Space);
    t.wait(6_000);
    let played = t.ticks();
    assert_eq!(played.len(), 3);
    let on_line = |start: i64| GridSize::Sixteenth.nearest(start) == start;
    assert!(played.iter().any(|(_, start, _)| !on_line(*start)));
    let clip = t.studio.tracks.clip.unwrap();
    let heard = t.studio.song().clip(clip).unwrap().heard_notes();
    assert!(heard.iter().all(|(_, note)| on_line(note.start)));
    // Saved, opened and taken off, every note is where it was played.
    t.save_as(folder.join("Loose.echea"));
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.open(folder.join("Loose.echea"));
    assert_eq!(t.timing(), sixteenths(100));
    t.run(ActionId::Timing(None));
    assert_eq!(t.ticks(), played);
    assert_eq!(t.timing(), None);
}

#[test]
fn an_export_has_the_timing_that_is_heard() {
    let folder = Folder::new();
    let mut t = folder.start();
    let clip = t.studio.tracks.clip.unwrap();
    for (pitch, start, end) in NEAR {
        let note = Note {
            pitch,
            start,
            length: end - start,
            velocity: 80,
        };
        let id = t.studio.song().new_note_id();
        t.studio.apply(Command::AddNote(clip, id, note));
    }
    let export = |t: &mut Test, name: &str| {
        t.export();
        t.export_to(folder.join(name));
        t.finish();
        std::fs::read(folder.join(name)).unwrap()
    };
    let loose = export(&mut t, "Loose.wav");
    t.run(ActionId::Timing(Some(100)));
    let tight = export(&mut t, "Tight.wav");
    assert!(tight != loose);
    let render = |t: &Test| {
        let sounds = fq_compiler::Sounds::default();
        let device = crate::sound::instrument;
        let song = t.studio.song();
        fq_compiler::render_offline(song, &sounds, 0, device, 48_000, 256, 24_000).unwrap()
    };
    // What plays is the same.
    t.key(Key::Space);
    let heard = t.device.record(24_000);
    t.key(Key::Space);
    assert!(heard == render(&t));
    // Notes that were played there sound the same.
    t.run(ActionId::Timing(None));
    t.key(Key::Escape);
    t.shortcut('a');
    t.shortcut('u');
    assert_ne!(t.ticks(), NEAR);
    assert!(render(&t) == heard);
    assert!(export(&mut t, "Tidied.wav") == tight);
}

impl Test {
    /// With another part straight after the first of each track, so that a note cannot make
    /// it longer.
    pub fn walled(mut self) -> Self {
        let mut song = self.studio.song().clone();
        let tracks: Vec<_> = song.tracks().map(|(track, _)| track).collect();
        for track in tracks {
            let clips = song.track(track).unwrap().clips();
            let Some(end) = clips.map(|(_, clip)| clip.times().end()).max() else {
                continue;
            };
            let next = Clip::new(ClipTimes::new(end, LOOP / 2));
            let add = Command::AddClip(track, song.new_clip_id(), Box::new(next));
            song.apply(add).unwrap();
        }
        self.studio.history = History::new(song);
        self.studio.show_song();
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
        self
    }
}
