//! The line of one note's movement, as a person draws it: points that can be moved, with
//! straight or bent lines between them. This knows nothing about the screen.
//!
//! The song only has points, joined by straight lines. A bent line is written as points along
//! it, which are read back as one bend. So what is drawn is exactly what is heard.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use crate::tidy::tidied;

/// How many straight pieces a bent line is made of.
const PIECES: i64 = 16;

pub type Points = Vec<(i64, i16)>;

/// A point that can be moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Node {
    pub tick: i64,
    pub value: i16,
    /// How far the middle of the line to the next point is from a straight one.
    pub bend: i32,
}

/// The points along a bent line, both ends included. `None` if there is no room in the time
/// between them.
fn curve(from: Node, to: Node) -> Option<Points> {
    let (time, rise) = (
        to.tick - from.tick,
        i32::from(to.value) - i32::from(from.value),
    );
    if from.bend == 0 || time < PIECES {
        return None;
    }
    let point = |i: i64| {
        let u = i as f64 / PIECES as f64;
        let value = f64::from(from.value)
            + f64::from(rise) * u
            + f64::from(from.bend) * 4.0 * u * (1.0 - u);
        (from.tick + time * i / PIECES, value.round() as i16)
    };
    Some((0..=PIECES).map(point).collect())
}

/// The points that can be moved, with the bends between them.
pub fn nodes(points: &[(i64, i16)]) -> Vec<Node> {
    let node = |(tick, value): (i64, i16)| Node {
        tick,
        value,
        bend: 0,
    };
    let mut nodes = Vec::new();
    let mut i = 0;
    while let Some(&point) = points.get(i) {
        let mut from = node(point);
        let end = i + PIECES as usize;
        if let Some(run) = points.get(i..=end) {
            let to = node(run[run.len() - 1]);
            let straight = (i32::from(from.value) + i32::from(to.value)) / 2;
            let bend = i32::from(run[run.len() / 2].1) - straight;
            let found = (bend - 1..=bend + 1).find(|&bend| {
                let bent = Node { bend, ..from };
                curve(bent, to).is_some_and(|curve| curve == run)
            });
            if let Some(bend) = found {
                from.bend = bend;
                nodes.push(from);
                i = end;
                continue;
            }
        }
        nodes.push(from);
        i += 1;
    }
    nodes
}

/// The points to keep in the song.
pub fn points(nodes: &[Node]) -> Points {
    let mut points = Points::new();
    for (i, node) in nodes.iter().enumerate() {
        match nodes.get(i + 1).and_then(|next| curve(*node, *next)) {
            // The last of them is the next node, which adds itself.
            Some(curve) => points.extend(&curve[..curve.len() - 1]),
            None => points.push((node.tick, node.value)),
        }
    }
    points
}

/// The value at a time, along straight lines between points, as it is heard.
pub fn value_at(points: &[(i64, i16)], tick: i64) -> f64 {
    let next = points.partition_point(|(at, _)| *at <= tick);
    let before = next.checked_sub(1).and_then(|last| points.get(last));
    match (before, points.get(next)) {
        (Some(&(from, low)), Some(&(to, high))) => {
            let share = (tick - from) as f64 / (to - from) as f64;
            f64::from(low) + (f64::from(high) - f64::from(low)) * share
        }
        (Some((_, value)), None) | (None, Some((_, value))) => f64::from(*value),
        (None, None) => 0.0,
    }
}

/// Adds a point, and returns its place. One at that time already takes the value. A bent line
/// that it is on stays as it was on both sides.
pub fn add(nodes: &mut Vec<Node>, tick: i64, value: i16) -> usize {
    let after = nodes.partition_point(|node| node.tick < tick);
    if let Some(node) = nodes.get_mut(after).filter(|node| node.tick == tick) {
        node.value = value;
        return after;
    }
    let mut new = Node {
        tick,
        value,
        bend: 0,
    };
    let next = nodes.get(after).copied();
    if let (Some(before), Some(next)) = (after.checked_sub(1), next) {
        let old = nodes[before];
        let share = (tick - old.tick) as f64 / (next.tick - old.tick) as f64;
        // A part of a parabola is one too, which bends by the square of its share.
        let part = |share: f64| (f64::from(old.bend) * share * share).round() as i32;
        nodes[before].bend = part(share);
        new.bend = part(1.0 - share);
    }
    nodes.insert(after, new);
    after
}

/// Moves a point, which never passes the points beside it.
pub fn move_to(
    nodes: &mut [Node],
    i: usize,
    tick: i64,
    value: i16,
    length: i64,
    values: &RangeInclusive<i16>,
) {
    let Some(old) = nodes.get(i).copied() else {
        return;
    };
    let before = i.checked_sub(1).and_then(|i| nodes.get(i));
    let first = before.map_or(0, |node| node.tick + 1);
    // One that is past the end already can stay there.
    let last = nodes
        .get(i + 1)
        .map_or(length.max(old.tick), |node| node.tick - 1);
    nodes[i].tick = tick.clamp(first, last.max(first));
    nodes[i].value = value;
    // A bend beside it must still fit between the ends of what is allowed.
    for i in [i.checked_sub(1), Some(i)].into_iter().flatten() {
        if let Some(node) = nodes.get(i) {
            set_bend(nodes, i, node.bend, values);
        }
    }
}

/// Takes a point away. The line over its place is straight.
pub fn remove(nodes: &mut Vec<Node>, i: usize) {
    if i >= nodes.len() {
        return;
    }
    nodes.remove(i);
    if let Some(before) = i.checked_sub(1).and_then(|i| nodes.get_mut(i)) {
        before.bend = 0;
    }
}

/// Bends the line from a point to the next one, as far as the values allow.
pub fn set_bend(nodes: &mut [Node], i: usize, bend: i32, values: &RangeInclusive<i16>) {
    let (Some(&from), Some(&to)) = (nodes.get(i), nodes.get(i + 1)) else {
        if let Some(node) = nodes.get_mut(i) {
            node.bend = 0;
        }
        return;
    };
    let [low, high] = [*values.start(), *values.end()].map(f64::from);
    let [a, b] = [from.value, to.value].map(f64::from);
    let fits = |bend: i32| {
        (1..PIECES).all(|piece| {
            let u = piece as f64 / PIECES as f64;
            let value = a + (b - a) * u + f64::from(bend) * 4.0 * u * (1.0 - u);
            (low..=high).contains(&value)
        })
    };
    let mut bend = bend;
    while bend != 0 && !fits(bend) {
        bend -= bend.signum();
    }
    nodes[i].bend = bend;
}

/// The points after a free drawing over some time, tidied into a few that stay within `near`
/// of it. What the line did before and after that time stays.
pub fn drawn(old: &[(i64, i16)], drawing: &[(i64, i16)], length: i64, near: f64) -> Points {
    // What is drawn last counts, all the way from where the pointer was before.
    let mut over = BTreeMap::new();
    let mut before = None;
    for &(tick, value) in drawing {
        if let Some(before) = before {
            // Strictly between the two, which are both kept.
            let (low, high) = (tick.min(before), tick.max(before));
            let crossed = over.range(low + 1..high.max(low + 1));
            let gone: Vec<i64> = crossed.map(|(t, _)| *t).collect();
            for t in gone {
                over.remove(&t);
            }
        }
        over.insert(tick, value);
        before = Some(tick);
    }
    let line: Points = over.into_iter().collect();
    let (Some(&(from, _)), Some(&(to, _))) = (line.first(), line.last()) else {
        return old.to_vec();
    };
    let places: Vec<_> = line
        .iter()
        .map(|&(tick, value)| (tick as f64, f64::from(value)))
        .collect();
    let kept = tidied(&places, near, places.len());
    let mut new: Points = old.iter().copied().filter(|(t, _)| *t < from - 1).collect();
    let held = |tick: i64| (tick, value_at(old, tick).round() as i16);
    if from > 0 {
        new.push(held(from - 1));
    }
    new.extend(kept.into_iter().map(|i| line[i]));
    if to < length {
        new.push(held(to + 1));
    }
    new.extend(old.iter().copied().filter(|(t, _)| *t > to + 1));
    // A line that stayed at rest needs no points.
    if new.iter().all(|(_, value)| *value == 0) {
        new.clear();
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: RangeInclusive<i16> = -4_800..=4_800;
    const LENGTH: i64 = 100_000;

    fn node(tick: i64, value: i16, bend: i32) -> Node {
        Node { tick, value, bend }
    }

    #[test]
    fn a_bent_line_is_read_back_as_it_was_written() {
        for bend in [-400, -37, -2, 3, 55, 900] {
            for (a, b) in [(0, 0), (0, 200), (-301, 1_207), (700, -50)] {
                let written = [node(13, a, bend), node(50_000, b, 0)];
                let points = points(&written);
                assert_eq!(points.len(), 17, "{bend} {a} {b}");
                assert_eq!(nodes(&points), written, "{bend} {a} {b}");
            }
        }
        // The middle is as far from straight as the bend says.
        let line = points(&[node(0, 0, -200), node(1_600, 400, 0)]);
        assert_eq!(value_at(&line, 800), 0.0);
    }

    #[test]
    fn straight_points_stay_points() {
        let straight = vec![(0, 0), (10, 100), (20, -100)];
        assert_eq!(points(&nodes(&straight)), straight);
        assert_eq!(nodes(&straight).len(), 3);
    }

    #[test]
    fn a_point_added_on_a_bend_keeps_its_shape() {
        let mut line = vec![node(0, 0, 400), node(16_000, 0, 0)];
        let old = points(&line);
        add(&mut line, 8_000, 400);
        let new = points(&line);
        for tick in (0..=16_000).step_by(250) {
            let off = (value_at(&old, tick) - value_at(&new, tick)).abs();
            assert!(off <= 3.0, "{tick}: {off}");
        }
        assert_eq!((line[0].bend, line[1].bend), (100, 100));
    }

    #[test]
    fn points_move_between_their_neighbours_and_go() {
        let mut line = vec![node(0, 0, 0), node(100, 50, 9), node(200, 0, 0)];
        move_to(&mut line, 1, 999, 300, LENGTH, &ALL);
        assert_eq!((line[1].tick, line[1].value), (199, 300));
        move_to(&mut line, 2, LENGTH + 5, 0, LENGTH, &ALL);
        assert_eq!(line[2].tick, LENGTH);
        remove(&mut line, 1);
        assert_eq!(line, [node(0, 0, 0), node(LENGTH, 0, 0)]);
    }

    #[test]
    fn a_bend_stops_at_the_furthest_value() {
        let mut line = vec![node(0, 90, 0), node(1_000, 90, 0)];
        set_bend(&mut line, 0, 500, &(-100..=100));
        assert_eq!(line[0].bend, 10);
        assert!(points(&line).iter().all(|(_, value)| *value <= 100));
    }

    #[test]
    fn a_free_drawing_is_tidied_to_within_5_cents() {
        let old = vec![(0, 100), (9_000, 100)];
        let wobble = |tick: i64| ((tick as f64 / 300.0).sin() * 80.0).round() as i16;
        let drawing: Points = (2_000..=6_000)
            .step_by(10)
            .map(|t| (t, wobble(t)))
            .collect();
        let new = drawn(&old, &drawing, 10_000, 5.0);
        assert!(new.len() < drawing.len() / 4, "{}", new.len());
        for &(tick, value) in &drawing {
            let off = (value_at(&new, tick) - f64::from(value)).abs();
            assert!(off <= 5.0, "{tick}: {off}");
        }
        // Before and after, it is as it was.
        for tick in [0, 1_000, 1_999, 6_001, 8_000, 10_000] {
            assert_eq!(value_at(&new, tick), 100.0, "{tick}");
        }
        assert!(new.is_sorted_by(|a, b| a.0 < b.0));
    }

    #[test]
    fn drawing_back_over_a_stretch_replaces_it() {
        let forth = (2_000..=6_000).step_by(100).map(|t| (t, 100));
        let back = (4_000..=6_000).rev().step_by(130).map(|t| (t, 500));
        let drawing: Points = forth.chain(back).collect();
        let new = drawn(&[], &drawing, 10_000, 5.0);
        assert!(new.len() <= 8, "{new:?}");
        for (tick, value) in [(3_000, 100.0), (4_500, 500.0), (5_900, 500.0)] {
            assert_eq!(value_at(&new, tick), value, "{new:?}");
        }
    }

    #[test]
    fn a_drawing_at_rest_leaves_nothing() {
        assert_eq!(drawn(&[], &[(10, 0), (50, 0)], 100, 5.0), []);
    }
}
