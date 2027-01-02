//! Spread and Vary, which make rhythms for drum parts.

use std::collections::{BTreeMap, BTreeSet};

use fq_model::{Note, NoteId, Song};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH};

use super::{Change, Chosen, Random, cut};

#[cfg(test)]
mod fill_tests;
#[cfg(test)]
mod tests;

/// The most hits, and the most steps that they can be spread over.
pub const MOST_STEPS: u32 = 32;

/// Hits spaced as evenly as the steps of the grid allow, over and over to the end of the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spread {
    /// The drum, by its pitch. Without one, it is the drum of the chosen hits.
    pub row: Option<u8>,
    pub hits: u32,
    pub steps: u32,
    /// How many steps later it all starts.
    pub turn: u32,
}

impl Default for Spread {
    fn default() -> Self {
        Self {
            row: None,
            hits: 4,
            steps: 16,
            turn: 0,
        }
    }
}

/// A new version of a beat that keeps the hits on the main beats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vary {
    /// How much changes, in percent.
    pub amount: u32,
}

impl Default for Vary {
    fn default() -> Self {
        Self { amount: 30 }
    }
}

/// How much of the end of a part gets the fill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Length {
    #[default]
    Beat,
    Bar,
}

impl Length {
    pub const ALL: [Self; 2] = [Self::Beat, Self::Bar];

    pub fn name(self) -> &'static str {
        match self {
            Self::Beat => "Last beat",
            Self::Bar => "Last bar",
        }
    }
}

/// More hits towards the end of the part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrumFill {
    pub length: Length,
}

/// Where the fill starts.
fn from(length: Length, end: i64) -> i64 {
    let beats = match length {
        Length::Beat => 1,
        Length::Bar => 4,
    };
    (end - beats * TICKS_PER_QUARTER).max(0)
}

/// Adds hits in the free places of the end of the part, more of them and louder as it nears
/// the end. Only the drums that were given get them, and no hit that is there changes.
pub(super) fn drum_fill(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    fill: DrumFill,
    random: &mut Random,
) -> Change {
    let mut change = Change::default();
    let from = from(fill.length, chosen.end);
    let step = fine_step(chosen.grid.ticks());
    let rows: BTreeSet<_> = notes.iter().map(|(_, note)| note.pitch).collect();
    let mut free = Vec::new();
    for pitch in rows {
        let had: Vec<_> = (chosen.notes.iter().chain(chosen.others))
            .map(|(_, note)| note)
            .filter(|note| note.pitch == pitch && note.start < chosen.end)
            .collect();
        let velocity = u32::from(mean_loudness(had.iter().copied(), NEW_LOUDNESS));
        let first = (from + step - 1) / step;
        let starts = (first..).map(|slot| slot * step);
        for start in starts.take_while(|start| *start < chosen.end) {
            let length = step.min(chosen.end - start);
            // A hit here would cut short one that reaches it.
            let reached = |note: &&Note| note.start < start + length && note.end() > start;
            if had.iter().any(reached) {
                continue;
            }
            // How far through the fill it is, in percent.
            let through = ((start - from) * 100 / (chosen.end - from)) as u32;
            let hit = Note {
                pitch,
                start,
                length,
                velocity: (velocity * (60 + through * 2 / 5) / 100).clamp(1, 127) as u8,
            };
            free.push((hit, 30 + u64::from(through / 2)));
        }
    }
    let picked = free
        .iter()
        .filter(|(_, chance)| random.below(100) < *chance);
    change.added = picked
        .map(|(hit, _)| *hit)
        .take(Song::MOST_NOTES + 1)
        .collect();
    if change.added.is_empty() {
        if free.is_empty() {
            change.notice = Some("There is no room for more hits.");
        } else {
            let one = random.below(free.len() as u64) as usize;
            change.added.push(free[one].0);
        }
    }
    change
}

/// The grid step, or a sixteenth on a grid of whole beats, where there would be nowhere
/// between them to go.
fn fine_step(grid: i64) -> i64 {
    if grid < TICKS_PER_QUARTER {
        grid
    } else {
        TICKS_PER_SIXTEENTH
    }
}

/// The loudness of a new hit on a drum that has none.
const NEW_LOUDNESS: u32 = 100;
/// How far a hit may be from a beat and still count as on it.
const NEAR: i64 = TICKS_PER_SIXTEENTH / 2;
/// How far the loudness of a hit may move.
const LOUDNESS_MOVE: i64 = 32;

/// Which of the steps have a hit, counted from 0. Each gap between one and the next is the
/// same, or one step longer.
pub fn places(spread: Spread) -> Vec<u32> {
    let steps = spread.steps.clamp(2, MOST_STEPS);
    let hits = spread.hits.clamp(1, steps);
    let turned = (0..hits).map(|hit| (hit * steps / hits + spread.turn) % steps);
    let mut places: Vec<_> = turned.collect();
    places.sort_unstable();
    places
}

/// New hits for one drum, in place of those it had.
pub(super) fn spread(chosen: &Chosen, spread: Spread) -> Change {
    let mut change = Change::default();
    let Some(row) = spread.row else {
        return change;
    };
    // Hits past the end of the part are hidden, and stay.
    let old = chosen.notes.iter().chain(chosen.others);
    let old: Vec<_> = old
        .filter(|(_, note)| note.pitch == row && note.start < chosen.end)
        .collect();
    change.removed = old.iter().map(|(id, _)| *id).collect();
    let velocity = mean_loudness(old.iter().map(|(_, note)| note), NEW_LOUDNESS);
    let places = places(spread);
    let step = chosen.grid.ticks();
    let cycle = step * i64::from(spread.steps.clamp(2, MOST_STEPS));
    let starts = (0..)
        .map(|time| time * cycle)
        .take_while(|from| *from < chosen.end)
        .flat_map(|from| {
            places
                .iter()
                .map(move |place| from + i64::from(*place) * step)
        })
        .filter(|start| *start < chosen.end);
    // The song would refuse more notes than this, so there is no need to go on.
    change.added = starts
        .take(Song::MOST_NOTES + 1)
        .map(|start| Note {
            pitch: row,
            start,
            length: step.min(chosen.end - start),
            velocity,
        })
        .collect();
    change
}

fn mean_loudness<'a>(notes: impl Iterator<Item = &'a Note>, without: u32) -> u8 {
    let (sum, count) = notes.fold((0, 0), |(sum, count), note| {
        (sum + u32::from(note.velocity), count + 1)
    });
    sum.checked_div(count).unwrap_or(without).clamp(1, 127) as u8
}

fn on_a_beat(start: i64) -> bool {
    let off = start.rem_euclid(TICKS_PER_QUARTER);
    off.min(TICKS_PER_QUARTER - off) <= NEAR
}

/// Moves, drops, adds and changes the loudness of hits that are between the main beats.
/// Those on a beat stay as they are.
pub(super) fn vary(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    vary: Vary,
    random: &mut Random,
) -> Change {
    let mut change = Change::default();
    let amount = u64::from(vary.amount.clamp(1, 100));
    let step = fine_step(chosen.grid.ticks());
    let slot = |start: i64| (start + step / 2) / step;
    let every = chosen.notes.iter().chain(chosen.others);
    let mut taken: BTreeSet<_> = every.map(|(_, n)| (n.pitch, slot(n.start))).collect();
    for &(id, note) in notes {
        // The unchanged ones go in too, so that nothing is made to overlap them.
        if on_a_beat(note.start) || random.below(100) >= amount {
            change.made.push((id, Some(note)));
            continue;
        }
        match random.below(3) {
            0 => {
                change.removed.push(id);
                continue;
            }
            1 => {
                let later = random.below(2) == 0;
                let start = note.start + if later { step } else { -step };
                let free = !taken.contains(&(note.pitch, slot(start)));
                if (0..chosen.end).contains(&start) && !on_a_beat(start) && free {
                    taken.insert((note.pitch, slot(start)));
                    let moved = cut(Note { start, ..note }, chosen.end);
                    change.made.push((id, Some(moved)));
                    continue;
                }
            }
            _ => {}
        }
        change.made.push((id, Some(louder_or_softer(note, random))));
    }
    // With hits picked out, new ones go only in the beats that those are in.
    let (mut from, mut to) = (0, chosen.end);
    if chosen.picked && !notes.is_empty() {
        let starts = notes.iter().map(|(_, note)| note.start);
        let first = starts.clone().min().unwrap_or(from);
        let last = starts.max().unwrap_or(to);
        from = first - first % TICKS_PER_QUARTER;
        to = (last - last % TICKS_PER_QUARTER + TICKS_PER_QUARTER).min(to);
    }
    let rows: BTreeSet<_> = notes.iter().map(|(_, note)| note.pitch).collect();
    // Only the drums that were given get new hits, softer than those they have.
    let mut free = Vec::new();
    for pitch in rows {
        let had = notes.iter().map(|(_, note)| note);
        let had = had.filter(|note| note.pitch == pitch);
        let velocity = mean_loudness(had, NEW_LOUDNESS);
        let velocity = (u32::from(velocity) * 3 / 4).max(1) as u8;
        for start in (slot(from)..)
            .map(|slot| slot * step)
            .take_while(|s| *s < to)
        {
            if start >= from && !on_a_beat(start) && !taken.contains(&(pitch, slot(start))) {
                free.push(Note {
                    pitch,
                    start,
                    length: step.min(chosen.end - start),
                    velocity,
                });
            }
        }
    }
    let new = free.iter().filter(|_| random.below(500) < amount);
    change.added = new.take(Song::MOST_NOTES + 1).copied().collect();
    let old: BTreeMap<_, _> = notes.iter().copied().collect();
    let same = change
        .made
        .iter()
        .all(|(id, note)| old.get(id) == note.as_ref());
    if same && change.removed.is_empty() && change.added.is_empty() {
        // A version that is the same is no version.
        if !free.is_empty() {
            change
                .added
                .push(free[random.below(free.len() as u64) as usize]);
        } else if let Some((_, Some(note))) = change
            .made
            .iter_mut()
            .find(|(_, note)| note.is_some_and(|n| !on_a_beat(n.start)))
        {
            *note = louder_or_softer(*note, random);
        }
    }
    change
}

/// The hit a clear step louder or softer.
fn louder_or_softer(note: Note, random: &mut Random) -> Note {
    let by = LOUDNESS_MOVE / 4 + random.below(LOUDNESS_MOVE as u64) as i64;
    let old = i64::from(note.velocity);
    let up = random.below(2) == 0;
    // Where there is no room one way, it goes the other.
    let up = if old + by > 127 {
        false
    } else {
        up || old - by < 1
    };
    let velocity = if up { old + by } else { old - by };
    Note {
        velocity: velocity.clamp(1, 127) as u8,
        ..note
    }
}
