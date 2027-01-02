//! Draws clips along a line of time, from plain numbers. It knows nothing about songs.
//!
//! The work depends on what is in sight, and not on how much there is.

use std::ops::Range;

use fq_gfx::{Color, Primitive, Rect, Scene};

use crate::{
    look,
    timeline::{Span, crop, visible_range},
};

/// A repeat that is narrower than this has no notes in it.
const LEAST_PASS: f64 = 24.0;
/// Lines between repeats that are closer than this would only be a blur.
const LEAST_LINE: f64 = 3.0;
/// Clips that are lower than this have no notes in them.
const LEAST_HEIGHT: f32 = 10.0;
/// The height of a note's mark, and the space above the highest and below the lowest.
const MARK: f32 = 2.0;
/// In a clip this tall or taller, marks are thick enough to follow a tune by.
const TALL: f32 = 60.0;
const TALL_MARK: f32 = 4.0;
const PADDING: f32 = 4.0;
/// Between a clip and one that starts where it ends.
const GAP: f32 = 1.0;

/// How wide each upright bar of a sound's shape is.
const WAVE_BAR: f64 = 3.0;
/// A stretch of silence still shows as a line this thick.
const LEAST_WAVE: f32 = 1.0;

/// The narrowest bar of a shade.
const LEAST_BAR: f64 = 3.0;

/// A soft shape behind the notes of a clip, rising from its bottom.
#[derive(Clone, Copy, Debug)]
pub struct Shade<'a> {
    /// How high it is, from 0 to 255 of the clip's height, for each `step` from its start.
    pub levels: &'a [u8],
    /// In ticks.
    pub step: i64,
    pub color: Color,
}

/// A note in a clip. Times are in ticks, from the start of the clip's content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub start: i64,
    pub length: i64,
    /// From 0 at the bottom to 1 at the top.
    pub height: f32,
}

/// Where a clip is, and which part of its content it plays. All in ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Times {
    pub start: i64,
    pub length: i64,
    /// The place in the content where the clip begins.
    pub offset: i64,
    /// After the end of this part of the content comes its start again.
    pub repeat: (i64, i64),
}

/// One clip, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    times: Times,
    /// By when they start.
    marks: Vec<Mark>,
    longest: i64,
}

impl Clip {
    pub fn new(times: Times, mut marks: Vec<Mark>) -> Self {
        marks.sort_by_key(|mark| mark.start);
        let longest = marks.iter().map(|mark| mark.length).max().unwrap_or(0);
        Self {
            times,
            marks,
            longest,
        }
    }

    pub fn times(&self) -> Times {
        self.times
    }

    fn end(&self) -> i64 {
        self.times.start.saturating_add(self.times.length)
    }

    /// Where it would be with these times.
    fn area_at(times: Times, view: &View) -> Rect {
        let end = times.start.saturating_add(times.length);
        let area = view.between(times.start..end);
        Rect {
            w: (area.w - GAP).max(1.0),
            ..area
        }
    }
}

/// The part of time that is in sight, and where to draw it.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Clips fill its height.
    pub area: Rect,
    /// The tick at the left.
    pub start: f64,
    /// Points for each tick.
    pub scale: f64,
}

impl View {
    /// Where a tick is in the window. Exact however far away it is.
    pub fn x(&self, tick: i64) -> f64 {
        f64::from(self.area.x) + (tick as f64 - self.start) * self.scale
    }

    /// The ticks in sight, even if only in part.
    fn seen(&self) -> Range<i64> {
        let end = self.start + f64::from(self.area.w) / self.scale;
        self.start.floor() as i64..end.ceil() as i64
    }

    /// The area between two ticks, without what is far out of sight.
    fn between(&self, time: Range<i64>) -> Rect {
        let sides = self.area.x..self.area.x + self.area.w;
        let edges = crop(self.x(time.start)..self.x(time.end), sides);
        let width = edges.end - edges.start;
        Rect::new(edges.start, self.area.y, width, self.area.h)
    }
}

/// The colours of a clip.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub fill: Color,
    /// A line just inside, with its thickness.
    pub edge: Option<(f32, Color)>,
    pub marks: Color,
    /// The lines where it repeats.
    pub repeats: Color,
}

/// The clips of one track.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lane {
    /// Where each clip is, by when it starts.
    spans: Vec<Span>,
    longest: i64,
    clips: Vec<Clip>,
}

impl Lane {
    /// The clips must be in order, and must not overlap.
    pub fn new(clips: Vec<Clip>) -> Self {
        let spans = clips.iter().map(|clip| clip.times);
        let spans: Vec<_> = spans.map(|t| Span::new(t.start, t.length)).collect();
        debug_assert!(spans.is_sorted_by_key(|span| span.start));
        Self {
            longest: spans.iter().map(|span| span.len).max().unwrap_or(0),
            spans,
            clips,
        }
    }

    /// The clips in sight, by their places.
    pub fn visible(&self, view: &View) -> Range<usize> {
        visible_range(&self.spans, self.longest, view.seen())
    }

    /// The clip at a tick, by its place.
    pub fn at(&self, tick: i64) -> Option<usize> {
        let next = self.spans.partition_point(|span| span.start <= tick);
        let place = next.checked_sub(1)?;
        (tick < self.clips[place].end()).then_some(place)
    }

    /// The area of a clip, which can end just out of sight.
    pub fn area(&self, place: usize, view: &View) -> Rect {
        Clip::area_at(self.clips[place].times, view)
    }

    /// The area that a clip would have with these times.
    pub fn area_of(times: Times, view: &View) -> Rect {
        Clip::area_at(times, view)
    }

    /// Draws one clip with other times, such as where a drag would put it. Its notes stay with
    /// its content.
    pub fn paint_moved(
        &self,
        place: usize,
        times: Times,
        view: &View,
        look: Look,
        shade: Option<Shade>,
        scene: &mut Scene,
    ) {
        let area = Clip::area_at(times, view);
        self.clips[place].paint(times, view, area, look, shade, scene);
    }

    /// Draws the clips in sight, each with its own look. Clip the scene to the view first,
    /// because clips can reach a little way out of it.
    pub fn paint<'a>(
        &self,
        view: &View,
        look: impl Fn(usize) -> Look,
        shade: impl Fn(usize) -> Option<Shade<'a>>,
        scene: &mut Scene,
    ) {
        if view.area.is_empty() {
            return;
        }
        for place in self.visible(view) {
            let clip = &self.clips[place];
            let area = self.area(place, view);
            clip.paint(clip.times, view, area, look(place), shade(place), scene);
        }
    }
}

impl Clip {
    fn paint(
        &self,
        times: Times,
        view: &View,
        area: Rect,
        look: Look,
        shade: Option<Shade>,
        scene: &mut Scene,
    ) {
        let (border, border_color) = look.edge.unwrap_or((0.0, Color::TRANSPARENT));
        scene.push(Primitive::Quad {
            rect: area,
            radius: look::NOTE_RADIUS.min(area.w / 2.0).min(area.h / 4.0),
            fill: look.fill,
            border,
            border_color,
        });
        if let Some(shade) = shade {
            paint_shade(times, view, area, shade, scene);
        }
        let Times {
            start,
            offset,
            repeat: (repeat_start, repeat_length),
            ..
        } = times;
        let content_end = repeat_start.saturating_add(repeat_length);
        let first = start.saturating_add(content_end - offset);
        let end = times.start.saturating_add(times.length);
        self.paint_pass(view, start..end, offset..content_end, look.marks, scene);
        if repeat_length <= 0 || repeat_length as f64 * view.scale < LEAST_LINE {
            return;
        }
        let seen = view.seen();
        // Straight to the first repeat in sight.
        let before = ((seen.start - first) / repeat_length).max(0);
        let mut at = first.saturating_add(before.saturating_mul(repeat_length));
        while at < end.min(seen.end) {
            let line = Rect::new(view.x(at) as f32 - 0.5, area.y, 1.0, area.h);
            // One just before the view shows nothing.
            if at >= seen.start {
                scene.fill(line, 0.0, look.repeats);
            }
            self.paint_pass(view, at..end, repeat_start..content_end, look.marks, scene);
            at = at.saturating_add(repeat_length);
        }
    }

    /// Draws the notes that start in this part of the content, which is heard from `at`.
    fn paint_pass(
        &self,
        view: &View,
        song: Range<i64>,
        content: Range<i64>,
        color: Color,
        scene: &mut Scene,
    ) {
        let at = song.start;
        let length = (content.end - content.start).min(song.end - at);
        let width = length as f64 * view.scale;
        if width < LEAST_PASS || view.area.h < LEAST_HEIGHT {
            return;
        }
        let content = content.start..content.start + length;
        let first = self.marks.partition_point(|m| m.start < content.start);
        let last = self.marks.partition_point(|m| m.start < content.end);
        let marks = &self.marks[first..last];
        // With more notes than points, only some show. Which ones does not depend on the
        // view, so that they do not flicker while it scrolls.
        let every = marks.len().div_ceil(width as usize).next_power_of_two();
        // From the song to the content.
        let away = at - content.start;
        let seen = view.seen();
        let seen = seen.start.saturating_sub(away)..seen.end.saturating_sub(away);
        let from = marks.partition_point(|m| m.start.saturating_add(self.longest) <= seen.start);
        let to = marks.partition_point(|m| m.start < seen.end);
        let thick = if view.area.h < TALL { MARK } else { TALL_MARK };
        let room = view.area.h - 2.0 * PADDING - thick;
        for mark in (from.next_multiple_of(every)..to)
            .step_by(every)
            .map(|place| marks[place])
        {
            let end = mark.start.saturating_add(mark.length).min(content.end);
            if end <= seen.start {
                continue;
            }
            let time = view.between(mark.start + away..end + away);
            let y = view.area.y + PADDING + (1.0 - mark.height) * room;
            // A little shorter than it lasts, so that repeated notes stay apart.
            let width = (time.w - 1.0).max(1.0);
            scene.fill(Rect::new(time.x, y, width, thick), 0.0, color);
        }
    }
}

/// Draws the shape of a sound in a clip: upright bars from its lowest sample to its highest,
/// around the middle of `area`. `edges` says those two for a stretch of ticks counted from the
/// start of the clip, from -1 to 1, or `None` where there is no sound. Only what is in sight
/// is asked for, and the bars stay where they are in the clip while the view scrolls.
pub fn paint_wave(
    times: Times,
    view: &View,
    area: Rect,
    edges: impl Fn(Range<i64>) -> Option<(f32, f32)>,
    color: Color,
    scene: &mut Scene,
) {
    if area.is_empty() || view.scale <= 0.0 {
        return;
    }
    // Where the clip starts, which can be far out of sight.
    let left = view.x(times.start);
    let (from, to) = (f64::from(area.x), f64::from(area.x + area.w));
    let first = ((from - left) / WAVE_BAR).floor().max(0.0) as i64;
    let last = ((to - left) / WAVE_BAR).ceil().max(0.0) as i64;
    let tick = |bar: i64| (bar as f64 * WAVE_BAR / view.scale) as i64;
    let middle = area.y + area.h / 2.0;
    let half = area.h / 2.0 - 1.0;
    let mut held: Option<Rect> = None;
    for bar in first..last {
        let (start, end) = (tick(bar), tick(bar + 1).min(times.length));
        if start >= times.length {
            break;
        }
        let Some((low, high)) = edges(start..end.max(start + 1)) else {
            continue;
        };
        let x = left + bar as f64 * WAVE_BAR;
        let x = x.clamp(from, to) as f32;
        let right = (left + (bar + 1) as f64 * WAVE_BAR).clamp(from, to) as f32;
        let top = middle - high.clamp(-1.0, 1.0) * half;
        let bottom = middle - low.clamp(-1.0, 1.0) * half;
        let rect = Rect::new(x, top, right - x, (bottom - top).max(LEAST_WAVE));
        match &mut held {
            // Neighbours of one shape are one bar.
            Some(held) if (held.y, held.h) == (rect.y, rect.h) => held.w = right - held.x,
            _ => {
                if let Some(done) = held.replace(rect) {
                    scene.fill(done, 0.0, color);
                }
            }
        }
    }
    if let Some(done) = held {
        scene.fill(done, 0.0, color);
    }
}

/// Draws what is in sight of a shade, with no bar narrower than [`LEAST_BAR`]. Neighbours
/// of one height are one bar.
fn paint_shade(times: Times, view: &View, area: Rect, shade: Shade, scene: &mut Scene) {
    let step = shade.step.max(1);
    let width = step as f64 * view.scale;
    if area.h < LEAST_HEIGHT || width <= 0.0 {
        return;
    }
    // How many levels share a bar. Counted from the start of the clip, so that the bars stay
    // as they are while the view scrolls.
    let together = (LEAST_BAR / width).ceil().max(1.0) as usize;
    let seen = view.seen();
    let end = times.start.saturating_add(times.length);
    let place = |tick: i64| (tick.saturating_sub(times.start).max(0) / step) as usize;
    let first = place(seen.start) / together * together;
    let last = (place(seen.end.min(end)) + 1).min(shade.levels.len());
    let sides = area.x..area.x + area.w;
    let x = |level: usize| view.x(times.start.saturating_add(level as i64 * step));
    let mut bar: Option<(Rect, u8)> = None;
    let draw = |bar: Option<(Rect, u8)>, scene: &mut Scene| {
        if let Some((rect, _)) = bar.filter(|(rect, level)| *level > 0 && rect.w > 0.0) {
            scene.fill(rect, 0.0, shade.color);
        }
    };
    for from in (first..last).step_by(together) {
        let to = (from + together).min(shade.levels.len());
        let level = shade.levels[from..to].iter().copied().max().unwrap_or(0);
        let inside = |x: f64| x.clamp(sides.start.into(), sides.end.into()) as f32;
        let edges = inside(x(from))..inside(x(from + together));
        match &mut bar {
            Some((rect, height)) if *height == level => rect.w = edges.end - rect.x,
            _ => {
                draw(bar.take(), scene);
                let tall = f32::from(level) / f32::from(u8::MAX) * area.h;
                let top = area.y + area.h - tall;
                bar = Some((
                    Rect::new(edges.start, top, edges.end - edges.start, tall),
                    level,
                ));
            }
        }
    }
    draw(bar, scene);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILL: Color = Color([0.1, 0.0, 0.0, 1.0]);
    const NOTE: Color = Color([0.0, 0.1, 0.0, 1.0]);
    const LINE: Color = Color([0.0, 0.0, 0.1, 1.0]);
    const LOOK: Look = Look {
        fill: FILL,
        edge: None,
        marks: NOTE,
        repeats: LINE,
    };
    /// Not at 0, and 1,000 wide.
    const AREA: Rect = Rect {
        x: 200.0,
        y: 50.0,
        w: 1000.0,
        h: 40.0,
    };

    fn view(start: f64, scale: f64) -> View {
        View {
            area: AREA,
            start,
            scale,
        }
    }

    fn mark(start: i64, length: i64, height: f32) -> Mark {
        Mark {
            start,
            length,
            height,
        }
    }

    /// Plays its content once.
    fn once(start: i64, length: i64, marks: Vec<Mark>) -> Clip {
        repeating(start, length, length, marks)
    }

    fn repeating(start: i64, length: i64, every: i64, marks: Vec<Mark>) -> Clip {
        let times = Times {
            start,
            length,
            offset: 0,
            repeat: (0, every),
        };
        Clip::new(times, marks)
    }

    /// The areas of the clips, the notes and the lines.
    fn painted(clips: Vec<Clip>, view: View) -> [Vec<Rect>; 3] {
        let mut scene = Scene::default();
        Lane::new(clips).paint(&view, |_| LOOK, |_| None, &mut scene);
        [FILL, NOTE, LINE].map(|color| {
            let rects = scene.items().filter_map(|(item, _)| match item {
                Primitive::Quad { rect, fill, .. } if *fill == color => Some(*rect),
                _ => None,
            });
            rects.collect()
        })
    }

    const SHADE: Color = Color([0.1, 0.1, 0.0, 1.0]);

    /// One clip at 100, 400 long, with these levels for each 10 ticks, at this scale.
    fn shaded(levels: &[u8], scale: f64) -> Scene {
        let mut scene = Scene::default();
        let marks = vec![mark(0, 100, 0.0)];
        let shade = Shade {
            levels,
            step: 10,
            color: SHADE,
        };
        let lane = Lane::new(vec![once(100, 400, marks)]);
        lane.paint(&view(0.0, scale), |_| LOOK, |_| Some(shade), &mut scene);
        scene
    }

    fn quads(scene: &Scene, color: Color) -> Vec<Rect> {
        let quads = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == color => Some(*rect),
            _ => None,
        });
        quads.collect()
    }

    #[test]
    fn marks_are_thicker_in_a_tall_clip() {
        let thickness = |tall: f32| {
            let view = View {
                area: Rect { h: tall, ..AREA },
                ..view(0.0, 1.0)
            };
            let [_, marks, _] = painted(vec![once(100, 400, vec![mark(0, 10, 0.5)])], view);
            marks.iter().map(|mark| mark.h).collect::<Vec<_>>()
        };
        assert_eq!(thickness(42.0), [2.0]);
        assert_eq!(thickness(88.0), [4.0]);
    }

    #[test]
    fn a_shade_lies_between_the_clip_and_its_notes_and_rises_from_the_bottom() {
        let scene = shaded(&[255, 255, 51, 0, 255], 1.0);
        let order: Vec<_> = scene
            .items()
            .map(|(item, _)| match item {
                Primitive::Quad { fill, .. } => *fill,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(order, [FILL, SHADE, SHADE, SHADE, NOTE]);
        // Neighbours of one height are one bar, and silence draws nothing.
        assert_eq!(
            quads(&scene, SHADE),
            [
                Rect::new(300.0, 50.0, 20.0, 40.0),
                Rect::new(320.0, 82.0, 10.0, 8.0),
                Rect::new(340.0, 50.0, 10.0, 40.0),
            ]
        );
    }

    #[test]
    fn a_shade_has_at_most_one_bar_for_every_3_points_and_stays_in_the_clip() {
        let levels: Vec<u8> = (0..60).map(|i| 100 + i % 2 * 100 + i / 12).collect();
        for scale in [0.01, 0.1, 0.25, 1.0, 8.0] {
            let scene = shaded(&levels, scale);
            let [clip] = quads(&scene, FILL)[..] else {
                panic!("one clip");
            };
            let bars = quads(&scene, SHADE);
            assert!(bars.len() as f32 <= clip.w / 3.0 + 1.0, "{scale}");
            for bar in bars {
                assert!(bar.x >= clip.x && bar.x + bar.w <= clip.x + clip.w + 0.001);
                assert!(bar.y >= clip.y && bar.y + bar.h <= clip.y + clip.h + 0.001);
            }
        }
        // The highest of those that share a bar shows.
        let scene = shaded(&[10, 255, 10], 0.1);
        assert_eq!(quads(&scene, SHADE)[0].h, 40.0);
    }

    #[test]
    fn a_clip_without_a_shade_is_drawn_as_before() {
        let mut without = Scene::default();
        let lane = Lane::new(vec![once(100, 400, vec![mark(0, 100, 0.0)])]);
        lane.paint(&view(0.0, 1.0), |_| LOOK, |_| None, &mut without);
        assert_eq!(without.items().count(), 2);
        assert_eq!(shaded(&[], 1.0).items().count(), 2);
    }

    #[test]
    fn a_clip_is_drawn_where_it_is() {
        let marks = vec![mark(0, 100, 0.0), mark(200, 50, 1.0)];
        let [clips, notes, lines] = painted(vec![once(100, 400, marks)], view(0.0, 1.0));
        assert_eq!(clips, [Rect::new(300.0, 50.0, 399.0, 40.0)]);
        let low = Rect::new(300.0, 84.0, 99.0, 2.0);
        assert_eq!(notes, [low, Rect::new(500.0, 54.0, 49.0, 2.0)]);
        assert_eq!(lines, []);
    }

    #[test]
    fn only_clips_in_sight_are_drawn() {
        let clips = (0..100).map(|i| once(i * 100, 100, vec![mark(0, 50, 0.5)]));
        let [clips, notes, _] = painted(clips.collect(), view(5_000.0, 5.0));
        assert_eq!((clips.len(), notes.len()), (2, 2));
        assert_eq!((clips[0].x, clips[1].x), (200.0, 700.0));
    }

    #[test]
    fn a_clip_partly_outside_keeps_its_place() {
        let marks = vec![mark(0, 500, 0.5), mark(600, 100, 0.5), mark(2_000, 9, 0.5)];
        let [clips, notes, _] = painted(vec![once(0, 3_000, marks)], view(400.0, 1.0));
        let [clip] = clips[..] else { panic!() };
        assert!(clip.x <= 200.0 && clip.x + clip.w >= 1_200.0);
        // The first began before the view, and the last is after it.
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].x + notes[0].w, 299.0);
        assert_eq!(notes[1].x, 400.0);
    }

    #[test]
    fn a_clip_seen_from_very_close_stays_exact() {
        // A thousand bars, at 64 points for each sixteenth.
        let scale = 64.0 / 20_160.0;
        let (length, near) = (322_560_000, 300_000_000);
        let marks = vec![mark(0, length, 0.5), mark(near, 20_160, 0.5)];
        let clip = once(0, length, marks);
        let [clips, notes, _] = painted(vec![clip], view(near as f64, scale));
        for rect in clips.iter().chain(&notes[..1]) {
            assert!(rect.x < 200.0 && rect.x > 0.0);
            assert!(rect.x + rect.w > 1_200.0 && rect.x + rect.w < 1_400.0);
        }
        assert_eq!(notes[1], Rect::new(200.0, 69.0, 63.0, 2.0));
    }

    #[test]
    fn repeats_have_a_line_and_their_notes_again() {
        let clip = repeating(0, 250, 100, vec![mark(10, 20, 0.5), mark(60, 20, 0.5)]);
        let [_, notes, lines] = painted(vec![clip], view(0.0, 1.0));
        let x = |rects: &[Rect]| rects.iter().map(|rect| rect.x).collect::<Vec<_>>();
        assert_eq!(x(&lines), [299.5, 399.5]);
        assert_eq!(x(&notes), [210.0, 260.0, 310.0, 360.0, 410.0]);
    }

    #[test]
    fn a_clip_can_begin_before_or_inside_what_repeats() {
        let marks = vec![mark(0, 10, 0.5), mark(50, 10, 0.5), mark(120, 10, 0.5)];
        let starts = |offset| {
            let times = Times {
                start: 0,
                length: 300,
                offset,
                repeat: (40, 100),
            };
            let clip = Clip::new(times, marks.clone());
            let [_, notes, lines] = painted(vec![clip], view(0.0, 1.0));
            let x = |rects: Vec<Rect>| rects.iter().map(|r| r.x - 200.0).collect::<Vec<_>>();
            (x(notes), x(lines))
        };
        let notes = vec![0.0, 50.0, 120.0, 150.0, 220.0, 250.0];
        assert_eq!(starts(0), (notes, vec![139.5, 239.5]));
        let notes = vec![20.0, 50.0, 120.0, 150.0, 220.0, 250.0];
        assert_eq!(starts(100), (notes, vec![39.5, 139.5, 239.5]));
    }

    #[test]
    fn notes_outside_the_content_are_not_drawn() {
        let marks = vec![mark(90, 50, 0.5), mark(100, 10, 0.5), mark(500, 10, 0.5)];
        let [_, notes, _] = painted(vec![once(0, 100, marks)], view(0.0, 1.0));
        assert_eq!(notes, [Rect::new(290.0, 69.0, 9.0, 2.0)]);
    }

    #[test]
    fn a_narrow_repeat_has_no_notes() {
        let clip = |every| repeating(0, 1_000, every, vec![mark(0, 5, 0.5)]);
        let count = |every| {
            let [clips, notes, lines] = painted(vec![clip(every)], view(0.0, 1.0));
            assert_eq!(clips.len(), 1);
            (notes.len(), lines.len())
        };
        assert_eq!(count(25), (40, 39));
        assert_eq!(count(23), (0, 43));
        assert_eq!(count(2), (0, 0), "the lines would only be a blur");
        let narrow = once(0, 20, vec![mark(0, 5, 0.5)]);
        let [clips, notes, _] = painted(vec![narrow], view(0.0, 1.0));
        assert_eq!((clips.len(), notes.len()), (1, 0));
    }

    #[test]
    fn there_is_at_most_one_mark_for_each_point() {
        let marks: Vec<_> = (0..16_384).map(|i| mark(i, 1, 0.5)).collect();
        let clip = repeating(0, 4 * 16_384, 16_384, marks);
        for scale in [0.002, 0.004, 0.01, 0.05] {
            let [clips, notes, _] = painted(vec![clip.clone()], view(0.0, scale));
            assert!(!notes.is_empty());
            assert!(notes.len() as f32 <= clips[0].w + 1.0, "{scale}");
        }
        // Scrolling does not change which ones show.
        let at = |start| painted(vec![clip.clone()], view(start, 0.05))[1].clone();
        let (still, moved) = (at(0.0), at(200.0));
        let moved: Vec<_> = moved.iter().map(|rect| rect.x + 10.0).collect();
        let shown = still.iter().filter(|rect| rect.x >= 211.0);
        assert!(shown.clone().count() > 100);
        for rect in shown {
            assert!(moved.iter().any(|x| (x - rect.x).abs() < 0.01), "{rect:?}");
        }
    }

    #[test]
    fn the_largest_song_draws_little() {
        // As many clips and heard notes as a song can have, on one track.
        let marks: Vec<_> = (0..16).map(|i| mark(i * 1_000, 900, 0.5)).collect();
        let clips = (0..1_024).map(|i| repeating(i * 128_000, 128_000, 16_000, marks.clone()));
        let lane = Lane::new(clips.collect());
        for scale in [1_000.0 / 131_072_000.0, 0.001, 0.01, 1.0] {
            let mut scene = Scene::default();
            lane.paint(&view(0.0, scale), |_| LOOK, |_| None, &mut scene);
            assert!(scene.items().count() < 2_500, "{scale}");
        }
    }

    #[test]
    fn finds_the_clip_at_a_tick() {
        let lane = Lane::new(vec![once(100, 100, vec![]), once(200, 50, vec![])]);
        let at = [99, 100, 199, 200, 249, 250].map(|tick| lane.at(tick));
        assert_eq!(at, [None, Some(0), Some(0), Some(1), Some(1), None]);
        assert_eq!(Lane::default().at(0), None);
    }

    #[test]
    fn a_view_without_room_draws_nothing() {
        for area in [
            Rect::new(0.0, 0.0, 0.0, 40.0),
            Rect::new(0.0, 0.0, 40.0, 0.0),
        ] {
            let mut scene = Scene::default();
            let view = View {
                area,
                ..view(0.0, 1.0)
            };
            Lane::new(vec![once(0, 100, vec![])]).paint(&view, |_| LOOK, |_| None, &mut scene);
            assert_eq!(scene.items().count(), 0);
        }
    }

    #[test]
    fn a_moved_clip_takes_its_notes_along() {
        let lane = Lane::new(vec![once(0, 100, vec![mark(0, 50, 1.0)])]);
        let times = Times {
            start: 600,
            length: 100,
            offset: 0,
            repeat: (0, 100),
        };
        let mut scene = Scene::default();
        lane.paint_moved(0, times, &view(0.0, 1.0), LOOK, None, &mut scene);
        let notes = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == NOTE => Some(rect.x),
            _ => None,
        });
        assert_eq!(notes.collect::<Vec<_>>(), [800.0]);
    }
}
