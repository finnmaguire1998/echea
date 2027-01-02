//! The picture of the last seconds of a sound: how loud it was, and how far it was turned
//! down. A compressor shows four, and Soften S shows two with the sharp moments marked.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use fq_engine::meter::Reading;
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

use crate::control::shown;

/// How many places four seconds have, of 1/60 s each.
const PLACES: usize = 240;
/// How many places a picture of sharp moments has, for two seconds.
const SHARP_PLACES: usize = 120;
const PLACES_A_SECOND: f64 = 60.0;
/// After a longer wait, such as when the Mac slept, the picture starts afresh.
const GAP: Duration = Duration::from_millis(250);
/// The bottom of the scale. The top is 0.
pub const FLOOR_DB: f32 = -60.0;

/// The last seconds, oldest first.
pub struct History {
    /// How many places there are.
    most: usize,
    places: VecDeque<Reading>,
    /// When the last reading came, or `None` while the picture stands still.
    since: Option<Instant>,
    /// How much of a place has passed that has no place yet.
    part: f64,
    /// What was heard in that part.
    waiting: Option<Reading>,
    /// How far above full level the top of the picture is, in dB.
    headroom: f32,
}

/// One bar of the picture. Across it goes from 0 at the left to 1, and up from 0 at the bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub left: f32,
    pub right: f32,
    /// The top of what came in.
    pub top: f32,
    /// Where what comes out ends.
    pub out: f32,
    /// The sound was turned down enough here to be worth a mark.
    pub marked: bool,
}

impl Default for History {
    fn default() -> Self {
        Self::with_places(PLACES)
    }
}

impl History {
    fn with_places(most: usize) -> Self {
        Self {
            most,
            places: VecDeque::new(),
            since: None,
            part: 0.0,
            waiting: None,
            headroom: 0.0,
        }
    }

    /// Takes in what was heard since the last time, which fills every place in between.
    /// Returns whether the picture moved.
    pub fn hear(&mut self, reading: Reading, now: Instant) -> bool {
        let passed = self.since.map(|since| now.saturating_duration_since(since));
        self.since = Some(now);
        let count = match passed {
            Some(passed) if passed <= GAP => {
                // A little more, so that a rounding error cannot lose a place.
                let places = self.part + passed.as_secs_f64() * PLACES_A_SECOND + 1e-6;
                self.part = places.fract();
                places as usize
            }
            passed => {
                if passed.is_some() {
                    self.places.clear();
                }
                (self.part, self.waiting) = (0.0, None);
                1
            }
        };
        let mut reading = match self.waiting.take() {
            Some(waiting) => waiting.and(reading),
            None => reading,
        };
        if count == 0 {
            self.waiting = Some(reading);
            return false;
        }
        // Shared, so that the energies of the picture add up to those of the sound.
        reading.energy_in /= count as f64;
        reading.energy_out /= count as f64;
        for _ in 0..count {
            if self.places.len() == self.most {
                self.places.pop_front();
            }
            self.places.push_back(reading);
        }
        true
    }

    /// Stands still. The picture stays, and the time until the next reading does not count.
    pub fn pause(&mut self) {
        (self.since, self.waiting) = (None, None);
    }

    /// Empties it. Returns whether there was anything in it.
    pub fn clear(&mut self) -> bool {
        self.pause();
        let had = !self.places.is_empty();
        self.places.clear();
        had
    }

    /// Of the sound that came in, and of what came out before Level.
    pub fn energies(&self) -> [f64; 2] {
        let places = self.places.iter();
        places.fold([0.0; 2], |[before, after], place| {
            [before + place.energy_in, after + place.energy_out]
        })
    }

    /// The furthest that the sound was turned down, in dB.
    pub fn furthest_db(&self) -> f32 {
        let places = self.places.iter();
        places.fold(0.0, |most, place| most.max(place.down_db))
    }

    /// What to draw in a picture this wide, with no more than one bar for each point.
    pub fn bars(&self, width: f32) -> Vec<Bar> {
        let columns = (width.max(1.0) as usize).min(self.most);
        // The newest is at the right edge.
        let first = self.most - self.places.len();
        // Each column's number, highest level and furthest turn.
        let mut heights: Vec<(usize, f32, f32)> = Vec::new();
        for (i, place) in self.places.iter().enumerate() {
            let column = (first + i) * columns / self.most;
            let level = 20.0 * place.level.log10() - self.headroom;
            match heights.last_mut() {
                Some((last, top, down)) if *last == column => {
                    (*top, *down) = (top.max(level), down.max(place.down_db));
                }
                _ => heights.push((column, level, place.down_db)),
            }
        }
        let across = |column: usize| column as f32 / columns as f32;
        let mut bars: Vec<Bar> = Vec::new();
        for (column, level, down) in heights {
            let (top, out) = (up(level), up(level - down));
            let marked = top > 0.0 && down > LEAST_MARKED_DB;
            match bars.last_mut() {
                Some(bar) if (bar.top, bar.out, bar.marked) == (top, out, marked) => {
                    bar.right = across(column + 1);
                }
                _ => bars.push(Bar {
                    left: across(column),
                    right: across(column + 1),
                    top,
                    out,
                    marked,
                }),
            }
        }
        bars
    }

    /// The level at each of the last `count` places, oldest first. Where nothing was heard yet,
    /// it is 0.
    pub fn latest(&self, count: usize) -> impl Iterator<Item = f32> {
        let missing = count.saturating_sub(self.places.len());
        let older = self.places.len().saturating_sub(count);
        let levels = self.places.iter().skip(older).map(|place| place.level);
        std::iter::repeat_n(0.0, missing).chain(levels)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.places.len()
    }
}

/// How far a bar reaches under the one after it. Edges that only met would leave a faint
/// seam between them.
const OVERLAP: f32 = 0.5;
/// A sharp moment is marked if it was turned down by more than this, in dB.
const LEAST_MARKED_DB: f32 = 0.45;
/// How high the mark of a sharp moment is, at the top of the picture.
const MARK: f32 = 4.0;

impl Bar {
    /// Where it is drawn from, and how wide, in a picture this wide that starts here.
    fn span(&self, from: f32, width: f32) -> (f32, f32) {
        let x = from + self.left * width;
        (x, (self.right - self.left) * width + OVERLAP)
    }
}

/// Faint lines with their numbers.
const MARKS: [(f32, &str); 2] = [(-12.0, "−12"), (-36.0, "−36")];
/// Between the edge of the picture and its words.
const PADDING: f32 = 6.0;
/// The point at the right end of the line, and its edge.
const POINT: f32 = 12.0;
const POINT_EDGE: f32 = 2.0;
/// How much finer a drag is with Shift.
const FINE: f32 = 10.0;
/// How strong the two colours are.
const SOFT: f32 = 0.3;
const STRONG: f32 = 0.7;
const LINE_STRENGTH: f32 = 0.75;
/// The words for the furthest turn change at most this often.
const WORDS_LAST: Duration = Duration::from_millis(500);
const NOTHING_HEARD: &str = "Play to see the sound here";

struct Drag {
    /// Where the pointer was, and the line's value, when the drag began.
    from: f32,
    value: f32,
    fine: bool,
    /// The pointer has left the place where it was pressed.
    moved: bool,
}

/// What a picture is for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Shows {
    /// How far each moment was turned down, and a line that can be moved.
    #[default]
    Turn,
    /// Which moments were sharp. Nothing in it can be moved.
    SharpMoments,
}

/// The last seconds. For a compressor and a limiter, they have a line that a drag anywhere
/// moves, such as at Starts at. Sends
/// [`Action::PointMoved`] with the line's place, [`Action::PointReset`] after a double click,
/// and [`Action::PointStepped`] for the arrow keys.
#[derive(Default)]
pub struct HistoryPicture {
    shows: Shows,
    pub history: History,
    /// Where the line is, in dB.
    line: f32,
    /// What the line moves, if not Starts at.
    name: Option<&'static str>,
    /// The place of a track, which gives the colour.
    track: u8,
    drag: Option<Drag>,
    /// How far the sound was turned down, in words. Empty if it was not.
    held: String,
    held_since: Option<Instant>,
    shaped_held: Option<TextLayout>,
    shaped_nothing: Option<TextLayout>,
    shaped_marks: Vec<TextLayout>,
}

impl HistoryPicture {
    /// One whose line moves something else than Starts at, and whose scale reaches this far
    /// above full level, in dB. It is as many dB from top to bottom as any other.
    pub fn with_line(name: &'static str, headroom: f32) -> Self {
        let history = History {
            headroom,
            ..History::default()
        };
        Self {
            history,
            name: Some(name),
            ..Self::default()
        }
    }

    /// Two seconds in which every moment that was turned down is marked.
    pub fn of_sharp_moments() -> Self {
        Self {
            shows: Shows::SharpMoments,
            history: History::with_places(SHARP_PLACES),
            ..Self::default()
        }
    }

    /// Where the line is, in dB.
    pub fn line(&self) -> f32 {
        self.line
    }

    /// Returns whether that is a change.
    pub fn show(&mut self, line: f32, track: u8) -> bool {
        let same = (self.line, self.track) == (line, track);
        (self.line, self.track) = (line, track);
        !same
    }

    /// How far up the picture a level in dB is, from 0 to 1.
    fn height(&self, db: f32) -> f32 {
        up(db - self.history.headroom)
    }

    /// See [`History::hear`].
    pub fn hear(&mut self, reading: Reading, now: Instant) -> bool {
        let moved = self.history.hear(reading, now);
        let furthest = self.history.furthest_db();
        let words = if furthest >= 0.1 {
            format!("Up to {} held back", shown(furthest.into(), "dB", false))
        } else {
            String::new()
        };
        let is_due = self
            .held_since
            .is_none_or(|since| now.saturating_duration_since(since) >= WORDS_LAST);
        if words != self.held && is_due {
            (self.held, self.held_since) = (words, Some(now));
            self.shaped_held = None;
        }
        moved
    }

    /// Returns whether there was anything in it.
    pub fn clear(&mut self) -> bool {
        self.held.clear();
        (self.held_since, self.shaped_held) = (None, None);
        self.history.clear()
    }

    /// Whether it holds a sound.
    pub fn has_sound(&self) -> bool {
        self.history.places.iter().any(|place| place.level > 0.0)
    }

    /// The words about how far the sound was turned down.
    #[cfg(test)]
    pub fn held(&self) -> &str {
        &self.held
    }
}

impl Widget for HistoryPicture {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.shows == Shows::Turn {
            ctx.accept_focus();
        }
        let mut shape = |words: &str| ctx.text.layout(words, look::SMALL_TEXT, None);
        if self.shaped_marks.is_empty() {
            self.shaped_marks = MARKS.iter().map(|(_, word)| shape(word)).collect();
        }
        self.shaped_held.get_or_insert_with(|| shape(&self.held));
        self.shaped_nothing
            .get_or_insert_with(|| shape(NOTHING_HEARD));
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.shows == Shows::SharpMoments {
            return Handled::No;
        }
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                if clicks == 2 {
                    self.drag = None;
                    ctx.emit(Action::PointReset(0));
                } else {
                    self.drag = Some(Drag {
                        from: point[1],
                        value: self.line,
                        fine: modifiers.shift,
                        moved: false,
                    });
                }
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                let headroom = self.history.headroom;
                let Some(drag) = &mut self.drag else {
                    return Handled::No;
                };
                // A press that has not moved yet changes nothing.
                drag.moved |= point[1] != drag.from;
                let height = ctx.size().h;
                if drag.moved && height > 0.0 {
                    let finer = if drag.fine { FINE } else { 1.0 };
                    let turned = (drag.from - point[1]) / height * -FLOOR_DB / finer;
                    ctx.emit(Action::PointMoved(
                        0,
                        [0.0, up(drag.value + turned - headroom)],
                    ));
                }
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.drag.is_some() => {
                self.drag = None;
                ctx.redraw();
            }
            // Otherwise the panel would move under the pointer.
            Event::Scroll { .. } if self.drag.is_some() => {}
            Event::KeyDown {
                key: key @ (Key::Up | Key::Down),
                modifiers,
                ..
            } if !modifiers.command => {
                let way = if key == Key::Up { 1 } else { -1 };
                ctx.emit(Action::PointStepped(0, [0, way]));
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        if area.w <= 0.0 || area.h <= 0.0 {
            return;
        }
        let back = theme.window();
        let color = theme.track(self.track);
        scene.fill(area, look::RADIUS, back);
        let y_at = |up: f32| area.y + (1.0 - up) * area.h;
        scene.push_clip(area);
        for bar in self.history.bars(area.w) {
            let (x, width) = bar.span(area.x, area.w);
            let bottom = area.y + area.h;
            let (top, mut out) = (y_at(bar.top), y_at(bar.out));
            if self.shows == Shows::SharpMoments {
                // The whole bar is strong or soft, because only the highs were turned down.
                if bar.marked {
                    scene.fill(Rect::new(x, area.y, width, MARK), 0.0, color);
                    out = bottom;
                } else {
                    out = top;
                }
            }
            if bottom > out {
                let soft = Rect::new(x, out, width, bottom - out);
                scene.fill(soft, 0.0, back.mix(color, SOFT));
            }
            if out > top {
                let strong = Rect::new(x, top, width, out - top);
                scene.fill(strong, 0.0, back.mix(color, STRONG));
            }
        }
        let mut words = |layout: &TextLayout, x: f32, y: f32, color: Color| {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [x, y],
                color,
            });
        };
        for ((db, _), word) in MARKS.iter().zip(&self.shaped_marks) {
            let y = y_at(self.height(*db));
            words(
                word,
                area.x + PADDING,
                y - word.height(),
                theme.faint_text(),
            );
        }
        if self.has_sound() {
            if let Some(held) = self.shaped_held.as_ref().filter(|_| !self.held.is_empty()) {
                let x = area.x + area.w - PADDING - held.width();
                let y = area.y + area.h - PADDING / 2.0 - held.height();
                let color = match self.shows {
                    Shows::Turn => theme.faint_text(),
                    // It can be over a strong bar.
                    Shows::SharpMoments => theme.text(),
                };
                words(held, x, y, color);
            }
        } else if let Some(nothing) = &self.shaped_nothing {
            let x = area.x + (area.w - nothing.width()) / 2.0;
            let y = area.y + (area.h - nothing.height()) / 2.0;
            words(nothing, x, y, theme.faint_text());
        }
        for (db, _) in MARKS {
            let line = Rect::new(area.x, y_at(self.height(db)), area.w, 1.0);
            scene.fill(line, 0.0, theme.bar_line());
        }
        if self.shows == Shows::SharpMoments {
            scene.pop_clip();
            return;
        }
        let y = y_at(self.height(self.line));
        let across = area.w - POINT - PADDING;
        let line = Rect::new(area.x, y - 0.5, across, 1.0);
        scene.fill(line, 0.0, theme.playhead().with_opacity(LINE_STRENGTH));
        scene.pop_clip();
        // At the ends of the scale, the point stays whole.
        let middle = y.clamp(area.y + POINT / 2.0, area.y + area.h - POINT / 2.0);
        let point = Rect::new(area.x + across, middle - POINT / 2.0, POINT, POINT);
        scene.push(Primitive::Quad {
            rect: point,
            radius: POINT / 2.0,
            fill: back,
            border: POINT_EDGE,
            border_color: color,
        });
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        match self.shows {
            Shows::Turn => PointerShape::UpDown,
            Shows::SharpMoments => PointerShape::Usual,
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        match self.shows {
            Shows::Turn => {
                node.set_role(accesskit::Role::Slider);
                node.set_label(self.name.unwrap_or("Starts at"));
            }
            Shows::SharpMoments => {
                node.set_role(accesskit::Role::Image);
                node.set_label("Sharp moments");
            }
        }
    }
}

/// How far up the scale a level in dB is, from 0 to 1.
pub fn up(db: f32) -> f32 {
    ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(level: f32, down_db: f32) -> Reading {
        Reading {
            level,
            down_db,
            energy_in: 6.0,
            energy_out: 3.0,
        }
    }

    /// A history that has heard these, this many milliseconds apart.
    fn heard(millis: &[u64]) -> History {
        let start = Instant::now();
        let mut history = History::default();
        let mut at = 0;
        for wait in millis {
            at += wait;
            history.hear(reading(0.5, 6.0), start + Duration::from_millis(at));
        }
        history
    }

    #[test]
    fn a_slow_frame_fills_every_place() {
        // 100 ms are 6 places.
        let history = heard(&[0, 100]);
        assert_eq!(history.len(), 7);
        // The energy of the reading is shared between them, so that sums stay right.
        assert_eq!(history.energies(), [12.0, 6.0]);
        assert_eq!(history.bars(240.0).last().unwrap().right, 1.0);
    }

    #[test]
    fn readings_that_come_sooner_than_a_place_are_added_up() {
        let history = heard(&[0, 5, 5, 7]);
        assert_eq!(history.len(), 2);
        assert_eq!(history.energies(), [24.0, 12.0]);
    }

    #[test]
    fn a_long_gap_starts_afresh() {
        assert_eq!(heard(&[0, 100, 251]).len(), 1);
        assert_eq!(heard(&[0, 100, 250]).len(), 22);
    }

    #[test]
    fn a_pause_keeps_the_picture_and_takes_no_time() {
        let start = Instant::now();
        let mut history = History::default();
        history.hear(reading(0.5, 0.0), start);
        history.pause();
        history.hear(reading(0.5, 0.0), start + Duration::from_secs(9));
        assert_eq!(history.len(), 2);
        assert!(history.clear());
        assert_eq!(history.len(), 0);
        assert!(!history.clear());
    }

    #[test]
    fn four_seconds_and_no_more_are_kept() {
        let history = heard(&[200; 40]);
        assert_eq!(history.len(), 240);
    }

    #[test]
    fn headroom_shows_what_is_above_full_level() {
        let mut picture = HistoryPicture::with_line("Ceiling", 12.0);
        // 6 dB above full level, turned down by 7 dB.
        picture.hear(reading(2.0, 7.0), Instant::now());
        let bar = picture.history.bars(240.0)[0];
        assert!((bar.top - 0.9).abs() < 0.001, "{bar:?}");
        assert!((bar.out - (0.9 - 7.0 / 60.0)).abs() < 0.001, "{bar:?}");
    }

    #[test]
    fn a_picture_of_sharp_moments_keeps_two_seconds() {
        let start = Instant::now();
        let mut picture = HistoryPicture::of_sharp_moments();
        for i in 0..20 {
            picture.hear(reading(0.5, 0.0), start + Duration::from_millis(i * 200));
        }
        assert_eq!(picture.history.len(), 120);
        let bars = picture.history.bars(300.0);
        assert_eq!((bars[0].left, bars[0].right), (0.0, 1.0));
    }

    #[test]
    fn only_a_moment_that_was_turned_down_is_marked() {
        for (level, down_db, expected) in [
            (0.5, 0.0, false),
            (0.5, 0.3, false),
            (0.5, 0.5, true),
            (0.5, 12.0, true),
            // Far over full level, where both ends of the bar are at the top.
            (8.0, 6.0, true),
            (0.02, 6.0, true),
            (0.0, 0.0, false),
        ] {
            let mut history = History::default();
            history.hear(reading(level, down_db), Instant::now());
            let marked = history.bars(240.0)[0].marked;
            assert_eq!(marked, expected, "{level}, {down_db} dB");
        }
    }

    #[test]
    fn the_latest_levels_end_with_now() {
        let start = Instant::now();
        let mut history = History::default();
        for (place, level) in [0.1, 0.2, 0.3].into_iter().enumerate() {
            let at = start + Duration::from_secs_f64(place as f64 / 60.0 + 0.001);
            history.hear(reading(level, 0.0), at);
        }
        assert_eq!(history.latest(2).collect::<Vec<_>>(), [0.2, 0.3]);
        assert_eq!(history.latest(4).collect::<Vec<_>>(), [0.0, 0.1, 0.2, 0.3]);
    }

    #[test]
    fn a_quiet_sound_is_at_the_bottom() {
        assert_eq!(up(-60.0), 0.0);
        assert_eq!(up(-90.0), 0.0);
        assert_eq!(up(-30.0), 0.5);
        assert_eq!(up(6.0), 1.0);
        let mut history = History::default();
        history.hear(reading(0.0, 0.0), Instant::now());
        let bar = history.bars(240.0)[0];
        assert_eq!((bar.top, bar.out), (0.0, 0.0));
    }

    #[test]
    fn what_is_held_back_is_below_the_top() {
        let mut history = History::default();
        history.hear(reading(1.0, 30.0), Instant::now());
        let bar = history.bars(240.0)[0];
        assert_eq!((bar.top, bar.out), (1.0, 0.5));
        assert_eq!(history.furthest_db(), 30.0);
    }

    #[test]
    fn no_more_than_one_bar_for_each_point_and_nothing_outside() {
        let start = Instant::now();
        let mut history = History::default();
        for place in 0..400_u32 {
            let level = if place % 2 == 0 { 1.0 } else { 0.1 };
            let at = start + Duration::from_secs_f64(f64::from(place) / 60.0 + 0.001);
            history.hear(reading(level, 1.0), at);
        }
        for width in [1.0, 100.0, 228.0, 240.0, 328.0] {
            let bars = history.bars(width);
            assert!(!bars.is_empty() && bars.len() <= width as usize, "{width}");
            for bar in bars {
                assert!(bar.left >= 0.0 && bar.right <= 1.0 && bar.left < bar.right);
                assert!((0.0..=1.0).contains(&bar.top) && bar.out <= bar.top);
            }
        }
        // The highest in each is kept.
        assert!(history.bars(100.0).iter().all(|bar| bar.top == 1.0));
    }

    #[test]
    fn the_words_name_a_turn_of_a_tenth_or_more_and_change_twice_a_second_at_most() {
        let start = Instant::now();
        let mut picture = HistoryPicture::default();
        let mut hear = |millis: u64, down_db: f32| {
            picture.hear(reading(0.5, down_db), start + Duration::from_millis(millis));
            picture.held().to_owned()
        };
        assert_eq!(hear(0, 0.05), "");
        assert_eq!(hear(20, 3.0), "Up to 3.0 dB held back");
        assert_eq!(hear(120, 6.0), "Up to 3.0 dB held back");
        assert_eq!(hear(500, 6.0), "Up to 3.0 dB held back");
        assert_eq!(hear(540, 6.0), "Up to 6.0 dB held back");
    }

    #[test]
    fn neighbouring_bars_overlap_so_that_no_seam_shows_between_them() {
        let (first, next) = (bar(0.0, 0.25), bar(0.25, 0.5));
        let (x, width) = first.span(10.0, 101.0);
        assert!(x + width >= next.span(10.0, 101.0).0 + OVERLAP);
    }

    fn bar(left: f32, right: f32) -> Bar {
        Bar {
            left,
            right,
            top: 1.0,
            out: 0.5,
            marked: true,
        }
    }

    #[test]
    fn neighbours_of_the_same_height_are_one_bar() {
        assert_eq!(heard(&[200; 40]).bars(328.0).len(), 1);
    }
}
