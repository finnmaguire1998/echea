//! How lines that move controls are written in a file.

use std::collections::BTreeMap;

use fq_model::{
    Command, ControlId, DeviceId, PadId, TrackId,
    automation::{Line, Lines, Owner, Point, Target},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A time in ticks, a value in the real unit of the control, the bend towards the next point
/// from -1 to 1, and whether the value stays until then.
pub type PointData = (i64, f32, f32, bool);

/// Every line of one owner. Each item is the number of a control, and then a point of its line.
/// So each point has a line of text of its own, and a damaged file can still be read.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LinesData(Vec<(u32, i64, f32, f32, bool)>);

impl LinesData {
    pub fn new(lines: &Lines) -> Self {
        let points = lines.iter().flat_map(|(control, line)| {
            let points = line.points().iter().copied().map(point_data);
            points.map(move |(tick, value, bend, hold)| (control.0, tick, value, bend, hold))
        });
        Self(points.collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `None` if a point is not allowed, or if those of a line are not in order.
    pub fn lines(self) -> Option<Lines> {
        let mut all = BTreeMap::<u32, Vec<Point>>::new();
        for (control, tick, value, bend, hold) in self.0 {
            let points = all.entry(control).or_default();
            points.push(point((tick, value, bend, hold)));
        }
        let mut lines = Lines::default();
        for (control, points) in all {
            lines = lines.with(ControlId(control), Line::new(points)?);
        }
        Some(lines)
    }
}

/// Reads as much as possible of the lines of an owner. Returns how many points were left out as
/// well. `allows` says whether the owner can have a value.
pub fn read_lines(
    value: Option<&Value>,
    allows: impl Fn(ControlId, f32) -> bool,
) -> (Lines, usize) {
    let Some(value) = value else {
        return (Lines::default(), 0);
    };
    let Some(items) = value.as_array() else {
        return (Lines::default(), 1);
    };
    let (mut all, mut lost) = (BTreeMap::<ControlId, Vec<Point>>::new(), 0);
    for item in items {
        let data = <(u32, i64, f32, f32, bool)>::deserialize(item).ok();
        let new = data
            .map(|(id, tick, value, bend, hold)| (ControlId(id), point((tick, value, bend, hold))));
        let Some((control, new)) =
            new.filter(|(control, new)| allows(*control, new.value) && Line::new([*new]).is_some())
        else {
            lost += 1;
            continue;
        };
        let points = all.entry(control).or_default();
        if points.last().is_some_and(|last| last.tick >= new.tick) {
            lost += 1;
        } else {
            points.push(new);
        }
    }
    let lines = all
        .into_iter()
        .fold(Lines::default(), |lines, (id, points)| {
            lines.with(id, Line::new(points).unwrap_or_default())
        });
    (lines, lost)
}

fn point_data(point: Point) -> PointData {
    let Point {
        tick,
        value,
        bend,
        hold,
    } = point;
    (tick, value, bend, hold)
}

fn point((tick, value, bend, hold): PointData) -> Point {
    Point {
        tick,
        value,
        bend,
        hold,
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OwnerData {
    Track(u64),
    Pad(u64),
    Device(u64),
}

/// An edit to the line of one control, for the journal.
#[derive(Debug, Serialize, Deserialize)]
pub struct AutomateData {
    of: OwnerData,
    control: u32,
    start: i64,
    end: i64,
    points: Vec<PointData>,
}

impl AutomateData {
    pub fn new(target: Target, range: &std::ops::Range<i64>, points: &[Point]) -> Self {
        Self {
            of: match target.owner {
                Owner::Track(id) => OwnerData::Track(id.number()),
                Owner::Pad(id) => OwnerData::Pad(id.number()),
                Owner::Device(id) => OwnerData::Device(id.number()),
            },
            control: target.control.0,
            start: range.start,
            end: range.end,
            points: points.iter().copied().map(point_data).collect(),
        }
    }

    pub fn command(self) -> Command {
        let owner = match self.of {
            OwnerData::Track(id) => Owner::Track(TrackId::new(id)),
            OwnerData::Pad(id) => Owner::Pad(PadId::new(id)),
            OwnerData::Device(id) => Owner::Device(DeviceId::new(id)),
        };
        Command::SetPoints(
            Target::new(owner, ControlId(self.control)),
            self.start..self.end,
            self.points.into_iter().map(point).collect(),
        )
    }
}
