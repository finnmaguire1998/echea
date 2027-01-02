//! The lane below the grid that shows what a pedal or a wheel does, and dragging in it. This
//! gets places along the lane, and knows nothing about the grid or the song.
//!
//! Here, every value is counted from where its control rests, so that 0 is always at rest. For
//! all but the swell, that is as the song has it. See [`from_rest`] and [`in_song`].

use std::collections::BTreeMap;
use std::ops::Range;

use fq_gfx::{Rect, Scene};
use fq_model::{MIDI_MAX, MoveKind};
use fq_ui::look::Theme;

/// The gap between the area's edges and the furthest that a line goes.
const GAP: f32 = 6.0;
const LINE: f32 = 1.5;
/// The height of a press of the pedal, and its corners.
const BAR: f32 = 16.0;
const CORNER: f32 = 2.5;
/// This close to the middle, in points, a bend is at the centre.
const CENTRE: f32 = 3.0;
/// The number of times a key moves a wheel on its way from rest to the end.
const KEY_STEPS: f64 = 8.0;

/// What the area below the grid shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lane {
    #[default]
    Loudness,
    Pedal,
    Bend,
    Wheel,
    Pressure,
    Swell,
}

impl Lane {
    /// In the order of the menu.
    pub const ALL: [Self; 6] = [
        Self::Loudness,
        Self::Pedal,
        Self::Bend,
        Self::Wheel,
        Self::Pressure,
        Self::Swell,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Loudness => "Loudness",
            Self::Pedal => "Pedal",
            Self::Bend => "Bend",
            Self::Wheel => "Wheel",
            Self::Pressure => "Pressure",
            Self::Swell => "Swell",
        }
    }

    /// The control that it shows, unless that is how loud the notes are.
    pub fn control(self) -> Option<MoveKind> {
        match self {
            Self::Loudness => None,
            Self::Pedal => Some(MoveKind::Pedal),
            Self::Bend => Some(MoveKind::Bend),
            Self::Wheel => Some(MoveKind::Wheel),
            Self::Pressure => Some(MoveKind::Pressure),
            Self::Swell => Some(MoveKind::Swell),
        }
    }

    /// Whether a drum track has it. Drums ring by themselves, and take no notice of the others.
    pub fn is_for_drums(self) -> bool {
        matches!(self, Self::Loudness | Self::Swell)
    }
}

/// A value of the song as this file counts it.
pub fn from_rest(kind: MoveKind, value: i16) -> i16 {
    value - kind.rest()
}

/// The other way round.
pub fn in_song(kind: MoveKind, value: i16) -> i16 {
    value + kind.rest()
}

/// Where a control goes to each new value, in order. It is at rest before the first.
pub type Points = Vec<(i64, i16)>;

/// These points in place of everything from the start of a part up to its end. What comes after
/// stays as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub range: Range<i64>,
    pub points: Points,
}

impl Change {
    /// What a control does after this.
    pub fn applied(&self, old: &[(i64, i16)]) -> Points {
        let mut points: Points = Vec::with_capacity(old.len() + self.points.len() + 1);
        let from = old.partition_point(|(at, _)| *at < self.range.start);
        let to = old.partition_point(|(at, _)| *at <= self.range.end);
        points.extend(&old[..from]);
        points.extend(&self.points);
        points.push((self.range.end, value_at(old, self.range.end)));
        points.extend(&old[to..]);
        points
    }
}

/// The value at a place.
pub fn value_at(points: &[(i64, i16)], at: i64) -> i16 {
    let next = points.partition_point(|(tick, _)| *tick <= at);
    next.checked_sub(1).map_or(0, |last| points[last].1)
}

/// Each part before `end` where a control is away from rest.
pub fn away(points: &[(i64, i16)], end: i64) -> Vec<Range<i64>> {
    let mut parts = Vec::new();
    let mut start = None;
    for (at, value) in points.iter().copied().filter(|(at, _)| *at < end) {
        match (start, value) {
            (None, value) if value != 0 => start = Some(at),
            (Some(from), 0) => {
                parts.push(from..at);
                start = None;
            }
            _ => {}
        }
    }
    parts.extend(start.map(|from| from..end));
    parts
}

/// Puts a control at rest in the part around `at` where it is away from it, if there is one.
pub fn remove(points: &[(i64, i16)], end: i64, at: i64) -> Option<Change> {
    let mut parts = away(points, end).into_iter();
    let range = parts.find(|part| part.contains(&at))?;
    Some(Change {
        points: vec![(range.start, 0)],
        range,
    })
}

/// A stretch where a control is away from rest, put somewhere else or given another length.
/// `part` must be one of [`away`], and `new` must not reach over its neighbours. A longer one
/// keeps its last value for the rest of it.
pub fn retimed(points: &[(i64, i16)], part: &Range<i64>, new: Range<i64>) -> Change {
    let range = part.start.min(new.start)..part.end.max(new.end);
    let mut moved = Vec::new();
    if range.start < new.start {
        moved.push((range.start, 0));
    }
    moved.push((new.start, value_at(points, part.start)));
    let inside = points
        .iter()
        .filter(|(at, _)| part.start < *at && *at < part.end);
    let later = inside.map(|(at, value)| (at - part.start + new.start, *value));
    moved.extend(later.filter(|(at, _)| *at < new.end));
    if new.end < range.end {
        moved.push((new.end, 0));
    }
    Change {
        range,
        points: moved,
    }
}

/// The smallest step of a key for a wheel's value.
pub fn fine_step(kind: MoveKind) -> i16 {
    match kind {
        MoveKind::Bend => 64,
        // Just under one percent.
        MoveKind::Swell => MIDI_MAX.into(),
        MoveKind::Pedal | MoveKind::Wheel | MoveKind::Pressure => 1,
    }
}

/// A stretch of a wheel with each value further up or down by a small step, or a large one.
/// None comes to rest, which would take it away.
pub fn revalued(
    points: &[(i64, i16)],
    part: &Range<i64>,
    kind: MoveKind,
    up: bool,
    fine: bool,
) -> Change {
    let (least, most) = match kind {
        MoveKind::Swell => (-(furthest(kind, false) as i16), -fine_step(kind)),
        MoveKind::Bend => (-(furthest(kind, false) as i16), furthest(kind, true) as i16),
        _ => (1, furthest(kind, true) as i16),
    };
    let step = |value: i16| {
        let small = fine_step(kind);
        let new = if fine {
            value.saturating_add(if up { small } else { -small })
        } else {
            moved(kind, value, up)
        };
        // Only a bend can go past rest to the other side.
        let new = match new {
            0 if up => small,
            0 if kind == MoveKind::Bend => -small,
            new => new,
        };
        new.clamp(least, most)
    };
    let mut new = vec![(part.start, value_at(points, part.start))];
    let inside = |(at, _): &&(i64, i16)| part.start < *at && *at < part.end;
    new.extend(points.iter().filter(inside));
    for (_, value) in &mut new {
        *value = step(*value);
    }
    Change {
        range: part.clone(),
        points: new,
    }
}

/// How far a value can be above rest, for a wheel that goes this way.
fn furthest(kind: MoveKind, up: bool) -> f64 {
    match kind {
        MoveKind::Pedal => 1.0,
        // One less fits above the centre, which nobody can tell.
        MoveKind::Bend if up => 8191.0,
        MoveKind::Bend => 8192.0,
        MoveKind::Wheel | MoveKind::Pressure => MIDI_MAX.into(),
        // Only down.
        MoveKind::Swell => MoveKind::FULL_SWELL.into(),
    }
}

/// How far it goes below rest and above it, as shares of [`furthest`].
fn shares(kind: MoveKind) -> [f64; 2] {
    match kind {
        MoveKind::Pedal | MoveKind::Wheel | MoveKind::Pressure => [0.0, 1.0],
        MoveKind::Bend => [-1.0, 1.0],
        MoveKind::Swell => [-1.0, 0.0],
    }
}

/// Where a wheel at rest is drawn, and how far it goes from there.
fn rest(area: Rect, kind: MoveKind) -> (f32, f32) {
    match kind {
        MoveKind::Bend => (area.y + area.h / 2.0, area.h / 2.0 - GAP),
        MoveKind::Swell => (area.y + GAP, area.h - GAP),
        _ => (area.y + area.h, area.h - GAP),
    }
}

fn height(area: Rect, kind: MoveKind, value: i16) -> f32 {
    let (rest, most) = rest(area, kind);
    rest - (f64::from(value) / furthest(kind, value > 0)) as f32 * most
}

/// The value of a wheel at this height.
pub fn value(area: Rect, kind: MoveKind, y: f32) -> i16 {
    let (rest, most) = rest(area, kind);
    let up = rest - y;
    if kind == MoveKind::Bend && up.abs() <= CENTRE {
        return 0;
    }
    let [least, greatest] = shares(kind);
    let share = f64::from(up / most).clamp(least, greatest);
    (share * furthest(kind, up > 0.0)).round() as i16
}

/// One press of a key further up or down.
pub fn moved(kind: MoveKind, value: i16, up: bool) -> i16 {
    let value = f64::from(value);
    let step = match kind {
        MoveKind::Bend => 8192.0,
        _ => furthest(kind, true),
    } / KEY_STEPS;
    // From the very top, it goes back the way it came.
    let value = if kind == MoveKind::Bend && value >= 8191.0 {
        8192.0
    } else {
        value
    };
    let new = value + if up { step } else { -step };
    let [least, most] = shares(kind);
    let least = least * furthest(kind, false);
    new.round().clamp(least, most * furthest(kind, true)) as i16
}

/// What to say about a value. A bend goes this many semitones either way.
pub fn text(kind: MoveKind, value: i16, semitones: f32) -> String {
    let share = f64::from(value) / furthest(kind, value > 0);
    match kind {
        MoveKind::Pedal => format!("Pedal: {}", if value == 0 { "up" } else { "down" }),
        MoveKind::Bend if value == 0 => "Bend: centre".into(),
        MoveKind::Bend => {
            let way = if value > 0 { "up" } else { "down" };
            let far = (share.abs() * f64::from(semitones) * 10.0).round() / 10.0;
            let unit = if far == 1.0 { "semitone" } else { "semitones" };
            format!("Bend: {way} {far} {unit}")
        }
        MoveKind::Wheel => format!("Wheel: {:.0}%", share * 100.0),
        MoveKind::Pressure => format!("Pressure: {:.0}%", share * 100.0),
        MoveKind::Swell => format!("Swell: {:.0}%", 100.0 + share * 100.0),
    }
}

/// Which part of a press of the pedal is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Start,
    Middle,
    End,
}

/// The press that a pointer would hold here, and by which part. `reach` is how far inside it
/// each end can be held, and `beside` how far outside.
pub fn held(
    presses: &[Range<i64>],
    at: f64,
    reach: f64,
    beside: f64,
) -> Option<(Range<i64>, Part)> {
    let inside = |press: &&Range<i64>| (press.start as f64..press.end as f64).contains(&at);
    if let Some(press) = presses.iter().find(inside) {
        let reach = reach.min((press.end - press.start) as f64 / 3.0);
        let part = if press.end as f64 - at <= reach {
            Part::End
        } else if at - press.start as f64 <= reach {
            Part::Start
        } else {
            Part::Middle
        };
        return Some((press.clone(), part));
    }
    let near = presses.iter().map(|press| {
        if at < press.start as f64 {
            (press.start as f64 - at, press, Part::Start)
        } else {
            (at - press.end as f64, press, Part::End)
        }
    });
    let near = near.filter(|(away, ..)| *away <= beside);
    let near = near.min_by(|(a, ..), (b, ..)| a.total_cmp(b));
    near.map(|(_, press, part)| (press.clone(), part))
}

/// A press of the pedal that is being added, moved or changed.
#[derive(Clone, Debug)]
pub struct Press {
    /// The other presses.
    others: Vec<Range<i64>>,
    /// The one that is held, and by which part. `None` for a new one.
    old: Option<(Range<i64>, Part)>,
    /// Where the button went down.
    from: f64,
    /// What it would be if the button were released now.
    now: Option<Range<i64>>,
    /// Where the lane ends.
    end: i64,
}

impl Press {
    pub fn new(
        mut presses: Vec<Range<i64>>,
        old: Option<(Range<i64>, Part)>,
        from: f64,
        end: i64,
    ) -> Self {
        presses.retain(|press| old.as_ref().is_none_or(|(old, _)| press != old));
        Self {
            others: presses,
            now: old.as_ref().map(|(old, _)| old.clone()),
            old,
            from,
            end,
        }
    }

    /// The part of a press that is held, unless this adds one.
    pub fn part(&self) -> Option<Part> {
        self.old.as_ref().map(|(_, part)| *part)
    }

    /// The pointer is here. Its ends keep to lines this far apart, which is 1 for any place.
    pub fn move_to(&mut self, at: f64, unit: i64) {
        let at = at.clamp(0.0, self.end as f64);
        let before = |at: f64| (at / unit as f64).floor() as i64 * unit;
        let nearest = |at: f64| before(at + unit as f64 / 2.0);
        let end = self.end;
        let now = match &self.old {
            None => {
                // The steps under both ends of the drag belong to it.
                let (from, to) = (at.min(self.from), at.max(self.from));
                let start = before(from).clamp(0, end - 1);
                let last = before(to) + if unit > 1 { unit } else { 0 };
                start..last.clamp(start + 1, end)
            }
            Some((old, part)) => {
                let by = at - self.from;
                let least = unit.min(old.end - old.start);
                match part {
                    Part::Start => {
                        let start = nearest(old.start as f64 + by);
                        start.clamp(0, old.end - least)..old.end
                    }
                    Part::End => {
                        let to = nearest(old.end as f64 + by);
                        old.start..to.clamp(old.start + least, end)
                    }
                    Part::Middle => {
                        let length = old.end - old.start;
                        let start = nearest(old.start as f64 + by).clamp(0, end - length);
                        start..start + length
                    }
                }
            }
        };
        self.now = Some(now);
    }

    pub fn change(&self) -> Option<Change> {
        let now = self.now.clone()?;
        let old = self.old.as_ref().map(|(old, _)| old.clone());
        if old.as_ref() == Some(&now) {
            return None;
        }
        let whole = old.unwrap_or(now.clone());
        let range = whole.start.min(now.start)..whole.end.max(now.end);
        let mut presses = self.others.clone();
        presses.push(now);
        let presses = joined(presses);
        let is_down = presses.iter().any(|press| press.contains(&range.start));
        let mut points = vec![(range.start, is_down.into())];
        let edges = presses.iter().flat_map(|p| [(p.start, 1), (p.end, 0)]);
        points.extend(edges.filter(|(at, _)| range.start < *at && *at < range.end));
        Some(Change { range, points })
    }
}

/// Makes one of parts that meet, in order.
pub fn joined(mut presses: Vec<Range<i64>>) -> Vec<Range<i64>> {
    presses.sort_by_key(|press| press.start);
    let mut joined: Vec<Range<i64>> = Vec::new();
    for press in presses {
        match joined.last_mut() {
            Some(last) if press.start <= last.end => last.end = last.end.max(press.end),
            _ => joined.push(press),
        }
    }
    joined
}

/// A line that is being drawn for a wheel. It is a value for every so many ticks.
#[derive(Clone, Debug)]
pub struct Line {
    /// How many ticks each value lasts at most.
    step: i64,
    /// Counted in steps from the start of the lane.
    values: BTreeMap<i64, i16>,
    /// The part that the pointer has passed.
    range: Range<i64>,
    /// Where it was last.
    last: (f64, i16),
    end: i64,
}

impl Line {
    pub fn new(at: f64, value: i16, step: i64, end: i64) -> Self {
        let at = at.clamp(0.0, end as f64);
        Self {
            step: step.max(1),
            values: BTreeMap::new(),
            range: at as i64..at as i64,
            last: (at, value),
            end,
        }
    }

    /// The pointer went straight to here.
    pub fn move_to(&mut self, at: f64, value: i16) {
        let at = at.clamp(0.0, self.end as f64);
        let (old_at, old) = std::mem::replace(&mut self.last, (at, value));
        let passed = at.min(old_at) as i64..at.max(old_at) as i64;
        if passed.is_empty() {
            return;
        }
        let line = |tick: i64| {
            let along = ((tick as f64 - old_at) / (at - old_at)).clamp(0.0, 1.0);
            let value = f64::from(old) + (f64::from(value) - f64::from(old)) * along;
            value.round() as i16
        };
        let is_first = passed.start < self.range.start || self.values.is_empty();
        if is_first {
            let first = passed.start.div_euclid(self.step);
            self.values.insert(first, line(passed.start));
        }
        // The last move may have stopped just before the first of these.
        for step in (passed.start + self.step - 1).div_euclid(self.step).. {
            let tick = step * self.step;
            if tick >= passed.end {
                break;
            }
            self.values.insert(step, line(tick));
        }
        self.range = self.range.start.min(passed.start)..self.range.end.max(passed.end);
    }

    /// The value under the pointer.
    pub fn value(&self) -> i16 {
        self.last.1
    }

    pub fn change(&self) -> Option<Change> {
        let place = |step: i64| (step * self.step).max(self.range.start);
        let points = self
            .values
            .iter()
            .map(|(step, value)| (place(*step), *value));
        let change = Change {
            range: self.range.clone(),
            points: points.collect(),
        };
        (!change.range.is_empty()).then_some(change)
    }
}

/// What is being dragged in the lane. The song has not changed yet.
#[derive(Clone, Debug)]
pub enum Drag {
    Press(Press),
    Line(Line),
}

impl Drag {
    /// What to do to the song if the button were released now, if anything.
    pub fn change(&self) -> Option<Change> {
        match self {
            Self::Press(press) => press.change(),
            Self::Line(line) => line.change(),
        }
    }
}

/// Draws what a control does, for a track with this place in the palette. `points` say where in
/// the window it goes to each new value, in order. The first can be left of the area, and it all
/// ends at `end`.
pub fn paint(
    area: Rect,
    kind: MoveKind,
    points: impl IntoIterator<Item = (f32, i16)>,
    end: f32,
    place: u8,
    theme: Theme,
    scene: &mut Scene,
) {
    let end = end.min(area.x + area.w);
    if end <= area.x {
        return;
    }
    let line = theme.track_note(place, MIDI_MAX);
    if kind == MoveKind::Pedal {
        let y = area.y + (area.h - BAR) / 2.0;
        for (start, end) in bars(area, points, end) {
            let radius = CORNER.min((end - start) / 2.0);
            scene.fill(Rect::new(start, y, end - start, BAR), radius, line);
        }
        return;
    }
    // What the swell lets through is below its line, though it rests at the top.
    let rest = match kind {
        MoveKind::Swell => area.y + area.h,
        _ => rest(area, kind).0,
    };
    let faint = theme.faint_track_note(place);
    for run in runs(area, points, end) {
        let (top, bottom) = (height(area, kind, run.high), height(area, kind, run.low));
        let (highest, lowest) = (top.min(rest), bottom.max(rest));
        if lowest > highest {
            let fill = Rect::new(run.start, highest, run.end - run.start, lowest - highest);
            scene.fill(fill, 0.0, faint);
        }
        // The whole of it stays in the area, even at rest.
        let top = (top - LINE / 2.0).min(area.y + area.h - LINE);
        let bottom = (bottom + LINE / 2.0).min(area.y + area.h);
        scene.fill(
            Rect::new(run.start, top, run.end - run.start, bottom - top),
            0.0,
            line,
        );
    }
}

/// Where the pedal is down. Those less than a point apart are drawn as one.
fn bars(area: Rect, points: impl IntoIterator<Item = (f32, i16)>, end: f32) -> Vec<(f32, f32)> {
    let mut bars: Vec<(f32, f32)> = Vec::new();
    let mut down = None;
    let mut add = |from: f32, to: f32| {
        let (from, to) = (from.max(area.x), to.min(end));
        if to <= area.x || from >= end {
            return;
        }
        match bars.last_mut() {
            Some((_, last)) if from - *last < 1.0 => *last = to.max(*last),
            _ => bars.push((from, to.max(from + 1.0).min(end))),
        }
    };
    for (x, value) in points {
        match (down, value) {
            (None, value) if value != 0 => down = Some(x),
            (Some(from), 0) => {
                add(from, x);
                down = None;
            }
            _ => {}
        }
    }
    if let Some(from) = down {
        add(from, end);
    }
    bars
}

/// A part of a line that looks the same all along.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    start: f32,
    end: f32,
    low: i16,
    high: i16,
}

/// A line in parts of one point or more, however many times it changes.
fn runs(area: Rect, points: impl IntoIterator<Item = (f32, i16)>, end: f32) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    let mut add = |run: Run| match runs.last_mut() {
        Some(last) if (last.low, last.high) == (run.low, run.high) => last.end = run.end,
        _ if run.end > run.start => runs.push(run),
        _ => {}
    };
    // The point across that is being filled, with the values in it so far.
    let mut column = 0.0;
    let (mut now, mut low, mut high) = (0, 0, 0);
    for (x, value) in points {
        if x >= end {
            break;
        }
        let new = (x - area.x).max(0.0).floor();
        if new > column {
            let [a, b, c] = [column, column + 1.0, new].map(|column| area.x + column);
            add(Run {
                start: a,
                end: b,
                low,
                high,
            });
            add(Run {
                start: b,
                end: c,
                low: now,
                high: now,
            });
            (column, low, high) = (new, now, now);
        }
        if x <= area.x {
            // Nothing before it can be seen.
            (low, high) = (value, value);
        }
        (now, low, high) = (value, low.min(value), high.max(value));
    }
    let start = area.x + column;
    let next = (start + 1.0).min(end);
    add(Run {
        start,
        end: next,
        low,
        high,
    });
    add(Run {
        start: next,
        end,
        low: now,
        high: now,
    });
    runs
}

#[cfg(test)]
// A list of one press looks like a mistake for a list of numbers.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use fq_gfx::Primitive;

    use super::*;

    const AREA: Rect = Rect {
        x: 10.0,
        y: 100.0,
        w: 200.0,
        h: 72.0,
    };
    const END: i64 = 1_000;
    /// Down from 100 to 200, 300 to 400, and 900 to the end.
    const PEDAL: [(i64, i16); 5] = [(100, 1), (200, 0), (300, 1), (400, 0), (900, 1)];

    fn press(from: f64) -> Press {
        let presses = away(&PEDAL, END);
        let held = held(&presses, from, 20.0, 5.0);
        Press::new(presses, held, from, END)
    }

    /// Where the pedal is down after a drag from one place to another.
    fn dragged(from: f64, to: f64, unit: i64) -> Vec<Range<i64>> {
        let mut press = press(from);
        press.move_to(to, unit);
        let change = press.change();
        let points = change.map_or(PEDAL.to_vec(), |change| change.applied(&PEDAL));
        away(&points, END)
    }

    /// The value at each place, with rest before the first.
    fn values(points: &[(i64, i16)]) -> Vec<i16> {
        (0..=END).map(|at| value_at(points, at)).collect()
    }

    #[test]
    fn the_pedal_is_down_from_each_press_to_the_next_release() {
        assert_eq!(away(&PEDAL, END), [100..200, 300..400, 900..1_000]);
        assert_eq!(away(&PEDAL, 350), [100..200, 300..350]);
        assert_eq!(away(&[], END), []);
        // A wheel is away from rest until it is back, however it moves.
        assert_eq!(away(&[(5, -3), (8, 70), (9, 0)], END), [5..9]);
    }

    #[test]
    fn each_part_of_a_press_can_be_held() {
        let presses = away(&PEDAL, END);
        let part = |at| held(&presses, at, 20.0, 5.0).map(|(press, part)| (press.start, part));
        for (at, expected) in [
            (94.0, None),
            (96.0, Some((100, Part::Start))),
            (119.0, Some((100, Part::Start))),
            (150.0, Some((100, Part::Middle))),
            (181.0, Some((100, Part::End))),
            (204.0, Some((100, Part::End))),
            (250.0, None),
        ] {
            assert_eq!(part(at), expected, "{at}");
        }
        // A short one still has a middle.
        let short = [(100..130)];
        let middle = held(&short, 115.0, 20.0, 5.0);
        assert_eq!(middle, Some((100..130, Part::Middle)));
    }

    #[test]
    fn a_drag_on_empty_space_adds_a_press() {
        for (from, to) in [(520.0, 610.0), (610.0, 520.0)] {
            let expected = [100..200, 300..400, 500..650, 900..1_000];
            assert_eq!(dragged(from, to, 50), expected);
            assert_eq!(dragged(from, to, 1)[2], 520..610);
        }
        // It becomes one with those that it meets.
        assert_eq!(dragged(220.0, 280.0, 100), [100..400, 900..1_000]);
        assert_eq!(dragged(500.0, 5_000.0, 1)[2..], [500..1_000]);
        assert_eq!(dragged(500.0, -50.0, 1), [0..500, 900..1_000]);
    }

    #[test]
    fn a_drag_of_an_end_moves_that_end() {
        assert_eq!(dragged(195.0, 235.0, 50)[0], 100..250);
        assert_eq!(dragged(195.0, 235.0, 1)[0], 100..240);
        assert_eq!(dragged(105.0, 160.0, 50)[0], 150..200);
        // It stops before the other end, and at the ends of the lane.
        assert_eq!(dragged(195.0, 0.0, 50)[0], 100..150);
        assert_eq!(dragged(105.0, 900.0, 50)[0], 150..200);
        assert_eq!(dragged(105.0, -900.0, 50)[0], 0..200);
        assert_eq!(dragged(395.0, 900.0, 1), [100..200, 300..1_000]);
        // Shorter than a step, it keeps its length at least.
        assert_eq!(dragged(195.0, 0.0, 400)[0], 100..200);
    }

    #[test]
    fn a_drag_of_the_middle_moves_the_press() {
        assert_eq!(dragged(150.0, 640.0, 1)[1], 590..690);
        assert_eq!(dragged(150.0, 640.0, 50)[1], 600..700);
        assert_eq!(dragged(150.0, -640.0, 50)[0], 0..100);
        assert_eq!(dragged(150.0, 5_000.0, 50), [300..400, 900..1_000]);
        // On its way over another, and back.
        let mut held = press(150.0);
        held.move_to(330.0, 1);
        let over = held.change().unwrap().applied(&PEDAL);
        assert_eq!(away(&over, END), [280..400, 900..1_000]);
        held.move_to(150.0, 1);
        assert_eq!(held.change(), None);
    }

    #[test]
    fn a_press_or_a_movement_can_be_removed() {
        let removed = |points: &[(i64, i16)], at| {
            let change = remove(points, END, at)?;
            Some(away(&change.applied(points), END))
        };
        assert_eq!(removed(&PEDAL, 150), Some(vec![300..400, 900..1_000]));
        assert_eq!(removed(&PEDAL, 950), Some(vec![100..200, 300..400]));
        assert_eq!(removed(&PEDAL, 250), None);
        let bend = [(10, 5), (20, -7), (30, 0), (40, 1), (50, 0)];
        assert_eq!(removed(&bend, 25), Some(vec![40..50]));
    }

    #[test]
    fn a_stretch_can_be_put_somewhere_else() {
        let after = |new| {
            let points = retimed(&PEDAL, &(300..400), new).applied(&PEDAL);
            away(&points, END)
        };
        for new in [250..350, 320..420, 200..300, 300..350, 300..700, 500..600] {
            let mut expected = vec![100..200, new.clone(), 900..1_000];
            if new.start == 200 {
                // It becomes one with what it touches.
                expected = vec![100..300, 900..1_000];
            }
            assert_eq!(after(new.clone()), expected, "{new:?}");
        }
        let bend = [(10, 5), (20, -7), (30, 0)];
        let moved = retimed(&bend, &(10..30), 40..60).applied(&bend);
        assert_eq!(value_at(&moved, 45), 5);
        assert_eq!(value_at(&moved, 55), -7);
        assert_eq!(value_at(&moved, 20), 0);
        let longer = retimed(&bend, &(10..30), 10..50).applied(&bend);
        assert_eq!(value_at(&longer, 49), -7);
    }

    #[test]
    fn a_stretch_of_a_wheel_can_go_up_and_down_but_not_to_rest() {
        let bend = [(10, 64), (20, -7), (30, 0)];
        let part = 10..30;
        let down = revalued(&bend, &part, MoveKind::Bend, false, true);
        assert_eq!(down.points, [(10, -64), (20, -71)]);
        let wheel = [(10, 1), (30, 0)];
        let down = revalued(&wheel, &part, MoveKind::Wheel, false, true);
        assert_eq!(down.points, [(10, 1)]);
        let up = revalued(&wheel, &part, MoveKind::Wheel, true, false);
        assert_eq!(up.points, [(10, 17)]);
    }

    #[test]
    fn a_fast_drag_draws_a_straight_line() {
        let mut line = Line::new(100.0, 0, 10, END);
        assert_eq!(line.change(), None, "a click draws nothing");
        line.move_to(200.0, 100);
        let change = line.change().unwrap();
        assert_eq!(change.range, 100..200);
        let expected: Vec<_> = (0..10).map(|i| (100 + i * 10, i as i16 * 10)).collect();
        assert_eq!(change.points, expected);
        assert_eq!(line.value(), 100);
        // Back over a part of it, which changes only that part.
        line.move_to(160.0, 0);
        let change = line.change().unwrap();
        assert_eq!(change.range, 100..200);
        assert_eq!(value_at(&change.points, 159), 50);
        assert_eq!(value_at(&change.points, 170), 25);
        // What was there before goes on after it.
        let applied = change.applied(&[(150, 9), (180, 33)]);
        assert_eq!(value_at(&applied, 99), 0);
        assert_eq!(value_at(&applied, 200), 33);
    }

    #[test]
    fn a_line_that_leaves_the_lane_stays_in_it() {
        let mut line = Line::new(950.0, value(AREA, MoveKind::Wheel, 150.0), 10, END);
        line.move_to(4_000.0, value(AREA, MoveKind::Wheel, -500.0));
        let change = line.change().unwrap();
        assert_eq!(change.range, 950..END);
        assert_eq!(line.value(), 127);
        let far = value(AREA, MoveKind::Bend, 9_000.0);
        line.move_to(-4_000.0, far);
        assert_eq!(
            (line.value(), line.change().unwrap().range),
            (-8192, 0..END)
        );
        assert_eq!(value(AREA, MoveKind::Wheel, 9_000.0), 0);
        assert_eq!(value(AREA, MoveKind::Bend, -9_000.0), 8191);
    }

    #[test]
    fn a_bend_is_at_the_centre_near_the_middle() {
        let bend = |y| value(AREA, MoveKind::Bend, y);
        for y in [133.0, 134.0, 136.0, 139.0] {
            assert_eq!(bend(y), 0, "{y}");
        }
        assert!(bend(132.5) > 800 && bend(139.5) < -800);
        for kind in [MoveKind::Bend, MoveKind::Wheel] {
            // Apart from those near enough to the centre to be there.
            let values = kind.values().step_by(1_000);
            for new in values.filter(|new| kind == MoveKind::Wheel || new.abs() > 820) {
                let y = height(AREA, kind, new);
                let back = value(AREA, kind, y);
                assert!((back - new).abs() <= 1, "{kind:?} {new} {back}");
            }
        }
    }

    #[test]
    fn what_a_line_passes_is_all_that_changes() {
        let mut state = 1_u64;
        let mut below = |n: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) % n
        };
        for round in 0..1_000 {
            let mut old = Points::new();
            while old.last().is_none_or(|(at, _)| *at < END) {
                let at = old.last().map_or(0, |(at, _)| *at) + 1 + below(300) as i64;
                old.push((at, below(200) as i16 - 100));
            }
            let step = 1 + below(30) as i64;
            let from = below(1_100) as f64 - 50.0;
            let mut line = Line::new(from, 0, step, END);
            let mut passed = from.clamp(0.0, 1_000.0)..from.clamp(0.0, 1_000.0);
            for _ in 0..=below(6) {
                let to = below(1_100) as f64 - 50.0;
                line.move_to(to, below(200) as i16 - 100);
                let to = to.clamp(0.0, 1_000.0);
                passed = passed.start.min(to)..passed.end.max(to);
            }
            let Some(change) = line.change() else {
                continue;
            };
            let passed = passed.start as i64..passed.end as i64;
            assert_eq!(change.range, passed, "{round}");
            assert_eq!(change.points[0].0, passed.start);
            assert!(change.points.is_sorted_by(|a, b| a.0 < b.0));
            let gaps = change.points.windows(2).map(|pair| pair[1].0 - pair[0].0);
            assert!(gaps.max().unwrap_or(0) <= step);
            let (old, new) = (values(&old), values(&change.applied(&old)));
            for at in (0..=END).filter(|at| !passed.contains(at)) {
                assert_eq!(new[at as usize], old[at as usize], "{round} {at}");
            }
        }
    }

    #[test]
    fn a_key_moves_a_wheel_an_eighth_of_its_way() {
        for (kind, most, least) in [(MoveKind::Bend, 8191, -8192), (MoveKind::Wheel, 127, 0)] {
            let mut value = 0;
            for up in [true; 9] {
                value = moved(kind, value, up);
            }
            assert_eq!(value, most);
            for up in [false; 8] {
                value = moved(kind, value, up);
            }
            assert_eq!(value, 0, "{kind:?}");
            for up in [false; 9] {
                value = moved(kind, value, up);
            }
            assert_eq!(value, least);
        }
        assert_eq!(moved(MoveKind::Bend, 0, true), 1_024);
        assert_eq!(moved(MoveKind::Wheel, 0, true), 16);
    }

    #[test]
    fn values_are_told_as_people_say_them() {
        let bend = |value| text(MoveKind::Bend, value, 2.0);
        assert_eq!(bend(0), "Bend: centre");
        assert_eq!(bend(6_143), "Bend: up 1.5 semitones");
        assert_eq!(bend(-4_096), "Bend: down 1 semitone");
        assert_eq!(bend(8_191), "Bend: up 2 semitones");
        assert_eq!(text(MoveKind::Wheel, 51, 2.0), "Wheel: 40%");
    }

    /// The areas that are drawn.
    fn painted(kind: MoveKind, points: &[(f32, i16)], end: f32) -> Vec<Rect> {
        let mut scene = Scene::default();
        let points = points.iter().copied();
        paint(AREA, kind, points, end, 0, Theme::Charcoal, &mut scene);
        let items = scene.items().map(|(item, _)| match item {
            Primitive::Quad { rect, .. } => *rect,
            other => panic!("{other:?}"),
        });
        items.collect()
    }

    #[test]
    fn a_line_has_steps_and_is_filled_towards_rest() {
        let rects = painted(MoveKind::Bend, &[(50.0, 8_191), (80.0, 0)], 150.0);
        let filled: Vec<_> = rects.iter().filter(|rect| rect.h > 10.0).collect();
        // The line goes up in one point, and is level after that.
        assert_eq!(filled[0], &Rect::new(50.0, 106.0, 1.0, 30.0));
        assert!(filled.contains(&&Rect::new(51.0, 106.0, 29.0, 30.0)));
        // It is also drawn at rest, up to the end.
        let level = |x: f32, w: f32| rects.contains(&Rect::new(x, 135.25, w, 1.5));
        assert!(level(10.0, 40.0) && level(81.0, 69.0), "{rects:?}");
        let wheel = painted(MoveKind::Wheel, &[(50.0, 127)], 900.0);
        assert!(
            wheel.contains(&Rect::new(51.0, 106.0, 159.0, 66.0)),
            "{wheel:?}"
        );
        for rect in rects.iter().chain(&wheel) {
            assert!(rect.x >= AREA.x && rect.x + rect.w <= AREA.x + AREA.w);
            assert!(rect.y >= AREA.y && rect.y + rect.h <= AREA.y + AREA.h);
        }
    }

    #[test]
    fn many_movements_are_drawn_as_one_for_each_point_across() {
        let many = |i: i32| (i as f32 / 100.0, (i % 100) as i16);
        let many: Vec<_> = (0..65_536).map(many).collect();
        for kind in [MoveKind::Bend, MoveKind::Wheel] {
            assert!(painted(kind, &many, 900.0).len() <= 2 * 200 + 4);
        }
        let presses: Vec<_> = many.iter().map(|(x, value)| (*x, value % 2)).collect();
        assert!(painted(MoveKind::Pedal, &presses, 900.0).len() <= 100);
    }

    #[test]
    fn the_pedal_is_a_row_of_bars() {
        let points = [(-20.0, 1), (30.0, 0), (50.0, 1), (70.0, 0), (180.0, 1)];
        let bar = |x, w| Rect::new(x, 128.0, w, 16.0);
        let expected = [bar(10.0, 20.0), bar(50.0, 20.0), bar(180.0, 20.0)];
        assert_eq!(painted(MoveKind::Pedal, &points, 200.0), expected);
    }
}
