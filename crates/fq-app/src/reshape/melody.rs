//! New melody, which writes one note at a time in the key of the part.

use fq_model::{Note, Song};
use fq_time::grid::GridSize;

use super::{Change, Chosen, Random};

#[cfg(test)]
mod tests;

/// The lengths that the notes can have. Each goes a whole number of times into the next.
pub const LENGTHS: [GridSize; 6] = [
    GridSize::ThirtySecond,
    GridSize::Sixteenth,
    GridSize::Eighth,
    GridSize::Quarter,
    GridSize::Half,
    GridSize::Bar,
];

/// What the melody may be like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Melody {
    /// The lowest and highest pitch, where 60 is middle C (C4).
    pub lowest: u8,
    pub highest: u8,
    pub shortest: GridSize,
    pub longest: GridSize,
    /// The least and most loudness.
    pub softest: u8,
    pub loudest: u8,
    /// How much of the time sounds, in percent.
    pub full: u32,
}

impl Default for Melody {
    fn default() -> Self {
        Self {
            lowest: 48,
            highest: 72,
            shortest: GridSize::Sixteenth,
            longest: GridSize::Quarter,
            softest: 70,
            loudest: 110,
            full: 50,
        }
    }
}

/// How far along the notes of the key the next one goes. Mostly to a neighbour, and now
/// and then a leap.
const MOVES: [i64; 18] = [-4, -3, -2, -2, -1, -1, -1, -1, 0, 0, 1, 1, 1, 1, 2, 2, 3, 4];

const NO_PITCH: &str = "No note of the key is that low and that high.";
const NO_TIME: &str = "The chosen time is too short for a note.";

/// The time that a tool which writes notes fills: from the first of the notes that were
/// picked out to the last of them, or the whole part.
pub fn span(chosen: &Chosen) -> (i64, i64) {
    if !chosen.picked || chosen.notes.is_empty() {
        return (0, chosen.end);
    }
    let starts = chosen.notes.iter().map(|(_, note)| note.start);
    let ends = chosen.notes.iter().map(|(_, note)| note.end());
    (
        starts.min().unwrap_or(0),
        ends.max().unwrap_or(chosen.end).min(chosen.end),
    )
}

/// It writes one note at a time, so whatever else is in that time goes.
pub(super) fn clear(chosen: &Chosen, from: i64, to: i64, change: &mut Change) {
    for (id, note) in chosen.notes.iter().chain(chosen.others) {
        if (from..to).contains(&note.start) {
            change.removed.push(*id);
        } else if note.start < from && note.end() > from {
            let length = from - note.start;
            change.made.push((*id, Some(Note { length, ..*note })));
        }
    }
}

/// A new melody in place of what is in its time.
pub(super) fn melody(chosen: &Chosen, melody: Melody, random: &mut Random) -> Change {
    let mut change = Change::default();
    let Some(key) = chosen.key else {
        return change;
    };
    let (from, to) = span(chosen);
    let lowest = melody.lowest.min(melody.highest);
    let highest = melody.lowest.max(melody.highest);
    let pitches: Vec<u8> = (lowest..=highest).filter(|p| key.contains(*p)).collect();
    let shortest = melody.shortest.ticks().min(melody.longest.ticks());
    let longest = melody.shortest.ticks().max(melody.longest.ticks());
    if pitches.is_empty() {
        change.notice = Some(NO_PITCH);
        return change;
    }
    if to - from < shortest {
        change.notice = Some(NO_TIME);
        return change;
    }
    clear(chosen, from, to, &mut change);
    // It starts on the key's first note, if that is low and high enough.
    let home: Vec<usize> = (0..pitches.len())
        .filter(|i| pitches[*i] % 12 == key.root())
        .collect();
    let mut place = match home.len() {
        0 => random.below(pitches.len() as u64) as usize,
        homes => home[random.below(homes as u64) as usize],
    } as i64;
    let last = pitches.len() as i64 - 1;
    let softest = melody.softest.min(melody.loudest);
    let loudest = melody.softest.max(melody.loudest);
    let mut at = from;
    // The song would refuse more notes than this, so there is no need to go on.
    while at + shortest <= to && change.added.len() <= Song::MOST_NOTES {
        // A longer note starts only where one of its length would.
        let lengths: Vec<i64> = LENGTHS
            .iter()
            .map(|size| size.ticks())
            .filter(|length| (shortest..=longest).contains(length))
            .filter(|length| at + length <= to && (at - from) % length == 0)
            .collect();
        let length = match lengths.len() {
            0 => shortest,
            count => lengths[random.below(count as u64) as usize],
        };
        if random.below(100) < u64::from(melody.full) {
            change.added.push(Note {
                pitch: pitches[place as usize],
                start: at,
                length,
                velocity: softest + random.below(u64::from(loudest - softest) + 1) as u8,
            });
            let next = place + MOVES[random.below(MOVES.len() as u64) as usize];
            // It turns back at the lowest and the highest.
            let turned = if next < 0 {
                -next
            } else if next > last {
                2 * last - next
            } else {
                next
            };
            place = turned.clamp(0, last);
        }
        at += length;
    }
    change
}
