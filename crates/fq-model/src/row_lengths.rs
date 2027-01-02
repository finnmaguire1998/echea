//! Drum rows that repeat after their own length, inside a part.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::{Note, NoteId};

/// A note as it is heard in one time round a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowNote {
    /// That of the hit that it repeats.
    pub id: NoteId,
    pub note: Note,
    /// Which time this is that the hit is heard. 0 for the first.
    pub repeat: u32,
}

/// The notes of one time round a part, whose content goes round over `part`. `rows` gives the
/// length of each row that has its own, by pitch.
///
/// Such a row plays the hits before its length, over and over, and not those after it. It
/// starts again with the part, unless `before` says how many ticks it has already gone round
/// for. Notes that start outside `part`, and rows without a length, are as they are.
pub fn written_out(
    notes: impl IntoIterator<Item = (NoteId, Note)>,
    rows: &BTreeMap<u8, i64>,
    part: Range<i64>,
    before: i64,
) -> Vec<RowNote> {
    let mut heard = Vec::new();
    for (id, note) in notes {
        let length = rows.get(&note.pitch).copied().filter(|length| *length > 0);
        let row = length.filter(|_| part.contains(&note.start));
        let Some(length) = row else {
            heard.push(RowNote {
                id,
                note,
                repeat: 0,
            });
            continue;
        };
        let place = note.start - part.start;
        if place >= length {
            continue;
        }
        let first = (place - before).rem_euclid(length);
        let starts = (part.start + first..part.end).step_by(length as usize);
        for (repeat, start) in starts.enumerate() {
            let note = Note {
                start,
                length: note.length.min(length),
                ..note
            };
            let repeat = repeat as u32;
            heard.push(RowNote { id, note, repeat });
        }
    }
    heard
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: i64 = fq_time::TICKS_PER_SIXTEENTH;

    fn hit(id: u64, pitch: u8, step: i64) -> (NoteId, Note) {
        let note = Note {
            pitch,
            start: step * STEP,
            length: STEP,
            velocity: 100,
        };
        (NoteId::new(id), note)
    }

    fn steps(heard: &[RowNote], pitch: u8) -> Vec<i64> {
        let heard = heard.iter().filter(|heard| heard.note.pitch == pitch);
        let mut steps: Vec<_> = heard.map(|heard| heard.note.start / STEP).collect();
        steps.sort_unstable();
        steps
    }

    fn row(pitch: u8, length: i64) -> BTreeMap<u8, i64> {
        BTreeMap::from([(pitch, length * STEP)])
    }

    #[test]
    fn a_row_of_7_steps_in_a_part_of_32_is_heard_at_1_8_15_22_and_29() {
        let heard = written_out([hit(1, 42, 0)], &row(42, 7), 0..32 * STEP, 0);
        assert_eq!(steps(&heard, 42), [0, 7, 14, 21, 28]);
        let repeats: Vec<_> = heard.iter().map(|heard| heard.repeat).collect();
        assert_eq!(repeats, [0, 1, 2, 3, 4]);
        assert!(heard.iter().all(|heard| heard.id == NoteId::new(1)));
    }

    #[test]
    fn hits_past_the_length_are_silent_and_other_rows_are_as_they_are() {
        let notes = [hit(1, 42, 1), hit(2, 42, 9), hit(3, 36, 9)];
        let heard = written_out(notes, &row(42, 8), 0..16 * STEP, 0);
        assert_eq!(steps(&heard, 42), [1, 9]);
        assert!(heard.iter().all(|heard| heard.id != NoteId::new(2)));
        assert_eq!(steps(&heard, 36), [9]);
    }

    #[test]
    fn a_row_that_keeps_going_carries_on_where_the_last_time_round_left_it() {
        // The part is 16 steps and the row 7, so the second time round starts 2 steps into
        // the row's third turn.
        let heard = written_out([hit(1, 42, 0)], &row(42, 7), 0..16 * STEP, 16 * STEP);
        assert_eq!(steps(&heard, 42), [5, 12]);
    }

    #[test]
    fn rows_count_from_where_the_part_starts_to_go_round() {
        let notes = [hit(1, 42, 0), hit(2, 42, 4)];
        let heard = written_out(notes, &row(42, 4), 4 * STEP..16 * STEP, 0);
        // The hit before that is a pickup, and plays once.
        assert_eq!(steps(&heard, 42), [0, 4, 8, 12]);
    }

    #[test]
    fn a_long_hit_ends_before_it_plays_again() {
        let mut long = hit(1, 42, 0);
        long.1.length = 10 * STEP;
        let heard = written_out([long], &row(42, 4), 0..8 * STEP, 0);
        assert!(heard.iter().all(|heard| heard.note.length == 4 * STEP));
    }
}
