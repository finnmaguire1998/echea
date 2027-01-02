//! How single notes bend, brighten and swell by themselves.
//!
//! A clip keeps these beside its notes, under the id of the note. So a note that does not move
//! costs nothing more, and [`Note`] stays small enough to copy. Anything else that only some
//! notes have can be kept in the same way. So whether a note is switched off is kept here too,
//! and everything that takes a note's movements along takes that along.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::{Clip, ClipId, Command, EditError, Note, NoteId, Song};

/// Something that changes during one note, while other notes stay as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NoteMoveKind {
    /// In cents, on top of the pitch wheel. 100 of them are a semitone.
    Pitch,
    /// In percent. It opens and closes the filter of a synth.
    Brightness,
    /// In percent, from silent to 6 dB louder.
    Loudness,
    /// How hard its key is pressed after it is down, from 0 to 127 as MIDI counts it. It is there
    /// only if the keyboard tells its keys apart.
    Pressure,
}

impl NoteMoveKind {
    pub const ALL: [Self; 4] = [
        Self::Pitch,
        Self::Brightness,
        Self::Loudness,
        Self::Pressure,
    ];

    /// The values that it can have. 0 is always at rest.
    pub fn values(self) -> RangeInclusive<i16> {
        match self {
            Self::Pitch => -4_800..=4_800,
            Self::Brightness | Self::Loudness => -100..=100,
            Self::Pressure => 0..=127,
        }
    }
}

/// The movements of one note, as a list of points for each kind. A point is a time in ticks
/// from the start of the note, and a value.
///
/// Between points, the value moves in a straight line. Before the first it is already there,
/// and after the last it stays. Without points, it is at rest. Points after the end of the note
/// are not heard, and come back when the note is made longer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteMoves {
    pitch: Vec<(i64, i16)>,
    brightness: Vec<(i64, i16)>,
    loudness: Vec<(i64, i16)>,
    pressure: Vec<(i64, i16)>,
    off: bool,
}

impl NoteMoves {
    /// The most points in one note, with all kinds together.
    pub const MOST: usize = 4_096;

    /// In order of time.
    pub fn points(&self, kind: NoteMoveKind) -> &[(i64, i16)] {
        match kind {
            NoteMoveKind::Pitch => &self.pitch,
            NoteMoveKind::Brightness => &self.brightness,
            NoteMoveKind::Loudness => &self.loudness,
            NoteMoveKind::Pressure => &self.pressure,
        }
    }

    /// Replaces the points of one kind. Checked when the note joins a song.
    pub fn with(mut self, kind: NoteMoveKind, points: Vec<(i64, i16)>) -> Self {
        self.replace(kind, points);
        self
    }

    /// Whether the note is heard. It is unless it was switched off.
    pub fn is_on(&self) -> bool {
        !self.off
    }

    pub fn with_on(mut self, on: bool) -> Self {
        self.off = !on;
        self
    }

    /// Returns the points that were there.
    fn replace(&mut self, kind: NoteMoveKind, points: Vec<(i64, i16)>) -> Vec<(i64, i16)> {
        let old = match kind {
            NoteMoveKind::Pitch => &mut self.pitch,
            NoteMoveKind::Brightness => &mut self.brightness,
            NoteMoveKind::Loudness => &mut self.loudness,
            NoteMoveKind::Pressure => &mut self.pressure,
        };
        std::mem::replace(old, points)
    }

    /// How many points there are.
    pub fn count(&self) -> usize {
        NoteMoveKind::ALL
            .map(|kind| self.points(kind).len())
            .iter()
            .sum()
    }

    /// Whether there is nothing to keep: no points, and the note is on.
    pub fn is_empty(&self) -> bool {
        self.count() == 0 && !self.off
    }

    /// The value at a time in the note.
    pub fn at(&self, kind: NoteMoveKind, tick: i64) -> f64 {
        let points = self.points(kind);
        let next = points.partition_point(|(at, _)| *at <= tick);
        let before = next.checked_sub(1).and_then(|last| points.get(last));
        match (before, points.get(next)) {
            (Some(&(from, low)), Some(&(to, high))) => {
                let share = (tick - from) as f64 / (to - from) as f64;
                f64::from(low) + (f64::from(high) - f64::from(low)) * share
            }
            (Some((_, value)), None) | (None, Some((_, value))) => f64::from(*value),
            (None, None) => 0.0,
        }
    }

    /// The movements of both halves of a note that is cut at this time in it. The second half
    /// starts at the value that the note had there, to the nearest cent or percent.
    pub fn split(&self, at: i64) -> (Self, Self) {
        let off = Self::default().with_on(!self.off);
        let (mut first, mut second) = (off.clone(), off);
        for kind in NoteMoveKind::ALL {
            let points = self.points(kind);
            if points.is_empty() {
                continue;
            }
            let here = self.at(kind, at).round() as i16;
            let mut before: Vec<_> = points.iter().filter(|(t, _)| *t < at).copied().collect();
            let after = points.iter().filter(|(t, _)| *t > at);
            let mut after: Vec<_> = after.map(|(t, value)| (t - at, *value)).collect();
            // A line that is level there needs no point to say so.
            if before.last().map(|(_, value)| *value) != Some(here) {
                before.push((at, here));
            }
            if !after.is_empty() || here != 0 {
                after.insert(0, (0, here));
            }
            if before.iter().any(|(_, value)| *value != 0) {
                first.replace(kind, before);
            }
            second.replace(kind, after);
        }
        (first, second)
    }

    /// Whether a note in a song could have these.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        for kind in NoteMoveKind::ALL {
            let points = self.points(kind);
            let (times, values) = (0..Song::LONGEST, kind.values());
            let fits = |(tick, value): &(i64, i16)| times.contains(tick) && values.contains(value);
            if !points.iter().all(fits) || !points.is_sorted_by(|a, b| a.0 < b.0) {
                return Err(EditError::BadNoteMoves);
            }
        }
        if self.count() > Self::MOST {
            return Err(EditError::TooManyMovesInNote);
        }
        Ok(())
    }
}

/// The movements of the notes in a clip that have any. Each is shared, so that a copy of the song
/// costs little.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ByNote {
    moves: BTreeMap<NoteId, Arc<NoteMoves>>,
    /// How many points they have. Counting them again for each edit would take long.
    count: usize,
}

impl ByNote {
    pub fn get(&self, id: NoteId) -> Option<&Arc<NoteMoves>> {
        self.moves.get(&id)
    }

    /// With nothing in them, there is nothing to keep.
    pub fn set(&mut self, id: NoteId, moves: Arc<NoteMoves>) {
        self.remove(id);
        if !moves.is_empty() {
            self.count += moves.count();
            self.moves.insert(id, moves);
        }
    }

    pub fn remove(&mut self, id: NoteId) -> Option<Box<NoteMoves>> {
        let old = self.moves.remove(&id)?;
        self.count -= old.count();
        Some(Box::new(Arc::unwrap_or_clone(old)))
    }

    pub fn keep_only(&mut self, stays: impl Fn(NoteId) -> bool) {
        self.moves.retain(|id, _| stays(*id));
        self.count = self.moves.values().map(|moves| moves.count()).sum();
    }
}

impl Clip {
    /// How a note moves by itself. `None` if it does not.
    pub fn note_moves(&self, id: NoteId) -> Option<&NoteMoves> {
        self.note_moves.get(id).map(|moves| &**moves)
    }

    /// Whether one of its notes is heard. Also true for a note that it does not have.
    pub fn is_on(&self, id: NoteId) -> bool {
        self.note_moves(id).is_none_or(NoteMoves::is_on)
    }

    /// The notes that move by themselves or are off. A copy of what is shared here costs little.
    pub fn moving_notes(&self) -> impl Iterator<Item = (NoteId, &Arc<NoteMoves>)> {
        self.note_moves.moves.iter().map(|(id, moves)| (*id, moves))
    }

    /// Gives one of its notes these movements. Checked when the clip joins a song.
    pub fn with_note_moves(mut self, id: NoteId, moves: NoteMoves) -> Self {
        self.set_note_moves(id, moves);
        self
    }

    pub(crate) fn set_note_moves(&mut self, id: NoteId, moves: NoteMoves) {
        self.note_moves.set(id, Arc::new(moves));
    }

    pub(crate) fn check_note_moves(&self) -> Result<(), EditError> {
        for (id, moves) in &self.note_moves.moves {
            if self.note(*id).is_none() {
                return Err(EditError::MissingNote);
            }
            moves.check()?;
        }
        Ok(())
    }

    /// How many points its notes have.
    pub(crate) fn note_move_count(&self) -> usize {
        self.note_moves.count
    }

    /// The same, counting repeats. Only for times that are allowed.
    pub(crate) fn note_moves_heard(&self) -> u64 {
        self.note_move_count() as u64 * self.times.pass_count()
    }
}

impl Song {
    /// How a note moves by itself. `None` if it does not.
    pub fn note_moves(&self, id: NoteId) -> Option<&NoteMoves> {
        self.clip(*self.clip_of.get(&id)?)?.note_moves(id)
    }

    /// Whether a note is heard. Also true for a note that is not there.
    pub fn is_on(&self, id: NoteId) -> bool {
        self.note_moves(id).is_none_or(NoteMoves::is_on)
    }

    /// See [`Command::SwitchNote`].
    pub(crate) fn switch_note(&mut self, id: NoteId, on: bool) -> Result<Command, EditError> {
        let clip_id = self.clip_with(id)?;
        let clip = self.clip(clip_id).ok_or(EditError::MissingClip)?;
        let was = clip.is_on(id);
        let moves = clip.note_moves(id).cloned().unwrap_or_default();
        self.clip_mut(clip_id)?
            .set_note_moves(id, moves.with_on(on));
        Ok(Command::SwitchNote(id, was))
    }

    /// Makes commands that take notes out and put them back under the same id keep how those
    /// notes move. Use it for edits that were worked out from the notes alone.
    pub fn keep_note_moves(&self, commands: &mut [Command]) {
        for command in commands {
            if let Command::AddNote(clip, id, note) = command
                && let Some(moves) = self.note_moves(*id)
            {
                *command = Command::AddMovingNote(*clip, *id, *note, Box::new(moves.clone()));
            }
        }
    }

    /// See [`Command::AddMovingNote`].
    pub(crate) fn add_moving_note(
        &mut self,
        clip: ClipId,
        id: NoteId,
        note: Note,
        moves: NoteMoves,
    ) -> Result<Command, EditError> {
        moves.check()?;
        let times = self.clip(clip).ok_or(EditError::MissingClip)?.times();
        let count = moves.count();
        self.check_note_moves(count, count as u64 * times.pass_count())?;
        let undo = self.apply(Command::AddNote(clip, id, note))?;
        self.clip_mut(clip)?.set_note_moves(id, moves);
        Ok(undo)
    }

    /// See [`Command::SetNoteMoves`].
    pub(crate) fn set_note_moves(
        &mut self,
        id: NoteId,
        kind: NoteMoveKind,
        points: Vec<(i64, i16)>,
    ) -> Result<Command, EditError> {
        let clip_id = self.clip_with(id)?;
        let clip = self.clip(clip_id).ok_or(EditError::MissingClip)?;
        let mut moves = clip.note_moves(id).cloned().unwrap_or_default();
        let before = moves.count();
        let old = moves.replace(kind, points);
        moves.check()?;
        let more = moves.count().saturating_sub(before);
        if more > 0 {
            self.check_note_moves(more, more as u64 * clip.times.pass_count())?;
        }
        self.clip_mut(clip_id)?.set_note_moves(id, moves);
        Ok(Command::SetNoteMoves(id, kind, old))
    }

    /// How many more points the notes of this clip have room for.
    pub fn spare_note_moves(&self, clip: ClipId) -> usize {
        let Some(clip) = self.clip(clip) else {
            return 0;
        };
        let clips = || self.all_clips().map(|(_, clip)| clip);
        let stored: usize = clips().map(Clip::note_move_count).sum();
        let heard: u64 = clips().map(Clip::note_moves_heard).sum();
        let unheard = (Self::MOST_NOTE_MOVES_HEARD as u64).saturating_sub(heard);
        let to_play = unheard / clip.times.pass_count().max(1);
        Self::MOST_NOTE_MOVES
            .saturating_sub(stored)
            .min(to_play as usize)
    }

    /// Whether the song has room for this many more points in its notes, and could play this
    /// many more counting repeats.
    pub(crate) fn check_note_moves(&self, more: usize, more_heard: u64) -> Result<(), EditError> {
        let clips = || self.all_clips().map(|(_, clip)| clip);
        if clips().map(Clip::note_move_count).sum::<usize>() + more > Self::MOST_NOTE_MOVES {
            return Err(EditError::TooManyNoteMoves);
        }
        let heard: u64 = clips().map(Clip::note_moves_heard).sum();
        if heard + more_heard > Self::MOST_NOTE_MOVES_HEARD as u64 {
            return Err(EditError::TooManyNoteMovesToPlay);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use fq_time::TICKS_PER_SIXTEENTH as STEP;

    use super::*;
    use crate::tests::{CLIP, note, random_numbers};
    use crate::{ClipTimes, History, Placed, TrackId, What};
    use NoteMoveKind::{Brightness, Loudness, Pitch};

    fn track() -> TrackId {
        TrackId::new(0)
    }

    /// A song with these notes in its first clip, and their ids.
    fn song(notes: &[Note]) -> (Song, Vec<NoteId>) {
        let mut song = Song::default();
        let mut ids = Vec::new();
        for note in notes {
            ids.push(song.new_note_id());
            song.apply(Command::AddNote(CLIP, song.new_note_id(), *note))
                .unwrap();
        }
        (song, ids)
    }

    /// Goes up and down, and is never at rest for long.
    fn moves() -> NoteMoves {
        NoteMoves::default()
            .with(Pitch, vec![(0, 0), (100, 200), (300, -4_800)])
            .with(Brightness, vec![(50, 100)])
            .with(Loudness, vec![(0, -100), (200, 100)])
    }

    #[test]
    fn a_value_moves_in_straight_lines_between_points() {
        let moves = moves();
        for (kind, tick, value) in [
            (Pitch, 0, 0.0),
            (Pitch, 25, 50.0),
            (Pitch, 100, 200.0),
            (Pitch, 200, -2_300.0),
            (Pitch, 300, -4_800.0),
            (Pitch, Song::LONGEST, -4_800.0),
            // It is there before its first point.
            (Brightness, 0, 100.0),
            (Brightness, 51, 100.0),
            (Loudness, 1, -99.0),
            (Loudness, 100, 0.0),
        ] {
            assert_eq!(moves.at(kind, tick), value, "{kind:?} {tick}");
        }
        assert_eq!(NoteMoves::default().at(Pitch, 5), 0.0);
    }

    #[test]
    fn each_half_of_a_note_keeps_its_own_part() {
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        for _ in 0..2_000 {
            let mut whole = NoteMoves::default();
            for kind in NoteMoveKind::ALL {
                let mut points = Vec::new();
                let mut tick = 0;
                for _ in 0..below(6) {
                    tick += below(40) as i64;
                    let (low, high) = kind.values().into_inner();
                    let value =
                        low.max(-100) + below(201) as i16 % (high.min(127) - low.max(-100) + 1);
                    if points.last().is_none_or(|(last, _)| *last < tick) {
                        points.push((tick, value));
                    }
                }
                whole = whole.with(kind, points);
            }
            let cut = 1 + below(200) as i64;
            let (first, second) = whole.split(cut);
            assert_eq!((first.check(), second.check()), (Ok(()), Ok(())));
            for kind in NoteMoveKind::ALL {
                for tick in 0..cut {
                    let (new, old) = (first.at(kind, tick), whole.at(kind, tick));
                    assert!((new - old).abs() <= 0.5, "{whole:?} cut at {cut}: {tick}");
                }
                for tick in 0..250 {
                    let (new, old) = (second.at(kind, tick), whole.at(kind, cut + tick));
                    assert!((new - old).abs() <= 0.5, "{whole:?} cut at {cut}: {tick}");
                }
            }
        }
        // Each has only its own.
        let (first, second) = moves().split(200);
        assert_eq!(first.points(Pitch), [(0, 0), (100, 200), (200, -2_300)]);
        assert_eq!(second.points(Pitch), [(0, -2_300), (100, -4_800)]);
        assert_eq!(second.points(Loudness), [(0, 100)]);
        let rest = NoteMoves::default().with(Pitch, vec![(0, 100), (10, 0)]);
        assert!(rest.split(20).1.is_empty());
    }

    #[test]
    fn edits_to_a_note_keep_its_movements() {
        let (mut song, ids) = song(&[note(60, 0, 4), note(64, 0, 4)]);
        let original = song.clone();
        let mut undo = Vec::new();
        for kind in NoteMoveKind::ALL {
            let points = moves().points(kind).to_vec();
            undo.push(
                song.apply(Command::SetNoteMoves(ids[0], kind, points))
                    .unwrap(),
            );
        }
        assert_eq!(song.note_moves(ids[0]), Some(&moves()));
        assert_eq!(song.note_moves(ids[1]), None);
        let moving = song.clone();
        for command in [
            Command::ChangeNote(ids[0], note(61, 4, 4)),
            // Shorter than its movements, which are kept.
            Command::ChangeNote(
                ids[0],
                Note {
                    length: 1,
                    ..note(61, 4, 4)
                },
            ),
            Command::RemoveNote(ids[1]),
        ] {
            undo.push(song.apply(command).unwrap());
            assert_eq!(song.note_moves(ids[0]), Some(&moves()));
        }
        let back = song.apply(Command::RemoveNote(ids[0])).unwrap();
        assert!(matches!(back, Command::AddMovingNote(..)), "{back:?}");
        assert_eq!(song.note_moves(ids[0]), None);
        let without = song.clone();
        let again = song.apply(back).unwrap();
        assert_eq!(song.note_moves(ids[0]), Some(&moves()));
        let back = song.apply(again).unwrap();
        assert_eq!(song, without);
        undo.push(back);
        while let Some(command) = undo.pop() {
            song.apply(command).unwrap();
            if undo.len() == 3 {
                assert_eq!(song, moving);
            }
        }
        assert_eq!(song, original);
        assert_ne!(moving, original, "movements are part of the song");
    }

    #[test]
    fn a_note_that_is_put_back_under_its_id_keeps_its_movements() {
        let (mut song, ids) = song(&[note(60, 0, 4), note(64, 0, 4)]);
        for kind in NoteMoveKind::ALL {
            let points = moves().points(kind).to_vec();
            song.apply(Command::SetNoteMoves(ids[0], kind, points))
                .unwrap();
        }
        let mut commands = vec![
            Command::RemoveNote(ids[0]),
            Command::RemoveNote(ids[1]),
            Command::AddNote(CLIP, ids[0], note(64, 0, 4)),
            Command::AddNote(CLIP, ids[1], note(60, 0, 4)),
        ];
        let still = commands[3].clone();
        song.keep_note_moves(&mut commands);
        assert_eq!(commands[3], still);
        for command in commands {
            song.apply(command).unwrap();
        }
        assert_eq!(song.note_moves(ids[0]), Some(&moves()));
        assert_eq!(song.note_moves(ids[1]), None);
    }

    #[test]
    fn copies_and_pieces_of_a_clip_keep_what_its_notes_do() {
        let bar = fq_time::bar_start(1);
        let (mut song, ids) = song(&[note(60, 0, 4), note(64, 0, 4), note(60, 8, 4)]);
        song.apply(Command::SetNoteMoves(ids[2], Pitch, vec![(0, 5)]))
            .unwrap();
        let long = ClipTimes::new(0, 2 * bar).with_edges(0, 8 * bar).unwrap();
        song.apply(Command::ChangeClip(CLIP, track(), long))
            .unwrap();
        // The copy lands on the clip that it is a copy of, and splits it.
        let source = song.clip(CLIP).unwrap().clone();
        let copy = Placed {
            track: track(),
            times: ClipTimes::new(2 * bar, bar),
            what: What::Copy(Box::new(source)),
        };
        for command in song.place(&[copy]).unwrap() {
            song.apply(command).unwrap();
        }
        let clips: Vec<_> = song.track(track()).unwrap().clips().collect();
        assert_eq!(clips.len(), 3);
        for (id, clip) in clips {
            let moving: Vec<_> = clip
                .notes()
                .map(|(id, note)| (note.start, clip.note_moves(id).map(|m| m.at(Pitch, 0))))
                .collect();
            let expected = [(0, None), (0, None), (8 * STEP, Some(5.0))];
            assert_eq!(moving, expected, "{id:?}");
        }
    }

    #[test]
    fn points_that_are_not_allowed_change_nothing() {
        let (mut song, ids) = song(&[note(60, 0, 4)]);
        song.apply(Command::SetNoteMoves(ids[0], Pitch, vec![(0, 5)]))
            .unwrap();
        let before = song.clone();
        for (kind, bad) in [
            (Pitch, vec![(0, 4_801)]),
            (Pitch, vec![(0, -4_801)]),
            (Brightness, vec![(0, 101)]),
            (Loudness, vec![(0, -101)]),
            (Pitch, vec![(-1, 0)]),
            (Pitch, vec![(Song::LONGEST, 0)]),
            (Pitch, vec![(5, 0), (5, 1)]),
            (Pitch, vec![(5, 0), (4, 1)]),
        ] {
            let set = Command::SetNoteMoves(ids[0], kind, bad.clone());
            assert_eq!(song.apply(set), Err(EditError::BadNoteMoves), "{bad:?}");
            let moves = Box::new(NoteMoves::default().with(kind, bad));
            let new = Command::AddMovingNote(CLIP, song.new_note_id(), note(70, 0, 1), moves);
            assert_eq!(song.apply(new), Err(EditError::BadNoteMoves));
        }
        let missing = Command::SetNoteMoves(song.new_note_id(), Pitch, vec![]);
        assert_eq!(song.apply(missing), Err(EditError::MissingNote));
        // A clip can only have movements of its own notes.
        let clip = Clip::new(ClipTimes::new(fq_time::bar_start(4), STEP));
        let clip = clip.with_note_moves(song.new_note_id(), moves());
        let add = Command::AddClip(track(), song.new_clip_id(), Box::new(clip));
        assert_eq!(song.apply(add), Err(EditError::MissingNote));
        assert_eq!(song, before);
    }

    fn many(count: usize) -> Vec<(i64, i16)> {
        (0..count as i64).map(|i| (i, (i % 2) as i16)).collect()
    }

    #[test]
    fn notes_and_songs_have_room_for_only_so_many_points() {
        let notes = Song::MOST_NOTE_MOVES / NoteMoves::MOST;
        let places: Vec<_> = (0..=notes).map(|i| note(i as u8, 0, 4)).collect();
        let (mut song, ids) = song(&places);
        let too_many = Command::SetNoteMoves(ids[0], Pitch, many(NoteMoves::MOST + 1));
        assert_eq!(song.apply(too_many), Err(EditError::TooManyMovesInNote));
        for id in &ids[..notes] {
            song.apply(Command::SetNoteMoves(*id, Pitch, many(NoteMoves::MOST)))
                .unwrap();
        }
        assert_eq!(song.spare_note_moves(CLIP), 0);
        let one = Command::SetNoteMoves(ids[0], Loudness, many(1));
        assert_eq!(song.apply(one), Err(EditError::TooManyMovesInNote));
        let before = song.clone();
        let one = Command::SetNoteMoves(ids[notes], Loudness, many(1));
        assert_eq!(song.apply(one), Err(EditError::TooManyNoteMoves));
        let new = NoteMoves::default().with(Pitch, many(1));
        let add = Command::AddMovingNote(CLIP, song.new_note_id(), note(99, 0, 1), Box::new(new));
        assert_eq!(song.apply(add), Err(EditError::TooManyNoteMoves));
        assert_eq!(song, before);
        // Fewer are always fine, and undo can put them back.
        let undo = song
            .apply(Command::SetNoteMoves(ids[0], Pitch, vec![]))
            .unwrap();
        assert_eq!(song.note_moves(ids[0]), None);
        assert_eq!(song.spare_note_moves(CLIP), NoteMoves::MOST);
        song.apply(undo).unwrap();
        assert_eq!(song, before);

        // Repeats count towards what is played.
        let most = (Song::MOST_NOTE_MOVES_HEARD / Song::MOST_NOTE_MOVES) as i64;
        let times = ClipTimes::new(0, 4 * STEP);
        let times = |passes: i64| times.with_edges(0, 4 * STEP * passes).unwrap();
        song.apply(Command::ChangeClip(CLIP, track(), times(most)))
            .unwrap();
        assert_eq!(song.spare_note_moves(CLIP), 0);
        let longer = Command::ChangeClip(CLIP, track(), times(most + 1));
        assert_eq!(song.apply(longer), Err(EditError::TooManyNoteMovesToPlay));
    }

    #[test]
    fn dragging_a_point_is_one_small_step() {
        let (song, ids) = song(&[note(60, 0, 4)]);
        let mut history = History::new(song);
        let before = history.song().clone();
        let set = |value| Command::SetNoteMoves(ids[0], Pitch, vec![(0, value)]);
        for value in 1..100 {
            history.apply(set(value)).unwrap();
        }
        history.end_step();
        // This changes nothing, so there is nothing to undo.
        history.apply(set(99)).unwrap();
        history.end_step();
        assert!(history.undo());
        assert_eq!(*history.song(), before);
        assert!(!history.can_undo());
        assert!(history.redo());
        assert_eq!(
            history.song().note_moves(ids[0]).unwrap().at(Pitch, 0),
            99.0
        );
    }

    #[test]
    fn a_note_is_switched_off_and_on_and_keeps_the_rest() {
        let (mut song, ids) = song(&[note(60, 0, 4), note(64, 0, 4)]);
        let original = song.clone();
        let on = song.apply(Command::SwitchNote(ids[0], false)).unwrap();
        assert_eq!(on, Command::SwitchNote(ids[0], true));
        assert!(!song.is_on(ids[0]));
        assert!(song.is_on(ids[1]));
        assert_eq!(song.note(ids[0]), Some(note(60, 0, 4)), "it is still there");
        assert_ne!(song, original, "it is part of the song");
        song.apply(on).unwrap();
        assert_eq!(song, original);
        assert!(song.is_on(ids[0]));
    }

    #[test]
    fn an_off_note_stays_off_through_edits_and_when_it_is_put_back() {
        let (mut song, ids) = song(&[note(60, 0, 4)]);
        song.apply(Command::SwitchNote(ids[0], false)).unwrap();
        song.apply(Command::ChangeNote(ids[0], note(61, 4, 2)))
            .unwrap();
        // Clearing every movement leaves it off.
        song.apply(Command::SetNoteMoves(ids[0], Pitch, vec![(0, 5)]))
            .unwrap();
        song.apply(Command::SetNoteMoves(ids[0], Pitch, vec![]))
            .unwrap();
        assert!(!song.is_on(ids[0]));
        let back = song.apply(Command::RemoveNote(ids[0])).unwrap();
        song.apply(back).unwrap();
        assert!(!song.is_on(ids[0]));
        // Nothing may go on top of it.
        let on_top = Command::AddNote(CLIP, song.new_note_id(), note(61, 4, 2));
        assert_eq!(song.apply(on_top), Err(EditError::Overlap));
        assert_eq!(
            song.apply(Command::SwitchNote(NoteId::new(99), false)),
            Err(EditError::MissingNote)
        );
    }

    #[test]
    fn both_halves_of_an_off_note_are_off() {
        let off = NoteMoves::default().with_on(false);
        let (first, second) = off.split(20);
        assert!(!first.is_on() && !second.is_on());
        assert!(!first.is_empty() && first.count() == 0);
    }

    #[test]
    fn switching_off_and_on_are_one_undo_step_each() {
        let mut history = History::default();
        let id = history.song().new_note_id();
        history
            .apply(Command::AddNote(CLIP, id, note(60, 0, 4)))
            .unwrap();
        history.end_step();
        history.apply(Command::SwitchNote(id, false)).unwrap();
        history.end_step();
        history.apply(Command::SwitchNote(id, true)).unwrap();
        assert!(history.undo());
        assert!(!history.song().is_on(id));
        assert!(history.undo());
        assert!(history.song().is_on(id) && history.song().note(id).is_some());
    }
}
