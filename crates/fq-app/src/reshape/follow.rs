//! Follow a shape, which writes notes in the key of the part along a line.

use fq_model::{Key, Note};
use fq_time::grid::GridSize;

use super::{Change, Chosen, Random, curves::Points, melody};
use crate::tidy::tidied;

#[cfg(test)]
mod tests;

/// The shapes to choose from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outline {
    #[default]
    Rise,
    Fall,
    Arch,
    Dip,
    Wave,
    /// The one that was drawn.
    Own,
}

impl Outline {
    pub const ALL: [Self; 6] = [
        Self::Rise,
        Self::Fall,
        Self::Arch,
        Self::Dip,
        Self::Wave,
        Self::Own,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Rise => "Rise",
            Self::Fall => "Fall",
            Self::Arch => "Arch",
            Self::Dip => "Dip",
            Self::Wave => "Wave",
            Self::Own => "Your own",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Follow {
    pub outline: Outline,
    /// Your own: across is time, and up goes from the lowest note to the highest.
    pub drawn: Points,
    /// The lowest and highest pitch, where 60 is middle C (C4).
    pub lowest: u8,
    pub highest: u8,
    /// The length of each note. `None` goes by the grid.
    pub each: Option<GridSize>,
    /// How often neighbours of one pitch become one longer note, in percent.
    pub join: u32,
    /// How much of the time sounds, in percent.
    pub full: u32,
    /// How often a note goes a step or two away from the shape, in percent.
    pub stray: u32,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            outline: Outline::Rise,
            drawn: Points::new(&[[0, 0], [500, 1000], [1000, 500]]),
            lowest: 48,
            highest: 72,
            each: None,
            join: 25,
            full: 100,
            stray: 10,
        }
    }
}

/// A place that was drawn on the grid: a time in ticks, and a pitch with its part of a row.
pub type Drawn = (i64, f64);

/// How near to the drawing its points stay, in semitones.
const NEAR: f64 = 0.4;
const VELOCITY: u8 = 90;
const NO_PITCH: &str = "No note of the key is that low and that high.";
const NO_TIME: &str = "The chosen time is too short for a note.";

impl Follow {
    /// This tool with a shape of its own, as it was drawn over the time from `from` to `to`.
    /// Its lowest and highest note become those of the drawing.
    pub fn drawn_as(mut self, path: &[Drawn], from: i64, to: i64) -> Self {
        let pitches = || {
            path.iter()
                .map(|(_, pitch)| pitch.round().clamp(0.0, 127.0))
        };
        let (Some(low), Some(high)) = (
            pitches().min_by(f64::total_cmp),
            pitches().max_by(f64::total_cmp),
        ) else {
            return self;
        };
        let length = (to - from).max(1) as f64;
        let across = |tick: i64| ((tick - from) as f64 / length).clamp(0.0, 1.0);
        let mut line: Vec<(f64, f64)> = path.iter().map(|(t, p)| (across(*t), *p)).collect();
        // Of two at one time, the one drawn last counts.
        line.reverse();
        line.sort_by(|a, b| a.0.total_cmp(&b.0));
        line.dedup_by(|later, first| later.0 == first.0);
        let kept = tidied(&line, NEAR, super::curves::MOST_POINTS);
        let up = |pitch: f64| {
            if high > low {
                ((pitch - low) / (high - low)).clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        let part = |v: f64| (v * 1000.0).round() as u16;
        let places: Vec<_> = kept
            .into_iter()
            .map(|i| [part(line[i].0), part(up(line[i].1))])
            .collect();
        self.outline = Outline::Own;
        self.drawn = Points::new(&places);
        (self.lowest, self.highest) = (low as u8, high as u8);
        self
    }

    /// How high the shape is, from 0 to 1, at a share of the way along.
    fn height(&self, x: f64) -> f64 {
        use std::f64::consts::{PI, TAU};
        match self.outline {
            Outline::Rise => x,
            Outline::Fall => 1.0 - x,
            Outline::Arch => (PI * x).sin(),
            Outline::Dip => 1.0 - (PI * x).sin(),
            Outline::Wave => 0.5 + 0.5 * (TAU * x).sin(),
            Outline::Own => {
                let x = x * 1000.0;
                let places = self.drawn.places();
                let next = places.partition_point(|place| f64::from(place[0]) <= x);
                let before = next.checked_sub(1).and_then(|i| places.get(i));
                let height = match (before, places.get(next)) {
                    (Some(&[a, b]), Some(&[c, d])) => {
                        let share = (x - f64::from(a)) / f64::from(c - a);
                        f64::from(b) + (f64::from(d) - f64::from(b)) * share
                    }
                    (Some(place), None) | (None, Some(place)) => f64::from(place[1]),
                    (None, None) => 500.0,
                };
                height / 1000.0
            }
        }
    }
}

/// The pitches of the key between the two ends.
fn pitches(follow: Follow, key: Key) -> Vec<u8> {
    let lowest = follow.lowest.min(follow.highest);
    let highest = follow.lowest.max(follow.highest);
    (lowest..=highest).filter(|p| key.contains(*p)).collect()
}

/// New notes along the shape, in place of what is in its time, as New melody does.
pub(super) fn follow(chosen: &Chosen, follow: Follow, random: &mut Random) -> Change {
    let mut change = Change::default();
    let Some(key) = chosen.key else {
        return change;
    };
    let (from, to) = melody::span(chosen);
    let each = follow.each.unwrap_or(chosen.grid).ticks();
    let pitches = pitches(follow, key);
    if pitches.is_empty() {
        change.notice = Some(NO_PITCH);
        return change;
    }
    let count = (to - from) / each;
    if count < 1 {
        change.notice = Some(NO_TIME);
        return change;
    }
    melody::clear(chosen, from, to, &mut change);
    let low = f64::from(follow.lowest.min(follow.highest));
    let high = f64::from(follow.lowest.max(follow.highest));
    // More than a song can have would be refused, so there is no need to go on.
    let count = count.min(fq_model::Song::MOST_NOTES as i64 + 1);
    for i in 0..count {
        // Each note has its own throws, so that one control does not reshuffle the rest.
        let [sounds, strays, which, joins] = std::array::from_fn(|_| random.below(100));
        if sounds >= u64::from(follow.full) {
            continue;
        }
        let along = match follow.outline {
            // A drawing is followed where it was drawn: at the middle of each note.
            Outline::Own => (i * each + each / 2) as f64 / (to - from) as f64,
            _ if count > 1 => i as f64 / (count - 1) as f64,
            _ => 0.0,
        };
        let target = low + follow.height(along).clamp(0.0, 1.0) * (high - low);
        // The nearest, and the lower of two that are as near.
        let nearest = (0..pitches.len()).min_by(|a, b| {
            let away = |i: &usize| (f64::from(pitches[*i]) - target).abs();
            // Rounding must not decide between two that are as near.
            let (a, b) = (away(a), away(b));
            if (a - b).abs() < 1e-9 {
                std::cmp::Ordering::Equal
            } else {
                a.total_cmp(&b)
            }
        });
        let Some(mut place) = nearest else { continue };
        if strays < u64::from(follow.stray) {
            let by = [-2, -1, 1, 2][which as usize % 4];
            place = place.saturating_add_signed(by).min(pitches.len() - 1);
        }
        let note = Note {
            pitch: pitches[place],
            start: from + i * each,
            length: each,
            velocity: VELOCITY,
        };
        match change.added.last_mut() {
            Some(last)
                if joins < u64::from(follow.join)
                    && last.pitch == note.pitch
                    && last.end() == note.start =>
            {
                last.length += each;
            }
            _ => change.added.push(note),
        }
    }
    change
}
