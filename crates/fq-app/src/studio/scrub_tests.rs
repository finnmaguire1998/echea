//! Dragging the position in the top bar to move through the song.

use fq_model::{Clip, ClipTimes};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_start};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

/// The middle of the position, moved this far up.
fn up(t: &Test, points: f32) -> [f32; 2] {
    let [x, y] = t.middle(t.studio.ids.position);
    [x, y - points]
}

fn down(t: &mut Test, modifiers: Modifiers) -> [f32; 2] {
    let point = up(t, 0.0);
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers,
    });
    point
}

fn pull(t: &mut Test, from: [f32; 2], points: f32) {
    let point = [from[0], from[1] - points];
    t.send(Event::PointerMove { point });
}

fn release(t: &mut Test, from: [f32; 2], points: f32) {
    let point = [from[0], from[1] - points];
    t.send(Event::PointerUp { point });
}

fn is_going(t: &Test) -> bool {
    t.is_visible(t.studio.ids.position_field)
}

#[test]
fn dragging_up_moves_a_bar_for_every_8_points() {
    let mut t = Test::new();
    let from = down(&mut t, NONE);
    for (points, bar) in [(7.0, 0), (8.0, 1), (41.0, 5), (16.0, 2), (-40.0, 0)] {
        pull(&mut t, from, points);
        assert_eq!(t.cursor(), bar_start(bar), "{points}");
    }
    pull(&mut t, from, 32.0);
    release(&mut t, from, 32.0);
    assert_eq!(t.cursor(), bar_start(4));
    assert!(!is_going(&t), "a drag is not a click");
}

#[test]
fn shift_moves_by_beats_also_when_pressed_part_way() {
    let mut t = Test::new();
    let from = down(&mut t, SHIFT);
    pull(&mut t, from, 24.0);
    assert_eq!(t.cursor(), 3 * TICKS_PER_QUARTER);
    t.send(Event::ModifiersChanged(NONE));
    pull(&mut t, from, 32.0);
    assert_eq!(t.cursor(), 3 * TICKS_PER_QUARTER + bar_start(1));
    t.send(Event::ModifiersChanged(SHIFT));
    pull(&mut t, from, 40.0);
    assert_eq!(t.cursor(), 4 * TICKS_PER_QUARTER + bar_start(1));
}

#[test]
fn it_stays_between_the_start_and_the_longest_song() {
    let mut t = Test::new();
    let from = down(&mut t, NONE);
    pull(&mut t, from, -800.0);
    assert_eq!(t.cursor(), 0);
    pull(&mut t, from, 1_000_000.0);
    assert_eq!(t.cursor(), Song::LONGEST - TICKS_PER_SIXTEENTH);
    release(&mut t, from, 1_000_000.0);
}

#[test]
fn escape_goes_back_and_it_is_not_an_edit() {
    let mut t = Test::new();
    let song = t.studio.song().clone();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 24.0);
    release(&mut t, from, 24.0);
    let from = down(&mut t, NONE);
    pull(&mut t, from, 40.0);
    t.key(Key::Escape);
    pull(&mut t, from, 80.0);
    release(&mut t, from, 80.0);
    assert_eq!(t.cursor(), bar_start(3));
    assert_eq!(
        *t.studio.song(),
        song,
        "the song and its loop are as they were"
    );
    assert!(!t.undo());
}

#[test]
fn a_click_without_moving_still_opens_the_box() {
    let mut t = Test::new();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 2.0);
    release(&mut t, from, 2.0);
    assert!(is_going(&t));
    assert_eq!(t.cursor(), 0);
}

#[test]
fn pressing_the_position_does_not_move_the_window() {
    let t = Test::new();
    assert!(!t.studio.moves_window(up(&t, 0.0)));
}

#[test]
fn up_and_down_move_when_the_position_has_the_keyboard() {
    let mut t = Test::new();
    t.focus_by_key(t.studio.ids.position);
    t.key(Key::Up);
    t.key(Key::Up);
    assert_eq!(t.cursor(), bar_start(2));
    t.send(Event::KeyDown {
        key: Key::Up,
        modifiers: SHIFT,
        repeat: false,
    });
    assert_eq!(t.cursor(), bar_start(2) + TICKS_PER_QUARTER);
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.cursor(), 0);
    assert_eq!(t.focused(), Some(t.studio.ids.position));
}

/// A song of 40 bars that plays.
fn playing() -> Test {
    let mut t = Test::new();
    let track = t.studio.tracks.chosen;
    let id = t.studio.song().new_clip_id();
    let times = ClipTimes::new(bar_start(39), bar_start(1));
    t.studio
        .apply(Command::AddClip(track, id, Box::new(Clip::new(times))));
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    t
}

fn heard_at(t: &mut Test) -> i64 {
    t.listen(512);
    t.studio.update();
    t.studio.sound.position().expect("it plays")
}

#[test]
fn while_playing_it_plays_from_each_new_place_no_more_than_ten_times_a_second() {
    let mut t = playing();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 8.0 * 4.0);
    assert!(
        heard_at(&mut t) >= bar_start(4),
        "the first jump is at once"
    );
    pull(&mut t, from, 8.0 * 10.0);
    assert!(heard_at(&mut t) < bar_start(6), "too soon for another");
    std::thread::sleep(Duration::from_millis(110));
    t.studio.update();
    assert!(heard_at(&mut t) >= bar_start(10), "now it may");
}

#[test]
fn letting_go_carries_on_from_there_without_starting_again() {
    let mut t = playing();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 8.0 * 4.0);
    for _ in 0..40 {
        t.listen(512);
    }
    t.studio.update();
    let before = heard_at(&mut t);
    release(&mut t, from, 8.0 * 4.0);
    assert!(heard_at(&mut t) >= before);
}

#[test]
fn escape_while_playing_goes_back() {
    let mut t = playing();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 8.0 * 20.0);
    assert!(heard_at(&mut t) >= bar_start(20));
    t.key(Key::Escape);
    assert!(heard_at(&mut t) < bar_start(2));
}

#[test]
fn a_jump_while_playing_does_not_click_and_no_note_hangs() {
    let mut t = Test::new();
    // A note that lasts all of bar 1, and a part far along, so that bar 9 is empty.
    t.click(60, 0);
    let track = t.studio.tracks.chosen;
    let (clip, _) = t.studio.song().first_clip(track).unwrap();
    let (note, _) = t.studio.song().notes().next().unwrap();
    let held = fq_model::Note {
        pitch: 60,
        start: 0,
        length: bar_start(1),
        velocity: 100,
    };
    t.studio.apply(Command::RemoveNote(note));
    let id = t.studio.song().new_note_id();
    t.studio.apply(Command::AddNote(clip, id, held));
    let far = t.studio.song().new_clip_id();
    let times = ClipTimes::new(bar_start(39), bar_start(1));
    t.studio
        .apply(Command::AddClip(track, far, Box::new(Clip::new(times))));
    t.studio.apply(Command::SetLoop(fq_model::LoopRange {
        start: 0,
        length: bar_start(1),
        on: false,
    }));
    t.key(Key::Space);
    let steepest = |samples: &[f32]| {
        let steps = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        steps.fold(0.0_f32, f32::max)
    };
    let (playing, _) = t.device.record(24_000);
    t.studio.update();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 8.0 * 8.0);
    release(&mut t, from, 8.0 * 8.0);
    let (after, _) = t.device.record(48_000);
    assert!(steepest(&after) <= steepest(&playing) * 1.5, "it clicks");
    let end = &after[after.len() - 4_800..];
    assert!(end.iter().all(|sample| sample.abs() < 1e-3), "a note hangs");
}

#[test]
fn letting_go_does_not_jump_again_too_soon() {
    let mut t = playing();
    let from = down(&mut t, NONE);
    pull(&mut t, from, 8.0 * 4.0);
    pull(&mut t, from, 8.0 * 10.0);
    release(&mut t, from, 8.0 * 10.0);
    assert!(heard_at(&mut t) < bar_start(6), "too soon for another");
    std::thread::sleep(Duration::from_millis(110));
    t.studio.update();
    assert!(heard_at(&mut t) >= bar_start(10), "where it was let go");
}

#[test]
fn it_drags_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize(super::layout_tests::SMALLEST);
    assert!(t.is_visible(t.studio.ids.position));
    let from = down(&mut t, NONE);
    pull(&mut t, from, 16.0);
    release(&mut t, from, 16.0);
    assert_eq!(t.cursor(), bar_start(2));
}
