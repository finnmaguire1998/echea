//! Grace notes, Fill gaps and Swap round, which dress up a melody or a beat.

use std::collections::BTreeMap;

use fq_model::{Note, NoteId, Song};
use fq_time::grid::GridSize;

use super::{Change, Chosen, Random, SHORTEST, patterns::shuffled, steps_from};
use crate::piano_roll::HIT;

const NO_ROOM: &str = "No room before a note for grace notes.";

/// The pitch of the grace notes, beside that of their note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Beside {
    #[default]
    Same,
    Above,
    Below,
}

impl Beside {
    pub const ALL: [Self; 3] = [Self::Same, Self::Above, Self::Below];

    pub fn name(self) -> &'static str {
        match self {
            Self::Same => "Same",
            Self::Above => "One step above",
            Self::Below => "One step below",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grace {
    pub count: u32,
    pub pitch: Beside,
    /// How much time they take, in percent of a grid step. Below 0 they come before the
    /// note, and above 0 the note starts later.
    pub place: i32,
    /// In percent of the note's own.
    pub loudness: u32,
}

impl Default for Grace {
    fn default() -> Self {
        Self {
            count: 1,
            pitch: Beside::Same,
            place: -25,
            loudness: 60,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fill {
    /// The length of each new note.
    pub each: GridSize,
    /// How many of the steps in a gap get a note, in percent.
    pub full: u32,
    /// Steps, as [`steps_from`] counts them.
    pub wander: u32,
    /// The chance, in percent, that a new note lasts until the next.
    pub hold: u32,
}

impl Default for Fill {
    fn default() -> Self {
        Self {
            each: GridSize::Sixteenth,
            full: 50,
            wander: 2,
            hold: 0,
        }
    }
}

/// What Swap round moves from note to note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Swapped {
    #[default]
    Pitches,
    Places,
    Lengths,
    Loudness,
}

impl Swapped {
    pub const ALL: [Self; 4] = [Self::Pitches, Self::Places, Self::Lengths, Self::Loudness];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pitches => "Pitches",
            Self::Places => "Places",
            Self::Lengths => "Lengths",
            Self::Loudness => "Loudness",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swap {
    pub what: Swapped,
    pub shuffle: bool,
    pub mirror: bool,
    pub turn: i32,
    /// These two are for places only.
    pub chords: bool,
    pub by_grid: bool,
}

impl Default for Swap {
    fn default() -> Self {
        Self {
            what: Swapped::Pitches,
            shuffle: true,
            mirror: false,
            turn: 0,
            chords: true,
            by_grid: false,
        }
    }
}

/// `notes` are in order of start.
pub(super) fn grace(notes: &[(NoteId, Note)], chosen: &Chosen, grace: Grace) -> Change {
    let mut change = Change::default();
    let window = chosen.grid.ticks() * i64::from(grace.place.unsigned_abs()) / 100;
    let count = i64::from(grace.count.max(1));
    // The chosen notes as they are by now.
    let mut now: BTreeMap<NoteId, Note> = notes.iter().copied().collect();
    // Those that began before the grace notes and may still sound there. The grace notes
    // only get later, so each is looked at for as long as it sounds and no longer.
    let mut sounding: Vec<NoteId> = Vec::new();
    let mut later = notes.iter().peekable();
    for (id, _) in notes {
        if change.added.len() > Song::MOST_NOTES || window == 0 {
            break;
        }
        let Some(&note) = now.get(id) else { continue };
        // Where they begin and end, and where the note then starts.
        let (from, to) = if grace.place < 0 {
            ((note.start - window).max(0), note.start)
        } else {
            let length = note.length.min(chosen.end - note.start);
            let room = if chosen.drums {
                chosen.end - note.start - 1
            } else {
                length - SHORTEST
            };
            (note.start, note.start + window.min(room.max(0)))
        };
        let time = to - from;
        if time < count {
            change.notice = Some(NO_ROOM);
            continue;
        }
        if grace.place > 0 {
            let length = if chosen.drums {
                note.length.min(chosen.end - to)
            } else {
                note.end().min(chosen.end) - to
            };
            let moved = Note {
                start: to,
                length,
                ..note
            };
            now.insert(*id, moved);
        }
        // A melody stays clean.
        while let Some((other, _)) = later.next_if(|(_, other)| other.start < from) {
            sounding.push(*other);
        }
        sounding.retain(|other| {
            let Some(earlier) = now.get_mut(other) else {
                return false;
            };
            if other != id && earlier.start < from && earlier.end() > from {
                earlier.length = from - earlier.start;
            }
            earlier.end() > from
        });
        let velocity = i64::from(note.velocity) * i64::from(grace.loudness) / 100;
        let other = match grace.pitch {
            Beside::Same => None,
            Beside::Above => steps_from(chosen.key, note.pitch, 1),
            Beside::Below => steps_from(chosen.key, note.pitch, -1),
        };
        for i in 0..count {
            let start = from + time * i / count;
            let length = from + time * (i + 1) / count - start;
            // Counted back from the note, every other one is the other pitch.
            let pitch = other.filter(|_| (count - 1 - i) % 2 == 0);
            change.added.push(Note {
                pitch: pitch.unwrap_or(note.pitch),
                start,
                length: if chosen.drums {
                    length.min(HIT)
                } else {
                    length
                },
                velocity: velocity.clamp(1, 127) as u8,
            });
        }
    }
    change.made = notes
        .iter()
        .map(|(id, note)| (*id, Some(now.get(id).copied().unwrap_or(*note))))
        .collect();
    change
}

/// The highest of the notes that have this start.
fn highest_at(notes: &[(NoteId, Note)], start: i64) -> Option<Note> {
    let here = notes.iter().filter(|(_, note)| note.start == start);
    here.map(|(_, note)| *note).max_by_key(|note| note.pitch)
}

/// `notes` are in order of start. None of them change.
pub(super) fn fill(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    fill: Fill,
    random: &mut Random,
) -> Change {
    let mut change = Change::default();
    let step = fill.each.ticks();
    // Until when something sounds, and the start of the last note to end there.
    let mut sounds: Option<(i64, Note)> = None;
    let mut gaps = Vec::new();
    for (_, note) in notes {
        let end = note.end().min(chosen.end);
        if let Some((until, before)) = sounds
            && note.start > until
        {
            let after = highest_at(notes, note.start).unwrap_or(*note);
            gaps.push((until, note.start, before, after));
        }
        let later = sounds
            .is_none_or(|(_, before)| (note.start, note.pitch) > (before.start, before.pitch));
        let until = sounds.map_or(end, |(until, _)| until.max(end));
        if let Some((_, before)) = sounds.filter(|_| !later) {
            sounds = Some((until, before));
        } else {
            sounds = Some((until, *note));
        }
    }
    for (from, to, before, after) in gaps {
        if change.added.len() > Song::MOST_NOTES {
            break;
        }
        let steps = (to - from) / step;
        let count = (steps * i64::from(fill.full) + 50) / 100;
        let mut picked = shuffled(steps as usize, random);
        picked.truncate(count as usize);
        picked.sort_unstable();
        let starts: Vec<_> = picked.into_iter().map(|i| from + step * i as i64).collect();
        for (i, &start) in starts.iter().enumerate() {
            let along = (start - before.start) as f64 / (after.start - before.start) as f64;
            let between = |a: u8, b: u8| {
                (f64::from(a) + (f64::from(b) - f64::from(a)) * along).round() as i32
            };
            let pitch = if chosen.drums {
                before.pitch
            } else {
                let wander = i64::from(fill.wander);
                let by = random.below(2 * wander as u64 + 1) as i64 - wander;
                let line = between(before.pitch, after.pitch).clamp(0, 127) as u8;
                let line = chosen.key.map_or(line, |key| key.nearest(line));
                let mut wandered = line;
                for _ in 0..by.unsigned_abs() {
                    // As far as there are pitches.
                    let next = steps_from(chosen.key, wandered, by.signum() as i32);
                    wandered = next.unwrap_or(wandered);
                }
                wandered
            };
            let next = starts.get(i + 1).copied().unwrap_or(to);
            let held = random.below(100) < u64::from(fill.hold);
            let length = if held { next - start } else { step };
            change.added.push(Note {
                pitch,
                start,
                length: if chosen.drums {
                    length.min(HIT)
                } else {
                    length
                },
                velocity: between(before.velocity, after.velocity).clamp(1, 127) as u8,
            });
        }
    }
    change
}

/// Shuffles a list, mirrors it and turns it, in that order.
fn rearrange<T: Copy>(list: &mut [T], swap: Swap, by_list: bool, random: &mut Random) {
    if swap.shuffle {
        let old = list.to_vec();
        for (place, from) in shuffled(list.len(), random).into_iter().enumerate() {
            list[place] = old[from];
        }
    }
    if swap.mirror {
        list.reverse();
    }
    if by_list && !list.is_empty() {
        let by = i64::from(swap.turn).rem_euclid(list.len() as i64);
        list.rotate_right(by as usize);
    }
}

/// `notes` are in order of start, then of pitch.
pub(super) fn swap(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    swap: Swap,
    random: &mut Random,
) -> Change {
    let mut new: Vec<(NoteId, Note)> = notes.to_vec();
    match swap.what {
        Swapped::Pitches => {
            let mut list: Vec<_> = notes.iter().map(|(_, note)| note.pitch).collect();
            rearrange(&mut list, swap, true, random);
            for ((_, note), pitch) in new.iter_mut().zip(list) {
                note.pitch = pitch;
            }
        }
        Swapped::Loudness => {
            let mut list: Vec<_> = notes.iter().map(|(_, note)| note.velocity).collect();
            rearrange(&mut list, swap, true, random);
            for ((_, note), velocity) in new.iter_mut().zip(list) {
                note.velocity = velocity;
            }
        }
        Swapped::Lengths => {
            // A hit has no length to hear.
            if !chosen.drums {
                let mut list: Vec<_> = notes.iter().map(|(_, note)| note.length).collect();
                rearrange(&mut list, swap, true, random);
                for ((_, note), length) in new.iter_mut().zip(list) {
                    note.length = length.min(chosen.end - note.start);
                }
            }
        }
        Swapped::Places => {
            // Each note's unit, and where each unit starts.
            let mut starts: Vec<i64> = Vec::new();
            let units: Vec<usize> = notes
                .iter()
                .map(|(_, note)| {
                    if !swap.chords || starts.last() != Some(&note.start) {
                        starts.push(note.start);
                    }
                    starts.len() - 1
                })
                .collect();
            let mut places = starts.clone();
            rearrange(&mut places, swap, !swap.by_grid, random);
            if swap.by_grid && swap.turn != 0 {
                turn_by_grid(&mut places, notes, chosen, swap.turn);
            }
            for ((_, note), unit) in new.iter_mut().zip(units) {
                if note.start != places[unit] {
                    note.start = places[unit];
                    note.length = note.length.min(chosen.end - note.start);
                }
            }
        }
    }
    new.into_iter()
        .map(|(id, note)| (id, Some(note)))
        .collect::<Vec<_>>()
        .into()
}

/// Moves every start by whole grid steps, within the grid lines around the notes. What
/// passes one end comes in at the other.
fn turn_by_grid(places: &mut [i64], notes: &[(NoteId, Note)], chosen: &Chosen, turn: i32) {
    let step = chosen.grid.ticks();
    let first = notes.iter().map(|(_, note)| note.start).min().unwrap_or(0);
    let last = notes
        .iter()
        .map(|(_, note)| note.end().min(chosen.end))
        .max();
    let from = chosen.grid.before(first);
    let mut to = chosen.grid.before(last.unwrap_or(first));
    if to < last.unwrap_or(first) {
        to = chosen.grid.after(to);
    }
    let span = (to.min(chosen.end) - from).max(1);
    for place in places {
        *place = from + (*place - from + i64::from(turn) * step).rem_euclid(span);
    }
}

#[cfg(test)]
mod tests;
