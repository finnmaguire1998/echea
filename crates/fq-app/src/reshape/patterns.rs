//! Pattern, Split and Join: a chord becomes a run of notes, a note becomes several, and
//! several become one.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use fq_model::{Command, Note, NoteId, Song};
use fq_time::{TICKS_PER_SIXTEENTH, grid::GridSize};

use super::{Change, Chosen, Random, steps_from};
use crate::piano_roll::HIT;

/// No part of a split note is shorter than a 64th of a 1/16 note.
const SHORTEST_PART: i64 = TICKS_PER_SIXTEENTH / 64;
/// How many boxes there are. More parts go round them again.
pub const BOXES: u32 = 16;
const TOO_SHORT: &str = "A short note was split into fewer parts.";

/// The order in which the notes of a chord are played.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Up,
    Down,
    UpAndDown,
    DownAndUp,
    UpAndDownTwice,
    DownAndUpTwice,
    OutsideIn,
    InsideOut,
    OutsideInAndBack,
    LowestBetweenUp,
    LowestBetweenUpAndDown,
    HighestBetweenUp,
    HighestBetweenUpAndDown,
    AsWritten,
    AllTogether,
    Random,
    RandomNoRepeats,
    SameRandom,
}

impl Order {
    pub const ALL: [Self; 18] = [
        Self::Up,
        Self::Down,
        Self::UpAndDown,
        Self::DownAndUp,
        Self::UpAndDownTwice,
        Self::DownAndUpTwice,
        Self::OutsideIn,
        Self::InsideOut,
        Self::OutsideInAndBack,
        Self::LowestBetweenUp,
        Self::LowestBetweenUpAndDown,
        Self::HighestBetweenUp,
        Self::HighestBetweenUpAndDown,
        Self::AsWritten,
        Self::AllTogether,
        Self::Random,
        Self::RandomNoRepeats,
        Self::SameRandom,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Up => "Up",
            Self::Down => "Down",
            Self::UpAndDown => "Up and down",
            Self::DownAndUp => "Down and up",
            Self::UpAndDownTwice => "Up and down, ends twice",
            Self::DownAndUpTwice => "Down and up, ends twice",
            Self::OutsideIn => "Outside in",
            Self::InsideOut => "Inside out",
            Self::OutsideInAndBack => "Outside in and back",
            Self::LowestBetweenUp => "Lowest in between, up",
            Self::LowestBetweenUpAndDown => "Lowest in between, up and down",
            Self::HighestBetweenUp => "Highest in between, up",
            Self::HighestBetweenUpAndDown => "Highest in between, up and down",
            Self::AsWritten => "As written",
            Self::AllTogether => "All together",
            Self::Random => "Random",
            Self::RandomNoRepeats => "Random, no repeats",
            Self::SameRandom => "One random order",
        }
    }
}

/// From one end to the other and back, without playing an end twice.
fn there_and_back(run: Vec<usize>) -> Vec<usize> {
    let inner = run.len().saturating_sub(1).max(1);
    let back = run[..inner].iter().skip(1).rev().copied();
    let back: Vec<_> = back.collect();
    [run, back].concat()
}

/// Every place from 0 to `count`, in an order of chance.
pub fn shuffled(count: usize, random: &mut Random) -> Vec<usize> {
    let mut places: Vec<_> = (0..count).collect();
    for i in (1..count).rev() {
        places.swap(i, random.below(i as u64 + 1) as usize);
    }
    places
}

/// One time through an order of `count` notes, which are counted from the lowest, or from
/// the first for [`Order::AsWritten`]. Each step is the notes that sound at once. `random`
/// changes from one time to the next, and `seed` stays.
pub fn pass(order: Order, count: usize, random: &mut Random, seed: u64) -> Vec<Vec<usize>> {
    if count == 0 {
        return Vec::new();
    }
    let top = count - 1;
    let up: Vec<_> = (0..count).collect();
    let down: Vec<_> = up.iter().rev().copied().collect();
    let outside_in = || {
        let places = (0..count).map(|i| if i % 2 == 0 { i / 2 } else { top - i / 2 });
        places.collect::<Vec<_>>()
    };
    // Every other step is the same note.
    let between = |note: usize, others: Vec<usize>| {
        let pairs = others.into_iter().flat_map(|other| [note, other]);
        pairs.collect::<Vec<_>>()
    };
    let above: Vec<_> = (1..count).collect();
    let below: Vec<_> = (0..top).collect();
    let flat = match order {
        Order::Up | Order::AsWritten => up,
        Order::Down => down,
        Order::UpAndDown => there_and_back(up),
        Order::DownAndUp => there_and_back(down),
        Order::UpAndDownTwice => [up, down].concat(),
        Order::DownAndUpTwice => [down, up].concat(),
        Order::OutsideIn => outside_in(),
        Order::InsideOut => outside_in().into_iter().rev().collect(),
        Order::OutsideInAndBack => there_and_back(outside_in()),
        Order::LowestBetweenUp if count > 1 => between(0, above),
        Order::LowestBetweenUpAndDown if count > 1 => between(0, there_and_back(above)),
        // The note that comes between is the second of each pair.
        Order::HighestBetweenUp if count > 1 => {
            below.into_iter().flat_map(|other| [other, top]).collect()
        }
        Order::HighestBetweenUpAndDown if count > 1 => {
            let others = there_and_back(below).into_iter();
            others.flat_map(|other| [other, top]).collect()
        }
        Order::LowestBetweenUp
        | Order::LowestBetweenUpAndDown
        | Order::HighestBetweenUp
        | Order::HighestBetweenUpAndDown => up,
        Order::AllTogether => return vec![up],
        Order::Random => up
            .iter()
            .map(|_| random.below(count as u64) as usize)
            .collect(),
        Order::RandomNoRepeats => shuffled(count, random),
        Order::SameRandom => shuffled(count, &mut Random(seed)),
    };
    flat.into_iter().map(|place| vec![place]).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pattern {
    pub order: Order,
    /// The length of each step.
    pub each: GridSize,
    /// How long each note lasts, in percent of a step.
    pub length: u32,
    /// Steps, as [`steps_from`] counts them, and how many times to move by that before going back.
    pub climb: i32,
    pub climbs: u32,
}

impl Default for Pattern {
    fn default() -> Self {
        Self {
            order: Order::Up,
            each: GridSize::Sixteenth,
            length: 100,
            climb: 12,
            climbs: 0,
        }
    }
}

/// What Split cuts a note into.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cuts {
    #[default]
    Parts,
    GridLines,
}

impl Cuts {
    pub const ALL: [Self; 2] = [Self::Parts, Self::GridLines];

    pub fn name(self) -> &'static str {
        match self {
            Self::Parts => "Equal parts",
            Self::GridLines => "At the grid lines",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Split {
    pub cuts: Cuts,
    pub parts: u32,
    /// One bit for each box.
    pub on: u16,
    pub long: u16,
    /// How many times as long as the others a long part lasts.
    pub long_lasts: u32,
    pub vary: u32,
}

impl Default for Split {
    fn default() -> Self {
        Self {
            cuts: Cuts::Parts,
            parts: 4,
            on: u16::MAX,
            long: 0,
            long_lasts: 2,
            vary: 0,
        }
    }
}

impl Split {
    /// How many boxes show.
    pub fn boxes(&self) -> u32 {
        match self.cuts {
            Cuts::Parts => self.parts.min(BOXES),
            Cuts::GridLines => BOXES,
        }
    }

    fn is_on(&self, part: usize) -> bool {
        self.on >> (part % BOXES as usize) & 1 == 1
    }

    /// How many shares of the time a part gets.
    fn weight(&self, part: usize) -> i64 {
        if self.long >> (part % BOXES as usize) & 1 == 1 {
            i64::from(self.long_lasts)
        } else {
            1
        }
    }
}

/// `notes` are in order of start.
pub(super) fn pattern(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    pattern: Pattern,
    random: &mut Random,
) -> Change {
    let mut change = Change {
        removed: notes.iter().map(|(id, _)| *id).collect(),
        ..Change::default()
    };
    let end_of = |note: &Note| note.end().min(chosen.end);
    let first = notes.first().map_or(0, |(_, note)| note.start);
    let last = notes.iter().map(|(_, note)| end_of(note)).max();
    let step = pattern.each.ticks();
    let length = (step * i64::from(pattern.length) / 100).max(1);
    // The notes that sound, in order of start, and as the order counts them.
    let mut found: Vec<NoteId> = Vec::new();
    let mut counted: Vec<Note> = Vec::new();
    let mut waiting = VecDeque::new();
    // Times through the order since the sounding notes changed.
    let mut passes = 0;
    let mut time = first;
    while time < last.unwrap_or(first) && change.added.len() <= Song::MOST_NOTES {
        let now = notes
            .iter()
            .take_while(|(_, note)| note.start <= time)
            .filter(|(_, note)| end_of(note) > time);
        if !now.clone().map(|(id, _)| *id).eq(found.iter().copied()) {
            found = now.clone().map(|(id, _)| *id).collect();
            counted = now.map(|(_, note)| *note).collect();
            if pattern.order != Order::AsWritten {
                counted.sort_by_key(|note| (note.pitch, note.start));
            }
            waiting.clear();
            passes = 0;
        }
        if !counted.is_empty() {
            if waiting.is_empty() {
                waiting.extend(pass(pattern.order, counted.len(), random, chosen.seed));
                passes += 1;
            }
            let climbed = (passes - 1) % (pattern.climbs + 1);
            for place in waiting.pop_front().unwrap_or_default() {
                let note = counted[place];
                if let Some(pitch) =
                    steps_from(chosen.key, note.pitch, pattern.climb * climbed as i32)
                {
                    change.added.push(Note {
                        pitch,
                        start: time,
                        length: length.min(chosen.end - time),
                        velocity: note.velocity,
                    });
                }
            }
        }
        time += step;
    }
    change
}

/// Where the parts of a span begin and end, and how many shares each gets.
fn parts(split: &Split, count: u32, start: i64, length: i64) -> Vec<i64> {
    let weights = (0..count as usize).map(|part| split.weight(part));
    let total: i64 = weights.clone().sum();
    let mut shares = 0;
    let after = weights.map(|weight| {
        shares += weight;
        start + length * shares / total
    });
    [start].into_iter().chain(after).collect()
}

/// The edges of the parts that a note is cut into.
fn edges(split: &Split, chosen: &Chosen, start: i64, length: i64) -> (Vec<i64>, bool) {
    let end = start + length;
    match split.cuts {
        Cuts::GridLines => {
            let mut edges = vec![start];
            let mut line = chosen.grid.before(start) + chosen.grid.ticks();
            while line < end {
                let before = edges.last().copied().unwrap_or(start);
                if line - before >= SHORTEST_PART && end - line >= SHORTEST_PART {
                    edges.push(line);
                }
                line += chosen.grid.ticks();
            }
            edges.push(end);
            (edges, false)
        }
        Cuts::Parts => {
            let mut count = split.parts.max(1);
            let long_enough = |count| {
                let edges = parts(split, count, start, length);
                edges.windows(2).all(|two| two[1] - two[0] >= SHORTEST_PART)
            };
            while count > 1 && !long_enough(count) {
                count -= 1;
            }
            (parts(split, count, start, length), count < split.parts)
        }
    }
}

/// Moves each edge between two parts by up to half of the shorter part beside it.
fn vary(edges: &mut [i64], percent: u32, random: &mut Random) {
    let old = edges.to_vec();
    for i in 1..edges.len().saturating_sub(1) {
        let shorter = (old[i] - old[i - 1]).min(old[i + 1] - old[i]);
        let by = random.around(shorter / 2 * i64::from(percent) / 100);
        let first = edges[i - 1] + SHORTEST_PART;
        let last = old[i + 1] - SHORTEST_PART;
        edges[i] = (old[i] + by).min(last).max(first.min(last));
    }
}

pub(super) fn split(
    notes: &[(NoteId, Note)],
    chosen: &Chosen,
    split: Split,
    random: &mut Random,
) -> Change {
    // Where the hits on each pitch are, which a hit's space runs to.
    let mut hits = BTreeSet::new();
    if chosen.drums {
        let all = chosen.notes.iter().chain(chosen.others);
        hits = all.map(|(_, note)| (note.pitch, note.start)).collect();
    }
    let mut change = Change::default();
    for (id, note) in notes {
        if change.added.len() > Song::MOST_NOTES {
            break;
        }
        let space = if chosen.drums {
            let after = (note.pitch, note.start + 1)..=(note.pitch, i64::MAX);
            let next = hits
                .range(after)
                .next()
                .map(|(_, start)| start - note.start);
            next.unwrap_or(i64::MAX).min(chosen.grid.ticks())
        } else {
            note.length
        };
        let space = space.min(chosen.end - note.start);
        let (mut edges, fewer) = edges(&split, chosen, note.start, space);
        if fewer {
            change.notice = Some(TOO_SHORT);
        }
        if edges.len() == 2 && split.is_on(0) {
            change.made.push((*id, Some(*note)));
            continue;
        }
        vary(&mut edges, split.vary, random);
        let on = edges
            .windows(2)
            .enumerate()
            .filter(|(i, _)| split.is_on(*i));
        let mut new = on.map(|(_, two)| {
            let length = two[1] - two[0];
            Note {
                start: two[0],
                length: if chosen.drums {
                    length.min(HIT)
                } else {
                    length
                },
                ..*note
            }
        });
        // The first part is the note itself, and the others are new.
        match new.next() {
            Some(first) => change.made.push((*id, Some(first))),
            None => change.removed.push(*id),
        }
        change.added.extend(new);
    }
    change
}

/// The commands that make the chosen notes of each pitch one, from the first start to the
/// last end. A note that is not chosen stops the join there.
pub fn join(all: &[(NoteId, Note)], chosen: &BTreeSet<NoteId>) -> Vec<Command> {
    let mut pitches: BTreeMap<u8, Vec<(NoteId, Note)>> = BTreeMap::new();
    for &(id, note) in all {
        pitches.entry(note.pitch).or_default().push((id, note));
    }
    let mut commands = Vec::new();
    for notes in pitches.values_mut() {
        notes.sort_by_key(|(_, note)| note.start);
        for run in notes.split(|(id, _)| !chosen.contains(id)) {
            let [(id, first), rest @ ..] = run else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            let end = run.iter().map(|(_, note)| note.end()).max();
            let length = end.unwrap_or(first.end()) - first.start;
            commands.extend(rest.iter().map(|(id, _)| Command::RemoveNote(*id)));
            commands.push(Command::ChangeNote(*id, Note { length, ..*first }));
        }
    }
    commands
}

#[cfg(test)]
mod tests;
