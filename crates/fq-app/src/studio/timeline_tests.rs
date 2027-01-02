//! The timeline, by mouse and by keyboard: every action, and what undoes it.

use fq_model::{Clip, ClipId, ClipTimes, LoopRange, Note, TrackId};
use fq_time::{TICKS_PER_QUARTER, bar_start};
use fq_ui::tree::Modifiers;

use super::{
    tests::{Test, drawn},
    *,
};
use crate::{timeline::RULER, track_list::LEFT};

const STEP: i64 = TICKS_PER_SIXTEENTH;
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

fn bars(start: i64, end: i64) -> LoopRange {
    LoopRange {
        start: bar_start(start),
        length: bar_start(end - start),
        on: true,
    }
}

impl Test {
    /// Where the ruler is, or the same part of a strip.
    fn ruler(&self) -> Rect {
        let song = self.studio.tree.rect(self.studio.ids.song);
        Rect::new(song.x + LEFT, song.y, song.w - LEFT - 12.0, RULER)
    }

    /// Where a tick is across the window.
    fn x_of(&self, tick: i64) -> f32 {
        let place = self
            .studio
            .tracks
            .list
            .timeline()
            .across()
            .place(tick as f64);
        self.ruler().x + place as f32
    }

    pub(super) fn ruler_point(&self, tick: i64) -> [f32; 2] {
        [self.x_of(tick), self.ruler().y + RULER / 2.0]
    }

    /// Clicks where a bar starts, counted from 0.
    pub fn click_ruler(&mut self, bar: i64) {
        let point = self.ruler_point(bar_start(bar));
        self.drag(point, point);
    }

    pub fn cursor(&self) -> i64 {
        self.studio.tracks.list.timeline().cursor()
    }

    /// A point in the row of a track, or in the strip if that shows.
    pub fn row_point(&self, place: usize, tick: i64) -> [f32; 2] {
        let list = &self.studio.tracks.list;
        let id = if list.is_shown(&self.studio.tree) {
            self.row(place)[4]
        } else {
            list.strip()[1]
        };
        let row = self.studio.tree.rect(id);
        [self.x_of(tick), row.y + row.h / 2.0]
    }

    /// Clicks the middle of a track's first clip.
    pub fn click_clip(&mut self, place: usize) {
        let point = self.clip_point(place);
        self.drag(point, point);
    }

    /// The middle of a track's first clip.
    pub fn clip_point(&self, place: usize) -> [f32; 2] {
        let track = self.studio.track_at(place).unwrap();
        let times = self.studio.song().first_clip(track).unwrap().1.times();
        self.row_point(place, times.start + times.length / 2)
    }

    fn loop_range(&self) -> LoopRange {
        self.studio.song().loop_range()
    }

    fn clip(&self) -> Option<u64> {
        self.studio.tracks.clip.map(ClipId::number)
    }

    fn pitches_shown(&mut self) -> Vec<u8> {
        self.shortcut('a');
        let id = self.studio.tracks.clip;
        let clip = id.and_then(|id| self.studio.song().clip(id));
        clip.map_or(Vec::new(), |clip| {
            clip.notes().map(|(_, n)| n.pitch).collect()
        })
    }

    /// Adds a clip with one note, which lasts a step, at its start. Bars are counted from 0.
    pub fn add_clip(&mut self, place: usize, start: i64, length: i64, pitch: u8) -> u64 {
        let song = self.studio.song();
        let id = song.new_clip_id();
        let note = Note {
            pitch,
            velocity: 100,
            start: 0,
            length: STEP,
        };
        let times = ClipTimes::new(bar_start(start), bar_start(length));
        let clip = Clip::new(times).with_notes([(song.new_note_id(), note)]);
        let track = self.studio.track_at(place).unwrap();
        self.studio
            .apply(Command::AddClip(track, id, Box::new(clip)));
        self.studio.history.end_step();
        self.studio.layout(self.size, &mut self.text);
        id.number()
    }

    /// Two tracks. The first has clips in bars 1 to 2 and 5 to 6, and the second in 3 to 4.
    fn with_clips() -> Self {
        let mut t = Self::new();
        t.click(60, 0);
        t.add_clip(0, 4, 2, 62);
        t.studio.add_track(Track::SYNTH, &mut t.text);
        let second = t.studio.track_at(1).unwrap();
        let clip = t.studio.song().first_clip(second).unwrap().0;
        t.studio.apply(Command::RemoveClip(clip));
        t.add_clip(1, 2, 2, 64);
        t.click_clip(0);
        // With the keyboard in the timeline.
        t
    }

    fn focus_is_in_timeline(&self) -> bool {
        let focused = self.studio.tree.focused();
        focused.is_some_and(|id| self.studio.tracks.list.is_timeline(id))
    }

    fn shown(&self) -> std::ops::Range<f64> {
        self.studio.tracks.list.timeline().across().visible()
    }

    fn scale(&self) -> f64 {
        self.studio.tracks.list.timeline().across().scale()
    }
}

#[test]
fn play_starts_at_the_cursor_and_stop_returns_to_it() {
    let mut t = Test::new();
    t.click_ruler(1);
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.playhead().unwrap() >= bar_start(1));
    t.key(Key::Space);
    t.listen(256);
    t.studio.update();
    assert_eq!(t.studio.playhead(), None);
    assert_eq!(t.cursor(), bar_start(1));
}

#[test]
fn a_click_on_the_ruler_or_an_empty_place_moves_the_cursor() {
    let mut t = Test::with_clips();
    let before = t.studio.song().clone();
    let chosen = t.clip();
    for (point, bar) in [
        (t.ruler_point(bar_start(5)), 5),
        (t.row_point(0, bar_start(3)), 3),
        // Below the last track.
        ([t.x_of(bar_start(7)), t.row_point(1, 0)[1] + 40.0], 7),
    ] {
        t.drag(point, point);
        assert_eq!(t.cursor(), bar_start(bar));
        assert_eq!(t.clip(), chosen, "the notes still show");
        assert!(t.focus_is_in_timeline());
    }
    assert_eq!(*t.studio.song(), before);
    assert!(t.studio.history.can_undo());
}

#[test]
fn the_top_bar_shows_the_cursor_while_stopped() {
    let mut t = Test::new();
    let shown = |t: &Test| {
        let label = t.studio.tree.get::<Position>(t.studio.ids.position);
        label.unwrap().text().to_owned()
    };
    t.click_ruler(1);
    assert_eq!(shown(&t), "2.1.1");
    t.key(Key::Space);
    t.listen(48_000);
    t.studio.update();
    assert_ne!(shown(&t), "2.1.1");
    t.key(Key::Space);
    assert_eq!(shown(&t), "2.1.1");
}

#[test]
fn the_cursor_lands_on_the_grid_unless_command_is_held() {
    let mut t = Test::new();
    // 8 bars in 740 points, so the lines are beats.
    let at = 3 * TICKS_PER_QUARTER + 7_000;
    let point = t.ruler_point(at);
    t.drag(point, point);
    assert_eq!(t.cursor(), 3 * TICKS_PER_QUARTER);
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: COMMAND,
    });
    t.send(Event::PointerUp { point });
    assert!((t.cursor() - at).abs() < 100, "{}", t.cursor());
}

#[test]
fn play_starts_at_bar_1_if_nothing_would_play() {
    let mut t = Test::new();
    for (bar, on, from) in [
        (1, true, 1),
        (2, true, 0),
        (5, true, 0),
        (1, false, 1),
        (2, false, 0),
    ] {
        if t.loop_range().on != on {
            t.shortcut('l');
        }
        t.click_ruler(bar);
        t.key(Key::Space);
        t.listen(256);
        assert_eq!(
            t.studio.sound.position().map(|at| at / bar_start(1)),
            Some(from)
        );
        t.key(Key::Space);
        assert_eq!(t.cursor(), bar_start(bar));
    }
    // Inside a loop that is after the end, it does play from there.
    let mut t = Test::new();
    t.studio.apply(Command::SetLoop(bars(4, 6)));
    t.click_ruler(5);
    t.key(Key::Space);
    t.listen(256);
    assert!(t.studio.sound.position() >= Some(bar_start(5)));
}

#[test]
fn the_cursor_stays_when_the_song_ends_by_itself() {
    let mut t = Test::new();
    t.shortcut('l');
    t.click_ruler(1);
    t.key(Key::Space);
    for _ in 0..10 {
        t.listen(48_000);
        t.studio.update();
    }
    assert!(!t.studio.is_playing());
    assert_eq!(t.cursor(), bar_start(1));
}

#[test]
fn a_click_while_playing_jumps() {
    let mut t = Test::with_clips();
    t.shortcut('l');
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.sound.position() < Some(bar_start(1)));
    let starts = t.device_starts();
    t.click_ruler(5);
    t.listen(4_800);
    t.studio.update();
    let position = t.studio.sound.position().unwrap();
    assert!((bar_start(5)..bar_start(6)).contains(&position));
    assert!(t.studio.is_playing());
    assert_eq!(t.device_starts(), starts);
    t.key(Key::Home);
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.sound.position() < Some(bar_start(1)));
}

#[test]
fn dragging_the_loop_moves_it_as_one_step() {
    let mut t = Test::new();
    let first = t.loop_range();
    assert_eq!(first, bars(0, 2));
    let steps = [
        // Its body, its end and its start.
        (bar_start(1), bar_start(4), bars(3, 5)),
        (bar_start(5) - 200, bar_start(7), bars(3, 7)),
        (bar_start(3) + 200, bar_start(4), bars(4, 7)),
    ];
    for (from, to, after) in steps {
        let before = t.loop_range();
        let [from, to] = [from, to].map(|tick| t.ruler_point(tick));
        t.down(from);
        for part in [0.3, 0.6, 1.0] {
            let x = from[0] + (to[0] - from[0]) * part;
            t.send(Event::PointerMove { point: [x, to[1]] });
            assert_eq!(t.loop_range(), before, "not before the release");
        }
        assert_eq!(t.studio.tracks.list.timeline().shown_loop(), after);
        t.send(Event::PointerUp { point: to });
        assert_eq!(t.loop_range(), after);
        assert!(t.undo());
        assert_eq!(t.loop_range(), before);
        assert!(t.redo());
        assert_eq!(t.loop_range(), after);
    }
    assert_eq!(t.cursor(), 0);
    for _ in 0..3 {
        t.undo();
    }
    assert_eq!(t.loop_range(), first);
    assert!(!t.studio.history.can_undo());
}

#[test]
fn escape_undo_and_another_song_cancel_a_loop_drag() {
    for how in 0..3 {
        let mut t = Test::new();
        t.click(60, 0);
        let before = t.studio.song().clone();
        let (from, to) = (t.ruler_point(bar_start(1)), t.ruler_point(bar_start(4)));
        t.down(from);
        t.send(Event::PointerMove { point: to });
        assert_ne!(t.studio.tracks.list.timeline().shown_loop(), bars(0, 2));
        match how {
            0 => t.key(Key::Escape),
            1 => {
                t.undo();
            }
            _ => {
                let other = Some(Song::default());
                t.studio.replace_song(other, &mut t.text);
            }
        }
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(t.studio.tracks.list.timeline().shown_loop(), bars(0, 2));
        t.send(Event::PointerMove { point: from });
        t.send(Event::PointerUp { point: from });
        let after = if how == 2 { Song::default() } else { before };
        assert_eq!(*t.studio.song(), after, "{how}");
        assert_eq!(t.cursor(), 0);
    }
}

#[test]
fn command_ignores_the_grid_only_while_it_is_held() {
    let mut t = Test::new();
    let (from, to) = (bar_start(1), bar_start(2) + 9_000);
    let [from, to] = [from, to].map(|tick| t.ruler_point(tick));
    let start = |t: &Test| t.studio.tracks.list.timeline().shown_loop().start;
    t.down(from);
    t.send(Event::PointerMove { point: to });
    assert_eq!(start(&t), bar_start(1));
    t.send(Event::ModifiersChanged(COMMAND));
    assert!((start(&t) - bar_start(1) - 9_000).abs() < 100);
    t.send(Event::ModifiersChanged(NONE));
    assert_eq!(start(&t), bar_start(1));
}

#[test]
fn a_loop_that_is_dragged_far_away_stays_in_sight() {
    let mut t = Test::new();
    let from = t.ruler_point(bar_start(2) - 200);
    t.down(from);
    let far = [t.size.w + 200.0, from[1]];
    for _ in 0..5 {
        t.send(Event::PointerMove { point: far });
    }
    let shown = t.studio.tracks.list.timeline().shown_loop();
    let end = (shown.start + shown.length) as f64;
    assert!(end > bar_start(8) as f64, "{end}");
    let before = t.shown();
    t.send(Event::PointerUp { point: far });
    assert_eq!(t.loop_range(), shown);
    assert_eq!(t.shown(), before, "nothing jumps on release");
    // Fully zoomed out, it does not run away either.
    let mut t = Test::new();
    t.studio.tracks.list.timeline().zoom_step(false);
    for _ in 0..40 {
        t.studio.tracks.list.timeline().zoom_step(false);
    }
    let scale = t.scale();
    let [from, to] = [bar_start(2) - 200, bar_start(5)].map(|tick| t.ruler_point(tick));
    t.down(from);
    for _ in 0..5 {
        t.send(Event::PointerMove { point: to });
        assert_eq!(t.studio.tracks.list.timeline().shown_loop(), bars(0, 5));
        assert_eq!(t.scale(), scale);
    }
}

#[test]
fn the_button_and_command_l_turn_the_loop_on_and_off() {
    let mut t = Test::new();
    let button = t.studio.ids.turn_loop;
    let on = t.loop_range();
    let off = LoopRange { on: false, ..on };
    t.click_on(button);
    assert_eq!(t.loop_range(), off);
    // Space still plays afterwards.
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.key(Key::Space);
    assert_eq!(t.loop_range(), off);
    t.undo();
    assert_eq!(t.loop_range(), on);
    t.shortcut('l');
    assert_eq!(t.loop_range(), off);
    t.shortcut('l');
    assert_eq!(t.loop_range(), on);
    let rect = t.studio.tree.rect(button);
    let point = [rect.x + 5.0, rect.y + 5.0];
    t.leave();
    t.send(Event::PointerMove { point });
    t.rest();
    let about = "Repeats the part of the song below the loop's bar.";
    assert_eq!(t.help(), Some(format!("Turn the loop off ⌘L {about}")));
}

#[test]
fn command_shift_l_loops_the_chosen_clip() {
    let mut t = Test::with_clips();
    t.shortcut('l');
    let before = t.loop_range();
    t.click_clip(1);
    t.command('l', true);
    assert_eq!(t.loop_range(), bars(2, 4));
    t.undo();
    assert_eq!(t.loop_range(), before);
    // Without a clip there is nothing to loop.
    t.key(Key::Home);
    t.key(Key::Right);
    assert_eq!(t.clip(), None);
    t.command('l', true);
    assert_eq!(t.loop_range(), before);
}

#[test]
fn a_click_on_a_clip_shows_its_notes_and_leaves_the_cursor() {
    let mut t = Test::with_clips();
    t.click_ruler(7);
    t.show_sound_tab();
    let before = t.studio.song().clone();
    for (place, tick, pitch) in [
        (0, bar_start(5), 62),
        (1, bar_start(3), 64),
        (0, bar_start(1), 60),
    ] {
        let point = t.row_point(place, tick);
        t.drag(point, point);
        assert!(t.studio.shows_notes());
        assert_eq!(t.studio.chosen_place(), place);
        assert!(t.focus_is_in_timeline());
        assert!(!t.studio.shell().is_expanded());
        assert_eq!(t.pitches_shown(), [pitch]);
        assert_eq!(t.cursor(), bar_start(7));
    }
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_double_click_or_enter_opens_the_notes() {
    for by_key in [false, true] {
        let mut t = Test::with_clips();
        t.resize((1280.0, 900.0));
        if by_key {
            t.click_clip(1);
            t.key(Key::Enter);
        } else {
            let point = t.clip_point(1);
            t.double_click_at(point);
        }
        assert!(t.studio.shell().is_expanded());
        assert_eq!(t.studio.tree.focused(), Some(t.studio.ids.roll));
        assert_eq!(t.studio.chosen_place(), 1);
    }
}

#[test]
fn left_and_right_move_the_cursor_and_choose_the_clip_there() {
    let mut t = Test::with_clips();
    let first = t.clip();
    t.key(Key::Right);
    assert_eq!(t.cursor(), TICKS_PER_QUARTER);
    assert_eq!(t.clip(), first);
    for _ in 1..8 {
        t.key(Key::Right);
    }
    assert_eq!((t.cursor(), t.clip()), (bar_start(2), None));
    assert!(says(&mut t, "Choose a clip to see its notes."));
    for _ in 0..8 {
        t.key(Key::Right);
    }
    assert_eq!(t.cursor(), bar_start(4));
    assert_eq!(t.pitches_shown(), [62]);
    t.key(Key::Left);
    assert_eq!(t.clip(), None);
    assert!(t.focus_is_in_timeline());
    // It lands on lines, and stops at the start.
    t.studio.tracks.list.timeline().set_cursor(100);
    t.key(Key::Left);
    t.key(Key::Left);
    assert_eq!(t.cursor(), 0);
}

/// Whether this is written in the window.
fn says(t: &mut Test, words: &str) -> bool {
    let words = t.text.layout(words, fq_ui::look::TEXT, None);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    scene.items().any(|(item, _)| match item {
        fq_gfx::Primitive::Text { layout, .. } => {
            (layout.width(), layout.height()) == (words.width(), words.height())
        }
        _ => false,
    })
}

#[test]
fn up_and_down_go_to_another_track_at_the_same_place() {
    let mut t = Test::with_clips();
    t.click_ruler(2);
    t.key(Key::Down);
    assert_eq!(t.studio.chosen_place(), 1);
    assert_eq!(t.pitches_shown(), [64]);
    assert_eq!(t.cursor(), bar_start(2));
    assert_eq!(t.studio.tree.focused(), Some(t.row(1)[4]));
    t.key(Key::Up);
    assert_eq!((t.studio.chosen_place(), t.clip()), (0, None));
    // In the strip too.
    t.resize((640.0, 420.0));
    t.click_ruler(1);
    assert!(t.focus_is_in_timeline());
    t.key(Key::Down);
    assert_eq!(t.studio.chosen_place(), 1);
    assert!(t.focus_is_in_timeline());
}

#[test]
fn home_and_end_go_to_the_ends_of_the_song() {
    let mut t = Test::with_clips();
    t.key(Key::End);
    assert_eq!(t.cursor(), bar_start(6));
    t.key(Key::Home);
    assert_eq!(t.cursor(), 0);
}

#[test]
fn scrolling_goes_both_ways_at_once() {
    let mut t = Test::with_clips();
    for _ in 0..8 {
        t.studio.add_track(Track::SYNTH, &mut t.text);
    }
    t.studio.choose_place(0, &mut t.text);
    t.resize((1000.0, 700.0));
    for _ in 0..6 {
        t.studio.tracks.list.timeline().zoom_step(true);
    }
    let left = t.studio.tree.rect(t.row(0)[4]);
    let point = t.row_point(0, bar_start(1));
    let start = t.shown().start;
    let scale = t.scale();
    t.send(Event::Scroll {
        point,
        delta: [40.0, 30.0],
    });
    let moved = (t.shown().start - start) * scale;
    assert!((moved - 40.0).abs() < 0.01, "{moved}");
    assert_eq!(t.studio.tree.rect(t.row(0)[4]).y, left.y - 30.0);
    // Over the names, only the tracks move.
    let start = t.shown().start;
    t.send(Event::Scroll {
        point: [30.0, point[1]],
        delta: [40.0, 0.0],
    });
    assert_eq!(t.shown().start, start);
}

#[test]
fn pinching_zooms_around_the_pointer() {
    let mut t = Test::with_clips();
    for point in [
        t.ruler_point(bar_start(5)),
        t.row_point(0, bar_start(5)),
        t.row_point(1, bar_start(3)),
    ] {
        let under = |t: &Test| {
            let timeline = t.studio.tracks.list.timeline();
            timeline.across().at(point[0] - t.ruler().x)
        };
        let (before, scale) = (under(&t), t.scale());
        t.send(Event::Zoom {
            point,
            amount: [2.0, 1.0],
        });
        assert!((under(&t) - before).abs() < 1.0);
        assert!((t.scale() / scale - 2.0).abs() < 1e-9);
    }
}

#[test]
fn zoom_stops_at_both_ends() {
    let mut t = Test::with_clips();
    let point = t.ruler_point(bar_start(1));
    let zoom = |t: &mut Test, by| {
        for _ in 0..60 {
            t.send(Event::Zoom {
                point,
                amount: [by, 1.0],
            });
        }
    };
    zoom(&mut t, 2.0);
    assert!((t.scale() * STEP as f64 - 64.0).abs() < 1e-6);
    // The finest lines are sixteenths now.
    t.key(Key::Home);
    t.key(Key::Right);
    assert_eq!(t.cursor(), STEP);
    zoom(&mut t, 0.5);
    // 8 bars after the end of the song.
    assert_eq!(t.shown(), 0.0..bar_start(14) as f64);
    // The same grid is used for nothing else.
    assert!(t.studio.roll().snap());
}

#[test]
fn zoom_keys_work_where_the_keyboard_is() {
    let mut t = Test::with_clips();
    let roll = |t: &Test| t.cell(60, 0).w;
    let (scale, cell) = (t.scale(), roll(&t));
    t.shortcut(']');
    assert!(t.scale() > scale);
    assert_eq!(roll(&t), cell);
    t.shortcut('[');
    assert!((t.scale() / scale - 1.0).abs() < 1e-6);
    t.shortcut(']');
    t.shortcut('9');
    assert_eq!(t.scale(), scale);
    // While the Sound tab shows, too.
    t.studio.show_panel(SOUND, false);
    t.studio.layout(t.size, &mut t.text);
    t.shortcut(']');
    assert!(t.scale() > scale);
    t.shortcut('9');
    // In the notes, they zoom those.
    t.studio.show_panel(NOTES, true);
    t.studio.layout(t.size, &mut t.text);
    t.shortcut(']');
    assert_eq!(t.scale(), scale);
    assert!(roll(&t) > cell);
}

#[test]
fn find_names_what_fit_and_the_loop_do_now() {
    let mut t = Test::with_clips();
    let fit = ActionId::Note(NoteAction::Fit);
    assert_eq!(t.studio.name_of(fit), "Show the whole song");
    assert_eq!(t.studio.name_of(ActionId::Loop), "Turn the loop off");
    t.shortcut(']');
    let scale = t.scale();
    // The box does it where the keyboard was.
    t.shortcut('k');
    assert_eq!(t.studio.name_of(fit), "Show the whole song");
    for letter in "whole song".chars() {
        t.send(Event::Text(letter.to_string()));
    }
    t.key(Key::Enter);
    assert!(t.scale() < scale);
    t.studio.show_panel(NOTES, true);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.name_of(fit), "Show the whole clip");
}

#[test]
fn a_song_opens_with_all_of_it_in_sight() {
    let t = Test::new();
    assert!((t.shown().end - bar_start(8) as f64).abs() < 1.0);
    let mut long = Test::with_clips();
    long.add_clip(0, 20, 4, 60);
    let song = long.studio.song().clone();
    let mut t = Test::with_clips();
    t.click_ruler(3);
    t.shortcut(']');
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.shown().start, 0.0);
    assert!((t.shown().end - bar_start(24) as f64).abs() < 1.0);
    assert_eq!(t.cursor(), 0);
    // It keeps fitting in another size, until someone moves the view.
    t.resize((1280.0, 800.0));
    assert!((t.shown().end - bar_start(24) as f64).abs() < 1.0);
}

#[test]
fn the_view_turns_a_page_until_someone_moves_it() {
    let mut t = Test::with_clips();
    t.shortcut('l');
    for _ in 0..8 {
        t.shortcut(']');
    }
    let play = |t: &mut Test, seconds: usize| {
        for _ in 0..seconds {
            t.listen(48_000);
            t.studio.update();
        }
        t.studio.sound.position().unwrap() as f64
    };
    t.key(Key::Space);
    let position = play(&mut t, 4);
    assert!(t.shown().start > 0.0 && t.shown().contains(&position));
    let point = t.ruler_point(t.shown().start as i64 + 10);
    t.send(Event::Scroll {
        point,
        delta: [-100_000.0, 0.0],
    });
    play(&mut t, 1);
    assert_eq!(t.shown().start, 0.0);
    t.key(Key::Space);
    t.key(Key::Space);
    let position = play(&mut t, 3);
    assert!(t.shown().contains(&position));
}

#[test]
fn the_piano_rolls_playhead_goes_round_with_the_clip() {
    let mut t = Test::new();
    let id = t.studio.tracks.clip.unwrap();
    // One bar that repeats, in bars 2 to 4.
    let times = ClipTimes {
        start: bar_start(1),
        length: bar_start(3),
        offset: 0,
        loop_start: 0,
        loop_length: bar_start(1),
    };
    t.studio
        .apply(Command::ChangeClip(id, TrackId::new(0), times));
    t.shortcut('l');
    t.click_ruler(2);
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    let at = t.studio.sound.position().unwrap();
    assert!(at >= bar_start(2));
    assert_eq!(t.studio.playhead(), Some(at - bar_start(2)));
    assert_eq!(t.studio.tracks.list.timeline().playhead(), Some(at));
    // It is not in the clip.
    t.click_ruler(0);
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.sound.position() < Some(bar_start(1)));
    assert_eq!(t.studio.playhead(), None);
    assert!(t.studio.tracks.list.timeline().playhead().is_some());
}

#[test]
fn a_new_track_starts_at_the_loop_or_the_cursor() {
    let mut t = Test::new();
    let start = |t: &Test| {
        let id = t.studio.tracks.clip.unwrap();
        t.studio.song().clip(id).unwrap().times().start
    };
    t.studio.apply(Command::SetLoop(bars(3, 5)));
    t.click_ruler(6);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    assert_eq!(start(&t), bar_start(3));
    t.shortcut('l');
    t.studio
        .tracks
        .list
        .timeline()
        .set_cursor(bar_start(6) + 5 * STEP);
    t.studio.add_track(Track::SYNTH, &mut t.text);
    assert_eq!(start(&t), bar_start(6));
}

#[test]
fn undo_chooses_the_clip_that_changed() {
    let mut t = Test::with_clips();
    let first = t.clip();
    let point = t.row_point(0, bar_start(5));
    t.drag(point, point);
    let second = t.clip();
    assert_ne!(first, second);
    t.key(Key::Enter);
    t.key(Key::Home);
    t.key(Key::Enter);
    let changed = t.studio.song().clone();
    t.click_clip(1);
    t.undo();
    assert_ne!(*t.studio.song(), changed);
    assert_eq!((t.studio.chosen_place(), t.clip()), (0, second));
    let point = t.row_point(0, bar_start(1));
    t.drag(point, point);
    t.redo();
    assert_eq!(*t.studio.song(), changed);
    assert_eq!(t.clip(), second);
}

#[test]
fn if_the_chosen_clip_goes_the_nearest_is_chosen() {
    let mut t = Test::with_clips();
    let near = t.clip();
    t.add_clip(0, 20, 2, 70);
    let last = t.add_clip(0, 9, 2, 71);
    let point = t.row_point(0, bar_start(5));
    t.drag(point, point);
    let id = t.studio.tracks.clip.unwrap();
    let before = t.studio.song().clone();
    t.studio.apply(Command::RemoveClip(id));
    t.studio.choose_after(&before);
    t.studio.show_song();
    // One ends 2 bars before it, and the other starts 3 bars after.
    assert_eq!(t.clip(), near);
    assert_ne!(t.clip(), Some(last));
}

#[test]
fn a_song_without_clips_can_still_be_used() {
    let mut t = Test::new();
    let id = t.studio.tracks.clip.unwrap();
    let before = t.studio.song().clone();
    t.studio.apply(Command::RemoveClip(id));
    t.studio.choose_after(&before);
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.clip(), None);
    let empty = t.studio.song().clone();
    let middle = t.studio.tree.rect(t.studio.ids.roll);
    let middle = [middle.x + middle.w / 2.0, middle.y + middle.h / 2.0];
    t.drag(middle, [middle[0] + 60.0, middle[1]]);
    for key in [Key::Delete, Key::End, Key::Right, Key::Up] {
        t.key(key);
    }
    for letter in ['a', 'v', 'd', 'x', 'u', ']', '9'] {
        t.shortcut(letter);
    }
    t.click_ruler(3);
    for key in [Key::Delete, Key::End, Key::Right, Key::Home, Key::Down] {
        t.key(key);
    }
    assert_eq!(*t.studio.song(), empty);
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.is_playing(), "the loop still goes round");
}

#[test]
fn a_loop_that_is_out_of_sight_is_not_drawn_or_held() {
    let mut t = Test::with_clips();
    for _ in 0..12 {
        t.shortcut(']');
    }
    let point = t.ruler_point(0);
    t.send(Event::Scroll {
        point,
        delta: [100_000.0, 0.0],
    });
    assert!(t.shown().start > bar_start(2) as f64);
    let before = t.loop_range();
    let x = t.ruler().x + 1.0;
    t.drag([x, point[1]], [x + 200.0, point[1]]);
    assert_eq!(t.loop_range(), before);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let accent = t.studio.theme().accent();
    let ruler = t.ruler();
    let shown = scene.items().filter(|(item, clip)| match item {
        fq_gfx::Primitive::Quad { rect, fill, .. } => {
            *fill == accent && !rect.intersect(*clip).intersect(ruler).is_empty()
        }
        _ => false,
    });
    assert_eq!(shown.count(), 0);
}

/// A clip of one bar that holds a second bar, which no one can see.
#[test]
fn notes_that_are_not_shown_stay_as_they_are() {
    let mut t = Test::new();
    t.click(60, 4);
    t.click(62, 20);
    let hidden = t.notes()[1];
    let id = t.studio.tracks.clip.unwrap();
    // It was chosen when it was hidden.
    t.studio.apply(Command::ChangeClip(
        id,
        TrackId::new(0),
        ClipTimes::new(0, bar_start(1)),
    ));
    // Another part follows, so that a drag cannot make this one longer.
    let song = t.studio.song().clone();
    let next = Clip::new(ClipTimes::new(bar_start(1), bar_start(1)));
    let add = Command::AddClip(TrackId::new(0), song.new_clip_id(), Box::new(next));
    t.studio.apply(add);
    t.studio.history.end_step();
    t.studio.layout(t.size, &mut t.text);
    t.key(Key::Delete);
    assert!(t.notes().contains(&hidden));
    // A note that runs past the end onto it ends where it starts.
    t.click(62, 15);
    t.drag(
        t.point(62, 15, 0.98),
        [t.size.w - 20.0, t.point(62, 15, 0.5)[1]],
    );
    t.shortcut('a');
    for key in [Key::Up, Key::Down, Key::Down, Key::Right] {
        t.send(Event::KeyDown {
            key,
            modifiers: Modifiers { word: true, ..NONE },
            repeat: false,
        });
        assert!(t.notes().contains(&hidden), "{:?}", t.notes());
    }
    t.shortcut('a');
    t.key(Key::Delete);
    assert_eq!(t.notes(), [hidden]);
}

#[test]
fn nothing_is_drawn_again_while_nothing_changes() {
    let mut t = Test::with_clips();
    t.click_ruler(1);
    assert!(!t.studio.update());
    let point = t.row_point(0, bar_start(3));
    t.send(Event::PointerMove { point });
    assert!(!t.send(Event::PointerMove {
        point: [point[0] + 5.0, point[1]]
    }));
    // At the end there is nothing more to scroll to.
    t.shortcut('9');
    assert!(!t.send(Event::Scroll {
        point,
        delta: [-50.0, 0.0]
    }));
}

#[test]
fn a_click_never_scrolls_the_tracks() {
    let mut t = Test::new();
    for _ in 0..12 {
        t.studio.add_track(Track::SYNTH, &mut t.text);
    }
    t.resize((1000.0, 700.0));
    let area = t.studio.tree.rect(t.row(12)[4]);
    // The first is out of sight, and it is chosen from the box.
    t.studio.tracks.chosen = TrackId::new(0);
    t.studio.show_song();
    t.studio.layout(t.size, &mut t.text);
    let after = t.studio.tree.rect(t.row(12)[4]);
    assert_eq!(after, area);
    t.click_ruler(3);
    assert_eq!(t.studio.tree.rect(t.row(12)[4]), area);
}

#[test]
fn the_playhead_is_one_line_from_the_ruler_to_the_last_row() {
    let mut t = Test::with_clips();
    t.resize((1280.0, 800.0));
    t.key(Key::Space);
    t.listen(48_000);
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    let song = t.studio.tree.rect(t.studio.ids.song);
    let mut parts = drawn(&t, t.studio.theme().playhead());
    parts.retain(|part| part.w < 3.0 && !part.intersect(song).is_empty());
    parts.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut reached = song.y;
    for part in &parts {
        assert_eq!(part.x, parts[0].x);
        assert!(part.y <= reached, "nothing from {reached} to {}", part.y);
        reached = reached.max(part.y + part.h);
    }
    assert_eq!(reached, song.y + song.h);
}

#[test]
fn the_timeline_fits_at_every_size() {
    for (size, expanded, has_ruler) in [
        ((640.0, 420.0), false, false),
        ((640.0, 420.0), true, false),
        ((1280.0, 800.0), false, true),
        ((1280.0, 800.0), true, false),
    ] {
        let mut t = Test::with_clips();
        t.expand(expanded);
        t.resize(size);
        let song = t.studio.tree.rect(t.studio.ids.song);
        assert_eq!(t.is_visible(t.studio.ids.turn_loop), has_ruler, "{size:?}");
        let clips = if has_ruler {
            let button = t.studio.tree.rect(t.studio.ids.turn_loop);
            assert!(button.x >= song.x && button.x + button.w < song.x + LEFT);
            assert!(button.y >= song.y && button.y + button.h <= song.y + RULER);
            t.row(0)[4]
        } else {
            t.studio.tracks.list.strip()[1]
        };
        assert!(t.is_visible(clips));
        let clips = t.studio.tree.rect(clips);
        assert_eq!(clips.x, song.x + LEFT);
        assert!(clips.x + clips.w <= song.x + song.w);
        // Every clip is in sight, and a bar is easy to hit.
        let place = |tick: i64| t.studio.tracks.list.timeline().across().place(tick as f64) as f32;
        assert_eq!(place(0), 0.0);
        assert!(place(t.studio.song().end()) <= clips.w + 0.01);
        assert!(place(bar_start(1)) >= 20.0);
    }
}

#[test]
fn the_playhead_is_drawn_at_its_place_in_the_song() {
    let later = bars(2, 4);
    for (range, from) in [
        // The loop is off, so the playhead goes on past it.
        (
            LoopRange {
                on: false,
                ..bars(0, 1)
            },
            2,
        ),
        // It starts later, before the playhead has reached it and inside it.
        (later, 0),
        (later, 3),
    ] {
        let mut t = Test::with_clips();
        t.studio.apply(Command::SetLoop(range));
        t.studio.layout(t.size, &mut t.text);
        t.click_ruler(from);
        t.key(Key::Space);
        t.listen(24_000);
        t.studio.update();
        t.studio.layout(t.size, &mut t.text);
        let at = t.studio.sound.position().unwrap();
        assert!(at > bar_start(from) && at < bar_start(from + 1), "{at}");
        let x = t.x_of(at);
        let ruler = t.ruler();
        let mut parts = drawn(&t, t.studio.theme().playhead());
        parts.retain(|part| part.w < 3.0 && !part.intersect(ruler).is_empty());
        assert_eq!(parts.len(), 1);
        assert!((parts[0].x + parts[0].w / 2.0 - x).abs() < 0.01);
    }
}

/// A note that is held ends where the song was, and not where it went.
#[test]
fn jumping_while_recording_ends_a_held_note() {
    for (from, to) in [(0, 3), (3, 0)] {
        let mut t = Test::with_keys();
        t.studio.apply(Command::ChangeClip(
            t.studio.tracks.clip.unwrap(),
            TrackId::new(0),
            ClipTimes::new(0, bar_start(5)),
        ));
        t.studio.history.end_step();
        t.studio.layout(t.size, &mut t.text);
        t.click_ruler(from);
        t.shortcut('r');
        t.wait(2_400);
        t.play('a');
        t.wait(12_000);
        t.click_ruler(to);
        t.wait(24_000);
        t.lift('a');
        t.wait(2_400);
        t.tap('d');
        t.key(Key::Space);
        let clip = t.studio.song().clip(t.studio.tracks.clip.unwrap());
        let mut notes: Vec<_> = clip.unwrap().notes().map(|(_, note)| note).collect();
        notes.sort_by_key(|note| note.pitch);
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].start >= bar_start(from));
        let length = notes[0].length;
        assert!((STEP..3 * STEP).contains(&length), "{from} {to}: {length}");
        assert!((bar_start(to)..bar_start(to + 1)).contains(&notes[1].start));
    }
}

#[test]
fn asking_for_what_is_there_already_changes_nothing() {
    let mut t = Test::with_clips();
    t.click_clip(0);
    let point = t.row_point(0, bar_start(5));
    t.drag(point, point);
    let clip = t.clip();
    // The loop is already around it, so one undo is enough.
    let before = t.loop_range();
    for _ in 0..2 {
        t.studio.run(ActionId::LoopClip, false, &mut t.text);
    }
    assert_ne!(t.loop_range(), before);
    assert!(t.undo());
    assert_eq!(t.loop_range(), before);
    // The cursor is not in this clip, but it stays chosen with its track.
    t.click_on(t.row(0)[0]);
    assert_eq!(t.clip(), clip);
}

#[test]
fn a_jump_while_playing_does_not_take_the_view_back() {
    for (from, key) in [(0, Key::End), (5, Key::Home)] {
        let mut t = Test::with_clips();
        t.shortcut('l');
        t.click_ruler(from);
        for _ in 0..8 {
            t.shortcut(']');
        }
        t.key(Key::Space);
        t.listen(4_800);
        t.studio.update();
        t.key(key);
        let (cursor, view) = (t.cursor() as f64, t.shown());
        assert!((view.start..=view.end).contains(&cursor));
        // The sound has not caught up yet, and then it has.
        for _ in 0..3 {
            t.studio.update();
            assert_eq!(t.shown(), view, "{key:?}");
            t.listen(4_800);
        }
        t.studio.update();
        assert_eq!(t.shown(), view, "{key:?}");
        // From there the view keeps up again.
        if key == Key::Home {
            for _ in 0..4 {
                t.listen(48_000);
                t.studio.update();
            }
            let position = t.studio.sound.position().unwrap() as f64;
            assert!(position > view.end && t.shown().contains(&position));
        }
    }
}

#[test]
fn end_while_playing_only_moves_the_cursor() {
    let mut t = Test::with_clips();
    t.shortcut('l');
    t.click_ruler(0);
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    let before = t.studio.sound.position().unwrap();
    t.key(Key::End);
    assert_eq!(t.cursor(), t.studio.song().end());
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.is_playing());
    let after = t.studio.sound.position().unwrap();
    assert!((before + 1..bar_start(1)).contains(&after), "{after}");
}

#[test]
fn the_view_keeps_up_after_a_jump_to_its_edge() {
    let mut t = Test::with_clips();
    t.studio.apply(Command::SetLoop(bars(4, 6)));
    t.click_ruler(5);
    for _ in 0..14 {
        t.shortcut(']');
    }
    t.key(Key::Space);
    // The loop goes back to its start, and the view with it.
    for _ in 0..12 {
        t.listen(9_600);
        t.studio.update();
    }
    assert!(t.shown().end < t.cursor() as f64);
    t.key(Key::Right);
    assert_eq!(t.shown().end.round() as i64, t.cursor());
    for _ in 0..4 {
        t.listen(4_800);
        t.studio.update();
    }
    let position = t.studio.sound.position().unwrap();
    assert!(position > t.cursor(), "{position}");
    assert!(t.shown().contains(&(position as f64)));
}

#[test]
fn the_cursor_stays_where_people_can_scroll() {
    let mut t = Test::new();
    t.studio.history.end_step();
    t.add_clip(0, 40, 2, 62);
    t.key(Key::End);
    t.click_clip(0);
    t.key(Key::End);
    assert_eq!(t.cursor(), bar_start(42));
    while t.studio.song().end() > bar_start(2) {
        assert!(t.undo());
    }
    // 8 bars after the end.
    assert_eq!(t.cursor(), bar_start(10));
    assert!(t.shown().end >= bar_start(10) as f64);
}

#[test]
fn a_click_past_the_end_while_playing_only_moves_the_cursor() {
    // The song is two bars long.
    for loops in [true, false] {
        for bar in [2, 5] {
            let mut t = Test::new();
            if !loops {
                t.shortcut('l');
            }
            t.key(Key::Space);
            t.listen(4_800);
            t.studio.update();
            let before = t.studio.sound.position().unwrap();
            t.click_ruler(bar);
            assert_eq!(t.cursor(), bar_start(bar));
            t.listen(4_800);
            t.studio.update();
            assert!(t.studio.is_playing(), "{loops} {bar}");
            let after = t.studio.sound.position().unwrap();
            assert!((before + 1..bar_start(1)).contains(&after), "{after}");
            // Stop leaves the cursor there.
            t.key(Key::Space);
            assert_eq!(t.cursor(), bar_start(bar));
        }
    }
    // Inside a loop that is after the end, there is something to jump to.
    let mut t = Test::new();
    t.studio.apply(Command::SetLoop(bars(4, 6)));
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    t.click_ruler(5);
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.sound.position() >= Some(bar_start(5)));
}

#[test]
fn a_click_past_the_end_does_not_end_a_recording() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(2_400);
    t.play('a');
    t.wait(12_000);
    t.click_ruler(5);
    t.wait(12_000);
    assert!(t.studio.is_playing() && t.studio.live.is_recording());
    t.lift('a');
    t.wait(2_400);
    t.tap('d');
    t.key(Key::Space);
    let mut notes: Vec<_> = t.studio.song().notes().map(|(_, note)| note).collect();
    notes.sort_by_key(|note| note.start);
    assert_eq!(notes.len(), 2, "{notes:?}");
    // The held one goes on through the click. A sixteenth is 6,000 samples.
    let length = notes[0].length;
    assert!((3 * STEP..5 * STEP).contains(&length), "{length}");
    assert!((notes[0].start..bar_start(1)).contains(&notes[1].start));
}

#[test]
fn clicks_while_the_device_opens_choose_where_the_song_starts() {
    // Inside the song, then past its end, where nothing would play.
    for past in [false, true] {
        let mut t = Test::with_clips();
        t.shortcut('l');
        t.click_ruler(1);
        t.studio.sound.forget_last_use();
        t.studio.update();
        t.set_slow(true);
        t.key(Key::Space);
        assert!(t.studio.is_playing() && t.studio.sound.is_opening());
        t.click_ruler(5);
        if past {
            t.click_ruler(7);
            assert!(t.cursor() > t.studio.song().end());
        }
        t.set_slow(false);
        t.studio.update();
        t.listen(4_800);
        t.studio.update();
        let position = t.studio.sound.position().unwrap();
        assert!((bar_start(5)..bar_start(6)).contains(&position));
    }
}

#[test]
fn stop_while_the_device_opens_leaves_the_cursor_and_the_device_closed() {
    let mut t = Test::with_clips();
    t.shortcut('l');
    t.studio.sound.forget_last_use();
    t.studio.update();
    assert!(!t.studio.sound.is_open());
    t.set_slow(true);
    t.key(Key::Space);
    t.click_ruler(5);
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    t.set_slow(false);
    t.studio.update();
    assert!(!t.studio.sound.is_open());
    assert_eq!(t.cursor(), bar_start(5));
    // Play starts there.
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    let position = t.studio.sound.position().unwrap();
    assert!((bar_start(5)..bar_start(6)).contains(&position));
}

impl Test {
    fn shift_space(&mut self) {
        self.send(Event::KeyDown {
            key: Key::Space,
            modifiers: Modifiers {
                shift: true,
                ..NONE
            },
            repeat: false,
        });
    }

    /// Lets the song play this many samples, and returns where it then is.
    fn plays_to(&mut self, frames: usize) -> i64 {
        self.listen(frames);
        self.studio.update();
        self.studio.sound.position().expect("the song is playing")
    }
}

/// One block of sound at 120 beats a minute, in ticks, rounded up.
const BLOCK: i64 = TICKS_PER_QUARTER * 2 * 256 / 48_000 + 1;

#[test]
fn shift_space_plays_from_where_the_song_stopped() {
    let mut t = Test::new();
    t.key(Key::Space);
    let stopped = t.plays_to(48_000);
    t.key(Key::Space);
    assert_eq!(t.studio.sound.position(), None);
    t.listen(256);
    // Moving the cursor does not move the place where it stopped.
    t.click_ruler(1);
    t.shift_space();
    let now = t.plays_to(256);
    assert!((now - stopped).abs() <= BLOCK, "{stopped} then {now}");
    // It stops as Space does, and leaves the cursor alone.
    t.shift_space();
    assert!(!t.studio.is_playing());
    assert_eq!(t.cursor(), bar_start(1));
    // Space still starts at the cursor.
    t.listen(256);
    t.key(Key::Space);
    assert!(t.plays_to(256) >= bar_start(1));
}

#[test]
fn shift_space_plays_from_the_cursor_before_anything_has_played() {
    let mut t = Test::new();
    t.click_ruler(1);
    t.shift_space();
    let now = t.plays_to(256);
    assert!((now - bar_start(1)).abs() <= BLOCK, "{now}");
}

#[test]
fn another_song_forgets_where_the_last_one_stopped() {
    let mut t = Test::new();
    t.key(Key::Space);
    t.plays_to(48_000);
    t.key(Key::Space);
    let song = t.studio.song().clone();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.sound.stopped_at(), None);
    // The sound takes the new song.
    t.listen(256);
    t.studio.update();
    t.shift_space();
    let now = t.plays_to(4_800);
    assert!(now < bar_start(1) / 4, "{now}");
}

#[test]
fn shift_space_plays_from_the_cursor_after_the_song_ended_by_itself() {
    let mut t = Test::new();
    t.shortcut('l');
    t.click_ruler(1);
    t.key(Key::Space);
    for _ in 0..10 {
        t.listen(48_000);
        t.studio.update();
    }
    assert!(!t.studio.is_playing());
    t.shift_space();
    let now = t.plays_to(256);
    assert!((now - bar_start(1)).abs() <= BLOCK, "{now}");
}

#[test]
fn the_box_can_play_from_where_the_song_stopped() {
    let mut t = Test::new();
    assert_eq!(
        t.studio.name_of(ActionId::PlayOn),
        "Play from where it stopped"
    );
    t.key(Key::Space);
    assert_eq!(
        t.studio.refusal(ActionId::PlayOn),
        Some("The song is already playing.")
    );
    let stopped = t.plays_to(48_000);
    t.key(Key::Space);
    t.listen(256);
    assert_eq!(t.studio.refusal(ActionId::PlayOn), None);
    t.studio.run(ActionId::PlayOn, false, &mut t.text);
    let now = t.plays_to(256);
    assert!((now - stopped).abs() <= BLOCK, "{stopped} then {now}");
}
