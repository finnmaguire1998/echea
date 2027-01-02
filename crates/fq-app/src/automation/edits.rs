//! What each edit does to the points of a line. Every function takes all the points of a line
//! and returns all that it has afterwards, and [`change`] turns that into one edit of the song.
//!
//! None of it knows about the screen. Places are in ticks, and how far up a value is goes from
//! 0 to 1, as on the control itself.

use std::ops::Range;

use fq_compiler::automation::{Scale, place, playable};
use fq_model::{
    Command, Song,
    automation::{Line, Point, Target},
};
use fq_time::{TICKS_PER_QUARTER, bar_start};

/// The bends of the two halves of a quarter of a sine, which starts fast. They are the ones that
/// come closest to it: within 0.6% of its height.
const SINE_BENDS: [f32; 2] = [-0.055, -0.336];
/// How high a sine is halfway through its first quarter, from 0 to 1.
const SINE_EIGHTH: f64 = 0.5 + std::f64::consts::FRAC_1_SQRT_2 / 2.0;

/// The edit that makes a control have `new` instead of `old`, or `None` if they are the same.
/// It touches no more of the line than it has to.
pub fn change(target: Target, old: &[Point], new: Vec<Point>) -> Option<Command> {
    if old == new {
        return None;
    }
    let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let rest = old[same..].iter().rev().zip(new[same..].iter().rev());
    let after = rest.take_while(|(a, b)| a == b).count();
    let (gone, added) = (&old[same..old.len() - after], &new[same..new.len() - after]);
    let all = gone.iter().chain(added).map(|point| point.tick);
    let (first, last) = (all.clone().min()?, all.max()?);
    Some(Command::SetPoints(target, first..last + 1, added.to_vec()))
}

/// The value of a line at a place. `rest` is that of the control without a line.
pub fn value_at(points: &[Point], scale: Scale, rest: f32, tick: i64) -> f32 {
    let line = Line::new(points.iter().copied());
    let line = line.and_then(|line| playable(&line, scale));
    line.map_or(rest, |line| line.at(place(tick)))
}

/// The points whose times are in this range, by their place in the line.
pub fn inside(points: &[Point], range: &Range<i64>) -> Range<usize> {
    let first = points.partition_point(|point| point.tick < range.start);
    let end = points.partition_point(|point| point.tick < range.end);
    first..end.max(first)
}

/// Adds a point, or gives the one at that time this value.
pub fn added(points: &[Point], tick: i64, value: f32) -> Vec<Point> {
    let mut new = points.to_vec();
    match new.binary_search_by_key(&tick, |point| point.tick) {
        Ok(at) => new[at].value = value,
        Err(at) => new.insert(at, Point::new(tick, value)),
    }
    new
}

/// Takes out the points in this range.
pub fn removed(points: &[Point], range: &Range<i64>) -> Vec<Point> {
    let keep = points.iter().filter(|point| !range.contains(&point.tick));
    keep.copied().collect()
}

/// Moves the points in this range by so many ticks, and by this much of the control's way.
/// They stay in the song, and together. Any others that they land on or around go.
pub fn moved(points: &[Point], range: &Range<i64>, scale: Scale, by: i64, up: f64) -> Vec<Point> {
    let held = &points[inside(points, range)];
    let (Some(first), Some(last)) = (held.first(), held.last()) else {
        return points.to_vec();
    };
    let by = by.clamp(-first.tick, Song::LONGEST - last.tick);
    let alongs = held.iter().map(|point| scale.along(point.value));
    let highest = alongs.clone().fold(0.0, f64::max);
    let lowest = alongs.fold(1.0, f64::min);
    // The whole group stops where one of them would leave.
    let up = up.clamp(-lowest, 1.0 - highest);
    let landed = first.tick + by..last.tick + by + 1;
    let moved = held.iter().map(|point| Point {
        tick: point.tick + by,
        value: if up == 0.0 {
            point.value
        } else {
            scale.value(scale.along(point.value) + up)
        },
        ..*point
    });
    let mut new = removed(&removed(points, range), &landed);
    let at = new.partition_point(|point| point.tick < landed.start);
    new.splice(at..at, moved);
    new
}

/// Spreads the points of a range over another one. Others that are in the way go.
pub fn stretched(points: &[Point], range: &Range<i64>, to: &Range<i64>) -> Vec<Point> {
    let held = &points[inside(points, range)];
    let (old, new) = (range.end - range.start, to.end - to.start);
    if held.is_empty() || old <= 0 || new <= 0 {
        return points.to_vec();
    }
    let place = |tick: i64| {
        let share = (tick - range.start) as f64 / old as f64;
        (to.start + (share * new as f64).round() as i64).clamp(0, Song::LONGEST)
    };
    let mut spread: Vec<Point> = Vec::with_capacity(held.len());
    for point in held {
        let tick = place(point.tick);
        // Two that end up at one time become the later one.
        if spread.last().is_some_and(|last| last.tick == tick) {
            spread.pop();
        }
        spread.push(Point { tick, ..*point });
    }
    let mut rest = removed(&removed(points, range), to);
    let at = rest.partition_point(|point| point.tick < to.start);
    rest.splice(at..at, spread);
    rest
}

/// Bends the line from the point at this time to the next one.
pub fn bent(points: &[Point], tick: i64, bend: f32) -> Vec<Point> {
    let mut new = points.to_vec();
    if let Ok(at) = new.binary_search_by_key(&tick, |point| point.tick) {
        new[at].bend = bend.clamp(-1.0, 1.0);
        new[at].hold = false;
    }
    new
}

/// Makes the line wait at each of these points, or go on again if it waits at all of them.
pub fn held(points: &[Point], range: &Range<i64>) -> Vec<Point> {
    let mut new = points.to_vec();
    let chosen = &mut new[inside(points, range)];
    let hold = !chosen.iter().all(|point| point.hold);
    chosen.iter_mut().for_each(|point| point.hold = hold);
    new
}

/// Puts `new` in place of a range, and leaves the line exactly as it was before and after it.
/// The new points must be in the range. `rest` is the value of a control without a line.
pub fn filled(
    points: &[Point],
    scale: Scale,
    rest: f32,
    range: &Range<i64>,
    new: &[Point],
) -> Vec<Point> {
    let value = |tick| value_at(points, scale, rest, tick);
    let span = inside(points, range);
    let mut before = points[..span.start].to_vec();
    let mut after = points[span.end..].to_vec();
    // How far from one point to the next a place is.
    let share = |from: &Point, to: &Point, tick: i64| {
        (tick - from.tick) as f32 / (to.tick - from.tick) as f32
    };
    let edge = range.start - 1;
    let next = points.get(span.start);
    let last = before.last().copied();
    if edge >= 0 && last.is_none_or(|last| last.tick < edge && !last.hold) {
        if let (Some(last), Some(next)) = (before.last_mut(), next) {
            last.bend *= share(last, next, edge);
        }
        before.push(Point::new(edge, value(edge)));
    }
    if after.first().is_none_or(|first| first.tick > range.end) && range.end <= Song::LONGEST {
        let from = span.end.checked_sub(1).map(|last| points[last]);
        let (bend, hold) = match (from, after.first()) {
            (Some(from), Some(to)) => (from.bend * (1.0 - share(&from, to, range.end)), from.hold),
            _ => (0.0, false),
        };
        let point = Point {
            bend,
            hold,
            ..Point::new(range.end, value(range.end))
        };
        after.insert(0, point);
    }
    before.extend(new);
    before.extend(after);
    before
}

/// What a range can be filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Sine,
    Triangle,
    Saw,
    Square,
    Ramp,
}

impl Shape {
    pub const ALL: [Self; 5] = [
        Self::Sine,
        Self::Triangle,
        Self::Saw,
        Self::Square,
        Self::Ramp,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Triangle => "Triangle",
            Self::Saw => "Saw",
            Self::Square => "Square",
            Self::Ramp => "Ramp",
        }
    }
}

/// How long a shape is before it starts again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cycle {
    Beat,
    HalfBar,
    #[default]
    Bar,
    /// As long as what it fills.
    Once,
}

impl Cycle {
    pub const ALL: [Self; 4] = [Self::Beat, Self::HalfBar, Self::Bar, Self::Once];

    pub fn name(self) -> &'static str {
        match self {
            Self::Beat => "Each lasts a beat",
            Self::HalfBar => "Each lasts half a bar",
            Self::Bar => "Each lasts a bar",
            Self::Once => "One for it all",
        }
    }

    fn ticks(self, range: &Range<i64>) -> i64 {
        match self {
            Self::Beat => TICKS_PER_QUARTER,
            Self::HalfBar => bar_start(1) / 2,
            Self::Bar => bar_start(1),
            Self::Once => range.end - range.start,
        }
    }
}

/// The points of a shape that fills a range, between two places on the control's way. They are
/// ordinary points. A ramp goes up once, whatever the cycle.
pub fn shape(
    shape: Shape,
    cycle: Cycle,
    range: &Range<i64>,
    scale: Scale,
    (low, high): (f64, f64),
) -> Vec<Point> {
    let length = match shape {
        Shape::Ramp => range.end - range.start,
        _ => cycle.ticks(range),
    };
    // The points of one cycle: how far along it each is, how high, and how it goes on.
    let [near, far] = SINE_BENDS;
    let sine = |share, high, bend| (share, high, bend, false);
    let corner = |share, high| (share, high, 0.0, false);
    let step = |share, high| (share, high, 0.0, true);
    let parts: &[(f64, f64, f32, bool)] = match shape {
        Shape::Sine => &[
            sine(0.0, 0.5, near),
            sine(0.125, SINE_EIGHTH, far),
            sine(0.25, 1.0, -far),
            sine(0.375, SINE_EIGHTH, -near),
            sine(0.5, 0.5, near),
            sine(0.625, 1.0 - SINE_EIGHTH, far),
            sine(0.75, 0.0, -far),
            sine(0.875, 1.0 - SINE_EIGHTH, -near),
        ],
        Shape::Triangle => &[corner(0.0, 0.0), corner(0.5, 1.0)],
        Shape::Saw => &[corner(0.0, 1.0), corner(1.0, 0.0)],
        Shape::Square if scale.slopes() => &[step(0.0, 1.0), step(0.5, 0.0)],
        Shape::Square => &[corner(0.0, 1.0), corner(0.5, 0.0)],
        Shape::Ramp => &[corner(0.0, 0.0), corner(1.0, 1.0)],
    };
    let mut points: Vec<Point> = Vec::new();
    let mut start = range.start;
    let value = |up: f64| scale.value(low + (high - low) * up);
    // These come back to where they began, so the last one needs its end.
    let closes = matches!(shape, Shape::Sine | Shape::Triangle);
    while length > 0 && (start < range.end || closes && start == range.end) {
        for &(share, up, bend, hold) in parts {
            // The end of one is just before the start of the next.
            let tick = start + (length as f64 * share).round() as i64;
            let tick = tick.min(start + length - 1);
            if points.last().is_none_or(|last| last.tick < tick) {
                points.push(Point {
                    tick,
                    value: value(up),
                    bend,
                    hold,
                });
            }
        }
        start += length;
    }
    // The last one is cut where the range ends.
    let last = range.end - 1;
    if points.last().is_some_and(|point| point.tick > last) {
        let whole = points.clone();
        points.retain(|point| point.tick < last);
        let end = value_at(&whole, scale, 0.0, last);
        let next = whole.get(points.len());
        if let (Some(from), Some(to)) = (points.last_mut(), next) {
            from.bend *= (last - from.tick) as f32 / (to.tick - from.tick) as f32;
        }
        points.push(Point::new(last, end));
    }
    points
}

/// A part of a line, or all of it, to put somewhere else.
#[derive(Clone, Debug)]
pub struct Copied {
    /// Times are from the start of the part.
    points: Vec<Point>,
    /// `None` for a whole line.
    length: Option<i64>,
    scale: Scale,
}

impl Copied {
    /// `None` if there is nothing in it.
    pub fn new(points: &[Point], scale: Scale, range: Option<&Range<i64>>) -> Option<Self> {
        let (points, length) = match range {
            None => (points.to_vec(), None),
            Some(range) => {
                let held = points[inside(points, range)].iter().map(|point| Point {
                    tick: point.tick - range.start,
                    ..*point
                });
                (held.collect(), Some(range.end - range.start))
            }
        };
        (!points.is_empty()).then_some(Self {
            points,
            length,
            scale,
        })
    }

    /// What a line is after this is pasted on it. A whole line takes its place, and a part of
    /// one goes at `tick`. On another control it goes as high as it was, not to the same number.
    pub fn pasted(&self, points: &[Point], scale: Scale, rest: f32, tick: i64) -> Vec<Point> {
        let start = self.length.map_or(0, |_| tick);
        let new = self.points.iter().map(|point| Point {
            tick: point.tick + start,
            value: if scale == self.scale {
                point.value
            } else {
                scale.value(self.scale.along(point.value))
            },
            ..*point
        });
        let new: Vec<_> = new.filter(|point| point.tick <= Song::LONGEST).collect();
        match self.length {
            None => new,
            Some(length) => filled(points, scale, rest, &(start..start + length), &new),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use fq_engine::device::Curve;
    use fq_model::{
        ControlId,
        automation::{Owner, PAN, VOLUME},
    };

    use super::*;

    const DB: Scale = Scale::Number {
        min: -60.0,
        max: 6.0,
        curve: Curve::Linear,
    };
    const HERTZ: Scale = Scale::Number {
        min: 20.0,
        max: 20_000.0,
        curve: Curve::Exponential,
    };
    const SWITCH: Scale = Scale::Places(1);
    const END: i64 = 1_000;

    fn line() -> Vec<Point> {
        vec![
            Point::new(100, -40.0).bent(0.5),
            Point::new(300, 0.0),
            Point::new(500, -20.0).held(),
            Point::new(700, -10.0).bent(-0.3),
            Point::new(900, 6.0),
        ]
    }

    fn times(points: &[Point]) -> Vec<i64> {
        points.iter().map(|point| point.tick).collect()
    }

    fn near(points: &[Point], other: &[Point], scale: Scale, ticks: Range<i64>) {
        for tick in ticks {
            let [a, b] = [points, other].map(|p| value_at(p, scale, -12.0, tick));
            assert!((a - b).abs() < 0.01, "{tick}: {a} is not {b}");
        }
    }

    #[test]
    fn a_change_covers_only_what_differs() {
        let track = Song::default().tracks().next().unwrap().0;
        let target = Target::new(Owner::Track(track), VOLUME);
        assert_eq!(change(target, &line(), line()), None);
        let new = added(&line(), 600, 3.0);
        let expected = Command::SetPoints(target, 600..601, vec![Point::new(600, 3.0)]);
        assert_eq!(change(target, &line(), new), Some(expected));
        let moved = moved(&line(), &(300..301), DB, 50, 0.0);
        let expected = Command::SetPoints(target, 300..351, vec![Point::new(350, 0.0)]);
        assert_eq!(change(target, &line(), moved), Some(expected));
        let all = Command::SetPoints(target, 100..901, vec![]);
        assert_eq!(change(target, &line(), vec![]), Some(all));
    }

    #[test]
    fn points_are_added_changed_and_removed() {
        assert_eq!(
            times(&added(&line(), 50, 1.0)),
            [50, 100, 300, 500, 700, 900]
        );
        let same = added(&line(), 500, 1.0);
        assert_eq!(same[2], Point::new(500, 1.0).held());
        assert_eq!(times(&removed(&line(), &(300..701))), [100, 900]);
        assert_eq!(times(&removed(&line(), &(301..500))), times(&line()));
    }

    #[test]
    fn points_move_together_and_stop_at_the_edges() {
        let after = moved(&line(), &(300..501), DB, 60, 0.0);
        assert_eq!(times(&after), [100, 360, 560, 700, 900]);
        // Past another one, which goes.
        let after = moved(&line(), &(300..501), DB, 250, 0.0);
        assert_eq!(times(&after), [100, 550, 750, 900]);
        assert_eq!(
            times(&moved(&line(), &(300..501), DB, -999, 0.0)),
            [0, 200, 700, 900]
        );
        let after = moved(&line(), &(300..501), DB, 0, 1.0);
        assert!((after[1].value - 6.0).abs() < 1e-4 && (after[2].value + 14.0).abs() < 1e-4);
        assert!(after[2].hold);
        let last = moved(&line(), &(900..901), DB, i64::MAX / 4, 0.0);
        assert_eq!(last[4].tick, Song::LONGEST);
        assert_eq!(moved(&line(), &(0..50), DB, 10, 0.1), line());
    }

    #[test]
    fn a_range_stretches_over_another() {
        let after = stretched(&line(), &(100..500), &(100..300));
        assert_eq!(times(&after), [100, 200, 500, 700, 900]);
        let after = stretched(&line(), &(100..500), &(100..900));
        assert_eq!(times(&after), [100, 500, 900]);
        // Nothing is ever at the same time twice.
        let after = stretched(&line(), &(100..901), &(100..102));
        assert!(after.windows(2).all(|pair| pair[0].tick < pair[1].tick));
    }

    #[test]
    fn lines_bend_and_wait() {
        let after = bent(&line(), 500, 7.0);
        assert_eq!((after[2].bend, after[2].hold), (1.0, false));
        let after = held(&line(), &(300..501));
        assert!(after[1].hold && after[2].hold);
        assert!(!held(&after, &(300..501))[1].hold);
    }

    #[test]
    fn filling_a_part_leaves_the_rest_exactly_as_it_was() {
        let new = [Point::new(400, 6.0), Point::new(590, -60.0)];
        for range in [350..600, 400..600, 300..700, 40..950, 400..591] {
            let after = filled(&line(), DB, -12.0, &range, &new);
            assert!(after.windows(2).all(|pair| pair[0].tick < pair[1].tick));
            near(&line(), &after, DB, 0..range.start);
            near(&line(), &after, DB, range.end..END);
            near(&new, &after, DB, 400..591);
        }
        // Without a line, the rest stays at the value that the control has.
        let after = filled(&[], DB, -12.0, &(400..600), &new);
        near(&[], &after, DB, 0..400);
        near(&[], &after, DB, 600..END);
        // From the very start of the song.
        let after = filled(&[], DB, -12.0, &(0..600), &new);
        assert_eq!(times(&after), [400, 590, 600]);
    }

    #[test]
    fn each_shape_looks_as_it_says() {
        let bar = bar_start(1);
        let range = bar..3 * bar;
        let up = |points: &[Point], share: f64| {
            let tick = range.start + (bar as f64 * share) as i64;
            HERTZ.along(value_at(points, HERTZ, 0.0, tick))
        };
        let make = |kind| shape(kind, Cycle::Bar, &range, HERTZ, (0.2, 0.8));
        let sine = make(Shape::Sine);
        for step in 0..200 {
            let share = f64::from(step) / 100.0;
            let expected = 0.5 + 0.3 * (share * TAU).sin();
            let error = (up(&sine, share) - expected).abs();
            // Within 1% of its height.
            assert!(error < 0.01 * 0.6, "{share}: {error}");
        }
        let triangle = make(Shape::Triangle);
        let (saw, square) = (make(Shape::Saw), make(Shape::Square));
        for (at, [a, b, c]) in [
            (0.0, [0.2, 0.8, 0.8]),
            (0.25, [0.5, 0.65, 0.8]),
            (0.5, [0.8, 0.5, 0.2]),
            (0.999, [0.2, 0.2, 0.2]),
            (1.25, [0.5, 0.65, 0.8]),
        ] {
            assert!((up(&triangle, at) - a).abs() < 0.01, "{at}");
            assert!((up(&saw, at) - b).abs() < 0.01, "{at}");
            assert!((up(&square, at) - c).abs() < 0.01, "{at}");
        }
        let ramp = make(Shape::Ramp);
        assert_eq!(times(&ramp), [range.start, range.end - 1]);
        for kind in Shape::ALL {
            for cycle in Cycle::ALL {
                // Not a whole number of cycles.
                let range = 5..3 * bar / 2 + 7;
                for scale in [HERTZ, SWITCH] {
                    let points = shape(kind, cycle, &range, scale, (0.0, 1.0));
                    assert!(points.windows(2).all(|pair| pair[0].tick < pair[1].tick));
                    assert!(points.iter().all(|point| range.contains(&point.tick)));
                    assert!(Line::new(points).is_some_and(|line| line.moves()));
                }
            }
        }
    }

    #[test]
    fn a_copied_line_goes_as_high_on_another_control() {
        let whole = Copied::new(&line(), DB, None).unwrap();
        assert_eq!(whole.pasted(&[], DB, 0.0, 777), line());
        let other = whole.pasted(&[Point::new(5, 50.0)], HERTZ, 440.0, 0);
        assert_eq!(times(&other), times(&line()));
        for (a, b) in line().iter().zip(&other) {
            assert!((DB.along(a.value) - HERTZ.along(b.value)).abs() < 1e-4);
            assert_eq!((a.bend, a.hold), (b.bend, b.hold));
        }
        let part = Copied::new(&line(), DB, Some(&(300..600))).unwrap();
        let after = part.pasted(&line(), DB, 0.0, 700);
        near(&line(), &after, DB, 0..700);
        assert_eq!(after[3], Point::new(700, 0.0));
        assert_eq!(after[4], Point::new(900, -20.0).held());
        assert!(Copied::new(&line(), DB, Some(&(301..500))).is_none());
        // A switch is on or off.
        let values = whole.pasted(&[], SWITCH, 0.0, 0);
        assert!(values.iter().all(|point| [0.0, 1.0].contains(&point.value)));
        assert_ne!(PAN, ControlId(0));
    }
}
