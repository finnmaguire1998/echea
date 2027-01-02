//! Draw movement, used as a person would.

use fq_devices::controls::{
    CUTOFF, FOLLOW_PITCH, LEVEL_2, SHAPE_AMOUNT, TOUCH_BRIGHTNESS, VOLUME_SUSTAIN, WAVE_1, WAVE_2,
};
use fq_model::{ControlId, Note, NoteId, NoteMoveKind};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::{actions::ActionId, note_line, piano_roll::NoteAction};

const LENGTH: i64 = 16 * STEP;

/// A song with notes of a bar each, one after the other, played by one plain sine.
fn with(pitches: &[u8]) -> Test {
    let mut t = Test::new();
    let mut song = Song::default();
    for (bar, pitch) in (0..).zip(pitches) {
        let note = Note {
            pitch: *pitch,
            start: bar * LENGTH,
            length: LENGTH,
            velocity: 100,
        };
        let command = Command::AddNote(ClipId::new(0), song.new_note_id(), note);
        song.apply(command).unwrap();
    }
    let synth = song.tracks().next().unwrap().1.instrument().0;
    for (id, value) in [
        (WAVE_1, 0.0),
        (WAVE_2, 0.0),
        (LEVEL_2, -60.0),
        (CUTOFF, 20_000.0),
        (SHAPE_AMOUNT, 0.0),
        (FOLLOW_PITCH, 0.0),
        (VOLUME_SUSTAIN, 100.0),
        (TOUCH_BRIGHTNESS, 0.0),
    ] {
        song.apply(Command::SetControl(synth, ControlId(id.0), Some(value)))
            .unwrap();
    }
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    t.resize((1280.0, 700.0));
    t
}

fn first(t: &Test) -> NoteId {
    let mut notes: Vec<_> = t.studio.song().notes().collect();
    notes.sort_by_key(|(_, note)| note.start);
    notes[0].0
}

/// The first note opened, ready to draw on.
fn opened() -> Test {
    let mut t = with(&[60]);
    t.click(60, 4);
    t.click_on(t.studio.ids.draw_movement);
    assert_eq!(t.roll_of().movement(), Some(NoteMoveKind::Pitch));
    t
}

impl Test {
    fn line_of(&self, id: NoteId, kind: NoteMoveKind) -> Vec<(i64, i16)> {
        let moves = self.studio.song().note_moves(id);
        moves.map_or(Vec::new(), |moves| moves.points(kind).to_vec())
    }

    fn pitch_line(&self) -> Vec<(i64, i16)> {
        self.line_of(first(self), NoteMoveKind::Pitch)
    }

    /// Where the drawn line is, a share of the way along the note.
    fn on_line(&self, share: f64) -> [f32; 2] {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        self.roll_of().movement_line_in(roll, share)
    }

    fn handles(&self) -> Vec<[f32; 2]> {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        self.roll_of().movement_nodes_in(roll)
    }

    /// The height of a semitone.
    fn semitone(&self) -> f32 {
        let one = self.point(60, 0, 0.5)[1] - self.point(61, 0, 0.5)[1];
        assert!(one > 5.0);
        one
    }

    fn point_is_on_the_grid(&self) {
        let roll = self.studio.tree.rect(self.studio.ids.roll);
        let grid = self.roll_of().movement_grid_in(roll);
        for point in self.handles() {
            assert!(grid.contains(point), "{point:?} is outside {grid:?}");
        }
    }

    fn press_with(&mut self, point: [f32; 2], clicks: u32, modifiers: Modifiers) {
        self.send(Event::PointerDown {
            point,
            clicks,
            modifiers,
        });
    }

    fn move_and_release(&mut self, to: [f32; 2]) {
        self.send(Event::PointerMove { point: to });
        self.send(Event::PointerUp { point: to });
    }

    fn held_key(&mut self, key: Key, shift: bool, command: bool) {
        self.send(Event::KeyDown {
            key,
            modifiers: Modifiers {
                shift,
                command,
                ..Modifiers::default()
            },
            repeat: false,
        });
    }
}

fn up([x, y]: [f32; 2], by: f32) -> [f32; 2] {
    [x, y - by]
}

#[test]
fn the_button_opens_the_chosen_note_and_needs_one() {
    let mut t = with(&[60, 64]);
    let draw = ActionId::Note(NoteAction::DrawMovement);
    assert_eq!(
        t.studio.refusal(draw),
        Some("Choose one note to draw its movement.")
    );
    t.click_on(t.studio.ids.draw_movement);
    assert_eq!(t.roll_of().movement(), None);
    t.click(60, 4);
    t.click_on(t.studio.ids.draw_movement);
    assert!(t.roll_of().movement().is_some());
    assert!(t.is_visible(t.studio.movement_bar.kind));
    // The note fills much of the grid.
    let wide = t.on_line(1.0)[0] - t.on_line(0.0)[0];
    assert!(wide > t.grid().w * 0.6, "{wide}");
    t.click_on(t.studio.movement_bar.done);
    assert_eq!(t.roll_of().movement(), None);
    assert!(!t.is_visible(t.studio.movement_bar.kind));
    assert!(t.pitch_line().is_empty());
}

#[test]
fn a_click_on_the_line_adds_a_point_and_a_drag_moves_it_by_semitones() {
    let mut t = opened();
    let middle = t.on_line(0.5);
    t.drag(middle, middle);
    let line = t.pitch_line();
    assert_eq!(line.len(), 1);
    assert_eq!(line[0].1, 0);
    let semitone = t.semitone();
    let handle = t.handles()[0];
    t.drag(handle, up(handle, 2.2 * semitone));
    assert_eq!(t.pitch_line()[0].1, 200);
    // Each is one step to undo.
    assert!(t.undo());
    assert_eq!(t.pitch_line()[0].1, 0);
    assert!(t.undo());
    assert!(t.pitch_line().is_empty());
}

#[test]
fn command_leaves_the_pitch_between_semitones() {
    let mut t = opened();
    let middle = t.on_line(0.5);
    t.drag(middle, middle);
    let semitone = t.semitone();
    let handle = t.handles()[0];
    t.press_with(handle, 1, Modifiers::default());
    t.send(Event::PointerMove {
        point: up(handle, 10.0),
    });
    t.send(Event::ModifiersChanged(Modifiers {
        command: true,
        ..Modifiers::default()
    }));
    t.move_and_release(up(handle, 0.5 * semitone));
    let cents = t.pitch_line()[0].1;
    assert!((30..70).contains(&cents), "{cents}");
}

#[test]
fn command_held_before_the_press_leaves_the_pitch_between_semitones() {
    let mut t = opened();
    let middle = t.on_line(0.5);
    t.drag(middle, middle);
    let semitone = t.semitone();
    let handle = t.handles()[0];
    let command = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    t.press_with(handle, 1, command);
    t.move_and_release(up(handle, 0.5 * semitone));
    let cents = t.pitch_line()[0].1;
    assert!((30..70).contains(&cents), "{cents}");
}

#[test]
fn command_pressed_or_let_go_before_the_drag_moves_counts() {
    let command = |command| Modifiers {
        command,
        ..Modifiers::default()
    };
    for held_at_the_end in [true, false] {
        let mut t = opened();
        let middle = t.on_line(0.5);
        t.drag(middle, middle);
        let semitone = t.semitone();
        let handle = t.handles()[0];
        t.press_with(handle, 1, command(!held_at_the_end));
        t.send(Event::ModifiersChanged(command(held_at_the_end)));
        t.move_and_release(up(handle, 0.5 * semitone));
        let cents = t.pitch_line()[0].1;
        assert_eq!(cents % 100 != 0, held_at_the_end, "{cents}");
    }
}

#[test]
fn the_grid_follows_the_keyboard_to_a_far_value_in_the_smallest_window() {
    let mut t = with(&[60]);
    t.click(60, 4);
    t.resize((640.0, 420.0));
    t.choose_action(NoteAction::DrawMovement);
    t.focus(t.studio.ids.roll);
    for _ in 0..30 {
        t.key(Key::Up);
    }
    t.point_is_on_the_grid();
    for _ in 0..60 {
        t.key(Key::Down);
    }
    t.point_is_on_the_grid();
    // Loudness reaches four rows either way, which fit as they are.
    t.pick_item(t.studio.movement_bar.kind, 2);
    t.focus(t.studio.ids.roll);
    for _ in 0..20 {
        t.key(Key::Up);
    }
    t.point_is_on_the_grid();
    for _ in 0..40 {
        t.key(Key::Down);
    }
    t.point_is_on_the_grid();
}

#[test]
fn a_double_click_removes_a_point() {
    let mut t = opened();
    let middle = t.on_line(0.5);
    t.drag(middle, middle);
    let handle = t.handles()[0];
    t.press_with(handle, 2, Modifiers::default());
    t.send(Event::PointerUp { point: handle });
    assert!(t.pitch_line().is_empty());
}

#[test]
fn a_drag_between_two_points_bends_the_line() {
    let mut t = opened();
    for share in [0.1, 0.9] {
        let at = t.on_line(share);
        t.drag(at, at);
    }
    assert_eq!(t.pitch_line().len(), 2);
    let semitone = t.semitone();
    let middle = t.on_line(0.5);
    t.drag(middle, up(middle, -3.0 * semitone));
    let line = t.pitch_line();
    let nodes = note_line::nodes(&line);
    assert_eq!(nodes.len(), 2);
    assert_eq!(nodes[0].bend, -300);
    assert!(t.undo());
    assert_eq!(t.pitch_line().len(), 2);
}

#[test]
fn option_draws_freely_and_the_drawing_is_tidied() {
    let mut t = opened();
    let semitone = t.semitone();
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    // Well above the line, and up by four semitones across the note.
    let from = up(t.on_line(0.1), 2.0 * semitone);
    let to = up(t.on_line(0.9), 6.0 * semitone);
    t.press_with(from, 1, option);
    for i in 1..=40 {
        let share = i as f32 / 40.0;
        let point = [
            from[0] + (to[0] - from[0]) * share,
            from[1] + (to[1] - from[1]) * share,
        ];
        t.send(Event::PointerMove { point });
    }
    t.send(Event::PointerUp { point: to });
    let line = t.pitch_line();
    assert!((3..30).contains(&line.len()), "{line:?}");
    assert!((note_line::value_at(&line, LENGTH / 10) - 200.0).abs() <= 60.0);
    assert!((note_line::value_at(&line, LENGTH * 9 / 10) - 600.0).abs() <= 60.0);
    // Where nothing was drawn, it is as it was.
    assert_eq!(note_line::value_at(&line, 0), 0.0);
    assert!(t.undo());
    assert!(t.pitch_line().is_empty());
}

#[test]
fn everything_works_by_keyboard() {
    let mut t = opened();
    t.focus(t.studio.ids.roll);
    t.key(Key::Up);
    assert_eq!(t.pitch_line(), [(0, 100)]);
    assert!(t.status().contains("+1 semitones"), "{}", t.status());
    t.key(Key::End);
    t.key(Key::Up);
    t.key(Key::Up);
    assert_eq!(t.pitch_line(), [(0, 100), (LENGTH, 300)]);
    // One cent.
    t.held_key(Key::Down, false, true);
    assert_eq!(t.pitch_line()[1].1, 299);
    t.held_key(Key::Left, false, false);
    t.held_key(Key::Down, true, false);
    assert_eq!(note_line::nodes(&t.pitch_line())[0].bend, -100);
    t.key(Key::Home);
    t.held_key(Key::Right, true, false);
    assert_eq!(t.pitch_line()[0].0, LENGTH / 64);
    t.key(Key::Delete);
    assert_eq!(t.pitch_line(), [(LENGTH, 299)]);
    t.key(Key::Home);
    t.key(Key::Enter);
    assert_eq!(t.pitch_line().len(), 2);
    t.key(Key::Enter);
    assert_eq!(t.pitch_line().len(), 1);
    t.key(Key::Escape);
    assert_eq!(t.roll_of().movement(), None);
}

#[test]
fn keys_with_no_point_under_them_leave_the_note_alone() {
    let mut t = opened();
    t.focus(t.studio.ids.roll);
    t.key(Key::Right);
    let before: Vec<_> = t.studio.song().notes().map(|(_, note)| note).collect();
    t.key(Key::Delete);
    t.key(Key::Backspace);
    t.held_key(Key::Left, true, false);
    t.held_key(Key::Up, true, false);
    let after: Vec<_> = t.studio.song().notes().map(|(_, note)| note).collect();
    assert_eq!(after, before);
    assert!(t.pitch_line().is_empty());
}

#[test]
fn a_press_on_the_keys_is_let_go_while_a_note_is_open() {
    let mut t = opened();
    let [_, y] = t.point(60, 0, 0.5);
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    let key = [roll.x + 10.0, y];
    t.press_with(key, 1, Modifiers::default());
    assert!(t.roll_of().is_pressed());
    t.send(Event::PointerUp { point: key });
    assert!(!t.roll_of().is_pressed());
}

#[test]
fn the_menu_chooses_loudness_and_the_movement_is_copied_to_other_notes() {
    let mut t = with(&[60, 64]);
    t.click(60, 4);
    t.click_on(t.studio.ids.draw_movement);
    t.pick_item(t.studio.movement_bar.kind, 2);
    assert_eq!(t.roll_of().movement(), Some(NoteMoveKind::Loudness));
    t.focus(t.studio.ids.roll);
    t.key(Key::Down);
    let id = first(&t);
    assert_eq!(t.line_of(id, NoteMoveKind::Loudness), [(0, -5)]);
    t.key(Key::Escape);
    t.choose_action(NoteAction::CopyMovement);
    t.choose_action(NoteAction::ChooseAll);
    t.choose_action(NoteAction::PasteMovement);
    let notes: Vec<_> = t.studio.song().notes().map(|(id, _)| id).collect();
    for id in &notes {
        assert_eq!(t.line_of(*id, NoteMoveKind::Loudness), [(0, -5)]);
    }
    assert!(t.undo());
    let moving = notes
        .iter()
        .filter(|id| t.studio.song().note_moves(**id).is_some());
    assert_eq!(moving.count(), 1);
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let mut t = with(&[60]);
    t.click(60, 4);
    t.resize((640.0, 420.0));
    t.choose_action(NoteAction::DrawMovement);
    assert!(t.roll_of().movement().is_some());
    let roll = t.studio.tree.rect(t.studio.ids.roll);
    for id in [t.studio.movement_bar.kind, t.studio.movement_bar.done] {
        let rect = t.studio.tree.rect(id);
        assert!(
            rect.x >= roll.x && rect.x + rect.w <= roll.x + roll.w,
            "{rect:?}"
        );
        assert!(
            rect.y >= roll.y && rect.y + rect.h <= roll.y + roll.h,
            "{rect:?}"
        );
    }
}

/// How often a sine rises through 0 each second, from the first time to the last.
fn hertz(sound: &[f32]) -> f64 {
    let rises: Vec<f64> = (1..sound.len())
        .filter(|i| sound[i - 1] < 0.0 && sound[*i] >= 0.0)
        .map(|i| i as f64 - f64::from(sound[i] / (sound[i] - sound[i - 1])))
        .collect();
    48_000.0 * (rises.len() - 1) as f64 / (rises[rises.len() - 1] - rises[0])
}

#[test]
fn the_sound_is_within_2_cents_of_the_line_that_is_drawn() {
    // A slow bend up that dips in the middle.
    let mut t = with(&[60]);
    let mut nodes = vec![
        note_line::Node {
            tick: 0,
            value: 0,
            bend: -250,
        },
        note_line::Node {
            tick: LENGTH,
            value: 400,
            bend: 0,
        },
    ];
    let line = note_line::points(&nodes);
    nodes.truncate(1);
    let set = Command::SetNoteMoves(first(&t), NoteMoveKind::Pitch, line.clone());
    t.studio.history.apply(set).unwrap();
    t.studio.show_song();
    let tempo = t.studio.song().tempo().samples_per_tick(48_000.0);
    t.key(Key::Space);
    let (left, _) = t.device.record((LENGTH as f64 * tempo) as usize);
    // Where the sound begins, which is a little after the first sample.
    let begins = left.iter().position(|s| s.abs() > 1e-4).expect("it sounds");
    let window = 2_400;
    let mut worst = 0.0_f64;
    for from in (4_800..left.len() - begins - window).step_by(4_800) {
        let sound = &left[begins + from..begins + from + window];
        let found = 1_200.0 * (hertz(sound) / 261.625_565).log2();
        let tick = |sample: usize| (sample as f64 / tempo) as i64;
        let drawn: f64 = (from..from + window)
            .step_by(100)
            .map(|sample| note_line::value_at(&line, tick(sample)))
            .sum::<f64>()
            / (window / 100) as f64;
        worst = worst.max((found - drawn).abs());
    }
    println!("sound and line differ by up to {worst:.2} cents");
    assert!(worst <= 2.0, "{worst}");
}
