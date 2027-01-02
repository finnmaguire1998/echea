//! Opens Score and plays, as a person would.

use std::time::{Duration, Instant};

use fq_gfx::{Color, Primitive};
use fq_model::{ClipId, Note};
use fq_time::{TICKS_PER_QUARTER as BEAT, TICKS_PER_SIXTEENTH as STEP};
use fq_ui::tree::Motion;

use super::{tests::Test, *};

/// A studio that shows Score, at a time of the test's own, with a long note in its first clip.
struct Watching {
    t: Test,
    start: Instant,
    ms: u64,
}

impl Watching {
    fn new() -> Self {
        let mut w = Self {
            t: Test::new(),
            start: Instant::now(),
            ms: 0,
        };
        w.t.studio.set_motion(Motion::Full);
        w.add_note(60, 0, 2 * BEAT);
        w.t.shortcut('4');
        w.frame(0);
        w
    }

    fn clip(&self) -> ClipId {
        let song = self.t.studio.song();
        song.first_clip(self.t.studio.tracks.chosen).unwrap().0
    }

    fn add_note(&mut self, pitch: u8, start: i64, length: i64) {
        let id = self.t.studio.song().new_note_id();
        let note = Note {
            pitch,
            start,
            length,
            velocity: 127,
        };
        self.t.studio.apply(Command::AddNote(self.clip(), id, note));
    }

    /// Lets this much of the made-up time go by. Returns whether there is a frame to draw.
    fn frame(&mut self, ms: u64) -> bool {
        self.ms += ms;
        let now = self.start + Duration::from_millis(self.ms);
        self.t.studio.pretend_time = Some(now);
        self.t.studio.set_time(now);
        let changed = self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
        changed
    }

    /// Plays on for about this long.
    fn play(&mut self, ms: u64) {
        for _ in 0..ms / 10 {
            self.t.listen(480);
            self.frame(10);
        }
    }

    /// The ends and colour of each line of Score, from left to right.
    fn lines(&mut self) -> Vec<([f32; 2], Color)> {
        let area = self.t.studio.tree.rect(self.t.studio.ids.score);
        let mut scene = Scene::default();
        self.t.studio.paint(&mut scene);
        let lines = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Line {
                from, to, color, ..
            } if clip == area => Some(([from[0], to[0]], *color)),
            _ => None,
        });
        let mut lines: Vec<_> = lines.collect();
        lines.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        lines
    }

    fn says_it_is_empty(&mut self) -> bool {
        let area = self.t.studio.tree.rect(self.t.studio.ids.score);
        let mut scene = Scene::default();
        self.t.studio.paint(&mut scene);
        let mut items = scene.items();
        items.any(|(item, clip)| clip == area && matches!(item, Primitive::Text { .. }))
    }
}

#[test]
fn a_click_command_4_and_find_all_open_it() {
    let mut t = Test::new();
    let score = t.studio.ids.score;
    assert!(!t.is_visible(score));
    let tab = |t: &Test| {
        let tabs = t.studio.tree.rect(t.studio.ids.tabs);
        [tabs.x + tabs.w - 14.0, tabs.y + tabs.h / 2.0]
    };
    let ways: [&dyn Fn(&mut Test); 3] = [
        &|t| {
            let tab = tab(t);
            t.drag(tab, tab);
        },
        &|t| {
            t.shortcut('4');
        },
        &|t| assert!(t.choose_in_box(ActionId::ShowScore)),
    ];
    for way in ways {
        way(&mut t);
        t.studio.layout(t.size, &mut t.text);
        assert!(t.is_visible(score) && !t.is_visible(t.studio.ids.roll));
        t.shortcut('1');
        t.studio.layout(t.size, &mut t.text);
        assert!(!t.is_visible(score) && t.is_visible(t.studio.ids.roll));
    }
}

#[test]
fn space_plays_and_stops_and_expand_works() {
    let mut w = Watching::new();
    w.t.click_on(w.t.studio.ids.score);
    assert_eq!(w.t.focused(), Some(w.t.studio.ids.score));
    w.t.key(Key::Space);
    assert!(w.t.studio.is_playing());
    w.t.key(Key::Space);
    assert!(!w.t.studio.is_playing());
    let before = w.t.studio.tree.rect(w.t.studio.ids.score).h;
    w.t.click_on(w.t.studio.ids.expand);
    w.frame(0);
    assert!(w.t.studio.tree.rect(w.t.studio.ids.score).h > before);
}

#[test]
fn it_drifts_while_the_song_plays_and_rests_where_it_stops() {
    let mut w = Watching::new();
    let before = w.lines();
    assert_eq!(before.len(), 1);
    w.t.key(Key::Space);
    w.play(500);
    let playing = w.lines();
    assert!(playing[0].0[0] < before[0].0[0] - 10.0);
    assert_ne!(playing[0].1, before[0].1, "it firms up");
    w.t.key(Key::Space);
    w.frame(10);
    let stopped = w.lines();
    for _ in 0..3 {
        w.frame(5_000);
        assert_eq!(w.lines(), stopped);
    }
}

#[test]
fn once_stopped_it_asks_for_no_more_frames() {
    let mut w = Watching::new();
    w.t.key(Key::Space);
    w.play(300);
    w.t.key(Key::Space);
    for _ in 0..10 {
        w.t.listen(4_800);
        w.frame(100);
        w.lines();
    }
    assert!(!w.frame(1_000));
    let now = w.start + Duration::from_millis(w.ms);
    assert!(!matches!(w.t.studio.wake_at(now), Wake::NextFrame));
}

#[test]
fn it_knows_what_was_heard_before_it_was_opened_and_follows_edits() {
    let mut w = Watching::new();
    w.t.shortcut('1');
    w.t.key(Key::Space);
    w.play(300);
    w.add_note(72, 2 * BEAT, STEP);
    w.play(200);
    w.t.shortcut('4');
    w.play(10);
    let lines = w.lines();
    let area = w.t.studio.tree.rect(w.t.studio.ids.score);
    assert!(lines.len() >= 2, "the new note shows too");
    // It began half a second ago, which is a twentieth of the width.
    let now = area.x + 0.72 * area.w;
    let ago = (now - lines[0].0[0]) / area.w;
    assert!((0.03..0.07).contains(&ago), "{ago}");
    w.add_note(74, 3 * BEAT, STEP);
    w.frame(0);
    assert!(w.lines().len() > lines.len(), "at once");
}

#[test]
fn the_focus_ring_hides_while_the_song_plays() {
    let mut w = Watching::new();
    let score = w.t.studio.ids.score;
    w.t.focus_by_key(score);
    let rings = |w: &mut Watching| {
        let mut scene = Scene::default();
        w.t.studio.paint(&mut scene);
        let ring = w.t.studio.tree.theme().focus_ring();
        let is_ring = |item: &Primitive| matches!(item, Primitive::Quad { border_color, border, .. } if *border_color == ring && *border > 1.0);
        scene.items().filter(|(item, _)| is_ring(item)).count()
    };
    assert_eq!(rings(&mut w), 1);
    w.t.key(Key::Space);
    w.play(50);
    assert_eq!(rings(&mut w), 0);
    w.t.key(Key::Space);
    w.frame(0);
    assert_eq!(rings(&mut w), 1);
}

#[test]
fn a_short_note_at_the_start_is_seen_to_be_heard() {
    let mut w = Watching::new();
    w.add_note(72, 0, BEAT / 4);
    w.frame(0);
    let before = w.lines();
    w.t.key(Key::Space);
    w.play(300);
    let after = w.lines();
    assert_eq!([before.len(), after.len()], [2, 2]);
    let changed = before.iter().zip(&after).filter(|(a, b)| a.1 != b.1);
    assert_eq!(changed.count(), 2, "{after:?}");
}

#[test]
fn a_muted_track_fades_away_and_comes_back() {
    let mut w = Watching::new();
    let whole = w.lines();
    w.t.studio.change_info(0, |info| info.muted = true);
    w.frame(0);
    assert_eq!(w.lines(), whole, "it starts from there");
    w.frame(60);
    let fading = w.lines();
    assert!(fading.len() == 1 && fading[0].1 != whole[0].1);
    w.frame(200);
    assert!(w.lines().is_empty());
    w.t.studio.change_info(0, |info| info.muted = false);
    w.frame(0);
    w.lines();
    w.frame(200);
    assert_eq!(w.lines(), whole);
    // A solo of another track does the same.
    w.t.studio.solo.insert(TrackId::new(99));
    w.t.studio.score_stale = true;
    w.frame(0);
    w.lines();
    w.frame(200);
    assert!(w.lines().is_empty());
}

#[test]
fn a_song_with_nothing_to_draw_says_so() {
    let mut w = Watching::new();
    assert!(!w.says_it_is_empty());
    w.t.undo();
    w.frame(0);
    assert!(w.lines().is_empty() && w.says_it_is_empty());
}

#[test]
fn another_song_starts_afresh() {
    let mut w = Watching::new();
    w.t.key(Key::Space);
    w.play(500);
    let played = w.lines();
    let song = w.t.studio.song().clone();
    w.t.studio.replace_song(Some(song), &mut w.t.text);
    w.frame(0);
    let fresh = Watching::new().lines();
    assert_ne!(played, fresh);
    assert_eq!(w.lines(), fresh);
}

#[test]
fn it_fits_the_smallest_window() {
    let mut w = Watching::new();
    for theme in Theme::ALL {
        w.t.studio.tree.set_theme(theme);
        w.t.resize((640.0, 420.0));
        let area = w.t.studio.tree.rect(w.t.studio.ids.score);
        assert!(w.t.is_visible(w.t.studio.ids.score));
        assert!(area.h > 150.0 && area.x + area.w <= 640.0, "{area:?}");
        let tabs = w.t.studio.tree.rect(w.t.studio.ids.tabs);
        assert!(tabs.x + tabs.w <= 640.0);
        for (ends, _) in w.lines() {
            assert!(ends[1] >= ends[0]);
        }
    }
    w.t.undo();
    w.frame(0);
    assert!(w.says_it_is_empty());
}

#[test]
#[ignore = "a measurement, for a release build"]
fn how_long_a_frame_of_a_big_song_takes() {
    // In one clip a track, as sixteenths and then so close that Score has them all in sight.
    for apart in [STEP, STEP / 8] {
        let mut t = Test::new();
        while t.studio.song().tracks().count() < 16 {
            t.studio
                .run(ActionId::AddTrack(Track::SYNTH), false, &mut t.text);
        }
        let tracks: Vec<_> = t.studio.song().tracks().map(|(id, _)| id).collect();
        for (track, id) in tracks.into_iter().enumerate() {
            let clip = t.studio.song().first_clip(id).unwrap().0;
            let times = ClipTimes::new(0, 625 * STEP);
            t.studio.apply(Command::ChangeClip(clip, id, times));
            for i in 0..625 {
                let id = t.studio.song().new_note_id();
                let note = Note {
                    pitch: 30 + ((i * 7 + track as i64 * 5) % 60) as u8,
                    start: i * apart,
                    length: apart,
                    velocity: 100,
                };
                t.studio.apply(Command::AddNote(clip, id, note));
            }
        }
        assert_eq!(t.studio.song().notes().count(), 10_000);
        t.studio.set_motion(Motion::Full);
        t.shortcut('4');
        t.resize((1280.0, 800.0));
        let (around, tempo) = (t.studio.song().loop_range(), t.studio.song().tempo());
        let around = fq_model::LoopRange {
            on: false,
            ..around
        };
        let start = Instant::now();
        let area = Rect::new(0.0, 0.0, 1280.0, 600.0);
        let median = |draw: &mut dyn FnMut(u64, &mut Scene)| {
            let mut scene = Scene::default();
            let mut times: Vec<_> = (0..600)
                .map(|frame| {
                    scene.clear();
                    let begin = Instant::now();
                    draw(frame, &mut scene);
                    begin.elapsed()
                })
                .collect();
            times.sort();
            (times[300], times[594], scene.items().count())
        };
        let score = t.studio.score();
        let follow = |score: &mut Score, frame: u64| {
            let passed = Duration::from_millis(frame * 16);
            let at = tempo.ticks(passed.as_secs_f64());
            score.follow(Some(at), 0, 0, around, tempo, start + passed);
        };
        let theme = Theme::Charcoal;
        let drawn = median(&mut |frame, scene| {
            follow(score, frame);
            score.draw(area, &[1.0; 16], theme, scene);
        });
        let timeline = t.studio.tracks.list.timeline();
        let rows = median(&mut |_, scene| {
            for row in 0..16 {
                let area = Rect::new(0.0, row as f32 * 46.0, 1280.0, 45.0);
                timeline.paint_row(row, area, theme, 0.0, scene);
            }
        });
        println!("notes {apart} ticks apart: Score {drawn:?}, timeline {rows:?}");
    }
}
