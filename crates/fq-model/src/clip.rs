//! Clips: windows onto their notes, at a place in the song.

use crate::Key;
use std::ops::Range;

use fq_time::TICKS_PER_SIXTEENTH;

use crate::{
    EditError, MIDI_MAX, Note, NoteId, NoteMoves, Song, Timing, moves::Moves, note_moves::ByNote,
    sorted::Sorted,
};

/// Identifies a clip for as long as the song exists. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ClipId(pub(crate) u64);

impl ClipId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// Where a clip is in the song, and which part of its content it plays. All in ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipTimes {
    /// From the start of the song.
    pub start: i64,
    pub length: i64,
    /// The place in the content where the clip begins.
    pub offset: i64,
    /// The content repeats from here...
    pub loop_start: i64,
    /// ...for this long. After the end of the loop comes its start.
    pub loop_length: i64,
}

/// One stretch of content that a clip plays without a jump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pass {
    /// Where it starts in the song.
    pub at: i64,
    pub content: Range<i64>,
}

impl ClipTimes {
    /// No clip or loop is shorter than a sixteenth.
    pub const SHORTEST: i64 = TICKS_PER_SIXTEENTH;

    /// Plays its content once, from the beginning.
    pub fn new(start: i64, length: i64) -> Self {
        Self {
            start,
            length,
            offset: 0,
            loop_start: 0,
            loop_length: length,
        }
    }

    /// The first tick after the clip.
    pub fn end(&self) -> i64 {
        self.start.saturating_add(self.length)
    }

    /// Where the content ends: `loop_start + loop_length`.
    pub fn content_end(&self) -> i64 {
        self.loop_start.saturating_add(self.loop_length)
    }

    /// The place in the content that is heard at a place in the song. `None` outside
    /// the clip.
    pub fn content_at(&self, song: i64) -> Option<i64> {
        if !(self.start..self.end()).contains(&song) {
            return None;
        }
        self.in_content(self.offset.checked_add(song.checked_sub(self.start)?)?)
    }

    /// Moves the edges, but not the content between them. An edge that goes past the
    /// content repeats it, on either side. `None` if the result is not allowed.
    ///
    /// Only the loop can repeat. So if the clip begins before its loop, and the edge
    /// goes back past the beginning of the content, the clip begins in the loop instead.
    pub fn with_edges(&self, start: i64, end: i64) -> Option<Self> {
        self.with_edges_from(start, end, Self::SHORTEST)
    }

    fn with_edges_from(&self, start: i64, end: i64, shortest: i64) -> Option<Self> {
        let moved = start.checked_sub(self.start)?;
        let edges = Self {
            start,
            length: end.checked_sub(start)?,
            offset: self.in_content(self.offset.checked_add(moved)?)?,
            ..*self
        };
        edges.allowed(shortest).then_some(edges)
    }

    /// Slides the content inside the clip, later in the song for a positive `by`, while the
    /// edges stay. What leaves one side comes back from the loop at the other.
    pub fn slipped(&self, by: i64) -> Option<Self> {
        let slipped = Self {
            offset: self.in_content(self.offset.checked_sub(by)?)?,
            ..*self
        };
        slipped.are_allowed().then_some(slipped)
    }

    /// Another part of the content repeats. The clip begins where it did, if that is still
    /// in the content, and otherwise where the repeat does. `None` if that is not allowed.
    pub fn with_repeat(&self, loop_start: i64, loop_length: i64) -> Option<Self> {
        let mut times = Self {
            loop_start,
            loop_length,
            ..*self
        };
        if times.offset >= times.content_end() {
            times.offset = loop_start;
        }
        times.are_allowed().then_some(times)
    }

    /// The clip begins at this place of the content. `None` outside it.
    pub fn starting_at(&self, offset: i64) -> Option<Self> {
        let moved = Self { offset, ..*self };
        moved.are_allowed().then_some(moved)
    }

    /// Brings a place that is outside the content into its loop.
    fn in_content(&self, place: i64) -> Option<i64> {
        if (0..self.content_end()).contains(&place) {
            return Some(place);
        }
        let into_loop = place.checked_sub(self.loop_start)?;
        self.loop_start
            .checked_add(into_loop.checked_rem_euclid(self.loop_length)?)
    }

    /// In order. Together they fill the clip.
    pub fn passes(&self) -> impl Iterator<Item = Pass> + use<> {
        let times = *self;
        let (mut at, mut from) = (times.start, times.offset);
        std::iter::from_fn(move || {
            let length = (times.content_end() - from).min(times.end() - at);
            if length <= 0 {
                return None;
            }
            let pass = Pass {
                at,
                content: from..from + length,
            };
            (at, from) = (at + length, times.loop_start);
            Some(pass)
        })
    }

    /// How many [`passes`](Self::passes) there are, without going through them. Only
    /// for times that are allowed.
    pub(crate) fn pass_count(&self) -> u64 {
        let after_first = self.length - (self.content_end() - self.offset);
        if after_first <= 0 {
            return 1;
        }
        1 + (after_first as u64).div_ceil(self.loop_length as u64)
    }

    /// Whether a clip in a song may have these.
    pub(crate) fn are_allowed(&self) -> bool {
        self.allowed(Self::SHORTEST)
    }

    fn allowed(&self, shortest: i64) -> bool {
        self.start >= 0
            && self.length >= shortest
            && self.end() <= Song::LONGEST
            && self.loop_start >= 0
            && self.loop_length >= shortest
            && self.content_end() <= Song::LONGEST
            && (0..self.content_end()).contains(&self.offset)
    }

    pub(crate) fn overlap(&self, other: &Self) -> bool {
        self.start < other.end() && other.start < self.end()
    }
}

/// The part of the song that repeats while it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopRange {
    pub start: i64,
    pub length: i64,
    pub on: bool,
}

impl LoopRange {
    pub(crate) fn is_allowed(&self) -> bool {
        self.start >= 0
            && self.length >= ClipTimes::SHORTEST
            && self.start.saturating_add(self.length) <= Song::LONGEST
    }
}

/// A window onto some notes, and what the pedal and the wheels did with them. Trimming it hides
/// some, and never removes them.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub(crate) times: ClipTimes,
    notes: Sorted<NoteId, Note>,
    /// The end and id of each of the same notes by its [`place`], to find what is in the way
    /// of another without looking at them all.
    by_place: Sorted<u64, (i64, NoteId)>,
    pub(crate) moves: Moves,
    pub(crate) note_moves: ByNote,
    pub(crate) timing: Option<Timing>,
    /// `None` while it follows the song's.
    key: Option<Option<Key>>,
}

impl Clip {
    /// A clip with nothing in it. Checked when it joins a song.
    pub fn new(times: ClipTimes) -> Self {
        Self {
            times,
            notes: Sorted::new(),
            by_place: Sorted::new(),
            moves: Moves::default(),
            note_moves: ByNote::default(),
            timing: None,
            key: None,
        }
    }

    pub fn times(&self) -> ClipTimes {
        self.times
    }

    /// Its own key, which can be none. `None` while it follows the song's.
    pub fn own_key(&self) -> Option<Option<Key>> {
        self.key
    }

    /// The same clip with this key of its own.
    pub fn with_key(mut self, key: Option<Option<Key>>) -> Self {
        self.key = key;
        self
    }

    pub(crate) fn set_key(&mut self, key: Option<Option<Key>>) -> Option<Option<Key>> {
        std::mem::replace(&mut self.key, key)
    }

    /// Every note, from the oldest to the newest.
    pub fn notes(&self) -> impl Iterator<Item = (NoteId, Note)> + '_ {
        self.notes.iter()
    }

    /// Replaces its notes. Those that keep their id also keep how they move. Checked when the clip joins a song.
    pub fn with_notes(mut self, notes: impl IntoIterator<Item = (NoteId, Note)>) -> Self {
        self.notes = notes.into_iter().collect();
        let places = self.notes.iter();
        self.by_place = places
            .map(|(id, note)| (place(note.pitch, note.start), (note.end(), id)))
            .collect();
        let notes = &self.notes;
        self.note_moves.keep_only(|id| notes.get(id).is_some());
        self
    }

    pub(crate) fn note(&self, id: NoteId) -> Option<Note> {
        self.notes.get(id)
    }

    pub(crate) fn note_count(&self) -> usize {
        self.notes.len()
    }

    /// Adds a note, or replaces the one with this id, which it returns.
    pub(crate) fn insert(&mut self, id: NoteId, note: Note) -> Option<Note> {
        let old = self.notes.insert(id, note);
        if let Some(old) = &old {
            self.by_place.remove(place(old.pitch, old.start));
        }
        let place = place(note.pitch, note.start);
        self.by_place.insert(place, (note.end(), id));
        old
    }

    /// Returns the note and how it moved.
    pub(crate) fn remove(&mut self, id: NoteId) -> (Option<Note>, Option<Box<NoteMoves>>) {
        let old = self.notes.remove(id);
        if let Some(old) = &old {
            self.by_place.remove(place(old.pitch, old.start));
        }
        (old, self.note_moves.remove(id))
    }

    /// Whether `note` could be in this clip under this id.
    pub(crate) fn check_note(&self, id: NoteId, note: &Note) -> Result<(), EditError> {
        if !fits(note) {
            return Err(EditError::OutOfRange);
        }
        // Those here do not overlap, so the last to start before this one ends is also
        // the last to end.
        let mut last = self.by_place.last_before(place(note.pitch, note.end()));
        if let Some((own, (_, other))) = last
            && other == id
        {
            last = self.by_place.last_before(own);
        }
        let overlaps = last
            .is_some_and(|(other, (end, _))| (other >= place(note.pitch, 0)) & (end > note.start));
        if overlaps {
            return Err(EditError::Overlap);
        }
        Ok(())
    }

    /// Whether a clip like this could be in a song, apart from what else is there.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        if !self.times.are_allowed() {
            return Err(EditError::BadTimes);
        }
        if !self.notes.iter().all(|(_, note)| fits(&note)) {
            return Err(EditError::OutOfRange);
        }
        let next = self.by_place.iter().skip(1);
        let mut pairs = self.by_place.iter().zip(next);
        // Notes that start together share a place, so there are fewer places than notes.
        if self.by_place.len() < self.notes.len()
            || pairs.any(|((one, (end, _)), (next, _))| next < end_place(one, end))
        {
            return Err(EditError::Overlap);
        }
        self.moves.check()?;
        self.timing.map_or(Ok(()), Timing::check)?;
        self.check_note_moves()
    }

    /// How many notes it plays, counting repeats. Only for times that are allowed.
    pub(crate) fn heard(&self) -> u64 {
        self.notes.len() as u64 * self.times.pass_count()
    }
}

/// One number for a pitch and a time, in order of pitch and then of time. Different for
/// each, for notes that [fit](fits).
fn place(pitch: u8, time: i64) -> u64 {
    u64::from(pitch) << TIME_BITS | time as u64 & TIME
}

/// The place at another time on the same pitch.
fn end_place(place: u64, time: i64) -> u64 {
    place & !TIME | time as u64 & TIME
}

const TIME_BITS: u32 = 56;
/// The part of a place that is the time.
const TIME: u64 = (1 << TIME_BITS) - 1;

fn fits(note: &Note) -> bool {
    note.pitch <= MIDI_MAX
        && (1..=MIDI_MAX).contains(&note.velocity)
        && note.start >= 0
        && note.length > 0
        && note.end() <= Song::LONGEST
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::random_numbers;

    const STEP: i64 = TICKS_PER_SIXTEENTH;

    /// What each tick of a clip plays, found by playing it.
    fn slowly(times: &ClipTimes) -> Vec<i64> {
        let mut place = times.offset;
        let mut heard = Vec::new();
        for _ in 0..times.length {
            heard.push(place);
            place += 1;
            if place == times.loop_start + times.loop_length {
                place = times.loop_start;
            }
        }
        heard
    }

    fn random_times(below: &mut impl FnMut(u64) -> u64) -> ClipTimes {
        let mut up_to = |most: i64| below(most as u64) as i64;
        let (loop_start, loop_length) = (up_to(3) * up_to(20), 1 + up_to(64));
        ClipTimes {
            start: up_to(200),
            length: 1 + up_to(64),
            offset: up_to(loop_start + loop_length),
            loop_start,
            loop_length,
        }
    }

    #[test]
    fn a_clip_plays_what_going_through_it_tick_by_tick_does() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        for _ in 0..10_000 {
            let times = random_times(&mut below);
            assert!(times.allowed(1), "{times:?}");
            let expected = slowly(&times);

            let song = times.start..times.end();
            let heard: Vec<_> = song.map(|tick| times.content_at(tick).unwrap()).collect();
            assert_eq!(heard, expected, "{times:?}");
            assert_eq!(times.content_at(times.start - 1), None);
            assert_eq!(times.content_at(times.end()), None);

            let mut at = times.start;
            let mut heard = Vec::new();
            for pass in times.passes() {
                assert_eq!(pass.at, at, "{times:?}");
                assert!(!pass.content.is_empty());
                at += pass.content.end - pass.content.start;
                heard.extend(pass.content);
            }
            assert_eq!(heard, expected, "{times:?}");
            assert_eq!(times.pass_count(), times.passes().count() as u64);
        }
    }

    #[test]
    fn moving_the_edges_leaves_the_content_where_it_is() {
        let mut below = random_numbers(0x9E37_79B9_7F4A_7C15);
        for _ in 0..10_000 {
            let times = random_times(&mut below);
            let start = times.start + below(140) as i64 - 70;
            let end = start + below(70) as i64 - 3;
            let edges = times.with_edges_from(start, end, 1);
            if start < 0 || end <= start {
                assert_eq!(edges, None, "{times:?} {start} {end}");
                continue;
            }
            let edges = edges.unwrap();
            assert_eq!((edges.start, edges.end()), (start, end));
            let content = |times: &ClipTimes| (times.loop_start, times.loop_length);
            assert_eq!(content(&edges), content(&times));
            // The same place, one loop at a time.
            let mut offset = times.offset + (start - times.start);
            let goes_back = offset < 0;
            while offset >= times.content_end() {
                offset -= times.loop_length;
            }
            while goes_back && offset < times.loop_start {
                offset += times.loop_length;
            }
            assert_eq!(edges.offset, offset, "{times:?} {start} {end}");

            if goes_back && times.offset < times.loop_start {
                // What is before the loop cannot repeat.
                continue;
            }
            for tick in start.max(times.start)..end.min(times.end()) {
                let (new, old) = (edges.content_at(tick), times.content_at(tick));
                assert_eq!(new, old, "{times:?} {start} {end}");
            }
        }
    }

    #[test]
    fn content_slides_inside_a_clip_and_back() {
        let times = ClipTimes::new(4 * STEP, 8 * STEP);
        let later = times.slipped(2 * STEP).unwrap();
        assert_eq!((later.start, later.length), (times.start, times.length));
        assert_eq!(later.content_at(6 * STEP), Some(0));
        assert_eq!(later.content_at(4 * STEP), Some(6 * STEP));
        assert_eq!(later.slipped(-2 * STEP), Some(times));
    }

    #[test]
    fn a_repeat_and_a_start_can_be_anywhere_in_the_content() {
        let times = ClipTimes::new(0, 8 * STEP);
        let beat = times.with_repeat(2 * STEP, 4 * STEP).unwrap();
        assert_eq!((beat.offset, beat.content_end()), (0, 6 * STEP));
        let from = beat.starting_at(4 * STEP).unwrap();
        assert_eq!(from.content_at(0), Some(4 * STEP));
        assert_eq!(from.content_at(2 * STEP), Some(2 * STEP));
        assert_eq!(beat.starting_at(6 * STEP), None);
        // Where it started is gone, so it starts with the repeat.
        let short = from.with_repeat(0, 2 * STEP).unwrap();
        assert_eq!(short.offset, 0);
        assert_eq!(times.with_repeat(0, STEP - 1), None);
    }

    #[test]
    fn times_outside_the_song_are_not_allowed() {
        let good = ClipTimes {
            start: 0,
            length: 4 * STEP,
            offset: STEP,
            loop_start: STEP,
            loop_length: 2 * STEP,
        };
        let last = ClipTimes {
            start: Song::LONGEST - STEP,
            length: STEP,
            offset: Song::LONGEST - 1,
            loop_start: Song::LONGEST - STEP,
            loop_length: STEP,
        };
        for times in [good, last, ClipTimes::new(0, Song::LONGEST)] {
            assert!(times.are_allowed(), "{times:?}");
        }
        for start in [-1, Song::LONGEST - 4 * STEP + 1, i64::MIN, i64::MAX] {
            assert!(!ClipTimes { start, ..good }.are_allowed(), "{start}");
        }
        for length in [STEP - 1, 0, -STEP, Song::LONGEST + 1, i64::MIN, i64::MAX] {
            assert!(!ClipTimes { length, ..good }.are_allowed(), "{length}");
            let bad = ClipTimes {
                loop_length: length,
                ..good
            };
            assert!(!bad.are_allowed(), "{length}");
        }
        for offset in [-1, 3 * STEP, i64::MIN, i64::MAX] {
            assert!(!ClipTimes { offset, ..good }.are_allowed(), "{offset}");
        }
        for loop_start in [-1, Song::LONGEST - 2 * STEP + 1, i64::MIN, i64::MAX] {
            let bad = ClipTimes { loop_start, ..good };
            assert!(!bad.are_allowed(), "{loop_start}");
        }
        for (start, end) in [
            (0, STEP - 1),
            (-1, STEP),
            (0, Song::LONGEST + 1),
            (i64::MIN, i64::MAX),
            (i64::MAX, i64::MIN),
        ] {
            assert_eq!(good.with_edges(start, end), None, "{start} {end}");
        }
    }

    #[test]
    fn repeats_are_counted_without_going_through_them() {
        let times = ClipTimes::new(0, STEP).with_edges(0, Song::LONGEST);
        assert_eq!(times.unwrap().pass_count(), 16_000);
    }
}
