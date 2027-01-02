//! What moves gently when something changes, and that it always comes to rest.

use std::time::{Duration, Instant};

use fq_gfx::{Color, Primitive, Rect, Scene};
use fq_ui::tree::Motion;

use super::{tests::Test, *};

/// A studio that moves, at a time of the test's own.
pub(super) struct Moving {
    pub t: Test,
    start: Instant,
    ms: u64,
}

impl Moving {
    pub fn new(t: Test) -> Self {
        Self::with(t, Motion::Full)
    }

    pub fn with(t: Test, motion: Motion) -> Self {
        let mut moving = Self {
            t,
            start: Instant::now(),
            ms: 0,
        };
        moving.t.studio.set_motion(motion);
        moving.frame(0);
        moving
    }

    fn now(&self) -> Instant {
        self.start + Duration::from_millis(self.ms)
    }

    /// Draws a frame this much later.
    pub fn frame(&mut self, ms: u64) -> Scene {
        self.ms += ms;
        let now = self.now();
        self.t.studio.pretend_time = Some(now);
        self.t.studio.set_time(now);
        self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
        let mut scene = Scene::default();
        self.t.studio.paint(&mut scene);
        scene
    }

    /// Long enough for everything to arrive.
    pub fn settle(&mut self) -> Scene {
        for _ in 0..12 {
            self.frame(100);
        }
        self.frame(100)
    }

    /// Whether another frame must follow the last one.
    pub fn is_moving(&self) -> bool {
        self.t.studio.wake_at(self.now()) == Wake::NextFrame
    }
}

pub(super) fn quads(scene: &Scene) -> impl Iterator<Item = (Rect, Color)> + '_ {
    scene.items().filter_map(|(item, clip)| match item {
        Primitive::Quad { rect, fill, .. } => Some((rect.intersect(clip), *fill)),
        _ => None,
    })
}

/// How strongly this is the colour, if it is it at all.
pub(super) fn strength_of(fill: Color, color: Color) -> Option<f32> {
    let strength = fill.0[3] / color.0[3];
    let same = (0..3).all(|i| (fill.0[i] - color.0[i] * strength).abs() < 0.001);
    (strength > 0.0 && same).then_some(strength)
}

/// The colour of the first clip of the chosen track.
fn clip_fill(m: &Moving, scene: &Scene) -> Color {
    let point = m.t.clip_point(0);
    // The last one drawn there is on top, above the row's background.
    let under = quads(scene).filter(|(rect, _)| rect.contains(point) && rect.h > 10.0);
    under
        .filter(|(rect, _)| rect.w > 40.0)
        .last()
        .expect("a clip")
        .1
}

#[test]
fn a_muted_track_sinks_back_and_returns() {
    let mut m = Moving::new(Test::new());
    let heard = m.settle();
    let heard = clip_fill(&m, &heard);
    let mute = m.t.studio.tracks.list.controls(0)[1];
    m.t.click_on(mute);
    let first = m.frame(0);
    assert_eq!(clip_fill(&m, &first), heard, "not in one frame");
    assert!(m.is_moving());
    let between = m.frame(60);
    let between = clip_fill(&m, &between);
    let muted = m.settle();
    let muted = clip_fill(&m, &muted);
    assert!(muted.0[3] < between.0[3] && between.0[3] < heard.0[3]);
    assert!(!m.is_moving());
    m.t.click_on(mute);
    m.frame(0);
    let between = m.frame(60);
    let between = clip_fill(&m, &between);
    assert!(muted.0[3] < between.0[3] && between.0[3] < heard.0[3]);
}

/// What dims the rows outside the loop.
fn shades(m: &Moving, scene: &Scene) -> Vec<(Rect, f32)> {
    let panel = m.t.studio.theme().panel();
    let shades = quads(scene).filter_map(|(rect, fill)| {
        let strength = strength_of(fill, panel).filter(|strength| *strength < 0.99)?;
        (!rect.is_empty()).then_some((rect, strength))
    });
    shades.collect()
}

#[test]
fn the_rows_outside_the_loop_are_dimmed_while_it_is_on() {
    let mut m = Moving::new(Test::new());
    let scene = m.settle();
    // A new song loops its first two bars, so what is after them is dimmed from the start.
    let [(rect, strength)] = shades(&m, &scene)[..] else {
        panic!("{:?}", shades(&m, &scene));
    };
    assert!((strength - 0.5).abs() < 0.01);
    assert!((rect.x - m.t.row_point(0, bar_start(2))[0]).abs() < 1.5);
    let loop_button = m.t.studio.ids.turn_loop;
    m.t.click_on(loop_button);
    m.frame(0);
    let between = m.frame(70);
    let faded = shades(&m, &between)[0].1;
    assert!(faded > 0.0 && faded < strength);
    let scene = m.settle();
    assert_eq!(shades(&m, &scene), []);
    assert!(!m.is_moving());
}

/// How strong the playhead is drawn, wherever it is.
fn playhead(m: &Moving, scene: &Scene) -> f32 {
    let color = m.t.studio.theme().playhead();
    let lines = quads(scene).filter(|(rect, _)| rect.w <= 2.0);
    let strengths = lines.filter_map(|(_, fill)| strength_of(fill, color));
    strengths.fold(0.0, f32::max)
}

#[test]
fn the_playhead_fades_when_the_song_stops() {
    let mut m = Moving::new(Test::new());
    m.settle();
    m.t.key(Key::Space);
    m.t.listen(4096);
    let scene = m.frame(0);
    assert_eq!(playhead(&m, &scene), 1.0, "it appears at once");
    m.t.key(Key::Space);
    let scene = m.frame(0);
    assert_eq!(playhead(&m, &scene), 1.0);
    let scene = m.frame(100);
    let strength = playhead(&m, &scene);
    assert!(strength > 0.0 && strength < 1.0, "{strength}");
    let scene = m.settle();
    assert_eq!(playhead(&m, &scene), 0.0);
    assert!(!m.is_moving());
}

/// How strong the red light in the record button is.
fn record_light(m: &Moving, scene: &Scene) -> f32 {
    let button = m.t.studio.tree.rect(m.t.studio.ids.record);
    let red = m.t.studio.theme().recording();
    let lights = quads(scene).filter(|(rect, _)| !rect.intersect(button).is_empty());
    let strengths = lights.filter_map(|(_, fill)| strength_of(fill, red));
    strengths.fold(0.0, f32::max)
}

#[test]
fn the_record_light_swells_while_recording() {
    let mut m = Moving::new(Test::new());
    m.settle();
    m.t.shortcut('r');
    m.frame(0);
    let scene = m.frame(2000);
    let full = record_light(&m, &scene);
    m.frame(500);
    let scene = m.frame(500);
    let low = record_light(&m, &scene);
    assert!(
        low < full && low > 0.3,
        "{low} of {full}: it never goes out"
    );
    let scene = m.frame(1000);
    assert!(
        (record_light(&m, &scene) - full).abs() < 0.01,
        "once every two seconds"
    );
    assert!(m.is_moving());
}

#[test]
fn the_record_light_holds_still_for_those_who_want_less_movement() {
    let mut m = Moving::with(Test::new(), Motion::FadesOnly);
    m.settle();
    m.t.shortcut('r');
    m.settle();
    let first = m.frame(0);
    let later = m.frame(1000);
    assert_eq!(record_light(&m, &first), record_light(&m, &later));
}

/// The part of the song and of the clip that show, in ticks.
fn seen(m: &mut Moving) -> [std::ops::Range<f64>; 2] {
    let timeline = m.t.studio.tracks.list.timeline().across().visible();
    [timeline, m.t.studio.roll().across().visible()]
}

#[test]
fn fitting_the_song_zooms_out_over_a_moment() {
    let mut m = Moving::new(Test::new());
    m.settle();
    for _ in 0..4 {
        m.t.studio.run(ActionId::ZoomIn, false, &mut m.t.text);
    }
    m.t.click_clip(0);
    m.t.studio.run(ActionId::ZoomIn, false, &mut m.t.text);
    m.settle();
    let [near, _] = seen(&mut m);
    m.t.studio
        .run(ActionId::Note(NoteAction::Fit), false, &mut m.t.text);
    m.frame(0);
    assert_eq!(seen(&mut m)[0], near, "not in one frame");
    assert!(m.is_moving());
    m.frame(100);
    let [between, _] = seen(&mut m);
    m.settle();
    let [all, _] = seen(&mut m);
    assert!(
        near.end < between.end && between.end < all.end,
        "{near:?} {between:?} {all:?}"
    );
    assert!(!m.is_moving());
}

#[test]
fn the_next_bars_slide_in_and_scrolling_takes_over() {
    for motion in [Motion::Full, Motion::FadesOnly] {
        let mut m = Moving::with(Test::new(), motion);
        m.settle();
        let now = m.now();
        let mut timeline = m.t.studio.tracks.list.timeline();
        for _ in 0..4 {
            timeline.zoom_step(true);
        }
        timeline.follow();
        let far = timeline.across().visible().end + 100.0;
        timeline.set_playhead(Some(far as i64), now);
        let first = timeline.across().visible().start;
        timeline.set_playhead(Some(far as i64), now + Duration::from_millis(100));
        let between = timeline.across().visible().start;
        timeline.set_playhead(Some(far as i64), now + Duration::from_millis(300));
        let there = timeline.across().visible().start;
        if motion == Motion::Full {
            assert!(
                first < between && between < there,
                "{first} {between} {there}"
            );
        } else {
            assert_eq!([first, between], [there, there], "it jumps");
        }
    }
}
