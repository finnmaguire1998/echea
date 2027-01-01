//! Folding tracks and making them taller.

use fq_model::{Track, TrackId};

use super::{
    drop_tests::{kick, write},
    file_tests::Folder,
    tests::Test,
    *,
};
use crate::{row_height::Height, track_list::Landing};

const FOLDED: f32 = 24.0;
const NORMAL: f32 = 46.0;
const TALL: f32 = 92.0;
const OPTION: Modifiers = Modifiers {
    word: true,
    ..Modifiers {
        shift: false,
        command: false,
        word: false,
        control: false,
    }
};

fn with_tracks(count: usize) -> Test {
    let mut t = Test::new();
    for _ in 1..count {
        t.studio.add_track(Track::SYNTH, &mut t.text);
    }
    t.studio.choose_place(0, &mut t.text);
    t.resize((1000.0, 700.0));
    t
}

fn ids(t: &Test) -> Vec<TrackId> {
    t.studio.song().tracks().map(|(id, _)| id).collect()
}

fn name(t: &Test, place: usize) -> Rect {
    t.studio.tree.rect(t.studio.tracks.list.controls(place)[0])
}

fn clips(t: &Test, place: usize) -> Rect {
    t.studio.tree.rect(t.studio.tracks.list.controls(place)[4])
}

fn arrow(t: &Test, place: usize) -> Rect {
    t.studio.tree.rect(t.studio.tracks.list.arrow(place))
}

fn heights(t: &Test, count: usize) -> Vec<f32> {
    (0..count).map(|place| name(t, place).h).collect()
}

fn press(t: &mut Test, point: [f32; 2], modifiers: Modifiers) {
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers,
    });
    t.send(Event::PointerUp { point });
}

fn middle(area: Rect) -> [f32; 2] {
    [area.x + area.w / 2.0, area.y + area.h / 2.0]
}

fn click_arrow(t: &mut Test, place: usize, modifiers: Modifiers) {
    let point = middle(arrow(t, place));
    press(t, point, modifiers);
}

fn set(t: &mut Test, place: usize, height: Height) {
    t.studio.choose_place(place, &mut t.text);
    t.studio.run(ActionId::Height(height), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

/// Where the notes of the first part of a track are, in the window.
fn part(t: &Test, place: usize, bar: i64) -> [f32; 2] {
    let area = clips(t, place);
    let tick = bar_start(bar) + bar_start(1) / 2;
    let x = t.studio.tracks.list.timeline().across().place(tick as f64) as f32;
    [area.x + x, area.y + area.h / 2.0]
}

#[test]
fn the_arrow_goes_between_the_three_heights_without_editing_the_song() {
    let mut t = with_tracks(3);
    let song = t.studio.song().clone();
    let top = name(&t, 0).y;
    for height in [TALL, FOLDED, NORMAL] {
        click_arrow(&mut t, 0, Modifiers::default());
        assert_eq!(heights(&t, 3), [height, NORMAL, NORMAL]);
        assert_eq!(name(&t, 0).y, top, "the clicked row stays");
        assert_eq!(name(&t, 1).y, top + height);
        assert_eq!(clips(&t, 0).h, height);
        assert_eq!(clips(&t, 1).y, top + height);
    }
    assert_eq!(*t.studio.song(), song);
    // The step before is still the adding of the last track.
    assert!(t.undo());
    assert_eq!(ids(&t).len(), 2);
}

#[test]
fn option_and_the_arrow_give_every_track_that_height() {
    let mut t = with_tracks(3);
    set(&mut t, 2, Height::Folded);
    click_arrow(&mut t, 1, OPTION);
    assert_eq!(heights(&t, 3), [TALL; 3]);
    click_arrow(&mut t, 1, OPTION);
    assert_eq!(heights(&t, 3), [FOLDED; 3]);
}

#[test]
fn a_folded_row_hides_the_volume_and_keeps_the_rest_inside_it() {
    let mut t = with_tracks(2);
    let [_, _, volume, ..] = t.studio.tracks.list.controls(0);
    assert!(t.is_visible(volume));
    set(&mut t, 0, Height::Folded);
    let [_, mute, volume, menu, _] = t.studio.tracks.list.controls(0);
    assert!(!t.is_visible(volume));
    let row = name(&t, 0);
    for id in [mute, menu, t.studio.tracks.list.arrow(0)] {
        let area = t.studio.tree.rect(id);
        assert!(t.is_visible(id));
        assert!(area.y >= row.y && area.y + area.h <= row.y + row.h);
    }
}

#[test]
fn the_keyboard_folds_with_the_arrow_and_with_find() {
    let mut t = with_tracks(2);
    click_arrow(&mut t, 0, Modifiers::default());
    t.key(Key::Enter);
    assert_eq!(heights(&t, 2), [FOLDED, NORMAL]);
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: OPTION,
        repeat: false,
    });
    assert_eq!(heights(&t, 2), [NORMAL; 2]);
    t.studio
        .run(ActionId::AllHeights(Height::Tall), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(heights(&t, 2), [TALL; 2]);
}

#[test]
fn clips_are_chosen_and_moved_between_rows_of_different_heights() {
    let mut t = with_tracks(3);
    set(&mut t, 0, Height::Folded);
    set(&mut t, 1, Height::Tall);
    t.scroll_list(-10_000.0);
    // The first track's part can be chosen while it is folded, and moved two rows down.
    let from = part(&t, 0, 0);
    // A bar of the third track that is free.
    let to = part(&t, 2, 4);
    let before = t.studio.song().track(ids(&t)[2]).unwrap().clips().count();
    t.drag(from, to);
    let song = t.studio.song();
    assert_eq!(song.track(ids(&t)[0]).unwrap().clips().count(), 0);
    assert_eq!(song.track(ids(&t)[2]).unwrap().clips().count(), before + 1);
}

#[test]
fn clips_move_to_and_from_tall_rows_with_the_list_scrolled() {
    let mut t = with_tracks(5);
    for (place, height) in [(0, Height::Tall), (1, Height::Folded), (2, Height::Tall)] {
        set(&mut t, place, height);
    }
    let count = |t: &Test, place: usize| {
        let track = t.studio.song().track(ids(t)[place]).unwrap();
        track.clips().count()
    };
    t.scroll_list(-10_000.0);
    t.scroll_list(40.0);
    // A press on a part in a tall row chooses it.
    let from = part(&t, 2, 0);
    press(&mut t, from, Modifiers::default());
    assert_eq!(t.studio.tracks.chosen, ids(&t)[2]);
    assert!(t.studio.tracks.clip.is_some());
    // From a tall row up into a folded one, and from there down into a tall one.
    let to = part(&t, 1, 4);
    t.drag(from, to);
    assert_eq!([count(&t, 1), count(&t, 2)], [2, 0]);
    let from = part(&t, 1, 4);
    let area = clips(&t, 2);
    // Low in the tall row, which a row of the usual height would not reach.
    t.drag(from, [part(&t, 2, 4)[0], area.y + area.h - 4.0]);
    assert_eq!([count(&t, 1), count(&t, 2)], [1, 1]);
}

#[test]
fn a_file_is_dropped_on_a_tall_row_and_on_a_normal_one() {
    let folder = Folder::new();
    let sound = write(&folder.join("Kick.wav"), &kick());
    let mut t = with_tracks(3);
    set(&mut t, 0, Height::Tall);
    t.scroll_list(-10_000.0);
    // The bottom of the tall row, and the row below it.
    for place in [0, 1] {
        let area = clips(&t, place);
        let point = [name(&t, place).x + 60.0, area.y + area.h - 3.0];
        let landing = t.studio.tracks.list.drop_at(&t.studio.tree, point, &[]);
        assert_eq!(landing, Some(Landing::Track(place)));
        let tracks = ids(&t).len();
        t.drop_at(std::slice::from_ref(&sound), Some(point));
        t.wait_for_sounds();
        assert_eq!(ids(&t).len(), tracks, "no new track");
        let track = t.studio.song().track(ids(&t)[place]).unwrap();
        assert!(track.clips().count() >= 1);
    }
}

#[test]
fn a_file_is_dropped_on_the_row_under_it_also_when_scrolled() {
    let folder = Folder::new();
    let sound = write(&folder.join("Kick.wav"), &kick());
    let mut t = with_tracks(16);
    for (place, height) in [(0, Height::Tall), (1, Height::Folded), (2, Height::Tall)] {
        set(&mut t, place, height);
    }
    for scroll in [-10_000.0, 100.0] {
        t.scroll_list(scroll);
        let song = t.studio.tree.rect(t.studio.ids.song);
        let seen: Vec<_> = (0..16)
            .filter(|place| {
                let y = middle(name(&t, *place))[1];
                y > song.y + crate::timeline::RULER && y < song.y + song.h
            })
            .collect();
        assert!(!seen.is_empty(), "{scroll}");
        for place in seen {
            let point = middle(name(&t, place));
            let landing = t.studio.tracks.list.drop_at(&t.studio.tree, point, &[]);
            assert_eq!(landing, Some(Landing::Track(place)), "{scroll}");
            let lit = t
                .studio
                .tracks
                .list
                .landing_area(&t.studio.tree, Landing::Track(place));
            // A row that is partly out of sight is lit from the ruler down.
            let row = name(&t, place);
            let first = song.y + crate::timeline::RULER;
            let top = row.y.min(song.y + song.h - row.h).max(first);
            assert_eq!((lit.y, lit.h), (top, row.h));
        }
    }
    // A real drop goes to that track too.
    t.scroll_list(-10_000.0);
    let point = middle(name(&t, 1));
    t.drop_at(&[sound], Some(point));
    t.wait_for_sounds();
    let second = t.studio.song().track(ids(&t)[1]).unwrap();
    assert_eq!(second.clips().count(), 1);
}

#[test]
fn the_row_that_was_clicked_stays_under_the_pointer() {
    let mut t = with_tracks(16);
    for place in 0..16 {
        set(&mut t, place, Height::Tall);
    }
    // Scrolled to the very end, where less content would pull every row down.
    t.scroll_list(10_000.0);
    let top = name(&t, 15).y;
    click_arrow(&mut t, 15, Modifiers::default());
    assert_eq!(name(&t, 15).y, top);
    assert_eq!(name(&t, 15).h, FOLDED);
    click_arrow(&mut t, 15, OPTION);
    assert_eq!(name(&t, 15).y, top);
    assert_eq!(heights(&t, 16), [NORMAL; 16]);
}

#[test]
fn the_clicked_row_stays_when_rows_above_it_shrink_near_the_top() {
    let mut t = with_tracks(6);
    for place in 0..6 {
        set(&mut t, place, Height::Tall);
    }
    for scroll in [0.0, 60.0] {
        click_arrow_of_all(&mut t, Height::Tall);
        t.scroll_list(-10_000.0);
        t.scroll_list(scroll);
        let top = name(&t, 1).y;
        click_arrow(&mut t, 1, OPTION);
        assert_eq!(heights(&t, 6), [FOLDED; 6]);
        assert_eq!(name(&t, 1).y, top, "{scroll}");
    }
    // Scrolling down closes the room that was left above the first row.
    let first = name(&t, 0).y;
    t.scroll_list(10_000.0);
    t.scroll_list(-10_000.0);
    assert!(name(&t, 0).y < first);
    assert_eq!(name(&t, 0).y, clips(&t, 0).y);
    let ruler = t.studio.tree.rect(t.studio.ids.song).y + crate::timeline::RULER;
    assert_eq!(name(&t, 0).y, ruler + fq_ui::look::RING_REACH);
}

fn click_arrow_of_all(t: &mut Test, height: Height) {
    t.studio
        .run(ActionId::AllHeights(height), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn heights_are_remembered_with_the_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio.add_track(Track::SYNTH, &mut t.text);
    t.resize((1000.0, 700.0));
    set(&mut t, 0, Height::Folded);
    set(&mut t, 1, Height::Tall);
    t.save_as(folder.join("Song"));
    t.quit();
    drop(t);
    let mut t = folder.launch();
    t.resize((1000.0, 700.0));
    assert_eq!(heights(&t, 2), [FOLDED, TALL]);
    // A copy has them too, and another song does not.
    t.save_as(folder.join("Copy"));
    t.command('n', false);
    t.resize((1000.0, 700.0));
    assert_eq!(name(&t, 0).h, NORMAL);
    t.open(folder.join("Copy.echea"));
    t.resize((1000.0, 700.0));
    assert_eq!(heights(&t, 2), [FOLDED, TALL]);
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let mut t = with_tracks(16);
    t.resize(crate::SMALLEST_WINDOW);
    for height in [Height::Folded, Height::Tall] {
        t.studio
            .run(ActionId::AllHeights(height), false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        // At this size the list is a strip, which rows of any height leave as it is.
        assert!(!t.studio.tracks.list.is_shown(&t.studio.tree));
    }
}

#[test]
fn a_height_of_a_track_that_is_gone_is_not_given_to_another() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1000.0, 700.0));
    t.save_as(folder.join("Song"));
    t.studio.add_track(Track::SYNTH, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    set(&mut t, 1, Height::Folded);
    t.command('n', false);
    t.press("save the changes to “Song”?", "Don’t Save");
    t.open(folder.join("Song.echea"));
    t.studio.add_track(Track::SYNTH, &mut t.text);
    t.resize((1000.0, 700.0));
    assert_eq!(heights(&t, 2), [NORMAL; 2]);
}

impl Test {
    fn scroll_list(&mut self, by: f32) {
        let song = self.studio.tree.rect(self.studio.ids.song);
        let point = [song.x + 60.0, song.y + crate::timeline::RULER + 10.0];
        self.send(Event::Scroll {
            point,
            delta: [0.0, by],
        });
        self.studio.layout(self.size, &mut self.text);
    }
}
