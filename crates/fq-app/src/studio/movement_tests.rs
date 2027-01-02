//! What moves gently when something changes, and that it always comes to rest.

use std::time::{Duration, Instant};

use fq_gfx::{Color, Primitive, Rect, Scene};
use fq_model::{Note, NoteId};
use fq_time::TICKS_PER_SIXTEENTH;
use fq_ui::{tabs::Tabs, tree::Motion};

use super::{file_tests::Folder, tests::Test, *};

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
fn the_next_bars_slide_in() {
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

/// Where the notes of this velocity are drawn, and how strongly, in order across.
fn notes(m: &Moving, scene: &Scene, velocity: u8) -> Vec<(Rect, f32)> {
    let track = m.t.studio.song().track(m.t.studio.tracks.chosen).unwrap();
    let theme = m.t.studio.theme();
    let color = theme.track_note(track.info().color, velocity);
    let chosen = theme.chosen_note_at(velocity);
    let mut found: Vec<_> = quads(scene)
        .filter_map(|(rect, fill)| {
            let strength = strength_of(fill, color).or_else(|| strength_of(fill, chosen))?;
            (!rect.is_empty()).then_some((rect, strength))
        })
        .collect();
    found.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    found
}

/// A note of this velocity, which tells it apart, an odd distance after a line.
fn add_note(m: &mut Moving, start: i64, velocity: u8) -> NoteId {
    let song = m.t.studio.song();
    let clip = song.first_clip(m.t.studio.tracks.chosen).unwrap().0;
    let id = song.new_note_id();
    let note = Note {
        pitch: 60,
        start,
        length: TICKS_PER_SIXTEENTH,
        velocity,
    };
    m.t.studio.apply(Command::AddNote(clip, id, note));
    m.t.studio.history.end_step();
    m.settle();
    id
}

fn run(m: &mut Moving, action: ActionId) -> Scene {
    m.t.studio.run(action, false, &mut m.t.text);
    m.frame(0)
}

#[test]
fn quantised_notes_slide_to_their_lines_and_undo_marks_them() {
    let mut m = Moving::new(Test::new());
    add_note(&mut m, TICKS_PER_SIXTEENTH * 2 / 5, 101);
    let scene = m.frame(0);
    let [(off, _)] = notes(&m, &scene, 101)[..] else {
        panic!("one note");
    };
    let scene = run(&mut m, ActionId::Note(NoteAction::Quantise));
    assert_eq!(notes(&m, &scene, 101)[0].0.x, off.x, "not in one frame");
    assert!(m.is_moving());
    let scene = m.frame(60);
    let between = notes(&m, &scene, 101)[0].0.x;
    let scene = m.settle();
    let on = notes(&m, &scene, 101)[0].0.x;
    assert!(on < between && between < off.x, "{on} {between} {}", off.x);
    assert!(!m.is_moving());
    let scene = run(&mut m, ActionId::Undo);
    assert_eq!(notes(&m, &scene, 101)[0].0.x, on);
    assert_eq!(marks(&m, &scene), 1);
    let scene = m.frame(500);
    assert_eq!(notes(&m, &scene, 101)[0].0.x, off.x);
    assert_eq!(marks(&m, &scene), 1);
    let scene = m.frame(600);
    assert_eq!(marks(&m, &scene), 0);
    assert!(!m.is_moving());
}

/// How many notes have the line that Undo leaves around them.
fn marks(m: &Moving, scene: &Scene) -> usize {
    let text = m.t.studio.theme().text();
    let marked = scene.items().filter(|(item, _)| match item {
        Primitive::Quad {
            fill,
            border,
            border_color,
            ..
        } => fill.0[3] == 0.0 && *border == 1.0 && strength_of(*border_color, text).is_some(),
        _ => false,
    });
    marked.count()
}

#[test]
fn a_deleted_note_fades_and_a_duplicate_slides_out() {
    let mut m = Moving::new(Test::new());
    let id = add_note(&mut m, 0, 101);
    m.t.studio.roll().set_chosen(&BTreeSet::from([id]));
    m.frame(0);
    let scene = run(&mut m, ActionId::Note(NoteAction::Duplicate));
    let first = notes(&m, &scene, 101);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].0.x, first[1].0.x, "it starts at the original");
    let scene = m.settle();
    let [original, copy] = notes(&m, &scene, 101)[..] else {
        panic!("two notes");
    };
    assert!(copy.0.x > original.0.x);
    let scene = run(&mut m, ActionId::Note(NoteAction::Delete));
    assert_eq!(notes(&m, &scene, 101).len(), 2, "not in one frame");
    let scene = m.frame(90);
    let fading = notes(&m, &scene, 101)[1].1;
    assert!(fading > 0.0 && fading < 1.0, "{fading}");
    let scene = m.settle();
    assert_eq!(notes(&m, &scene, 101).len(), 1);
    assert!(!m.is_moving());
}

#[test]
fn a_new_note_grows_unless_less_movement_is_wanted() {
    for motion in [Motion::Full, Motion::FadesOnly] {
        let mut m = Moving::with(Test::new(), motion);
        m.settle();
        m.t.click(64, 4);
        let velocity = m.t.studio.song().notes().next().unwrap().1.velocity;
        m.frame(0);
        let scene = m.frame(70);
        let between = notes(&m, &scene, velocity);
        let scene = m.settle();
        let there = notes(&m, &scene, velocity);
        assert_eq!([between.len(), there.len()], [1, 1], "{motion:?}");
        if motion == Motion::Full {
            assert!(between[0].0.w < there[0].0.w);
        } else {
            assert_eq!(between[0].0.w, there[0].0.w);
            assert!(between[0].1 < there[0].1);
        }
    }
}

/// The clips of the first track: what is as large as its first clip, from the left.
fn clips(scene: &Scene, like: Rect) -> Vec<Rect> {
    let same = |rect: &Rect| {
        (rect.w - like.w).abs() < 0.5 && (rect.h - like.h).abs() < 0.5 && rect.w > 40.0
    };
    let found = quads(scene).filter(|(rect, fill)| fill.0[3] > 0.0 && same(rect));
    let mut found: Vec<Rect> = found.map(|(rect, _)| rect).collect();
    found.sort_by(|a, b| a.x.total_cmp(&b.x));
    // One clip can be more than one quad in the same place.
    found.dedup_by(|a, b| (a.x - b.x).abs() < 0.5 && (a.y - b.y).abs() < 0.5);
    found
}

/// Where the first clip of the first track is drawn.
fn first_clip(m: &Moving, scene: &Scene) -> Rect {
    let point = m.t.clip_point(0);
    let under = quads(scene).filter(|(rect, _)| rect.contains(point) && rect.h > 10.0);
    under
        .filter(|(rect, _)| rect.w > 40.0)
        .last()
        .expect("a clip")
        .0
}

#[test]
fn a_duplicate_clip_slides_out_of_its_original() {
    let mut m = Moving::new(Test::new());
    m.t.click_clip(0);
    let scene = m.settle();
    let original = first_clip(&m, &scene);
    let scene = run(&mut m, ActionId::Note(NoteAction::Duplicate));
    assert_eq!(
        clips(&scene, original).len(),
        1,
        "it starts at the original"
    );
    assert!(m.is_moving());
    let scene = m.frame(60);
    let [_, between] = clips(&scene, original)[..] else {
        panic!("two clips");
    };
    // The loop ends with the original, so the copy is dim while it is still on its way.
    let shaded = shades(&m, &scene);
    let dim = shaded
        .iter()
        .any(|(rect, _)| (rect.y - between.y).abs() < 0.5);
    assert!(dim, "{shaded:?}");
    let scene = m.settle();
    let [_, there] = clips(&scene, original)[..] else {
        panic!("two clips");
    };
    assert!(original.x < between.x && between.x < there.x);
    assert!(!m.is_moving());
}

#[test]
fn a_dragged_clip_rises_and_settles() {
    for motion in [Motion::Full, Motion::Off] {
        let mut m = Moving::with(Test::new(), motion);
        m.t.click_clip(0);
        let scene = m.settle();
        let at_rest = first_clip(&m, &scene);
        let from = m.t.clip_point(0);
        let to = [from[0] + 2.0 * at_rest.w, from[1]];
        m.t.down(from);
        m.t.send(Event::PointerMove { point: to });
        m.frame(0);
        let held = m.frame(200);
        let moved = |rect: &Rect| rect.x > at_rest.x + at_rest.w;
        let held: Vec<Rect> = clips(&held, at_rest).into_iter().filter(moved).collect();
        assert!(!held.is_empty(), "{motion:?}");
        let up = held.iter().any(|rect| rect.y < at_rest.y - 1.0);
        assert_eq!(up, motion == Motion::Full);
        m.t.send(Event::PointerUp { point: to });
        let scene = m.settle();
        let there = clips(&scene, at_rest);
        assert_eq!(there.len(), 1);
        assert_eq!(there[0].y, at_rest.y);
        assert!(!m.is_moving());
    }
}

/// What is drawn in the grid of the notes, to tell one frame from another.
fn grid_quads(m: &Moving, scene: &Scene) -> Vec<(Rect, Color)> {
    let grid = m.t.grid();
    let inside = quads(scene).filter(|(rect, _)| {
        rect.w < 100.0 && rect.h > 4.0 && rect.h < 100.0 && grid.contains([rect.x, rect.y])
    });
    inside.collect()
}

#[test]
fn dragging_a_note_that_is_on_its_way_does_not_jump() {
    let mut m = Moving::new(Test::new());
    add_note(&mut m, TICKS_PER_SIXTEENTH * 2 / 5, 101);
    run(&mut m, ActionId::Note(NoteAction::Quantise));
    let scene = m.frame(60);
    let between = notes(&m, &scene, 101)[0].0;
    // Where it ends up, which is where it can be taken hold of.
    let from = m.t.point(60, 0, 0.5);
    m.t.down(from);
    m.t.send(Event::PointerMove {
        point: [from[0] + 8.0, from[1]],
    });
    let scene = m.frame(0);
    let held = notes(&m, &scene, 101)[0].0;
    assert!((held.x - between.x).abs() < 0.5, "{held:?} {between:?}");
}

#[test]
fn an_octave_move_and_redo_slide() {
    let mut m = Moving::new(Test::new());
    let id = add_note(&mut m, 0, 101);
    m.t.studio.roll().set_chosen(&BTreeSet::from([id]));
    let scene = m.frame(0);
    let low = notes(&m, &scene, 101)[0].0.y;
    run(&mut m, ActionId::Note(NoteAction::OctaveUp));
    assert!(m.is_moving());
    m.settle();
    run(&mut m, ActionId::Undo);
    let scene = m.settle();
    assert_eq!(marks(&m, &scene), 0);
    let scene = run(&mut m, ActionId::Redo);
    assert_eq!(marks(&m, &scene), 1);
    let start = notes(&m, &scene, 101)[0].0.y;
    let scene = m.frame(60);
    let between = notes(&m, &scene, 101)[0].0.y;
    assert!(between < start, "{between} {start} {low}");
    assert!(m.is_moving());
}

#[test]
fn a_pasted_note_slides_out_of_the_one_that_was_copied() {
    let mut m = Moving::new(Test::new());
    let id = add_note(&mut m, 0, 101);
    m.t.studio.roll().set_chosen(&BTreeSet::from([id]));
    run(&mut m, ActionId::Note(NoteAction::Copy));
    m.t.click(64, 8);
    m.settle();
    let scene = run(&mut m, ActionId::Note(NoteAction::Paste));
    let first = notes(&m, &scene, 101);
    assert_eq!(first.len(), 2);
    assert!((first[0].0.x - first[1].0.x).abs() < 0.5, "{first:?}");
    let scene = m.settle();
    let there = notes(&m, &scene, 101);
    assert!(there[1].0.x > there[0].0.x);
}

#[test]
fn a_pasted_clip_slides_out_of_the_one_that_was_copied() {
    let mut m = Moving::new(Test::new());
    m.t.click_clip(0);
    let scene = m.settle();
    let original = first_clip(&m, &scene);
    m.t.shortcut('c');
    m.t.click_ruler(3);
    m.settle();
    m.t.click_clip(0);
    m.t.click_ruler(3);
    m.settle();
    m.t.shortcut('v');
    let scene = m.frame(0);
    assert_eq!(
        clips(&scene, original).len(),
        1,
        "it starts at the original"
    );
    let scene = m.settle();
    assert_eq!(clips(&scene, original).len(), 2);
}

#[test]
fn a_drum_step_grows_in_and_fades_out() {
    let mut m = Moving::new(Test::with_steps());
    m.settle();
    for round in 0..2_usize {
        m.t.click_step(36, 4);
        assert_eq!(m.t.studio.song().notes().count(), 1 - round);
        m.frame(0);
        let first = m.frame(60);
        let between = grid_quads(&m, &first);
        let settled = m.settle();
        assert_ne!(between, grid_quads(&m, &settled), "round {round}");
        assert!(!m.is_moving());
    }
}

#[test]
fn the_notes_view_glides_when_it_fits_and_a_click_lands_on_what_is_drawn() {
    let mut m = Moving::new(Test::new());
    let id = add_note(&mut m, TICKS_PER_SIXTEENTH * 4, 101);
    m.t.click(64, 0);
    for _ in 0..3 {
        m.t.studio.roll().zoom(true);
    }
    m.settle();
    let [_, near] = seen(&mut m);
    m.t.studio
        .run(ActionId::Note(NoteAction::Fit), false, &mut m.t.text);
    m.frame(0);
    let scene = m.frame(80);
    let [_, between] = seen(&mut m);
    let drawn = notes(&m, &scene, 101)[0].0;
    let point = [drawn.x + drawn.w / 2.0, drawn.y + drawn.h / 2.0];
    m.t.drag(point, point);
    assert!(m.t.studio.roll().chosen_ids().contains(&id), "{drawn:?}");
    m.settle();
    let [_, all] = seen(&mut m);
    let [near, between, all] = [near, between, all].map(|seen| seen.end - seen.start);
    // The press took over, so the view stays where it was drawn.
    assert!(near < between, "{near} {between}");
    assert!((all - between).abs() < 1.0, "{between} {all}");
}

#[test]
fn the_notes_turn_their_page_over_a_moment() {
    let mut m = Moving::new(Test::new());
    m.t.click(64, 0);
    for _ in 0..4 {
        m.t.studio.roll().zoom(true);
    }
    m.settle();
    let now = m.now();
    let roll = m.t.studio.roll();
    roll.follow();
    let far = roll.across().visible().end + 100.0;
    let far = Some(far as i64);
    roll.set_playhead(far, None, now);
    let first = roll.across().visible().start;
    roll.set_playhead(far, None, now + Duration::from_millis(100));
    let between = roll.across().visible().start;
    roll.set_playhead(far, None, now + Duration::from_millis(300));
    let there = roll.across().visible().start;
    assert!(
        first < between && between < there,
        "{first} {between} {there}"
    );
}

/// How strongly the text at the left of a track's row is written.
fn name_colour(m: &Moving, scene: &Scene, place: usize) -> Color {
    let row = m.t.studio.tree.rect(m.t.row(place)[0]);
    let found = scene.items().find_map(|(item, _)| match item {
        Primitive::Text { origin, color, .. } if row.contains(*origin) => Some(*color),
        _ => None,
    });
    found.expect("a name")
}

#[test]
fn a_track_that_solo_silences_sinks_back_with_its_name() {
    let mut t = Test::new();
    t.studio.add_track(Track::SYNTH, &mut t.text);
    let mut m = Moving::new(t);
    let scene = m.settle();
    let loud = name_colour(&m, &scene, 0);
    let clip = clip_fill(&m, &scene).0[3];
    m.t.studio.run(ActionId::Solo, false, &mut m.t.text);
    let scene = m.frame(0);
    assert_eq!(name_colour(&m, &scene, 0), loud, "not in one frame");
    let scene = m.frame(60);
    let (name, fill) = (name_colour(&m, &scene, 0), clip_fill(&m, &scene).0[3]);
    let scene = m.settle();
    let quiet = name_colour(&m, &scene, 0);
    assert!(name != loud && name != quiet && quiet != loud);
    let quiet = clip_fill(&m, &scene).0[3];
    assert!(quiet < fill && fill < clip, "{quiet} {fill} {clip}");
}

#[test]
fn a_clip_on_its_way_stays_inside_the_sides_of_the_timeline() {
    let mut m = Moving::new(Test::new());
    m.t.click_clip(0);
    for _ in 0..2 {
        m.t.studio.tracks.list.timeline().zoom_step(true);
    }
    let scene = m.settle();
    let tall = first_clip(&m, &scene).h;
    let point = m.t.clip_point(0);
    m.t.send(Event::Scroll {
        point,
        delta: [200.0, 0.0],
    });
    m.settle();
    let start = seen(&mut m)[0].start;
    assert!(start > 0.0, "it scrolled");
    let left = m.t.row_point(0, start.ceil() as i64)[0];
    run(&mut m, ActionId::Note(NoteAction::Duplicate));
    let scene = m.frame(30);
    let row = m.t.row_point(0, 0)[1];
    let mut over = 0;
    for (item, clip) in scene.items() {
        let Primitive::Quad { rect, .. } = item else {
            continue;
        };
        let clip_sized = (rect.h - tall).abs() < 0.5;
        if clip_sized && rect.x < left - 1.0 && rect.contains([left, row]) {
            assert!(clip.x >= left - 1.0, "{rect:?} {clip:?}");
            over += 1;
        }
    }
    assert!(over > 0, "nothing reaches past the side");
}

#[test]
fn a_note_deleted_on_its_way_fades_where_it_was_drawn() {
    let mut m = Moving::new(Test::new());
    let id = add_note(&mut m, TICKS_PER_SIXTEENTH * 2 / 5, 101);
    m.t.studio.roll().set_chosen(&BTreeSet::from([id]));
    run(&mut m, ActionId::Note(NoteAction::Quantise));
    let scene = m.frame(60);
    let between = notes(&m, &scene, 101)[0].0;
    let scene = run(&mut m, ActionId::Note(NoteAction::Delete));
    let ghost = notes(&m, &scene, 101)[0].0;
    assert!((ghost.x - between.x).abs() < 0.5, "{ghost:?} {between:?}");
}

#[test]
fn a_paste_from_a_track_off_screen_fades_in_on_its_own_row() {
    let mut m = Moving::new(Test::new());
    m.t.click_clip(0);
    m.t.shortcut('c');
    for _ in 0..11 {
        m.t.studio.add_track(Track::SYNTH, &mut m.t.text);
    }
    m.settle();
    assert!(!m.t.studio.tracks.list.shows_row(&m.t.studio.tree, 0));
    let list = &m.t.studio.tracks.list;
    let area = list.clip_area(&m.t.studio.tree, 11, bar_start(2)..bar_start(4));
    let area = area.expect("the last track is in view");
    // The box of a clip over those bars of the last track.
    let there = |scene: &Scene| {
        let found = quads(scene).find(|(rect, fill)| {
            fill.0[3] > 0.0
                && (rect.w - area.w).abs() < 4.0
                && (rect.x - area.x).abs() < 4.0
                && rect.y >= area.y - 1.0
                && rect.y + rect.h <= area.y + area.h + 1.0
                && rect.h > area.h / 2.0
        });
        found.map(|(_, fill)| fill.0[3])
    };
    let clips_before =
        m.t.studio
            .song()
            .tracks()
            .nth(11)
            .unwrap()
            .1
            .clips()
            .count();
    m.t.studio.paste_clips_at(bar_start(2), 11);
    let clips_after =
        m.t.studio
            .song()
            .tracks()
            .nth(11)
            .unwrap()
            .1
            .clips()
            .count();
    assert_eq!([clips_before, clips_after], [1, 2]);
    m.frame(0);
    let scene = m.frame(60);
    let between = there(&scene).expect("it is on its own row from the start");
    let scene = m.settle();
    let settled = there(&scene).expect("the copy");
    assert!(between < settled, "{between} {settled}");
}

#[test]
fn notes_glide_in_a_window_of_their_own() {
    let mut m = Moving::new(Test::new());
    m.t.studio
        .toggle_window(crate::windows::Place::Notes, &mut m.t.text);
    m.frame(0);
    m.t.studio
        .set_front(crate::windows::Place::Notes, &mut m.t.text);
    add_note(&mut m, TICKS_PER_SIXTEENTH * 2 / 5, 101);
    m.settle();
    let scene = m.frame(0);
    let off = notes(&m, &scene, 101)[0].0.x;
    let scene = run(&mut m, ActionId::Note(NoteAction::Quantise));
    assert_eq!(notes(&m, &scene, 101)[0].0.x, off, "not in one frame");
    assert!(m.is_moving());
    let scene = m.settle();
    assert!(notes(&m, &scene, 101)[0].0.x < off);
    assert!(!m.is_moving());
}

#[test]
fn the_notes_view_takes_a_moment_to_fit() {
    let mut m = Moving::new(Test::new());
    add_note(&mut m, TICKS_PER_SIXTEENTH * 4, 101);
    m.t.click(64, 0);
    for _ in 0..3 {
        m.t.studio.roll().zoom(true);
    }
    m.settle();
    let [_, near] = seen(&mut m);
    m.t.studio
        .run(ActionId::Note(NoteAction::Fit), false, &mut m.t.text);
    m.frame(0);
    assert_eq!(seen(&mut m)[1], near, "not in one frame");
    m.frame(80);
    let [_, between] = seen(&mut m);
    m.settle();
    let [_, all] = seen(&mut m);
    let [near, between, all] = [near, between, all].map(|seen| seen.end - seen.start);
    assert!(near < between && between < all, "{near} {between} {all}");
}

#[test]
fn the_playhead_in_the_note_grid_fades_too() {
    let mut m = Moving::new(Test::new());
    m.settle();
    let grid = m.t.grid();
    let playhead = |m: &Moving, scene: &Scene| {
        let color = m.t.studio.theme().playhead();
        let lines = quads(scene)
            .filter(|(rect, _)| rect.w <= 2.0 && grid.contains([rect.x + 0.5, rect.y + 1.0]));
        let strengths = lines.filter_map(|(_, fill)| strength_of(fill, color));
        strengths.fold(0.0, f32::max)
    };
    m.t.key(Key::Space);
    m.t.listen(4096);
    let scene = m.frame(0);
    assert_eq!(playhead(&m, &scene), 1.0);
    m.t.key(Key::Space);
    m.frame(0);
    let scene = m.frame(100);
    let strength = playhead(&m, &scene);
    assert!(strength > 0.0 && strength < 1.0, "{strength}");
    let scene = m.settle();
    assert_eq!(playhead(&m, &scene), 0.0);
}

/// Where the name of a clip of sound is written.
fn names_written(scene: &Scene, row: Rect) -> Vec<f32> {
    let texts = scene.items().filter_map(|(item, _)| match item {
        Primitive::Text { origin, .. } if row.contains(*origin) => Some(origin[0]),
        _ => None,
    });
    let mut texts: Vec<f32> = texts.collect();
    texts.sort_by(f32::total_cmp);
    texts
}

#[test]
fn a_duplicate_clip_of_sound_slides_out_with_its_name() {
    let folder = Folder::new();
    let mut m = Moving::new(Test::with_clip(&folder, 2));
    m.settle();
    let list = &m.t.studio.tracks.list;
    let clip = list.clip_area(&m.t.studio.tree, 1, 0..bar_start(1));
    let clip = clip.expect("the sound track is in view");
    let row = Rect::new(clip.x, clip.y, 4.0 * clip.w, clip.h);
    let scene = m.settle();
    assert_eq!(names_written(&scene, row).len(), 1);
    run(&mut m, ActionId::Note(NoteAction::Duplicate));
    let scene = m.frame(60);
    let between = names_written(&scene, row);
    assert_eq!(between.len(), 2, "the copy keeps its name on the way");
    let scene = m.settle();
    let there = names_written(&scene, row);
    assert!(between[1] < there[1], "{between:?} {there:?}");
}

#[test]
fn the_words_tab_stays_when_the_chosen_track_holds_sound() {
    let folder = Folder::new();
    let mut t = Test::with_clip(&folder, 1);
    let names = |t: &Test| {
        let tabs = t.studio.tree.get::<Tabs>(t.studio.ids.tabs);
        tabs.expect("this widget is the tabs").names().to_vec()
    };
    t.studio.run(ActionId::ShowWords, false, &mut t.text);
    assert_eq!(names(&t), ["Wave", "Sound", "Mixer", "Score", "Words"]);
    t.studio.run(ActionId::ShowMixer, false, &mut t.text);
    assert_eq!(names(&t), ["Wave", "Sound", "Mixer", "Score"]);
    // A track with notes, and the words again.
    t.click_on(t.row(0)[0]);
    assert_eq!(names(&t), ["Notes", "Sound", "Mixer", "Score"]);
    t.studio.run(ActionId::ShowWords, false, &mut t.text);
    assert_eq!(names(&t), ["Notes", "Sound", "Mixer", "Score", "Words"]);
}
