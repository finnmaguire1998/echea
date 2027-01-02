//! A part grows when a note is put past its end.

use std::time::{Duration, Instant};

use fq_model::{Clip, ClipTimes, Command};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};
use fq_ui::tree::{Key, Modifiers};

use super::{tests::Test, *};

const BAR: i64 = 16 * STEP;
const REPEATS: &str = "This part repeats, so it keeps its length.";
const NEXT: &str = "The next part begins here.";

fn part(t: &Test) -> ClipTimes {
    let (_, track) = t.studio.song().tracks().next().unwrap();
    track.clips().next().unwrap().1.times()
}

/// The default part of two bars, with a note on its last beat, and the view wide enough to
/// see a bar past it.
fn ending_note() -> Test {
    Test::with_notes(&[(60, 28 * STEP, 32 * STEP)])
}

#[test]
fn a_note_dragged_past_the_end_makes_the_part_whole_bars_longer() {
    let mut t = ending_note();
    let range = t.studio.song().loop_range();
    t.down(t.at(60, 29 * STEP));
    t.to(t.at(60, 35 * STEP));
    assert_eq!(part(&t).length, 2 * BAR, "not before the button is let go");
    assert_eq!(t.status(), "Part grows to 3 bars.");
    t.up(t.at(60, 35 * STEP));
    assert_eq!(t.ticks(), [(60, 34 * STEP, 38 * STEP)]);
    assert_eq!((part(&t).length, part(&t).loop_length), (3 * BAR, 3 * BAR));
    // The only part takes the loop that ends with it.
    assert_eq!(t.studio.song().loop_length(), range.length + BAR);
    assert!(t.undo());
    assert_eq!(t.ticks(), [(60, 28 * STEP, 32 * STEP)]);
    assert_eq!(part(&t).length, 2 * BAR);
    assert!(!t.undo(), "the note and the length are one step");
}

#[test]
fn dragging_back_or_escape_keeps_the_length() {
    for escape in [false, true] {
        let mut t = ending_note();
        let before = t.studio.song().clone();
        t.down(t.at(60, 29 * STEP));
        t.to(t.at(60, 35 * STEP));
        if escape {
            t.key(Key::Escape);
        } else {
            t.to(t.at(60, 29 * STEP));
            assert_ne!(t.status(), "Part grows to 3 bars.");
        }
        t.up(t.at(60, 29 * STEP));
        assert!(*t.studio.song() == before, "escape: {escape}");
        assert_ne!(t.status(), "Part grows to 3 bars.");
        // The next drag says it again.
        t.down(t.at(60, 29 * STEP));
        t.to(t.at(60, 35 * STEP));
        assert_eq!(t.status(), "Part grows to 3 bars.");
    }
}

/// Swipes towards the end, as far as the view goes.
fn scroll_right(t: &mut Test) {
    let grid = t.grid();
    let point = [grid.x + grid.w / 2.0, grid.y + grid.h / 2.0];
    let delta = [10_000.0, 0.0];
    // The first swipe reaches the end, and the next goes past it.
    for _ in 0..2 {
        t.send(Event::Scroll { point, delta });
    }
}

#[test]
fn a_double_click_just_past_the_end_adds_a_note_there() {
    let mut t = ending_note();
    t.act(ActionId::Draw);
    scroll_right(&mut t);
    t.double_click_at(t.at(60, 34 * STEP + 100));
    assert!(t.ticks().iter().any(|note| note.1 == 34 * STEP));
    assert_eq!(part(&t).length, 3 * BAR);
    assert!(t.undo());
    assert_eq!(part(&t).length, 2 * BAR);
}

#[test]
fn the_view_can_be_scrolled_one_bar_past_the_end_and_no_further() {
    let mut t = ending_note();
    let before = t.at(60, 0)[0];
    scroll_right(&mut t);
    let bar = t.at(60, BAR)[0] - t.at(60, 0)[0];
    assert!((before - t.at(60, 0)[0] - bar).abs() < 1.0);
}

#[test]
fn the_keyboard_can_add_a_note_just_past_the_end() {
    let mut t = ending_note();
    t.key(Key::Home);
    (0..34).for_each(|_| t.key(Key::Right));
    t.key(Key::Enter);
    assert!(t.ticks().iter().any(|note| note.1 == 34 * STEP));
    assert_eq!(part(&t).length, 3 * BAR);
}

/// The first part, with another part of this length after a gap of this many bars.
fn followed(gap: i64) -> Test {
    let mut t = ending_note();
    let mut song = t.studio.song().clone();
    let (track, _) = song.tracks().next().unwrap();
    let next = Clip::new(ClipTimes::new(bar_start(2 + gap), BAR));
    let add = Command::AddClip(track, song.new_clip_id(), Box::new(next));
    song.apply(add).unwrap();
    t.studio.history = History::new(song);
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    t
}

#[test]
fn a_part_grows_only_as_far_as_the_next_one() {
    let mut t = followed(0);
    let range = t.studio.song().loop_range();
    t.down(t.at(60, 29 * STEP));
    t.to(t.at(60, 35 * STEP));
    assert_eq!(t.status(), NEXT);
    t.up(t.at(60, 35 * STEP));
    assert_eq!(t.ticks(), [(60, 28 * STEP, 32 * STEP)]);
    assert_eq!(part(&t).length, 2 * BAR);
    let mut t = followed(1);
    t.drag(t.at(60, 29 * STEP), t.at(60, 55 * STEP));
    assert_eq!(part(&t).length, 3 * BAR);
    assert_eq!(t.ticks(), [(60, 44 * STEP, 48 * STEP)]);
    // With two parts, the loop stays.
    assert_eq!(t.studio.song().loop_range(), range);
}

#[test]
fn a_part_that_repeats_keeps_its_length_and_says_why() {
    let mut t = ending_note();
    let mut song = t.studio.song().clone();
    let (track, entry) = song.tracks().next().unwrap();
    let (id, clip) = entry.clips().next().unwrap();
    let mut times = clip.times();
    times.length = 4 * BAR;
    song.apply(Command::ChangeClip(id, track, times)).unwrap();
    t.studio.history = History::new(song);
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    t.down(t.at(60, 29 * STEP));
    t.to(t.at(60, 35 * STEP));
    assert_eq!(t.status(), REPEATS);
    t.up(t.at(60, 35 * STEP));
    assert_eq!(part(&t), times);
    assert_eq!(t.ticks(), [(60, 28 * STEP, 32 * STEP)]);
}

#[test]
fn a_stretched_note_and_a_paste_make_the_part_longer_too() {
    let mut t = ending_note();
    let [x, y] = t.at(60, 32 * STEP);
    t.drag([x - 2.0, y], t.at(60, 36 * STEP));
    assert_eq!(t.ticks(), [(60, 28 * STEP, 36 * STEP)]);
    assert_eq!(part(&t).length, 3 * BAR);
    let mut t = ending_note();
    t.shortcut('a');
    t.shortcut('d');
    assert_eq!(t.ticks().len(), 2);
    assert_eq!(part(&t).length, 3 * BAR);
}

#[test]
fn the_view_follows_a_note_held_still_past_the_side() {
    let mut t = ending_note();
    t.down(t.at(60, 29 * STEP));
    let grid = t.grid();
    let near = [grid.x + grid.w + 10.0, t.at(60, 29 * STEP)[1]];
    t.to(near);
    hold(&mut t);
    let end = t.on_screen()[0].2;
    assert!(end > 4 * BAR, "{end}");
    t.up(near);
    assert_eq!(t.ticks()[0].2, end);
    assert!(part(&t).length >= end);
}

/// Lets the view scroll for a few seconds, with the pointer still.
fn hold(t: &mut Test) {
    let id = t.studio.ids.roll;
    let size = t.studio.tree.rect(id);
    let size = Size::new(size.w, size.h);
    let mut now = Instant::now();
    for _ in 0..200 {
        now += Duration::from_millis(16);
        let roll = t.studio.tree.get_mut::<PianoRoll>(id).unwrap();
        roll.auto_scroll(size, now);
    }
}

#[test]
fn painting_up_to_the_last_step_leaves_the_length_alone() {
    let mut t = ending_note();
    let grid = t.grid();
    let from = t.at(62, 24 * STEP + 100);
    let near = [grid.x + grid.w - 2.0, from[1]];
    let option = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    t.down_with(from, option);
    t.to(near);
    hold(&mut t);
    t.up(near);
    let last = t.ticks().iter().map(|note| note.2).max();
    assert_eq!((last, part(&t).length), (Some(2 * BAR), 2 * BAR));
}

#[test]
fn a_click_inside_the_part_never_makes_it_longer() {
    let mut t = Test::with_notes(&[]);
    // Half a bar long, which the next note would be too.
    t.drag(t.at(62, 100), t.at(62, 8 * STEP - 100));
    t.click(60, 30);
    assert!(
        t.ticks().contains(&(60, 30 * STEP, 2 * BAR)),
        "{:?}",
        t.ticks()
    );
    assert_eq!(part(&t).length, 2 * BAR);
}

#[test]
fn a_note_past_the_end_can_change_pitch_without_making_the_part_longer() {
    let mut t = Test::with_notes(&[(60, 30 * STEP, 34 * STEP)]);
    t.shortcut('a');
    t.key(Key::Up);
    assert_eq!(t.ticks(), [(61, 30 * STEP, 34 * STEP)]);
    assert_eq!(part(&t).length, 2 * BAR);
}

#[test]
fn the_next_part_is_named_across_a_gap_too() {
    let mut t = followed(1);
    t.down(t.at(60, 29 * STEP));
    t.to(t.at(60, 55 * STEP));
    assert_eq!(t.status(), NEXT);
}

#[test]
fn a_hit_past_the_end_of_the_steps_makes_the_part_longer() {
    let mut t = Test::with_steps();
    scroll_right(&mut t);
    let point = t.step(36, 34);
    t.drag(point, point);
    assert!(t.ticks().contains(&(36, 34 * STEP, 35 * STEP)));
    let (_, track) = t.studio.song().tracks().nth(1).unwrap();
    assert_eq!(track.clips().next().unwrap().1.times().length, 3 * BAR);
}
