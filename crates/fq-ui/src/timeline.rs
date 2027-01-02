//! Finding what is visible on a timeline, and scrolling and zooming it.

use std::{
    ops::{Range, RangeInclusive},
    time::{Duration, Instant},
};

use crate::Glide;

/// When something starts and how long it lasts, in ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub len: i64,
}

impl Span {
    pub const fn new(start: i64, len: i64) -> Self {
        Self { start, len }
    }
}

/// Finds the spans that may overlap `view`, without looking at every one.
///
/// `spans` must be sorted by start, and `max_len` must be at least the longest
/// length. The result contains every overlapping span. It can also contain a
/// few that end just before the view, when lengths differ a lot.
pub fn visible_range(spans: &[Span], max_len: i64, view: Range<i64>) -> Range<usize> {
    let first = spans.partition_point(|s| s.start.saturating_add(max_len) <= view.start);
    let end = spans.partition_point(|s| s.start < view.end);
    first..end.max(first)
}

/// Moves far-away edges to just outside `view`, in points.
///
/// The renderer uses 32-bit positions, which are only exact to a pixel up to
/// about 16 million. A long clip seen up close is wider than that.
pub fn crop(edges: Range<f64>, view: Range<f32>) -> Range<f32> {
    // Far enough that rounded corners and borders stay out of sight.
    const MARGIN: f32 = 100.0;
    let (low, high) = (view.start - MARGIN, view.end + MARGIN);
    let place = |edge: f64| edge.clamp(low.into(), high.into()) as f32;
    place(edges.start)..place(edges.end)
}

/// Takes a view over a moment from where it was to where it has just been put, such as
/// when it is fitted or turns a page. It lets go as soon as anything else moves the view.
#[derive(Clone, Debug)]
pub struct AxisGlide {
    /// The first and last units in the view that it left.
    from: [f64; 2],
    goal: Axis,
    /// The start and scale that it set last, to tell whether anything else has.
    set: [f64; 2],
    glide: Glide,
}

impl AxisGlide {
    /// `axis` has just been moved on from `before`. Puts it back there, and returns what
    /// takes it on again. `None` if it did not move, or `before` had no view yet.
    pub fn new(before: &Axis, axis: &mut Axis, time: Duration) -> Option<Self> {
        if before.view <= 0.0 || (before.start, before.scale) == (axis.start, axis.scale) {
            return None;
        }
        let goal = std::mem::replace(axis, before.clone());
        Some(Self {
            from: [before.start, before.start + before.view / before.scale],
            goal,
            set: [before.start, before.scale],
            glide: Glide::new(time),
        })
    }

    /// Where the view is going.
    pub fn goal(&self) -> &Axis {
        &self.goal
    }

    /// Moves the view on. Returns whether the glide is over: because it has arrived, or
    /// because something else moved the view.
    pub fn follow(&mut self, axis: &mut Axis, now: Instant) -> bool {
        if [axis.start, axis.scale] != self.set {
            return true;
        }
        // What there is to see, and the room for it, can change on the way.
        (self.goal.content, self.goal.view) = (axis.content, axis.view);
        self.goal.settle();
        let part = f64::from(self.glide.progress(now));
        if part >= 1.0 {
            *axis = self.goal.clone();
            return true;
        }
        let to = [
            self.goal.start,
            self.goal.start + axis.view / self.goal.scale,
        ];
        let [start, end] = [0, 1].map(|i| self.from[i] + (to[i] - self.from[i]) * part);
        axis.start = start;
        axis.scale = axis.view / (end - start);
        axis.fitted = false;
        self.set = [axis.start, axis.scale];
        false
    }
}

/// The shortest that a scroll bar can be, so that it is easy to hold.
const SHORTEST_BAR: f64 = 24.0;

/// One direction of a view that scrolls and zooms. It places things measured in ticks or
/// rows, in points from the start of the view. 64-bit, so that long songs stay exact.
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    /// How much there is to see, in units.
    content: f64,
    limits: RangeInclusive<f64>,
    /// The length of the view, in points.
    view: f64,
    /// Points for each unit.
    scale: f64,
    /// The first unit in the view.
    start: f64,
    /// Everything fits, and keeps fitting when the view or the content changes.
    fitted: bool,
}

impl Axis {
    /// `content` is how much there is to see. `scale` limits the points for each unit.
    /// Zooming out also stops once everything fits, unless that is below `scale`.
    /// It starts with everything fitted, as far as `scale` allows.
    ///
    /// # Panics
    ///
    /// If the limits of `scale` are not above 0 and in order.
    pub fn new(content: f64, scale: RangeInclusive<f64>) -> Self {
        assert!(*scale.start() > 0.0 && scale.start() <= scale.end() && scale.end().is_finite());
        let mut axis = Self {
            content: length(content),
            scale: *scale.start(),
            limits: scale,
            view: 0.0,
            start: 0.0,
            fitted: true,
        };
        axis.settle();
        axis
    }

    /// Keeps the scroll within its limits. While fitted, it stays fitted.
    pub fn set_content(&mut self, content: f64) {
        self.content = length(content);
        self.settle();
    }

    /// Keeps the scroll within its limits. While fitted, it stays fitted.
    pub fn set_view(&mut self, points: f32) {
        self.view = length(points.into());
        self.settle();
    }

    /// Points for each unit.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Sets the scale, within its limits, and keeps the start of the view.
    pub fn set_scale(&mut self, scale: f64) {
        if scale.is_nan() {
            return;
        }
        self.scale = scale.clamp(self.smallest(), *self.limits.end());
        self.fitted = self.scale == self.smallest();
        self.settle();
    }

    /// Where something is, in points from the start of the view.
    pub fn place(&self, at: f64) -> f64 {
        (at - self.start) * self.scale
    }

    /// What is at a point in the view.
    pub fn at(&self, point: f32) -> f64 {
        self.start + f64::from(point) / self.scale
    }

    pub fn visible(&self) -> Range<f64> {
        let end = self.start + self.view / self.scale;
        self.start..end.min(self.content).max(self.start)
    }

    /// Returns whether the view changed.
    pub fn scroll_by(&mut self, points: f32) -> bool {
        self.scroll_to(self.start + f64::from(points) / self.scale)
    }

    /// Multiplies the scale. Whatever is at `around` stays there, as far as the ends allow.
    /// Returns whether the view changed.
    pub fn zoom(&mut self, by: f32, around: f32) -> bool {
        if !(by.is_finite() && by > 0.0 && around.is_finite()) {
            return false;
        }
        let (old, still) = (self.scale, self.at(around));
        self.set_scale(old * f64::from(by));
        if self.scale == old {
            return false;
        }
        self.scroll_to(still - f64::from(around) / self.scale);
        true
    }

    /// Shows everything, as far as the scale allows. Returns whether the view changed.
    pub fn fit(&mut self) -> bool {
        let old = (self.scale, self.start);
        self.fitted = true;
        self.start = 0.0;
        self.settle();
        (self.scale, self.start) != old
    }

    /// Scrolls just far enough to show this. If it is longer than the view, shows its start.
    /// Returns whether the view changed.
    pub fn show(&mut self, range: Range<f64>) -> bool {
        let seen = self.view / self.scale;
        if range.start < self.start || range.end - range.start > seen {
            self.scroll_to(range.start)
        } else if range.end > self.start + seen {
            self.scroll_to(range.end - seen)
        } else {
            false
        }
    }

    /// If this is out of sight, puts it at the start of the view, or as near as the end allows.
    /// Returns whether the view changed.
    pub fn turn_page(&mut self, at: f64) -> bool {
        let seen = self.start..self.start + self.view / self.scale;
        !seen.contains(&at) && self.scroll_to(at)
    }

    /// The start and length of a scroll bar, or `None` if everything fits. At least 24 long.
    pub fn bar(&self) -> Option<(f32, f32)> {
        let furthest = self.furthest();
        if furthest <= 0.0 || self.view <= 0.0 {
            return None;
        }
        let length = self.bar_length();
        let start = (self.view - length) * self.start / furthest;
        Some((start as f32, length as f32))
    }

    /// Scrolls so that the bar starts here. Returns whether the view changed.
    pub fn drag_bar(&mut self, start: f32) -> bool {
        let travel = self.view - self.bar_length();
        if self.bar().is_none() || travel <= 0.0 {
            return false;
        }
        self.scroll_to(f64::from(start) / travel * self.furthest())
    }

    /// In a tiny view, no longer than the view.
    fn bar_length(&self) -> f64 {
        let length = self.view * self.view / (self.content * self.scale);
        length.max(SHORTEST_BAR).min(self.view)
    }

    /// The scale at which everything fits, or as near as the limits allow.
    fn smallest(&self) -> f64 {
        let (low, high) = (*self.limits.start(), *self.limits.end());
        if self.content > 0.0 {
            (self.view / self.content).clamp(low, high)
        } else {
            high
        }
    }

    /// The furthest that the view can start.
    fn furthest(&self) -> f64 {
        let hidden = self.content - self.view / self.scale;
        // Rounding can leave a sliver when everything fits.
        if hidden * self.scale < 0.01 {
            0.0
        } else {
            hidden
        }
    }

    fn scroll_to(&mut self, start: f64) -> bool {
        if start.is_nan() {
            return false;
        }
        let start = start.clamp(0.0, self.furthest());
        std::mem::replace(&mut self.start, start) != start
    }

    /// Brings everything back within its limits.
    fn settle(&mut self) {
        let smallest = self.smallest();
        if self.fitted || self.scale < smallest {
            self.scale = smallest;
            self.fitted = true;
        }
        self.scroll_to(self.start);
    }
}

/// A length that can be worked with, whatever was given.
fn length(given: f64) -> f64 {
    if given.is_finite() {
        given.max(0.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_a_long_span_starting_before_the_view() {
        let spans = [Span::new(0, 1000), Span::new(1000, 10), Span::new(5000, 10)];
        assert_eq!(visible_range(&spans, 1000, 500..1005), 0..2);
    }

    #[test]
    fn is_empty_when_nothing_overlaps() {
        let spans = [Span::new(0, 10), Span::new(5000, 10)];
        assert!(visible_range(&spans, 10, 100..200).is_empty());
        assert!(visible_range(&[], 10, 100..200).is_empty());
    }

    #[test]
    fn excludes_spans_that_only_touch_the_view() {
        let spans = [Span::new(0, 100), Span::new(100, 100), Span::new(200, 100)];
        assert_eq!(visible_range(&spans, 100, 100..200), 1..2);
    }

    /// An axis 100 points long over 1,000 units, showing from 0 to 100.
    fn near() -> Axis {
        let mut axis = Axis::new(1_000.0, 0.01..=10.0);
        axis.set_view(100.0);
        axis.set_scale(1.0);
        axis
    }

    #[test]
    fn a_glide_takes_the_view_there_and_ends_exactly() {
        let (before, mut axis) = (near(), near());
        axis.fit();
        let goal = axis.clone();
        let time = Duration::from_millis(100);
        let mut glide = AxisGlide::new(&before, &mut axis, time).unwrap();
        assert_eq!(axis, before);
        let start = Instant::now();
        assert!(!glide.follow(&mut axis, start));
        assert_eq!(axis.visible(), 0.0..100.0);
        assert!(!glide.follow(&mut axis, start + Duration::from_millis(50)));
        let seen = axis.visible();
        assert!((seen.end - 887.5).abs() < 0.01, "{seen:?}");
        assert!(glide.follow(&mut axis, start + time));
        assert_eq!(axis, goal);
    }

    #[test]
    fn a_glide_lets_go_when_something_else_moves_the_view() {
        let (before, mut axis) = (near(), near());
        axis.turn_page(500.0);
        let mut glide = AxisGlide::new(&before, &mut axis, Duration::from_secs(1)).unwrap();
        let start = Instant::now();
        glide.follow(&mut axis, start);
        axis.scroll_by(30.0);
        let moved = axis.clone();
        assert!(glide.follow(&mut axis, start + Duration::from_millis(10)));
        assert_eq!(axis, moved);
        assert!(AxisGlide::new(&moved, &mut axis, Duration::from_secs(1)).is_none());
    }

    #[test]
    fn a_huge_length_does_not_hide_spans() {
        let spans = [Span::new(10, i64::MAX), Span::new(20, 5)];
        assert_eq!(visible_range(&spans, i64::MAX, 100..200), 0..2);
    }

    #[test]
    fn never_misses_a_visible_span() {
        // Overlapping spans of varied length, compared with checking each one.
        let mut spans: Vec<_> = (0..500)
            .map(|i: i64| Span::new(i * 7919 % 10_000, 1 + i * 31 % 400))
            .collect();
        spans.sort_by_key(|s| s.start);
        for start in (-500..10_500).step_by(37) {
            let view = start..start + 250;
            let found = visible_range(&spans, 400, view.clone());
            for (i, s) in spans.iter().enumerate() {
                if s.start < view.end && s.start + s.len > view.start {
                    assert!(found.contains(&i), "missed {s:?} in {view:?}");
                }
            }
            // It must also stay close to the view, or it saves no work.
            for s in &spans[found] {
                assert!(s.start < view.end && s.start + 400 > view.start);
            }
        }
    }

    #[test]
    fn a_visible_edge_stays_exact_however_long_the_clip_is() {
        let cropped = crop(-28_800_000.0..501.25, 0.0..1000.0);
        // The renderer receives a position and a width, and adds them up.
        let width = cropped.end - cropped.start;
        assert_eq!(cropped.start + width, 501.25);
        assert!(cropped.start < 0.0);
    }

    #[test]
    fn nearby_edges_are_not_cropped() {
        assert_eq!(crop(-20.0..1010.0, 0.0..1000.0), -20.0..1010.0);
    }

    #[test]
    fn zooming_keeps_what_is_under_the_pointer() {
        let mut axis = Axis::new(1000.0, 0.01..=10.0);
        axis.set_view(500.0);
        assert_eq!(axis.visible(), 0.0..1000.0);
        assert_eq!(axis.at(120.0), 240.0);
        assert!(axis.zoom(4.0, 120.0));
        assert_eq!(axis.at(120.0), 240.0);
        assert_eq!(axis.visible(), 180.0..430.0);
        // Zooming out stops when everything fits.
        axis.zoom(0.001, 120.0);
        assert_eq!(axis.visible(), 0.0..1000.0);
        assert!(!axis.zoom(0.5, 120.0));
        assert_eq!(axis.bar(), None);
    }

    #[test]
    fn a_fitted_view_stays_fitted_until_it_is_zoomed() {
        let mut axis = Axis::new(1000.0, 0.01..=10.0);
        axis.set_view(500.0);
        axis.set_view(800.0);
        assert_eq!(axis.visible(), 0.0..1000.0);
        axis.zoom(2.0, 0.0);
        axis.set_view(400.0);
        assert_eq!(axis.visible(), 0.0..250.0);
    }

    /// 1,000 units at 2 points each, seen through 500 points.
    fn close_up() -> Axis {
        let mut axis = Axis::new(1000.0, 0.01..=10.0);
        axis.set_view(500.0);
        axis.set_scale(2.0);
        axis
    }

    #[test]
    fn a_scale_outside_the_limits_is_brought_inside() {
        let mut axis = close_up();
        axis.scroll_by(100.0);
        axis.set_scale(4.0);
        assert_eq!((axis.scale(), axis.visible().start), (4.0, 50.0));
        axis.set_scale(99.0);
        assert_eq!(axis.scale(), 10.0);
        axis.set_scale(0.0);
        assert_eq!(axis.scale(), 0.5, "everything fits");
        // Here everything would only fit at a smaller scale than is allowed.
        let mut rows = Axis::new(128.0, 10.0..=32.0);
        rows.set_view(200.0);
        assert_eq!(rows.scale(), 10.0);
        assert!(rows.bar().is_some());
        rows.set_view(2560.0);
        assert_eq!(rows.scale(), 20.0);
        rows.set_view(9999.0);
        assert_eq!(rows.scale(), 32.0);
        assert_eq!((rows.visible(), rows.bar()), (0.0..128.0, None));
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut axis = close_up();
        assert!(!axis.scroll_by(-1.0));
        assert!(axis.scroll_by(100.0));
        assert_eq!(axis.visible(), 50.0..300.0);
        assert_eq!((axis.place(60.0), axis.at(20.0)), (20.0, 60.0));
        assert!(axis.scroll_by(f32::INFINITY));
        assert_eq!(axis.visible(), 750.0..1000.0);
        assert!(!axis.scroll_by(1.0));
        assert!(!axis.scroll_by(f32::NAN));
        // With less to see, the end is still the end.
        axis.set_content(800.0);
        assert_eq!(axis.visible(), 550.0..800.0);
        assert!(axis.fit());
        assert!(!axis.fit());
        assert_eq!(axis.visible(), 0.0..800.0);
    }

    #[test]
    fn showing_something_moves_no_further_than_needed() {
        let mut axis = close_up();
        assert!(!axis.show(0.0..250.0));
        assert!(axis.show(240.0..260.0));
        assert_eq!(axis.visible(), 10.0..260.0);
        assert!(!axis.show(240.0..260.0));
        assert!(axis.show(5.0..15.0));
        assert_eq!(axis.visible(), 5.0..255.0);
        assert!(axis.show(990.0..1000.0));
        assert_eq!(axis.visible(), 750.0..1000.0);
        assert!(axis.show(100.0..900.0), "longer than the view");
        assert_eq!(axis.visible(), 100.0..350.0);
        assert!(axis.show(-50.0..10.0));
        assert_eq!(axis.visible().start, 0.0);
    }

    #[test]
    fn a_page_turns_when_something_leaves_the_view() {
        let mut axis = close_up();
        assert!(!axis.turn_page(0.0));
        assert!(!axis.turn_page(249.0));
        assert!(axis.turn_page(250.0));
        assert_eq!(axis.visible(), 250.0..500.0);
        assert!(axis.turn_page(900.0));
        assert_eq!(axis.visible(), 750.0..1000.0, "as near as the end allows");
        assert!(!axis.turn_page(1000.0));
        assert!(axis.turn_page(0.0));
        assert_eq!(axis.visible().start, 0.0);
    }

    #[test]
    fn the_bar_can_be_dragged_from_end_to_end() {
        let mut axis = close_up();
        assert_eq!(axis.bar(), Some((0.0, 125.0)));
        assert!(axis.drag_bar(187.5));
        assert_eq!(axis.visible(), 375.0..625.0);
        assert_eq!(axis.bar(), Some((187.5, 125.0)));
        assert!(axis.drag_bar(9999.0));
        assert_eq!(axis.visible(), 750.0..1000.0);
        assert_eq!(axis.bar(), Some((375.0, 125.0)));
        assert!(!axis.drag_bar(9999.0));
        assert!(axis.drag_bar(-5.0));
        assert_eq!(axis.visible().start, 0.0);
        // It never becomes too short to hold, or longer than the view.
        axis.set_content(1e9);
        axis.set_scale(2.0);
        assert_eq!(axis.bar().unwrap().1, 24.0);
        axis.set_view(10.0);
        assert_eq!(axis.bar(), Some((0.0, 10.0)));
        assert!(!axis.drag_bar(5.0));
    }

    #[test]
    fn no_size_or_call_breaks_the_limits() {
        let sizes = [
            0.0,
            1e-3,
            1.0,
            24.0,
            500.0,
            1e7,
            f32::NAN,
            f32::INFINITY,
            -5.0,
        ];
        let mut seed = 1u32;
        let mut pick = |limit: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize % limit
        };
        for (content, scale) in [
            (128.0, 10.0..=32.0),
            (645_120.0, 1e-9..=0.008),
            (0.0, 1.0..=2.0),
            (1e15, 1e-9..=1.0),
        ] {
            let mut axis = Axis::new(content, scale.clone());
            let mut moved = 0;
            for call in 0..10_000 {
                let number = (pick(4000) as f32 - 2000.0) * [0.01, 1.0, 1000.0][pick(3)];
                let number = if pick(50) == 0 {
                    sizes[pick(9)]
                } else {
                    number
                };
                let at = f64::from(number);
                let what = pick(12);
                moved += usize::from(match what {
                    0 => axis.scroll_by(number),
                    1 => axis.zoom(number / 500.0, pick(1000) as f32),
                    2 => axis.zoom(1.5, number),
                    3 => axis.fit(),
                    4 => axis.show(at..at + 10.0),
                    5 => axis.turn_page(at),
                    6 => axis.drag_bar(number),
                    7 => axis.zoom(0.8, 100.0),
                    8 => axis.scroll_by(-number),
                    9 => {
                        axis.set_view(sizes[pick(9)]);
                        false
                    }
                    10 => {
                        axis.set_content([content, at, 0.0][pick(3)]);
                        false
                    }
                    _ => {
                        axis.set_scale(at / 100.0);
                        false
                    }
                });
                let seen = axis.visible();
                assert!(scale.contains(&axis.scale()), "{axis:?} after {call}");
                assert!(seen.start >= 0.0 && seen.start <= seen.end, "{axis:?}");
                assert!(
                    seen.end.is_finite() && axis.place(1.0).is_finite(),
                    "{axis:?}"
                );
                assert!(axis.at(1.0).is_finite(), "{axis:?}");
                if let Some((start, length)) = axis.bar() {
                    assert!(start >= 0.0 && length > 0.0, "{axis:?} {start} {length}");
                    assert!((start + length).is_finite(), "{axis:?}");
                }
            }
            assert!(moved > 100 || content == 0.0, "{moved} for {content}");
        }
    }
}
