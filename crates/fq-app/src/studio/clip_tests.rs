//! Arranging clips on the timeline, by mouse and by keyboard, and what undoes it.

use fq_model::{Clip, ClipId, ClipTimes};
use fq_time::{TICKS_PER_QUARTER, bar_start};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};
const COMMAND: Modifiers = Modifiers {
    command: true,
    ..NONE
};
const OPTION: Modifiers = Modifiers { word: true, ..NONE };
const OPTION_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..OPTION
};

fn bars(start: i64, end: i64) -> ClipTimes {
    ClipTimes::new(bar_start(start), bar_start(end - start))
}

/// Where each clip of a track starts and ends, in bars.
fn places(t: &Test, track: usize) -> Vec<(i64, i64)> {
    let id = t.studio.track_at(track).unwrap();
    let clips = t.studio.song().track(id).unwrap().clips();
    let bar = fq_time::bar_at;
    clips
        .map(|(_, clip)| (bar(clip.times().start), bar(clip.times().end())))
        .collect()
}

fn times(t: &Test, id: u64) -> ClipTimes {
    t.studio.song().clip(ClipId::new(id)).unwrap().times()
}

fn chosen(t: &Test) -> Option<u64> {
    t.studio.tracks.clip.map(ClipId::number)
}

/// A point of a track's row, at the start of a bar and `along` points further.
fn point(t: &Test, track: usize, bar: i64, along: f32) -> [f32; 2] {
    let [x, y] = t.row_point(track, bar_start(bar));
    [x + along, y]
}

fn drag(t: &mut Test, from: [f32; 2], to: [f32; 2]) {
    t.drag(from, to);
}

/// Clicks, then presses again and drags before letting go.
fn double_drag(t: &mut Test, from: [f32; 2], to: [f32; 2]) {
    t.drag(from, from);
    t.send(Event::PointerDown {
        point: from,
        clicks: 2,
        modifiers: NONE,
    });
    if from != to {
        t.send(Event::PointerMove { point: to });
    }
    t.send(Event::PointerUp { point: to });
}

fn key(t: &mut Test, key: Key, modifiers: Modifiers) {
    t.send(Event::KeyDown {
        key,
        modifiers,
        repeat: false,
    });
}

/// Undoes once and checks that this is all it takes to get back.
fn undoes(t: &mut Test, before: &Song) {
    assert!(t.undo());
    assert_eq!(*t.studio.song(), *before);
}

/// The first track has clips in bars 1 to 2 and 5 to 6, and the second in 3 to 4. Returns their
/// ids. The first one is chosen, and the keyboard is in the timeline.
fn arranged() -> (Test, [u64; 3]) {
    let mut t = Test::new();
    t.click(60, 0);
    let later = t.add_clip(0, 4, 2, 62);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    let second = t.studio.track_at(1).unwrap();
    let clip = t.studio.song().first_clip(second).unwrap().0;
    t.studio.apply(Command::RemoveClip(clip));
    let other = t.add_clip(1, 2, 2, 64);
    let first = t.studio.track_at(0).unwrap();
    let first = t.studio.song().first_clip(first).unwrap().0.number();
    // A click at its middle chooses it.
    let at = point(&t, 0, 1, 0.0);
    drag(&mut t, at, at);
    assert_eq!(chosen(&t), Some(first));
    (t, [first, later, other])
}

#[test]
fn a_double_click_that_drags_sets_the_length_of_a_new_clip() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 1, 5, 4.0), point(&t, 1, 7, -4.0));
    double_drag(&mut t, from, to);
    assert_eq!(places(&t, 1), [(2, 4), (5, 7)]);
    let new = chosen(&t).unwrap();
    assert_eq!(times(&t, new), bars(5, 7));
    assert_eq!(t.studio.chosen_place(), 1);
    assert!(t.studio.shows_notes(), "ready to write in");
    undoes(&mut t, &before);
}

#[test]
fn a_double_click_adds_a_bar_and_chooses_it() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    let at = point(&t, 1, 6, 4.0);
    double_drag(&mut t, at, at);
    assert_eq!(places(&t, 1), [(2, 4), (6, 7)]);
    assert_eq!(times(&t, chosen(&t).unwrap()), bars(6, 7));
    assert!(t.studio.shows_notes(), "ready to write in");
    undoes(&mut t, &before);
}

#[test]
fn a_new_clip_stops_where_the_next_one_starts() {
    let (mut t, _) = arranged();
    let id = t.studio.track_at(1).unwrap();
    let close = ClipTimes::new(bar_start(5) + bar_start(1) / 2, bar_start(1));
    let next = t.studio.song().new_clip_id();
    let add = Command::AddClip(id, next, Box::new(Clip::new(close)));
    t.studio.apply(add);
    let at = point(&t, 1, 5, 4.0);
    double_drag(&mut t, at, at);
    let new = times(&t, chosen(&t).unwrap());
    assert_eq!((new.start, new.end()), (bar_start(5), close.start));
    assert_eq!(t.studio.song().clip(next).unwrap().times(), close);
}

#[test]
fn a_double_click_below_the_last_track_adds_nothing() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    let [x, y] = point(&t, 1, 6, 20.0);
    double_drag(&mut t, [x, y + 80.0], [x, y + 80.0]);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn one_click_or_a_plain_drag_on_an_empty_place_adds_nothing() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    let at = point(&t, 1, 6, 0.0);
    drag(&mut t, at, [at[0] + 3.0, at[1]]);
    assert_eq!(*t.studio.song(), before);
    let (from, to) = (point(&t, 1, 5, 4.0), point(&t, 1, 7, -4.0));
    drag(&mut t, from, to);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_drawn_clip_trims_what_is_beneath_it() {
    let (mut t, [_, later, _]) = arranged();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 3, 4.0), point(&t, 0, 5, -4.0));
    double_drag(&mut t, from, to);
    assert_eq!(places(&t, 0), [(0, 2), (3, 5), (5, 6)]);
    assert_eq!(times(&t, later).offset, bar_start(1));
    undoes(&mut t, &before);
}

#[test]
fn dragging_a_body_moves_a_clip_also_to_another_track() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 1, 7, 0.0));
    drag(&mut t, from, to);
    assert_eq!(places(&t, 0), [(4, 6)]);
    assert_eq!(places(&t, 1), [(2, 4), (6, 8)]);
    assert_eq!(chosen(&t), Some(first));
    assert_eq!(t.studio.chosen_place(), 1);
    undoes(&mut t, &before);
    assert_eq!(chosen(&t), Some(first));
    assert_eq!(t.studio.chosen_place(), 0, "the keyboard goes back with it");
}

#[test]
fn a_dropped_clip_splits_what_is_beneath_and_shows_it_first() {
    let (mut t, [first, later, other]) = arranged();
    let id = t.studio.track_at(0).unwrap();
    let long = Command::ChangeClip(ClipId::new(other), id, bars(8, 16));
    t.studio.apply(long);
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 0, 11, 0.0));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    let landing = t.studio.tracks.list.timeline().landing();
    assert_eq!(landing, Some((0, bars(10, 12))));
    assert_eq!(*t.studio.song(), before, "nothing changes until release");
    t.send(Event::PointerUp { point: to });
    assert_eq!(places(&t, 0), [(4, 6), (8, 10), (10, 12), (12, 16)]);
    assert_eq!(times(&t, first), bars(10, 12));
    assert_eq!(times(&t, later), bars(4, 6));
    undoes(&mut t, &before);
}

#[test]
fn dragging_the_right_edge_repeats_a_clip() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 2, -3.0), point(&t, 0, 4, -3.0));
    drag(&mut t, from, to);
    let after = times(&t, first);
    assert_eq!(
        (after.length, after.loop_length),
        (bar_start(4), bar_start(2))
    );
    assert_eq!(after.passes().count(), 2);
    undoes(&mut t, &before);
}

#[test]
fn dragging_the_left_edge_leaves_the_notes_where_they_are() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    let (from, to) = (point(&t, 0, 0, 3.0), point(&t, 0, 1, 3.0));
    drag(&mut t, from, to);
    let after = times(&t, first);
    assert_eq!((after.start, after.offset), (bar_start(1), bar_start(1)));
    assert_eq!(after.end(), bar_start(2));
    undoes(&mut t, &before);
}

#[test]
fn an_edge_that_passes_the_other_stops_one_grid_line_short() {
    let (mut t, [first, ..]) = arranged();
    let (from, to) = (point(&t, 0, 2, -3.0), point(&t, 0, 0, -30.0));
    drag(&mut t, from, to);
    let after = times(&t, first);
    assert_eq!(after.start, 0);
    assert!(after.length >= ClipTimes::SHORTEST && after.length <= bar_start(1));
}

#[test]
fn delete_and_the_menu_remove_a_clip() {
    let (mut t, [_, later, other]) = arranged();
    let before = t.studio.song().clone();
    t.key(Key::Delete);
    assert_eq!(places(&t, 0), [(4, 6)]);
    assert_eq!(chosen(&t), Some(later), "the nearest one left");
    undoes(&mut t, &before);
    let at = point(&t, 1, 3, 0.0);
    t.right_click(at);
    t.choose_context("Delete");
    assert_eq!(places(&t, 1), []);
    assert!(t.studio.song().clip(ClipId::new(other)).is_none());
    assert_eq!(t.studio.song().tracks().count(), 2, "the track stays");
    undoes(&mut t, &before);
}

#[test]
fn a_held_delete_removes_only_one() {
    let (mut t, _) = arranged();
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Delete,
            modifiers: NONE,
            repeat,
        });
    }
    assert_eq!(places(&t, 0), [(4, 6)]);
}

#[test]
fn find_can_delete_the_chosen_clip() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    assert!(t.choose_in_box(ActionId::DeleteClip));
    assert_eq!(places(&t, 0), [(4, 6)]);
    undoes(&mut t, &before);
    assert_eq!(ActionId::DeleteClip.id().as_deref(), Some("clip.delete"));
}

#[test]
fn home_and_end_choose_the_clip_there_or_none() {
    let (mut t, [first, ..]) = arranged();
    t.key(Key::End);
    assert_eq!(chosen(&t), None);
    t.key(Key::Home);
    assert_eq!(chosen(&t), Some(first));
}

#[test]
fn a_press_on_a_clip_that_is_not_chosen_can_drag_each_part_of_it() {
    for (from, to, expected) in [
        ((4, 20.0), (7, 20.0), bars(7, 9)),
        ((4, 3.0), (5, 3.0), bars(5, 6)),
        ((6, -3.0), (8, -3.0), bars(4, 8)),
    ] {
        let (mut t, [_, later, _]) = arranged();
        let (from, to) = (point(&t, 0, from.0, from.1), point(&t, 0, to.0, to.1));
        drag(&mut t, from, to);
        assert_eq!(times(&t, later).start, expected.start);
        assert_eq!(times(&t, later).end(), expected.end());
        assert_eq!(chosen(&t), Some(later));
    }
}

#[test]
fn delete_after_a_click_on_an_empty_place_removes_nothing() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    let at = point(&t, 0, 3, 0.0);
    drag(&mut t, at, at);
    t.key(Key::Delete);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn option_and_arrows_move_the_chosen_clip() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    key(&mut t, Key::Right, OPTION);
    // The grid at this zoom is a quarter note or a bar.
    let grid = t.studio.tracks.list.timeline().grid().ticks();
    assert_eq!(times(&t, first).start, grid);
    undoes(&mut t, &before);
    key(&mut t, Key::Down, OPTION);
    assert_eq!(places(&t, 1), [(0, 2), (2, 4)]);
    assert_eq!(chosen(&t), Some(first));
    undoes(&mut t, &before);
    // Not past the last track, the first, or the start.
    key(&mut t, Key::Up, OPTION);
    key(&mut t, Key::Left, OPTION);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn option_shift_and_arrows_move_the_right_edge() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    let grid = t.studio.tracks.list.timeline().grid().ticks();
    key(&mut t, Key::Right, OPTION_SHIFT);
    assert_eq!(times(&t, first).length, bar_start(2) + grid);
    assert_eq!(times(&t, first).loop_length, bar_start(2));
    undoes(&mut t, &before);
    key(&mut t, Key::Left, OPTION_SHIFT);
    assert_eq!(times(&t, first).length, bar_start(2) - grid);
    undoes(&mut t, &before);
}

#[test]
fn a_held_key_is_one_undo_step() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Right,
            modifiers: OPTION_SHIFT,
            repeat,
        });
    }
    let grid = t.studio.tracks.list.timeline().grid().ticks();
    assert_eq!(times(&t, first).length, bar_start(2) + 3 * grid);
    undoes(&mut t, &before);
}

#[test]
fn enter_on_an_empty_place_adds_a_bar() {
    let (mut t, _) = arranged();
    let before = t.studio.song().clone();
    t.key(Key::End);
    t.key(Key::Enter);
    assert_eq!(places(&t, 0), [(0, 2), (4, 6), (6, 7)]);
    assert_eq!(times(&t, chosen(&t).unwrap()), bars(6, 7));
    undoes(&mut t, &before);
}

#[test]
fn enter_on_a_clip_still_opens_it() {
    let (mut t, [first, ..]) = arranged();
    let before = t.studio.song().clone();
    t.key(Key::Enter);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(chosen(&t), Some(first));
}

#[test]
fn command_ignores_the_grid_while_a_clip_is_dragged() {
    let (mut t, [first, ..]) = arranged();
    let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 0, 1, 7.0));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.send(Event::ModifiersChanged(COMMAND));
    let free = t.studio.tracks.list.timeline().landing().unwrap().1;
    assert!(free.start > 0 && free.start < TICKS_PER_QUARTER * 2);
    t.send(Event::PointerUp { point: to });
    assert_eq!(times(&t, first), free);
}

#[test]
fn a_drag_is_cancelled_without_a_change() {
    for cancel in ["escape", "window", "undo"] {
        let (mut t, _) = arranged();
        let holds = [
            (point(&t, 0, 1, 0.0), point(&t, 1, 8, 0.0)),
            (point(&t, 0, 0, 3.0), point(&t, 0, 1, 3.0)),
            (point(&t, 0, 2, -3.0), point(&t, 0, 4, -3.0)),
            (point(&t, 1, 5, 4.0), point(&t, 1, 7, 0.0)),
        ];
        for (place, (from, to)) in holds.into_iter().enumerate() {
            let before = t.studio.song().clone();
            if place == 3 {
                t.drag(from, from);
                t.send(Event::PointerDown {
                    point: from,
                    clicks: 2,
                    modifiers: NONE,
                });
            } else {
                t.down(from);
            }
            t.send(Event::PointerMove { point: to });
            assert!(
                t.studio.tracks.list.timeline().is_dragging(),
                "{cancel} {place}"
            );
            match cancel {
                "escape" => t.key(Key::Escape),
                "window" => {
                    t.send(Event::PointerCancel);
                }
                _ => {
                    t.command_z(false);
                }
            }
            t.send(Event::PointerUp { point: to });
            assert_eq!(*t.studio.song(), before, "{cancel} {place}");
            assert!(!t.studio.tracks.list.timeline().is_dragging());
        }
    }
}

#[test]
fn opening_another_song_ends_a_drag() {
    // The body, the left edge, the right edge and a new clip.
    for place in 0..4 {
        let (mut t, _) = arranged();
        let (from, to) = [
            (point(&t, 0, 1, 0.0), point(&t, 1, 8, 0.0)),
            (point(&t, 0, 0, 3.0), point(&t, 0, 1, 3.0)),
            (point(&t, 0, 2, -3.0), point(&t, 0, 4, -3.0)),
            (point(&t, 1, 5, 4.0), point(&t, 1, 7, 0.0)),
        ][place];
        if place == 3 {
            t.drag(from, from);
            t.send(Event::PointerDown {
                point: from,
                clicks: 2,
                modifiers: NONE,
            });
        } else {
            t.down(from);
        }
        t.send(Event::PointerMove { point: to });
        assert!(t.studio.tracks.list.timeline().is_dragging(), "{place}");
        t.studio.replace_song(Some(Song::default()), &mut t.text);
        t.send(Event::PointerUp { point: to });
        assert_eq!(*t.studio.song(), Song::default(), "{place}");
    }
}

#[test]
fn a_drag_near_a_side_scrolls_the_view() {
    let (mut t, _) = arranged();
    for _ in 0..3 {
        t.shortcut('=');
    }
    let from = point(&t, 0, 1, 0.0);
    let ruler = t.studio.tree.rect(t.studio.ids.song);
    let to = [ruler.x + ruler.w - 4.0, from[1]];
    t.down(from);
    t.send(Event::PointerMove { point: to });
    let start = |t: &Test| t.studio.tracks.list.timeline().across().visible().start;
    let was = start(&t);
    let now = Instant::now();
    let mut timeline = t.studio.tracks.list.timeline();
    assert!(timeline.is_auto_scrolling());
    timeline.auto_scroll(now);
    assert!(timeline.auto_scroll(now + Duration::from_millis(16)));
    drop(timeline);
    assert!(start(&t) > was);
    t.send(Event::PointerCancel);
    assert!(!t.studio.tracks.list.timeline().is_auto_scrolling());
}

/// Zooms out as far as it goes, so that there is room to drag into.
fn zoom_out(t: &mut Test) {
    let at = point(t, 0, 0, 20.0);
    t.send(Event::Zoom {
        point: at,
        amount: [0.01, 1.0],
    });
}

#[test]
fn a_two_bar_loop_becomes_a_song_with_a_gap_using_only_the_mouse() {
    let mut t = Test::new();
    t.click(60, 0);
    zoom_out(&mut t);
    // Repeat it up to eight bars with the right edge.
    let (from, to) = (point(&t, 0, 2, -3.0), point(&t, 0, 8, -3.0));
    drag(&mut t, from, to);
    assert_eq!(places(&t, 0), [(0, 8)]);
    // A new clip after a gap, drawn to bar 16.
    zoom_out(&mut t);
    let (from, to) = (point(&t, 0, 10, 4.0), point(&t, 0, 16, -4.0));
    double_drag(&mut t, from, to);
    assert_eq!(places(&t, 0), [(0, 8), (10, 16)]);
}

/// Presses Tab until the keyboard is where `there` says.
fn tab_until(t: &mut Test, there: impl Fn(&Test) -> bool) {
    for _ in 0..60 {
        if there(t) {
            return;
        }
        t.key(Key::Tab);
    }
    panic!("Tab never got there");
}

#[test]
fn a_two_bar_loop_becomes_a_song_with_a_gap_using_only_the_keyboard() {
    let mut t = Test::new();
    // A note, so that there is a loop to repeat.
    tab_until(&mut t, |t| t.focused() == Some(t.studio.ids.roll));
    t.key(Key::Enter);
    assert_eq!(t.notes().len(), 1);
    tab_until(&mut t, |t| {
        t.focused()
            .is_some_and(|id| t.studio.tracks.list.is_timeline(id))
    });
    // The clip at the start, then its right edge to eight bars.
    t.key(Key::Home);
    let first = chosen(&t).unwrap();
    for _ in 0..200 {
        if times(&t, first).end() >= bar_start(8) {
            break;
        }
        key(&mut t, Key::Right, OPTION_SHIFT);
    }
    // Past its end there is nothing. Two bars on, a new clip, and its edge to 16.
    t.key(Key::End);
    assert_eq!(chosen(&t), None);
    for _ in 0..200 {
        if t.cursor() >= bar_start(10) {
            break;
        }
        t.key(Key::Right);
    }
    t.key(Key::Enter);
    let new = chosen(&t).unwrap();
    for _ in 0..200 {
        if times(&t, new).end() >= bar_start(16) {
            break;
        }
        key(&mut t, Key::Right, OPTION_SHIFT);
    }
    assert_eq!(places(&t, 0), [(0, 8), (10, 16)]);
}

/// What is left of the second clip of `two_apart`: its content stays where it was.
fn cut(start: i64, end: i64) -> ClipTimes {
    let [start, end] = [start, end].map(bar_start);
    bars(4, 6).with_edges(start, end).unwrap()
}

/// A clip in bars 1 and 2, and another in bars 5 and 6, to drop on. The first is chosen.
fn two_apart() -> (Test, u64, u64) {
    let mut t = Test::new();
    t.click(60, 0);
    let under = t.add_clip(0, 4, 2, 62);
    let track = t.studio.track_at(0).unwrap();
    let over = t.studio.song().first_clip(track).unwrap().0.number();
    let at = point(&t, 0, 1, 0.0);
    drag(&mut t, at, at);
    (t, over, under)
}

#[test]
fn a_clip_dragged_onto_the_start_the_end_or_all_of_another_takes_its_place() {
    for (bar, expected, left) in [
        (3, vec![(3, 5), (5, 6)], Some(cut(5, 6))),
        (5, vec![(4, 5), (5, 7)], Some(cut(4, 5))),
        (4, vec![(4, 6)], None),
    ] {
        let (mut t, over, under) = two_apart();
        let before = t.studio.song().clone();
        let (from, to) = (point(&t, 0, 1, 0.0), point(&t, 0, bar + 1, 0.0));
        drag(&mut t, from, to);
        assert_eq!(places(&t, 0), expected, "bar {bar}");
        assert_eq!(times(&t, over), bars(bar, bar + 2));
        let rest = t.studio.song().clip(ClipId::new(under));
        assert_eq!(rest.map(Clip::times), left, "bar {bar}");
        undoes(&mut t, &before);
    }
}

/// Moves the chosen clip with Option and an arrow until it starts at a bar. Holding the key
/// is one undo step.
fn move_to(t: &mut Test, id: u64, bar: i64) {
    let mut repeat = false;
    for _ in 0..200 {
        let start = times(t, id).start;
        if start == bar_start(bar) {
            return;
        }
        let towards = if start < bar_start(bar) {
            Key::Right
        } else {
            Key::Left
        };
        t.send(Event::KeyDown {
            key: towards,
            modifiers: OPTION,
            repeat,
        });
        repeat = true;
    }
    panic!("it never got to bar {bar}");
}

#[test]
fn the_keyboard_can_drop_a_clip_onto_the_start_the_end_or_all_of_another() {
    // A clip trims what it passes, so it comes to the end of the other from beyond it.
    for (first, bar, left) in [
        (None, 3, Some(cut(5, 6))),
        (Some(8), 5, Some(cut(4, 5))),
        (None, 4, None),
    ] {
        let (mut t, over, under) = two_apart();
        if let Some(beyond) = first {
            let track = t.studio.track_at(0).unwrap();
            let id = ClipId::new(over);
            t.studio
                .apply(Command::ChangeClip(id, track, bars(beyond, beyond + 2)));
            t.studio.history.end_step();
        }
        let before = t.studio.song().clone();
        move_to(&mut t, over, bar);
        assert_eq!(times(&t, over), bars(bar, bar + 2), "bar {bar}");
        let rest = t.studio.song().clip(ClipId::new(under));
        assert_eq!(rest.map(Clip::times), left, "bar {bar}");
        undoes(&mut t, &before);
    }
}

#[test]
fn the_keyboard_can_drop_a_clip_onto_the_middle_of_another() {
    let mut t = Test::new();
    t.click(60, 0);
    t.add_clip(0, 4, 4, 62);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    let second = t.studio.track_at(1).unwrap();
    let clip = t.studio.song().first_clip(second).unwrap().0;
    t.studio.apply(Command::RemoveClip(clip));
    let over = t.add_clip(1, 5, 1, 64);
    let at = point(&t, 1, 5, 4.0);
    drag(&mut t, at, at);
    assert_eq!(chosen(&t), Some(over));
    let before = t.studio.song().clone();
    key(&mut t, Key::Up, OPTION);
    assert_eq!(places(&t, 0), [(0, 2), (4, 5), (5, 6), (6, 8)]);
    assert_eq!(places(&t, 1), []);
    undoes(&mut t, &before);
}

#[test]
fn ten_thousand_random_edits_while_it_plays_leave_no_note_stuck() {
    let (mut t, [first, ..]) = arranged();
    t.studio.run(ActionId::Play, false, &mut t.text);
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let mut changes = 0;
    for _ in 0..10_000 {
        let before = t.studio.tracks.list.timeline().is_dragging();
        assert!(!before);
        let was = t.studio.history.song().clone();
        match random(12) {
            0 => key(&mut t, Key::Left, OPTION),
            1 => key(&mut t, Key::Right, OPTION),
            2 => key(&mut t, Key::Up, OPTION),
            3 => key(&mut t, Key::Down, OPTION),
            4 => key(&mut t, Key::Left, OPTION_SHIFT),
            5 => key(&mut t, Key::Right, OPTION_SHIFT),
            6 => key(&mut t, Key::Delete, NONE),
            7 => key(&mut t, Key::Enter, NONE),
            8 => key(&mut t, Key::Left, NONE),
            9 => key(&mut t, Key::Right, NONE),
            10 => {
                t.undo();
            }
            _ => {
                t.redo();
            }
        }
        changes += usize::from(*t.studio.song() != was);
        // Enter on a clip gives the keyboard to its notes.
        if !t
            .studio
            .tree
            .focused()
            .is_some_and(|id| t.studio.tracks.list.is_timeline(id))
        {
            let id = t.studio.tracks.list.chosen_clips(&t.studio.tree);
            let mut services = Services {
                text: &mut t.text,
                clipboard: &mut *t.studio.clipboard,
            };
            t.studio.tree.focus(id, &mut services);
        }
        t.listen(64);
    }
    assert!(changes > 2_000, "{changes}");
    let _ = first;
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.listen(96_000);
    assert!(t.listen(4_800) < 1e-4);
}
