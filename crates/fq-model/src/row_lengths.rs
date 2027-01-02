//! Drum rows that repeat after their own length, inside a part.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::{Clip, ClipId, ClipTimes, Command, EditError, MIDI_MAX, Note, NoteId, Song};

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

/// The rows of a part that have their own length.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Rows {
    pub lengths: BTreeMap<u8, i64>,
    /// `None` while every row starts again with the part. With a number, they carry on, as if
    /// they had already gone round for that many ticks when the clip starts.
    pub keep_going: Option<i64>,
}

impl Rows {
    pub fn check(&self) -> Result<(), EditError> {
        let fits = |length: &i64| (ClipTimes::SHORTEST..=Song::LONGEST).contains(length);
        let before = self.keep_going.unwrap_or(0);
        let rows_fit = self.lengths.keys().all(|pitch| *pitch <= MIDI_MAX);
        if !rows_fit || !self.lengths.values().all(fits) || !(0..=Song::LONGEST).contains(&before) {
            return Err(EditError::OutOfRange);
        }
        Ok(())
    }
}

impl Clip {
    /// How long a row is, if it has its own length.
    pub fn row_length(&self, pitch: u8) -> Option<i64> {
        self.rows.lengths.get(&pitch).copied()
    }

    /// The rows that have their own length, by pitch.
    pub fn row_lengths(&self) -> &BTreeMap<u8, i64> {
        &self.rows.lengths
    }

    /// See [`Command::SetKeepGoing`].
    pub fn keep_going(&self) -> Option<i64> {
        self.rows.keep_going
    }

    /// The same clip with these rows. Checked when the clip joins a song.
    pub fn with_rows(
        mut self,
        lengths: impl IntoIterator<Item = (u8, i64)>,
        keep_going: Option<i64>,
    ) -> Self {
        self.rows = Rows {
            lengths: lengths.into_iter().collect(),
            keep_going,
        };
        self
    }

    /// How many ticks the rows have gone round for when a pass starts, counting passes from 0.
    fn gone_round(&self, pass: usize) -> i64 {
        let turns = (pass as i64).saturating_mul(self.times.loop_length);
        let before = self.rows.keep_going;
        before.map_or(0, |before| before.saturating_add(turns))
    }

    /// These notes of the clip as one pass through it hears them. See [`written_out`].
    pub fn round(
        &self,
        notes: impl IntoIterator<Item = (NoteId, Note)>,
        pass: usize,
    ) -> Vec<RowNote> {
        let part = self.times.loop_start..self.times.content_end();
        written_out(notes, &self.rows.lengths, part, self.gone_round(pass))
    }

    /// The pass that is under way this many ticks after the clip starts.
    pub(crate) fn pass_at(&self, place: i64) -> usize {
        let first = self.times.content_end() - self.times.offset;
        if place < first {
            0
        } else {
            1 + ((place - first) / self.times.loop_length.max(1)) as usize
        }
    }

    /// How many notes one pass plays, at most.
    pub(crate) fn notes_in_a_pass(&self) -> u64 {
        if self.rows.lengths.is_empty() {
            return self.note_count() as u64;
        }
        let part = self.times.loop_length;
        let copies = |(_, note): (NoteId, Note)| {
            let row = self.row_length(note.pitch);
            let place = note.start - self.times.loop_start;
            match row {
                Some(length) if (0..part).contains(&place) => {
                    if place >= length {
                        0
                    } else {
                        (part as u64).div_ceil(length.max(1) as u64)
                    }
                }
                _ => 1,
            }
        };
        self.notes().map(copies).sum()
    }
}

impl Song {
    /// See [`Command::SetRowLength`].
    pub(crate) fn set_row_length(
        &mut self,
        id: ClipId,
        pitch: u8,
        length: Option<i64>,
    ) -> Result<Command, EditError> {
        let clip = self.clip(id).ok_or(EditError::MissingClip)?;
        let old = clip.row_length(pitch);
        let mut new = clip.clone();
        match length {
            Some(length) => new.rows.lengths.insert(pitch, length),
            None => new.rows.lengths.remove(&pitch),
        };
        new.rows.check()?;
        self.check_heard(new.heard().saturating_sub(clip.heard()))?;
        self.clip_mut(id)?.rows = new.rows;
        Ok(Command::SetRowLength(id, pitch, old))
    }

    /// See [`Command::SetKeepGoing`].
    pub(crate) fn set_keep_going(
        &mut self,
        id: ClipId,
        keep_going: Option<i64>,
    ) -> Result<Command, EditError> {
        let mut rows = self.clip(id).ok_or(EditError::MissingClip)?.rows.clone();
        let old = std::mem::replace(&mut rows.keep_going, keep_going);
        rows.check()?;
        self.clip_mut(id)?.rows = rows;
        Ok(Command::SetKeepGoing(id, old))
    }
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

    #[test]
    fn a_row_length_is_counted_undone_and_kept_by_a_copy() {
        let bar = fq_time::bar_start(2);
        let clip = Clip::new(ClipTimes::new(0, bar)).with_notes([(
            NoteId::new(0),
            Note {
                pitch: 42,
                start: 0,
                length: ClipTimes::SHORTEST,
                velocity: 100,
            },
        )]);
        assert_eq!(clip.heard(), 1);
        let seven = clip.with_rows([(42, 7 * ClipTimes::SHORTEST)], None);
        assert_eq!(seven.heard(), 5);
        assert_eq!(seven.check(), Ok(()));
        assert_eq!(seven.clone().with_rows([(42, 1)], None).check(), Err(EditError::OutOfRange));
    }

    #[test]
    fn rows_that_keep_going_start_each_pass_where_the_last_left_off() {
        let step = ClipTimes::SHORTEST;
        let times = ClipTimes::new(0, 16 * step).with_edges(0, 48 * step).unwrap();
        let note = Note {
            pitch: 42,
            start: 0,
            length: step,
            velocity: 100,
        };
        let clip = Clip::new(times).with_rows([(42, 7 * step)], Some(0));
        let starts = |pass| -> Vec<i64> {
            let round = clip.round([(NoteId::new(0), note)], pass);
            round.iter().map(|heard| heard.note.start / step).collect()
        };
        assert_eq!(starts(0), [0, 7, 14]);
        assert_eq!(starts(1), [5, 12]);
        assert_eq!(starts(2), [3, 10]);
        assert_eq!(clip.pass_at(0), 0);
        assert_eq!(clip.pass_at(16 * step), 1);
        assert_eq!(clip.pass_at(47 * step), 2);
    }
}
