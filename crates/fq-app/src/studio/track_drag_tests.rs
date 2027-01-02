//! Dragging tracks into order, and parts below the last one to make a track.

use fq_model::{ClipId, Track};
use fq_time::bar_start;
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::track_list::FULL;

const NONE: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: false,
    control: false,
};
const OPTION: Modifiers = Modifiers { word: true, ..NONE };
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};

fn key(t: &mut Test, key: Key, modifiers: Modifiers) {
    t.send(Event::KeyDown {
        key,
        modifiers,
        repeat: false,
    });
}

/// A point of a track's name, `down` of the way from its top.
fn name_point(t: &Test, place: usize, down: f32) -> [f32; 2] {
    let name = t.studio.tree.rect(t.row(place)[0]);
    [name.x + name.w / 2.0, name.y + name.h * down]
}

/// A point of the timeline one row below the last track.
fn below(t: &Test, tick: i64) -> [f32; 2] {
    let last = t.ids().len() - 1;
    let [x, y] = t.row_point(last, tick);
    let height = t.studio.tree.rect(t.row(last)[4]).h;
    [x, y + height * 0.8]
}

/// A point in the middle of a part in the first bar, away from its edges.
fn part_point(t: &Test, place: usize) -> [f32; 2] {
    t.row_point(place, bar_start(1) / 2)
}

fn clips(t: &Test, place: usize) -> Vec<ClipId> {
    let (_, track) = t.studio.song().tracks().nth(place).unwrap();
    track.clips().map(|(id, _)| id).collect()
}

fn press(t: &mut Test, point: [f32; 2], modifiers: Modifiers) {
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers,
    });
}

#[test]
fn a_track_dragged_by_its_name_moves_as_one_step() {
    for (from, to, down, order) in [
        (2, 0, 0.2, "CAB"),
        (0, 2, 0.8, "BCA"),
        (0, 1, 0.8, "BAC"),
        (2, 1, 0.2, "ACB"),
    ] {
        let mut t = Test::with_three();
        let before = t.studio.song().clone();
        let (a, b) = (name_point(&t, from, 0.5), name_point(&t, to, down));
        t.drag(a, b);
        assert_eq!(t.names().concat(), order, "{from} to {to}");
        assert_eq!(t.names()[t.chosen_track()], t_name(&before, from));
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before);
        assert!(t.redo());
        assert_eq!(t.names().concat(), order);
    }
}

fn t_name(song: &Song, place: usize) -> String {
    let (_, track) = song.tracks().nth(place).unwrap();
    track.info().name.clone()
}

#[test]
fn a_track_let_go_where_it_was_is_not_an_edit() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    let from = name_point(&t, 1, 0.5);
    t.drag(from, [from[0], from[1] + 8.0]);
    assert_eq!(*t.studio.song(), before);
    // The step before is the one that wrote the note, not a move.
    assert!(t.undo());
    assert_eq!(t.names().concat(), "ABC");
}

#[test]
fn escape_puts_a_dragged_track_back() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    let (from, to) = (name_point(&t, 2, 0.5), name_point(&t, 0, 0.2));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_press_without_a_drag_still_chooses() {
    let mut t = Test::with_three();
    let at = name_point(&t, 2, 0.5);
    t.drag(at, [at[0] + 2.0, at[1] + 2.0]);
    assert_eq!(t.chosen_track(), 2);
    assert_eq!(t.names().concat(), "ABC");
}

#[test]
fn a_track_that_is_not_chosen_can_be_dragged_straight_away() {
    let mut t = Test::with_three();
    assert_eq!(t.chosen_track(), 1);
    let (from, to) = (name_point(&t, 0, 0.5), name_point(&t, 2, 0.8));
    t.drag(from, to);
    assert_eq!((t.names().concat(), t.chosen_track()), ("BCA".into(), 2));
}

#[test]
fn the_mixer_has_the_same_order() {
    let mut t = Test::with_three();
    let mute = t.row(2)[1];
    t.click_on(mute);
    let (from, to) = (name_point(&t, 2, 0.5), name_point(&t, 0, 0.2));
    t.drag(from, to);
    t.show_mixer();
    assert_eq!(t.faint_strips(), [true, false, false]);
}

#[test]
fn a_part_dragged_below_the_last_track_makes_a_track() {
    let mut t = Test::with_three();
    let first = t.ids()[0];
    let effect = fq_model::Effect::new("freequency.echo");
    let id = t.studio.song().new_device_id();
    let chain = fq_model::Chain::Track(first);
    t.studio
        .apply(Command::AddEffect(chain, id, 0, Box::new(effect)));
    let before = t.studio.song().clone();
    let part = clips(&t, 0)[0];
    let from = part_point(&t, 0);
    let to = below(&t, bar_start(1) / 2);
    t.down(from);
    t.send(Event::PointerMove { point: to });
    assert_eq!(t.studio.new_track_label(), Some("New track"));
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.studio.new_track_label(), None);
    assert_eq!(t.ids().len(), 4);
    assert_eq!(t.chosen_track(), 3);
    assert_eq!(clips(&t, 3), [part]);
    assert!(clips(&t, 0).is_empty());
    let (_, first) = t.studio.song().tracks().next().unwrap();
    let (_, new) = t.studio.song().tracks().nth(3).unwrap();
    assert_eq!(new.kind(), first.kind());
    assert_eq!(new.instrument().1, first.instrument().1);
    let effects = |track: &Track| {
        let all = track.effects().map(|(_, effect)| effect.clone());
        all.collect::<Vec<_>>()
    };
    assert_eq!(effects(new).len(), 1);
    assert_eq!(effects(new), effects(first));
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn option_leaves_the_part_and_copies_it() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    let from = part_point(&t, 0);
    let to = below(&t, bar_start(1) / 2);
    press(&mut t, from, OPTION);
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.ids().len(), 4);
    assert_eq!(clips(&t, 0).len(), 1);
    assert_eq!((t.pitches(0), t.pitches(3)), (vec![60], vec![60]));
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn escape_cancels_a_part_held_below_the_tracks() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    let from = part_point(&t, 0);
    let to = below(&t, bar_start(1) / 2);
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.studio.new_track_label(), None);
}

#[test]
fn parts_that_play_together_cannot_share_a_track() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    // All three parts are in the first bars.
    let from = part_point(&t, 0);
    t.click_clip(0);
    t.studio
        .run(ActionId::Note(NoteAction::ChooseAll), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let to = below(&t, bar_start(1) / 2);
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    assert_eq!(*t.studio.song(), before);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Parts that play at the same time cannot go to one track.")
    );
}

#[test]
fn a_full_song_takes_no_new_track_and_says_why() {
    let mut t = Test::new();
    t.click(60, 0);
    while t.studio.song().tracks().count() < Song::MOST_TRACKS {
        t.studio.add_track(Track::SYNTH, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
    }
    t.studio.choose_place(0, &mut t.text);
    t.studio.run(ActionId::ZoomOut, false, &mut t.text);
    t.size.h = 1400.0;
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let before = t.studio.song().clone();
    let from = part_point(&t, 0);
    let to = below(&t, bar_start(1) / 2);
    t.down(from);
    t.send(Event::PointerMove { point: to });
    assert_eq!(t.studio.new_track_label(), Some(FULL));
    t.send(Event::PointerUp { point: to });
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn option_and_down_on_the_last_track_makes_one_by_keyboard() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    t.click_clip(2);
    key(&mut t, Key::Down, OPTION);
    assert_eq!(t.ids().len(), 4);
    assert_eq!(t.pitches(3), [64]);
    // A key that is held would go on to make track after track.
    t.send(Event::KeyDown {
        key: Key::Down,
        modifiers: OPTION,
        repeat: true,
    });
    assert_eq!(t.ids().len(), 4);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn tab_while_renaming_goes_on_to_the_next_track() {
    let mut t = Test::with_three();
    let first = name_point(&t, 0, 0.5);
    for clicks in [1, 2] {
        t.send(Event::PointerDown {
            point: first,
            clicks,
            modifiers: NONE,
        });
        t.send(Event::PointerUp { point: first });
    }
    t.type_text("One");
    t.key(Key::Tab);
    assert_eq!(t.names().concat(), "OneBC");
    t.type_text("Two");
    key(&mut t, Key::Tab, SHIFT);
    assert_eq!(t.names().concat(), "OneTwoC");
    t.type_text("First");
    t.key(Key::Enter);
    assert_eq!(t.names().concat(), "FirstTwoC");
}

/// A small generator, so that a failure can be run again.
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % count
    }
}

#[test]
fn undo_gives_back_the_song_after_a_thousand_random_drags() {
    let mut t = Test::with_three();
    let mut random = Random(1);
    let (mut tracks_moved, mut tracks_made) = (0, 0);
    for round in 0..1_000 {
        let before = t.studio.song().clone();
        let count = t.ids().len();
        if random.below(2) == 0 {
            let from = name_point(&t, random.below(count), 0.5);
            let to = name_point(&t, random.below(count), random.below(10) as f32 / 10.0);
            t.drag(from, to);
        } else {
            let places: Vec<_> = (0..count).filter(|p| !clips(&t, *p).is_empty()).collect();
            let from = part_point(&t, places[random.below(places.len())]);
            let to = below(&t, bar_start(random.below(3) as i64) + bar_start(1) / 2);
            let modifiers = if random.below(2) == 0 { NONE } else { OPTION };
            press(&mut t, from, modifiers);
            t.send(Event::PointerMove { point: to });
            t.send(Event::PointerUp { point: to });
        }
        if *t.studio.song() != before {
            if t.ids().len() > count {
                tracks_made += 1;
            } else {
                tracks_moved += 1;
            }
            assert!(t.undo(), "round {round}");
            assert_eq!(*t.studio.song(), before, "round {round}");
        }
    }
    assert!(
        tracks_moved > 200 && tracks_made > 200,
        "{tracks_moved} {tracks_made}"
    );
}

#[test]
fn a_change_of_order_while_playing_changes_nothing_that_is_heard() {
    let heard = |drag: bool| {
        let mut t = Test::with_three();
        t.key(Key::Space);
        let (mut left, _) = t.device.record(2_400);
        t.studio.update();
        if drag {
            let (from, to) = (name_point(&t, 2, 0.5), name_point(&t, 0, 0.2));
            t.drag(from, to);
            assert_eq!(t.names().concat(), "CAB");
        }
        t.studio.update();
        left.extend(t.device.record(48_000).0);
        assert!(t.studio.is_playing());
        left
    };
    let (still, moved) = (heard(false), heard(true));
    let apart = still
        .iter()
        .zip(&moved)
        .fold(0.0_f32, |most, (a, b)| most.max((a - b).abs()));
    assert!(
        still.iter().any(|sample| sample.abs() > 0.01),
        "it is heard"
    );
    // Only the order in which the tracks are added up differs.
    assert!(apart < 1e-5, "{apart}");
}

#[test]
fn a_line_shows_where_a_dragged_track_will_land() {
    let mut t = Test::with_three();
    let from = name_point(&t, 2, 0.5);
    t.down(from);
    for (place, down, gap) in [(0, 0.2, 0), (0, 0.8, 1), (1, 0.8, 2), (2, 0.8, 3)] {
        let point = name_point(&t, place, down);
        t.send(Event::PointerMove { point });
        assert_eq!(t.studio.tracks.list.gap(&t.studio.tree), Some(gap));
    }
    t.key(Key::Escape);
    assert_eq!(t.studio.tracks.list.gap(&t.studio.tree), None);
}

#[test]
fn the_list_scrolls_under_a_track_dragged_to_its_edge() {
    let mut t = Test::new();
    while t.studio.song().tracks().count() < Song::MOST_TRACKS {
        t.studio.add_track(Track::SYNTH, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
    }
    t.studio.choose_place(0, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let top = |t: &Test| t.studio.tree.rect(t.row(0)[0]).y;
    let view = t.studio.tracks.list.viewport(&t.studio.tree);
    let from = name_point(&t, 0, 0.5);
    let before = top(&t);
    t.down(from);
    t.send(Event::PointerMove {
        point: [from[0], view.y + view.h - 2.0],
    });
    assert_eq!(t.studio.wake(), Wake::NextFrame);
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(20));
        t.studio.update();
        t.studio.layout(t.size, &mut t.text);
    }
    assert!(top(&t) < before, "it has scrolled down");
}

#[test]
fn option_shift_and_down_copies_the_chosen_parts_to_a_new_track() {
    let mut t = Test::with_three();
    let before = t.studio.song().clone();
    t.click_clip(0);
    let modifiers = Modifiers {
        shift: true,
        ..OPTION
    };
    key(&mut t, Key::Down, modifiers);
    assert_eq!(t.ids().len(), 4);
    assert_eq!((t.pitches(0), t.pitches(3)), (vec![60], vec![60]));
    // A held key makes no more.
    t.send(Event::KeyDown {
        key: Key::Down,
        modifiers,
        repeat: true,
    });
    assert_eq!(t.ids().len(), 4);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}
