//! Playing a part's rhythm with one key: each tap plays the part's next note or chord, and the
//! notes take the time, length and force of the taps. Pitches and their order never change,
//! and no note is lost.

use fq_model::{Note, NoteId};

/// One key going down and coming up. Times are in ticks of the clip's content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tap {
    pub start: i64,
    /// `None` while the key is held.
    pub end: Option<i64>,
    pub velocity: u8,
}

/// The notes of a part as they are tapped in, one chord after another.
#[derive(Clone, Debug)]
pub struct Tapping {
    /// The notes that start together are one group. In order of time.
    groups: Vec<Vec<(NoteId, Note)>>,
    taps: Vec<Tap>,
}

impl Tapping {
    pub fn new(notes: impl IntoIterator<Item = (NoteId, Note)>) -> Self {
        let mut notes: Vec<_> = notes.into_iter().collect();
        notes.sort_by_key(|(id, note)| (note.start, note.pitch, *id));
        let groups = notes
            .chunk_by(|(_, a), (_, b)| a.start == b.start)
            .map(<[_]>::to_vec)
            .collect();
        Self {
            groups,
            taps: Vec::new(),
        }
    }

    /// How many chords have been tapped, and how many there are.
    pub fn progress(&self) -> (usize, usize) {
        (self.taps.len(), self.groups.len())
    }

    /// The pitches that a tap at this time would play, and moves on. Nothing once every note
    /// has had its tap, so more taps change nothing.
    pub fn press(&mut self, at: i64, velocity: u8) -> Vec<u8> {
        let Some(group) = self.groups.get(self.taps.len()) else {
            return Vec::new();
        };
        self.taps.push(Tap {
            start: at,
            end: None,
            velocity,
        });
        group.iter().map(|(_, note)| note.pitch).collect()
    }

    /// The key that made tap number `tap` came up. Taps count from 0.
    pub fn release(&mut self, tap: usize, at: i64) {
        if let Some(tap) = self.taps.get_mut(tap) {
            tap.end.get_or_insert(at);
        }
    }

    /// Every note where the taps put it, in a part whose content ends at `end`.
    ///
    /// A tapped chord takes the tap's start, length and force. Chords without a tap keep
    /// theirs, and move later together if the taps have overtaken them. Where two notes of
    /// one pitch would overlap, the earlier one is cut.
    pub fn result(&self, end: i64) -> Vec<(NoteId, Note)> {
        let mut starts: Vec<i64> = Vec::with_capacity(self.groups.len());
        let count = self.groups.len() as i64;
        let mut later_by = None;
        for (index, group) in self.groups.iter().enumerate() {
            // Room is left for one tick each for the chords still to come.
            let latest = end.saturating_sub(count - index as i64).max(index as i64);
            let after = starts.last().map_or(0, |last| last + 1);
            let own = group.first().map_or(0, |(_, note)| note.start);
            let wanted = match self.taps.get(index) {
                Some(tap) => tap.start,
                None => {
                    let later_by = *later_by.get_or_insert((after - own).max(0));
                    own.saturating_add(later_by)
                }
            };
            starts.push(wanted.clamp(after, latest.max(after)));
        }

        let mut notes: Vec<(NoteId, Note)> = Vec::new();
        for (index, group) in self.groups.iter().enumerate() {
            let Some(&start) = starts.get(index) else {
                continue;
            };
            let tap = self.taps.get(index);
            for &(id, note) in group {
                let mut note = Note { start, ..note };
                if let Some(tap) = tap {
                    note.velocity = tap.velocity;
                    // A key that is still held lasts as long as the note did.
                    let length = tap.end.map_or(note.length, |end| end - tap.start);
                    note.length = length.max(1);
                }
                note.length = note.length.min(end.saturating_sub(start)).max(1);
                notes.push((id, note));
            }
        }
        cut_overlaps(&mut notes);
        notes
    }
}

/// Cuts each note where the next one of its pitch starts. Starts of one pitch all differ.
fn cut_overlaps(notes: &mut [(NoteId, Note)]) {
    let mut next = [None::<i64>; 128];
    for (_, note) in notes.iter_mut().rev() {
        let next = &mut next[usize::from(note.pitch & 127)];
        if let Some(start) = *next {
            note.length = note.length.min(start - note.start).max(1);
        }
        *next = Some(note.start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const END: i64 = 1_000;

    fn note(id: u64, pitch: u8, start: i64, length: i64) -> (NoteId, Note) {
        let note = Note {
            pitch,
            start,
            length,
            velocity: 100,
        };
        (NoteId::new(id), note)
    }

    fn tap(tapping: &mut Tapping, start: i64, end: i64, velocity: u8) -> Vec<u8> {
        let index = tapping.progress().0;
        let pitches = tapping.press(start, velocity);
        tapping.release(index, end);
        pitches
    }

    fn shapes(notes: &[(NoteId, Note)]) -> Vec<(u8, i64, i64, u8)> {
        (notes.iter())
            .map(|(_, n)| (n.pitch, n.start, n.length, n.velocity))
            .collect()
    }

    fn part() -> Tapping {
        Tapping::new([
            note(3, 64, 200, 50),
            note(1, 60, 0, 50),
            note(2, 67, 0, 50),
            note(4, 60, 400, 50),
        ])
    }

    #[test]
    fn each_tap_plays_the_next_note_or_chord_and_gives_it_its_time_and_force() {
        let mut tapping = part();
        assert_eq!(tap(&mut tapping, 10, 40, 80), [60, 67]);
        assert_eq!(tap(&mut tapping, 250, 260, 90), [64]);
        assert_eq!(tap(&mut tapping, 390, 500, 127), [60]);
        let expected = [
            (60, 10, 30, 80),
            (67, 10, 30, 80),
            (64, 250, 10, 90),
            (60, 390, 110, 127),
        ];
        assert_eq!(shapes(&tapping.result(END)), expected);
    }

    #[test]
    fn too_few_taps_lose_no_notes_and_keep_the_order() {
        let mut tapping = part();
        tap(&mut tapping, 300, 320, 80);
        // The chords that were not tapped follow, as far apart as they were.
        let expected = [
            (60, 300, 20, 80),
            (67, 300, 20, 80),
            (64, 301, 50, 100),
            (60, 501, 50, 100),
        ];
        assert_eq!(shapes(&tapping.result(END)), expected);
    }

    #[test]
    fn taps_that_have_not_overtaken_the_rest_leave_it_where_it_is() {
        let mut tapping = part();
        tap(&mut tapping, 100, 120, 80);
        let starts: Vec<_> = tapping.result(END).iter().map(|(_, n)| n.start).collect();
        assert_eq!(starts, [100, 100, 200, 400]);
    }

    #[test]
    fn taps_too_many_play_nothing_and_change_nothing() {
        let mut tapping = part();
        for at in [0, 200, 400] {
            tap(&mut tapping, at, at + 50, 100);
        }
        let done = tapping.result(END);
        assert_eq!(tap(&mut tapping, 900, 950, 1), [] as [u8; 0]);
        assert_eq!(tapping.result(END), done);
        assert_eq!(tapping.progress(), (3, 3));
    }

    #[test]
    fn an_early_tap_cuts_the_note_of_that_pitch_before_it() {
        let mut tapping = Tapping::new([note(1, 60, 0, 100), note(2, 60, 500, 100)]);
        tap(&mut tapping, 0, 400, 100);
        tap(&mut tapping, 300, 350, 100);
        let expected = [(60, 0, 300, 100), (60, 300, 50, 100)];
        assert_eq!(shapes(&tapping.result(END)), expected);
    }

    #[test]
    fn taps_at_one_time_or_at_the_end_of_the_part_still_keep_every_note_in_order() {
        let mut tapping = part();
        for _ in 0..3 {
            tap(&mut tapping, END + 5, END + 10, 100);
        }
        let result = tapping.result(END);
        let starts: Vec<_> = result.iter().map(|(_, n)| n.start).collect();
        assert_eq!(starts, [997, 997, 998, 999]);
        assert!(result.iter().all(|(_, n)| n.end() <= END && n.length > 0));
    }

    #[test]
    fn a_key_still_held_when_it_is_kept_lasts_as_long_as_the_note_did() {
        let mut tapping = part();
        tapping.press(20, 70);
        let first = shapes(&tapping.result(END))[0];
        assert_eq!(first, (60, 20, 50, 70));
    }
}
