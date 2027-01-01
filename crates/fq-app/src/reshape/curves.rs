//! Strum, Bend time and Shape loudness, which spread a change across the chosen notes.

use std::iter;

use fq_model::{Note, NoteId};
use fq_time::TICKS_PER_SIXTEENTH;

use super::{Chosen, Made, Random, SHORTEST, cut};

/// The most points a picture can have.
pub const MOST_POINTS: usize = 8;

/// A place in a picture: across, then up, each from 0 to 1,000.
pub type Place = [u16; 2];

/// The points of a picture, from left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Points {
    places: [Place; MOST_POINTS],
    count: u8,
}

impl Points {
    /// From left to right. Any past the most are left out.
    pub fn new(places: &[Place]) -> Self {
        let mut all = [[0; 2]; MOST_POINTS];
        let count = places.len().min(MOST_POINTS);
        all[..count].copy_from_slice(&places[..count]);
        all[..count].sort_by_key(|place| place[0]);
        Self {
            places: all,
            count: count as u8,
        }
    }

    pub fn places(&self) -> &[Place] {
        &self.places[..usize::from(self.count)]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Strum {
    /// How far the lowest and highest note of a chord move, in percent of a grid step.
    pub low: i32,
    pub high: i32,
    pub curve: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bend {
    /// Up is the speed, from 4 times slower to 4 times faster.
    pub points: Points,
    pub fit: bool,
    pub to_grid: bool,
    pub lengths: bool,
}

impl Default for Bend {
    fn default() -> Self {
        Self {
            points: Points::new(&[[1000, 750]]),
            fit: true,
            to_grid: false,
            lengths: true,
        }
    }
}

/// How often the picture of Shape loudness starts again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeats {
    #[default]
    Whole,
    TwoBars,
    Bar,
    Half,
    Quarter,
    Eighth,
}

impl Repeats {
    pub const ALL: [Self; 6] = [
        Self::Whole,
        Self::TwoBars,
        Self::Bar,
        Self::Half,
        Self::Quarter,
        Self::Eighth,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Whole => "Whole choice",
            Self::TwoBars => "2 bars",
            Self::Bar => "1 bar",
            Self::Half => "1/2",
            Self::Quarter => "1/4",
            Self::Eighth => "1/8",
        }
    }

    /// The length of one, if it goes by the bar lines.
    fn ticks(self) -> Option<i64> {
        let sixteenths = match self {
            Self::Whole => return None,
            Self::TwoBars => 32,
            Self::Bar => 16,
            Self::Half => 8,
            Self::Quarter => 4,
            Self::Eighth => 2,
        };
        Some(sixteenths * TICKS_PER_SIXTEENTH)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// Up goes from `softest` to `loudest`.
    pub points: Points,
    pub softest: u8,
    pub loudest: u8,
    pub repeats: Repeats,
    /// Grid steps.
    pub shift: i32,
    /// How far from the old loudness to the new, in percent.
    pub amount: u32,
    pub vary: u32,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            points: Points::new(&[[0, 0], [1000, 1000]]),
            softest: 40,
            loudest: 110,
            repeats: Repeats::Whole,
            shift: 0,
            amount: 100,
            vary: 0,
        }
    }
}

/// Notes that start within 1/64 of the first of them are a chord.
pub(super) const TOGETHER: i64 = TICKS_PER_SIXTEENTH / 4;
/// How far Vary moves loudness at 100%.
const LOUDEST_VARY: i64 = 32;

/// Whether any two of these start so close together that they are a chord.
pub fn has_chord(notes: &[Note]) -> bool {
    let mut starts: Vec<_> = notes.iter().map(|note| note.start).collect();
    starts.sort_unstable();
    starts.windows(2).any(|two| two[1] - two[0] <= TOGETHER)
}

/// The notes that start together. `notes` are in order of start.
pub(super) fn chords(notes: &[(NoteId, Note)]) -> impl Iterator<Item = &[(NoteId, Note)]> {
    let mut rest = notes;
    iter::from_fn(move || {
        let (_, first) = rest.first()?;
        let count = rest.partition_point(|(_, note)| note.start - first.start <= TOGETHER);
        let (chord, after) = rest.split_at(count);
        rest = after;
        Some(chord)
    })
}

/// Each note no longer than the part allows.
fn end_of(note: &Note, end: i64) -> i64 {
    note.end().min(end)
}

/// `notes` are in order of start.
pub(super) fn strum(notes: &[(NoteId, Note)], chosen: &Chosen, strum: Strum) -> Vec<Made> {
    let step = chosen.grid.ticks() as f64;
    let mut made = Vec::with_capacity(notes.len());
    for chord in chords(notes) {
        let count = chord.len();
        if count < 2 {
            made.extend(chord.iter().map(|(id, note)| (*id, Some(*note))));
            continue;
        }
        let mut chord = chord.to_vec();
        chord.sort_by_key(|(_, note)| (note.pitch, note.start));
        let bend = 4.0_f64.powf(f64::from(strum.curve) / 100.0);
        for (i, (id, note)) in chord.into_iter().enumerate() {
            let place = (i as f64 / (count - 1) as f64).powf(bend);
            let steps = f64::from(strum.low) * (1.0 - place) + f64::from(strum.high) * place;
            let by = (steps / 100.0 * step).round() as i64;
            let end = end_of(&note, chosen.end);
            let last = end - SHORTEST.min(note.length);
            let start = (note.start + by).min(last).max(0);
            let note = if by == 0 || start == note.start {
                note
            } else {
                Note {
                    start,
                    length: end - start,
                    ..note
                }
            };
            made.push((id, Some(note)));
        }
    }
    made
}

/// The speed at each time of a span, as straight lines of its doublings.
struct Speeds {
    /// Each has a time and a doubling, from -2 to 2.
    corners: Vec<(f64, f64)>,
}

impl Speeds {
    /// The line starts at 1 times, unless a point is at the very start.
    fn new(points: Points, span: f64) -> Self {
        let mut corners: Vec<_> = points
            .places()
            .iter()
            .map(|&[x, y]| {
                let time = span * f64::from(x) / 1000.0;
                (time, f64::from(y) / 250.0 - 2.0)
            })
            .collect();
        if corners.first().is_none_or(|(time, _)| *time > 0.0) {
            corners.insert(0, (0.0, 0.0));
        }
        if let Some(&(time, speed)) = corners.last()
            && time < span
        {
            corners.push((span, speed));
        }
        Self { corners }
    }

    /// How long it takes to reach a time of the span: the exact sum of `1 / speed`.
    fn takes(&self, until: f64) -> f64 {
        let mut sum = 0.0;
        for two in self.corners.windows(2) {
            let ((from, a), (to, b)) = (two[0], two[1]);
            let part = until.min(to) - from;
            if part <= 0.0 {
                continue;
            }
            let slope = (b - a) / (to - from);
            sum += if slope.abs() < 1e-12 {
                part * (-a).exp2()
            } else {
                ((-a).exp2() - (-(a + slope * part)).exp2()) / (slope * std::f64::consts::LN_2)
            };
        }
        // Past the end the line is level.
        if let Some(&(last, speed)) = self.corners.last() {
            sum += (until - last).max(0.0) * (-speed).exp2();
        }
        sum
    }
}

pub(super) fn bend(notes: &[(NoteId, Note)], chosen: &Chosen, bend: &Bend) -> Vec<Made> {
    let first = notes.first().map_or(0, |(_, note)| note.start);
    let last = notes.iter().map(|(_, note)| end_of(note, chosen.end)).max();
    let last = last.unwrap_or(first).max(first + 1);
    let span = (last - first) as f64;
    let speeds = Speeds::new(bend.points, span);
    let scale = if bend.fit {
        span / speeds.takes(span)
    } else {
        1.0
    };
    let moved = |time: i64| first + (scale * speeds.takes((time - first) as f64)).round() as i64;
    let made = notes.iter().map(|(id, note)| {
        let mut start = moved(note.start);
        let end = end_of(note, chosen.end);
        let stretches = bend.lengths && !chosen.drums;
        let length = if stretches {
            (moved(end) - start).max(SHORTEST.min(note.length))
        } else {
            note.length
        };
        if bend.fit && stretches {
            // A note that cannot get any shorter still ends with the others.
            start = start.min(last - length);
        }
        if bend.to_grid {
            start = chosen.grid.nearest(start);
        }
        let same = start == note.start && (length == note.length || moved(end) == end);
        let new = Note {
            start,
            length,
            ..*note
        };
        let made = if same {
            Some(*note)
        } else {
            (start < chosen.end).then(|| cut(new, chosen.end))
        };
        (*id, made)
    });
    made.collect()
}

/// The height of a picture's line at a place across it, both from 0 to 1.
fn height(points: Points, x: f64) -> f64 {
    let places = points.places();
    let at = |&[x, y]: &Place| (f64::from(x) / 1000.0, f64::from(y) / 1000.0);
    let after = places.partition_point(|place| at(place).0 < x);
    let before = after.checked_sub(1).and_then(|i| places.get(i)).map(at);
    match (before, places.get(after).map(at)) {
        (Some((from, a)), Some((to, b))) => a + (b - a) * (x - from) / (to - from),
        (Some((_, y)), None) | (None, Some((_, y))) => y,
        (None, None) => 0.0,
    }
}

/// `notes` are in order of start.
pub(super) fn shape(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    shape: &Shape,
    random: &mut Random,
) -> Vec<Made> {
    let first = notes.first().map_or(0, |(_, note)| note.start);
    let span = notes.last().map_or(0, |(_, note)| note.start) - first;
    let step = chosen.grid.ticks();
    let by = i64::from(shape.shift) * step;
    let across = |start: i64| match shape.repeats.ticks() {
        Some(every) => (start - by).rem_euclid(every) as f64 / every as f64,
        None if span == 0 => 1.0,
        None if by == 0 => (start - first) as f64 / span as f64,
        // One step more, so that the last note and the first stay apart.
        None => {
            let moved = (start - first - by).rem_euclid(span + step);
            (moved as f64 / span as f64).min(1.0)
        }
    };
    let most = LOUDEST_VARY * i64::from(shape.vary) / 100;
    let (soft, loud) = (f64::from(shape.softest), f64::from(shape.loudest));
    let amount = f64::from(shape.amount) / 100.0;
    let made = notes.iter().map(|(id, note)| {
        let target = soft + (loud - soft) * height(shape.points, across(note.start));
        let old = f64::from(note.velocity);
        let new = (old + (target - old) * amount).round() as i64;
        let varied = random.around(most);
        let velocity = if shape.amount == 0 && most == 0 {
            note.velocity
        } else {
            (new + varied).clamp(1, 127) as u8
        };
        (*id, Some(Note { velocity, ..*note }))
    });
    made.collect()
}

#[cfg(test)]
mod tests;
