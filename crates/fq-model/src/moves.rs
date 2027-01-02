//! What the pedals, both wheels and pressure do in a clip.

use std::ops::{Range, RangeInclusive};

use crate::{Clip, ClipId, Command, EditError, Song};

/// Something that a player moves while playing notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MoveKind {
    /// 0 is up, and 1 is down.
    Pedal,
    /// From -8192 to 8191, where 0 is the centre.
    Bend,
    /// The modulation wheel, from 0 to 127.
    Wheel,
    /// How hard the whole keyboard is pressed after its keys are down, from 0 to 127.
    Pressure,
    /// How much the volume and expression pedals let through: one times the other, each from 0
    /// to 127. At rest, that is everything.
    Swell,
}

impl MoveKind {
    pub const ALL: [Self; 5] = [
        Self::Pedal,
        Self::Bend,
        Self::Wheel,
        Self::Pressure,
        Self::Swell,
    ];
    /// The swell at full level.
    pub const FULL_SWELL: i16 = 127 * 127;

    /// Where the control is before its first movement.
    pub fn rest(self) -> i16 {
        match self {
            Self::Pedal | Self::Bend | Self::Wheel | Self::Pressure => 0,
            Self::Swell => Self::FULL_SWELL,
        }
    }

    /// The values that it can have.
    pub fn values(self) -> RangeInclusive<i16> {
        match self {
            Self::Pedal => 0..=1,
            Self::Bend => -8192..=8191,
            Self::Wheel | Self::Pressure => 0..=127,
            Self::Swell => 0..=Self::FULL_SWELL,
        }
    }
}

/// Where a control goes to each new value. In order of time, and each value differs from the
/// one before it. The first differs from rest, because every control starts there.
type Points = Vec<(i64, i16)>;

/// What each control does in the content of a clip.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Moves {
    pedal: Points,
    bend: Points,
    wheel: Points,
    pressure: Points,
    swell: Points,
}

impl Moves {
    fn of(&self, kind: MoveKind) -> &Points {
        match kind {
            MoveKind::Pedal => &self.pedal,
            MoveKind::Bend => &self.bend,
            MoveKind::Wheel => &self.wheel,
            MoveKind::Pressure => &self.pressure,
            MoveKind::Swell => &self.swell,
        }
    }

    fn of_mut(&mut self, kind: MoveKind) -> &mut Points {
        match kind {
            MoveKind::Pedal => &mut self.pedal,
            MoveKind::Bend => &mut self.bend,
            MoveKind::Wheel => &mut self.wheel,
            MoveKind::Pressure => &mut self.pressure,
            MoveKind::Swell => &mut self.swell,
        }
    }

    pub(crate) fn len(&self) -> usize {
        MoveKind::ALL.iter().map(|kind| self.of(*kind).len()).sum()
    }

    /// Whether these could be in a song, apart from how many there are.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        for kind in MoveKind::ALL {
            let points = self.of(kind);
            if !points.is_sorted_by(|a, b| a.0 < b.0) {
                return Err(EditError::BadMoves);
            }
            check_each(kind, &(0..Song::LONGEST), points)?;
        }
        Ok(())
    }
}

fn check_each(kind: MoveKind, range: &Range<i64>, points: &[(i64, i16)]) -> Result<(), EditError> {
    let values = kind.values();
    let fits = |(tick, value): &(i64, i16)| range.contains(tick) && values.contains(value);
    if points.iter().all(fits) {
        Ok(())
    } else {
        Err(EditError::BadMoves)
    }
}

/// The value that these leave the control at, just before a place in the list.
fn value_before(kind: MoveKind, points: &[(i64, i16)], place: usize) -> i16 {
    let last = place.checked_sub(1).and_then(|last| points.get(last));
    last.map_or(kind.rest(), |(_, value)| *value)
}

/// Adds a point, unless the control has that value already.
fn push(kind: MoveKind, points: &mut Points, (tick, value): (i64, i16)) {
    if value_before(kind, points, points.len()) != value {
        points.push((tick, value));
    }
}

impl Clip {
    /// Where a control goes to a new value, and stays there until the next. In order of time,
    /// in ticks from the start of the content. Before the first, it is at [`MoveKind::rest`].
    pub fn moves(&self, kind: MoveKind) -> impl Iterator<Item = (i64, i16)> + '_ {
        self.moves.of(kind).iter().copied()
    }

    /// The value that a control has at a place in the content.
    pub fn move_at(&self, kind: MoveKind, tick: i64) -> i16 {
        let points = self.moves.of(kind);
        value_before(kind, points, points.partition_point(|(at, _)| *at <= tick))
    }

    /// Replaces everything that a control does. A value that repeats the one before it is left
    /// out. The rest is checked when the clip joins a song.
    pub fn with_moves(
        mut self,
        kind: MoveKind,
        moves: impl IntoIterator<Item = (i64, i16)>,
    ) -> Self {
        let mut points = Points::new();
        let mut last = None;
        for (tick, value) in moves {
            // One that is out of order stays, so that the song refuses the clip.
            if last.is_some_and(|last| tick <= last) {
                points.push((tick, value));
            } else {
                push(kind, &mut points, (tick, value));
            }
            last = Some(tick);
        }
        *self.moves.of_mut(kind) = points;
        self
    }

    /// The same movements as in another clip.
    pub fn with_moves_of(mut self, other: &Clip) -> Self {
        self.moves = other.moves.clone();
        self
    }

    /// Everything that a control does once this part is replaced, as in [`Command::SetMoves`].
    fn moves_after(
        &self,
        kind: MoveKind,
        range: &Range<i64>,
        new: &[(i64, i16)],
    ) -> Result<Points, EditError> {
        if range.start < 0 || range.start > range.end || range.end > Song::LONGEST {
            return Err(EditError::BadMoves);
        }
        check_each(kind, range, new)?;
        let mut new = new.to_vec();
        new.sort_by_key(|(tick, _)| *tick);
        if new.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(EditError::BadMoves);
        }
        let old = self.moves.of(kind);
        let from = old.partition_point(|(tick, _)| *tick < range.start);
        let to = old.partition_point(|(tick, _)| *tick <= range.end);
        let mut points = old[..from].to_vec();
        for point in new {
            push(kind, &mut points, point);
        }
        // Nothing in a song comes after the longest time.
        if range.end < Song::LONGEST {
            push(
                kind,
                &mut points,
                (range.end, self.move_at(kind, range.end)),
            );
        }
        points.extend_from_slice(&old[to..]);
        Ok(points)
    }

    /// Whether [`Command::SetMoves`] would change nothing.
    pub(crate) fn has_moves(&self, kind: MoveKind, range: &Range<i64>, new: &[(i64, i16)]) -> bool {
        self.moves_after(kind, range, new).as_ref() == Ok(self.moves.of(kind))
    }

    pub(crate) fn move_count(&self) -> usize {
        self.moves.len()
    }

    /// How many movements it plays, counting repeats. Only for times that are allowed.
    pub(crate) fn moves_heard(&self) -> u64 {
        self.moves.len() as u64 * self.times.pass_count()
    }
}

impl Song {
    /// See [`Command::SetMoves`].
    pub(crate) fn set_moves(
        &mut self,
        id: ClipId,
        kind: MoveKind,
        range: Range<i64>,
        new: &[(i64, i16)],
    ) -> Result<Command, EditError> {
        let clip = self.clip(id).ok_or(EditError::MissingClip)?;
        let points = clip.moves_after(kind, &range, new)?;
        let old = clip.moves.of(kind);
        if let Some(more) = points.len().checked_sub(old.len()).filter(|more| *more > 0) {
            self.check_moves(more, more as u64 * clip.times.pass_count())?;
        }
        let undo = old.iter().filter(|(tick, _)| range.contains(tick));
        let undo = undo.copied().collect();
        *self.clip_mut(id)?.moves.of_mut(kind) = points;
        Ok(Command::SetMoves(id, kind, range, undo))
    }

    /// Whether the song has room for this many more movements, and could play this many more
    /// counting repeats.
    pub(crate) fn check_moves(&self, more: usize, more_heard: u64) -> Result<(), EditError> {
        let count: usize = self.all_clips().map(|(_, clip)| clip.move_count()).sum();
        if count + more > Self::MOST_MOVES {
            return Err(EditError::TooManyMoves);
        }
        let heard: u64 = self.all_clips().map(|(_, clip)| clip.moves_heard()).sum();
        if heard + more_heard > Self::MOST_MOVES_HEARD as u64 {
            return Err(EditError::TooManyMovesToPlay);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use fq_time::TICKS_PER_SIXTEENTH as STEP;

    use super::*;
    use crate::tests::{CLIP, random_numbers};
    use crate::{ClipTimes, Placed, TrackId, What};
    use MoveKind::{Bend, Pedal, Pressure, Swell, Wheel};

    fn set(kind: MoveKind, range: Range<i64>, moves: &[(i64, i16)]) -> Command {
        Command::SetMoves(CLIP, kind, range, moves.to_vec())
    }

    fn moves(song: &Song, clip: ClipId, kind: MoveKind) -> Vec<(i64, i16)> {
        song.clip(clip).unwrap().moves(kind).collect()
    }

    #[test]
    fn a_control_stays_at_each_value_until_the_next() {
        let mut song = Song::default();
        assert_eq!(song.clip(CLIP).unwrap().move_at(Bend, 0), 0);
        song.apply(set(Bend, 0..100, &[(10, -8192), (20, 8191), (30, 0)]))
            .unwrap();
        let clip = song.clip(CLIP).unwrap();
        for (tick, value) in [
            (0, 0),
            (9, 0),
            (10, -8192),
            (19, -8192),
            (20, 8191),
            (30, 0),
            (Song::LONGEST, 0),
        ] {
            assert_eq!(clip.move_at(Bend, tick), value, "{tick}");
        }
        assert_eq!(clip.moves(Pedal).count() + clip.moves(Wheel).count(), 0);
    }

    #[test]
    fn the_swell_rests_at_full_level() {
        let mut song = Song::default();
        let full = MoveKind::FULL_SWELL;
        assert_eq!(full, 127 * 127);
        assert_eq!(song.clip(CLIP).unwrap().move_at(Swell, 50), full);
        let before = song.clone();
        let undo = song.apply(set(Swell, 0..100, &[(0, full), (10, 0), (20, 9_000)]));
        assert_eq!(
            moves(&song, CLIP, Swell),
            [(10, 0), (20, 9_000), (100, full)]
        );
        assert_eq!(song.clip(CLIP).unwrap().move_at(Swell, 9), full);
        song.apply(undo.unwrap()).unwrap();
        assert_eq!(song, before);
        for bad in [-1, full + 1] {
            let refused = song.apply(set(Swell, 0..100, &[(10, bad)]));
            assert_eq!(refused, Err(EditError::BadMoves));
        }
    }

    #[test]
    fn a_control_goes_back_to_its_value_after_the_range() {
        let mut song = Song::default();
        song.apply(set(Wheel, 0..100, &[(10, 50), (80, 60)]))
            .unwrap();
        assert_eq!(moves(&song, CLIP, Wheel), [(10, 50), (80, 60), (100, 0)]);
        let before = song.clone();
        for (range, new, expected) in [
            // It was at 50 at the end of the range, so it goes back there.
            (20..40, vec![(20, 7)], vec![(20, 7), (40, 50), (80, 60)]),
            // It is there already.
            (
                20..40,
                vec![(20, 7), (30, 50)],
                vec![(20, 7), (30, 50), (80, 60)],
            ),
            (20..40, vec![], vec![(80, 60)]),
            // One on the very end says so itself.
            (20..80, vec![(20, 7)], vec![(20, 7), (80, 60)]),
            // But not if that is where it is now.
            (20..80, vec![(20, 60)], vec![(20, 60)]),
            // Repeats are left out, and any order will do.
            (
                20..40,
                vec![(35, 50), (22, 50), (25, 9)],
                vec![(25, 9), (35, 50), (80, 60)],
            ),
        ] {
            let undo = song.apply(set(Wheel, range.clone(), &new)).unwrap();
            let all = [vec![(10, 50)], expected, vec![(100, 0)]].concat();
            assert_eq!(moves(&song, CLIP, Wheel), all, "{range:?} {new:?}");
            song.apply(undo).unwrap();
            assert_eq!(song, before);
        }
        // With nothing before the range, it was at rest.
        song.apply(set(Wheel, 0..50, &[])).unwrap();
        assert_eq!(moves(&song, CLIP, Wheel), [(50, 50), (80, 60), (100, 0)]);
    }

    #[test]
    fn the_end_of_the_longest_song_needs_no_way_back() {
        let mut song = Song::default();
        let before = song.clone();
        let last = Song::LONGEST - 1;
        let undo = song.apply(set(Pedal, 0..Song::LONGEST, &[(last, 1)]));
        assert_eq!(moves(&song, CLIP, Pedal), [(last, 1)]);
        song.apply(undo.unwrap()).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn movements_that_are_not_allowed_change_nothing() {
        let mut song = Song::default();
        song.apply(set(Bend, 0..100, &[(10, 5)])).unwrap();
        let before = song.clone();
        for (kind, range, bad) in [
            (Bend, 10..20, vec![(9, 1)]),
            (Bend, 10..20, vec![(20, 1)]),
            (Bend, 10..20, vec![(12, 1), (12, 1)]),
            (Bend, 10..20, vec![(12, 1), (15, 3), (12, 2)]),
            (Bend, 10..20, vec![(12, 8192)]),
            (Bend, 10..20, vec![(12, -8193)]),
            (Pedal, 10..20, vec![(12, 2)]),
            (Pedal, 10..20, vec![(12, -1)]),
            (Wheel, 10..20, vec![(12, 128)]),
            (Wheel, 10..20, vec![(12, -1)]),
            (Pressure, 10..20, vec![(12, 128)]),
            (Pressure, 10..20, vec![(12, -1)]),
            (Bend, -1..20, vec![]),
            (Bend, 0..Song::LONGEST + 1, vec![]),
            (Bend, i64::MIN..i64::MAX, vec![]),
            (Bend, Range { start: 20, end: 10 }, vec![]),
        ] {
            let refused = song.apply(set(kind, range.clone(), &bad));
            assert_eq!(
                refused,
                Err(EditError::BadMoves),
                "{kind:?} {range:?} {bad:?}"
            );
        }
        let missing = Command::SetMoves(song.new_clip_id(), Bend, 0..10, vec![]);
        assert_eq!(song.apply(missing), Err(EditError::MissingClip));
        assert_eq!(song, before);
    }

    /// Goes up and down all the time.
    fn many(count: usize) -> Vec<(i64, i16)> {
        (0..count as i64).map(|i| (i, 1 + (i % 2) as i16)).collect()
    }

    #[test]
    fn a_song_has_room_for_only_so_many_movements() {
        let mut song = Song::default();
        let all = 0..Song::LONGEST;
        song.apply(set(Bend, all.clone(), &many(Song::MOST_MOVES - 1)))
            .unwrap();
        let before = song.clone();
        let two = set(Wheel, all.clone(), &many(2));
        assert_eq!(song.apply(two), Err(EditError::TooManyMoves));
        // The way back counts too.
        let one = set(Wheel, 0..10, &many(1));
        assert_eq!(song.apply(one), Err(EditError::TooManyMoves));
        assert_eq!(song, before);
        song.apply(set(Wheel, all, &many(1))).unwrap();
        // Nor may a clip bring more.
        let track = TrackId::new(0);
        let times = ClipTimes::new(fq_time::bar_start(4), STEP);
        let clip = Clip::new(times).with_moves(Pedal, [(0, 1)]);
        let add = Command::AddClip(track, song.new_clip_id(), Box::new(clip));
        assert_eq!(song.apply(add), Err(EditError::TooManyMoves));
        // Fewer are always fine, and undo can put them back.
        let undo = song.apply(set(Bend, 0..1_000, &[])).unwrap();
        song.apply(undo).unwrap();
    }

    #[test]
    fn repeats_count_towards_what_is_played() {
        let mut song = Song::default();
        let track = TrackId::new(0);
        // 16 passes, which may have 16,384 movements each.
        let times = ClipTimes::new(0, 4 * STEP)
            .with_edges(0, 64 * STEP)
            .unwrap();
        song.apply(Command::ChangeClip(CLIP, track, times)).unwrap();
        let most = Song::MOST_MOVES_HEARD / 16;
        let all = 0..Song::LONGEST;
        song.apply(set(Bend, all.clone(), &many(most))).unwrap();
        let before = song.clone();
        let more = set(Wheel, all, &[(0, 1)]);
        assert_eq!(song.apply(more), Err(EditError::TooManyMovesToPlay));
        let longer = times.with_edges(0, 65 * STEP).unwrap();
        let longer = Command::ChangeClip(CLIP, track, longer);
        assert_eq!(song.apply(longer), Err(EditError::TooManyMovesToPlay));
        assert_eq!(song, before);
    }

    #[test]
    fn a_clip_with_bad_movements_cannot_join() {
        let song = Song::default();
        let track = TrackId::new(0);
        let times = ClipTimes::new(fq_time::bar_start(4), STEP);
        for (kind, bad) in [
            (Pedal, vec![(0, 2)]),
            (Bend, vec![(-1, 5)]),
            (Bend, vec![(Song::LONGEST, 5)]),
            (Bend, vec![(5, 5), (4, 6)]),
            (Bend, vec![(5, 5), (5, 5)]),
            (Bend, vec![(5, 5), (4, 5)]),
        ] {
            let clip = Clip::new(times).with_moves(kind, bad.clone());
            let add = Command::AddClip(track, song.new_clip_id(), Box::new(clip));
            assert_eq!(song.clone().apply(add), Err(EditError::BadMoves), "{bad:?}");
        }
        let clip = Clip::new(times).with_moves(Bend, [(0, 0), (5, 5), (6, 5), (7, 0)]);
        assert!(clip.moves(Bend).eq([(5, 5), (7, 0)]));
    }

    #[test]
    fn copies_and_pieces_of_a_clip_keep_its_movements() {
        let bar = fq_time::bar_start(1);
        let mut song = Song::default();
        let track = TrackId::new(0);
        for (kind, value) in [
            (Pedal, 1),
            (Bend, -300),
            (Wheel, 90),
            (Pressure, 70),
            (Swell, 0),
        ] {
            song.apply(set(kind, 0..2 * bar, &[(STEP, value)])).unwrap();
        }
        let long = ClipTimes::new(0, 2 * bar).with_edges(0, 8 * bar).unwrap();
        song.apply(Command::ChangeClip(CLIP, track, long)).unwrap();
        // The copy lands on the clip that it is a copy of, and splits it.
        let source = song.clip(CLIP).unwrap().clone();
        let copy = Placed {
            track,
            times: ClipTimes::new(2 * bar, bar),
            what: What::Copy(Box::new(source.clone())),
        };
        for command in song.place(&[copy]).unwrap() {
            song.apply(command).unwrap();
        }
        let clips: Vec<_> = song.track(track).unwrap().clips().collect();
        assert_eq!(clips.len(), 3);
        for (id, clip) in clips {
            for kind in MoveKind::ALL {
                assert!(clip.moves(kind).eq(source.moves(kind)), "{id:?} {kind:?}");
            }
        }
    }

    #[test]
    fn random_edits_do_what_a_slow_version_does() {
        const LENGTH: usize = 40;
        let mut below = random_numbers(0x2545_F491_4F6C_DD1D);
        let mut song = Song::default();
        // The value at each tick.
        let mut slow = [0; LENGTH];
        for _ in 0..5_000 {
            let start = below(LENGTH as u64) as usize;
            let end = start + below((LENGTH - start) as u64 + 1) as usize;
            let mut new = Vec::new();
            for tick in start..end {
                if below(4) == 0 {
                    new.push((tick as i64, below(3) as i16 - 1));
                }
            }
            let before = song.clone();
            let mut value = start.checked_sub(1).map_or(0, |last| slow[last]);
            for (tick, slow) in slow.iter_mut().enumerate().take(end).skip(start) {
                let point = new.iter().find(|(at, _)| *at == tick as i64);
                value = point.map_or(value, |(_, value)| *value);
                *slow = value;
            }
            let undo = song.apply(set(Bend, start as i64..end as i64, &new));
            let clip = song.clip(CLIP).unwrap();
            for (tick, value) in slow.iter().enumerate() {
                assert_eq!(clip.move_at(Bend, tick as i64), *value);
            }
            let values: Vec<_> = clip.moves(Bend).map(|(_, value)| value).collect();
            assert!(values.first() != Some(&0) && values.windows(2).all(|w| w[0] != w[1]));
            let mut undone = song.clone();
            let redo = undone.apply(undo.unwrap()).unwrap();
            assert_eq!(undone, before);
            undone.apply(redo).unwrap();
            assert_eq!(undone, song);
        }
    }
}
