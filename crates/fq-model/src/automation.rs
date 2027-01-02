//! Lines that move controls by themselves while the song plays.
//!
//! Everything that can move has a permanent address, a [`Target`]: who owns the control, and the
//! number of the control. The volume and pan of a track or pad have numbers too, so that they
//! work in the same way as the controls of an instrument or effect.
//!
//! A line lives with its owner. So it is copied, removed and put back together with it.

use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};

use crate::{Command, ControlId, DeviceId, EditError, Pad, PadId, Song, Track, TrackId, TrackInfo};

/// The volume of a track or a pad, in decibels. Permanent, as are all numbers here.
pub const VOLUME: ControlId = ControlId(1);
/// The pan of a track or a pad, from -1 to 1.
pub const PAN: ControlId = ControlId(2);

/// Who has a control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// For its [`VOLUME`] and its [`PAN`].
    Track(TrackId),
    /// As a track.
    Pad(PadId),
    /// An instrument or effect, for each control that it has.
    Device(DeviceId),
}

/// The permanent address of a control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Target {
    pub owner: Owner,
    pub control: ControlId,
}

impl Target {
    pub const fn new(owner: Owner, control: ControlId) -> Self {
        Self { owner, control }
    }

    pub const fn device(device: DeviceId, control: ControlId) -> Self {
        Self::new(Owner::Device(device), control)
    }
}

/// A place that a line goes through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// From the start of the song.
    pub tick: i64,
    /// In the real unit of the control, such as Hz or dB.
    pub value: f32,
    /// How the line bends on its way to the next point, from -1 to 1. 0 is straight. Above 0 it
    /// starts slowly and ends fast, and below 0 the other way round.
    pub bend: f32,
    /// The value stays until the next point, and then jumps there. The bend is kept, but means
    /// nothing until this is off.
    pub hold: bool,
}

impl Point {
    /// With a straight line to the next one.
    pub const fn new(tick: i64, value: f32) -> Self {
        Self {
            tick,
            value,
            bend: 0.0,
            hold: false,
        }
    }

    pub const fn held(mut self) -> Self {
        self.hold = true;
        self
    }

    pub const fn bent(mut self, bend: f32) -> Self {
        self.bend = bend;
        self
    }

    /// The same, if it may be in a song.
    fn checked(mut self) -> Result<Self, EditError> {
        let fits = (0..=Song::LONGEST).contains(&self.tick)
            && self.value.is_finite()
            // This also refuses what is not a number.
            && (-1.0..=1.0).contains(&self.bend);
        // Turns -0.0 into 0.0, so that equal songs are saved alike.
        self.value += 0.0;
        self.bend += 0.0;
        fits.then_some(self).ok_or(EditError::BadPoints)
    }
}

/// How one control moves. Before the first point it has the value of that one, and after the
/// last point the value of the last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// In order of time. No two are at the same time.
    points: Vec<Point>,
}

impl Line {
    /// `None` if a point is not allowed, or if they are not in order.
    pub fn new(points: impl IntoIterator<Item = Point>) -> Option<Self> {
        let points = points.into_iter().map(Point::checked);
        let points: Vec<_> = points.collect::<Result<_, _>>().ok()?;
        let in_order = points.is_sorted_by(|a, b| a.tick < b.tick);
        in_order.then_some(Self { points })
    }

    /// In order of time.
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// The places in the list of the points in this stretch of time.
    pub fn within(&self, range: &Range<i64>) -> Range<usize> {
        let from = |tick| self.points.partition_point(|point| point.tick < tick);
        let start = from(range.start);
        start..from(range.end).max(start)
    }

    /// Whether the control ever has two different values.
    pub fn moves(&self) -> bool {
        self.points
            .windows(2)
            .any(|pair| pair[0].value != pair[1].value)
    }
}

/// Every line of one owner, by control. None of them is empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines(BTreeMap<ControlId, Line>);

impl Lines {
    pub fn get(&self, control: ControlId) -> Option<&Line> {
        self.0.get(&control)
    }

    /// In order of the numbers of their controls.
    pub fn iter(&self) -> impl Iterator<Item = (ControlId, &Line)> + '_ {
        self.0.iter().map(|(id, line)| (*id, line))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Gives a control this line instead of the one that it has. For reading a saved song. One
    /// without points is none.
    pub fn with(mut self, control: ControlId, line: Line) -> Self {
        if line.points.is_empty() {
            self.0.remove(&control);
        } else {
            self.0.insert(control, line);
        }
        self
    }

    pub(crate) fn point_count(&self) -> usize {
        self.0.values().map(|line| line.points.len()).sum()
    }

    /// Whether a track or pad may have these.
    pub(crate) fn check_mix(&self) -> Result<(), EditError> {
        for (control, line) in self.iter() {
            check_mix(control, &line.points)?;
        }
        Ok(())
    }
}

/// The values that a control of a track or pad can have. `None` if there is no such control. The
/// song knows these itself, unlike those of devices.
pub fn mix_values(control: ControlId) -> Option<RangeInclusive<f32>> {
    match control {
        VOLUME => Some(TrackInfo::SILENT_DB..=TrackInfo::LOUDEST_DB),
        PAN => Some(-1.0..=1.0),
        _ => None,
    }
}

fn check_mix(control: ControlId, points: &[Point]) -> Result<(), EditError> {
    let values = mix_values(control).ok_or(EditError::BadPoints)?;
    if points.iter().all(|point| values.contains(&point.value)) {
        Ok(())
    } else {
        Err(EditError::BadPoints)
    }
}

impl Track {
    /// How its own volume and pan move.
    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    /// Checked when the track joins a song.
    pub fn with_lines(mut self, lines: Lines) -> Self {
        self.lines = lines;
        self
    }

    /// The same track with nothing that moves by itself. For reading a song that has too much.
    pub fn without_lines(mut self) -> Self {
        let pads = self.pads.iter_mut();
        let in_pads = pads.flat_map(|(_, pad)| {
            pad.lines = Lines::default();
            let effects = pad.effects.iter_mut().map(|(_, effect)| &mut effect.sound);
            effects.chain(std::iter::once(&mut pad.sound))
        });
        let effects = self.effects.iter_mut().map(|(_, effect)| &mut effect.sound);
        for sound in effects
            .chain(in_pads)
            .chain(std::iter::once(&mut self.sound))
        {
            *sound.lines_mut() = Lines::default();
        }
        self.lines = Lines::default();
        self
    }

    /// Every line of the track, with those of its instrument, effects and pads.
    pub fn all_lines(&self, id: TrackId) -> impl Iterator<Item = (Target, &Line)> + '_ {
        let devices = self.sounds();
        let devices = devices.map(|(id, sound)| (Owner::Device(id), sound.lines()));
        let pads = self.pads.iter();
        let pads = pads.map(|(id, pad)| (Owner::Pad(*id), &pad.lines));
        std::iter::once((Owner::Track(id), &self.lines))
            .chain(devices)
            .chain(pads)
            .flat_map(|(owner, lines)| {
                let lines = lines.iter();
                lines.map(move |(control, line)| (Target::new(owner, control), line))
            })
    }

    /// Whether a song may have these lines, apart from how many points there are. Returns that
    /// number.
    pub(crate) fn check_lines(&self) -> Result<usize, EditError> {
        self.lines.check_mix()?;
        for (_, pad) in &self.pads {
            pad.lines.check_mix()?;
        }
        Ok(self.point_count())
    }

    fn point_count(&self) -> usize {
        let pads = self.pads.iter().map(|(_, pad)| pad.point_count());
        let own = std::iter::once(&self.sound);
        let effects = self.effects.iter().map(|(_, effect)| &effect.sound);
        let sounds = own.chain(effects).map(|sound| sound.lines().point_count());
        self.lines.point_count() + pads.sum::<usize>() + sounds.sum::<usize>()
    }
}

impl Pad {
    pub(crate) fn point_count(&self) -> usize {
        let sounds = self.sounds().map(|(_, sound)| sound.lines().point_count());
        self.lines.point_count() + sounds.sum::<usize>()
    }
}

impl Song {
    /// The most points of all lines together.
    pub const MOST_POINTS: usize = 65_536;

    /// Every line of an owner. `None` if it is not in the song.
    pub fn lines(&self, owner: Owner) -> Option<&Lines> {
        match owner {
            Owner::Track(id) => Some(&self.track(id)?.lines),
            Owner::Pad(id) => Some(&self.pad(id)?.lines),
            Owner::Device(id) => Some(self.sound(id)?.lines()),
        }
    }

    /// How a control moves by itself, if it does.
    pub fn line(&self, target: Target) -> Option<&Line> {
        self.lines(target.owner)?.get(target.control)
    }

    /// Every line of the song, from the first track to the last.
    pub fn all_lines(&self) -> impl Iterator<Item = (Target, &Line)> + '_ {
        self.tracks().flat_map(|(id, track)| track.all_lines(id))
    }

    /// The track that an owner is, or is in.
    pub fn track_with(&self, owner: Owner) -> Option<TrackId> {
        let has = |(id, track): &(TrackId, &Track)| match owner {
            Owner::Track(track) => *id == track,
            Owner::Pad(pad) => track.pads().any(|(id, _)| id == pad),
            Owner::Device(device) => track.sounds().any(|(id, _)| id == device),
        };
        self.tracks().find(has).map(|(id, _)| id)
    }

    pub(crate) fn check_points(&self, more: usize) -> Result<(), EditError> {
        let now: usize = self.tracks().map(|(_, track)| track.point_count()).sum();
        if more > 0 && now + more > Self::MOST_POINTS {
            return Err(EditError::TooManyPoints);
        }
        Ok(())
    }

    fn lines_mut(&mut self, owner: Owner) -> Result<&mut Lines, EditError> {
        Ok(match owner {
            Owner::Track(id) => {
                let place = self.index_of(id)?;
                &mut self.tracks[place].1.lines
            }
            Owner::Pad(id) => {
                let (track, place) = self.find_pad(id)?;
                &mut self.tracks[track].1.pads[place].1.lines
            }
            Owner::Device(id) => self.sound_mut(id)?.lines_mut(),
        })
    }

    /// Whether [`Command::SetPoints`] would change nothing.
    pub(crate) fn has_points(&self, target: Target, range: &Range<i64>, new: &[Point]) -> bool {
        let Some(lines) = self.lines(target.owner) else {
            return false;
        };
        let line = lines.get(target.control);
        line.map_or(&[][..], |line| &line.points[line.within(range)]) == new
    }

    /// See [`Command::SetPoints`].
    pub(crate) fn set_points(
        &mut self,
        target: Target,
        range: Range<i64>,
        new: Vec<Point>,
    ) -> Result<Command, EditError> {
        let old = self.lines(target.owner).ok_or(match target.owner {
            Owner::Track(_) => EditError::MissingTrack,
            Owner::Pad(_) => EditError::MissingPad,
            Owner::Device(_) => EditError::MissingDevice,
        })?;
        let fits = 0 <= range.start && range.start <= range.end && range.end <= Self::LONGEST + 1;
        let new = Line::new(new).ok_or(EditError::BadPoints)?.points;
        if !fits || !new.iter().all(|point| range.contains(&point.tick)) {
            return Err(EditError::BadPoints);
        }
        if !matches!(target.owner, Owner::Device(_)) {
            check_mix(target.control, &new)?;
        }
        let places = old
            .get(target.control)
            .map_or(0..0, |line| line.within(&range));
        self.check_points(new.len().saturating_sub(places.len()))?;
        let lines = self.lines_mut(target.owner)?;
        let line = lines.0.entry(target.control).or_default();
        let undo: Vec<_> = line.points.splice(places, new).collect();
        if line.points.is_empty() {
            lines.0.remove(&target.control);
        }
        Ok(Command::SetPoints(target, range, undo))
    }
}

#[cfg(test)]
mod tests {
    use fq_time::bar_start;

    use super::*;
    use crate::{Chain, Effect, History, Instrument, Sound};

    const ALL: Range<i64> = 0..Song::LONGEST + 1;
    const CUTOFF: ControlId = ControlId(30);

    fn track(song: &Song) -> TrackId {
        song.tracks().next().unwrap().0
    }

    fn synth(song: &Song) -> Target {
        let device = song.tracks().next().unwrap().1.instrument().0;
        Target::device(device, CUTOFF)
    }

    fn ticks(song: &Song, target: Target) -> Vec<i64> {
        let line = song.line(target).map(Line::points).unwrap_or_default();
        line.iter().map(|point| point.tick).collect()
    }

    fn add_filter(song: &mut Song) -> DeviceId {
        let (id, chain) = (song.new_device_id(), Chain::Track(track(song)));
        let filter = Box::new(Effect::new("freequency.filter"));
        song.apply(Command::AddEffect(chain, id, 0, filter))
            .unwrap();
        id
    }

    #[test]
    fn points_are_added_changed_and_removed_and_each_change_can_be_undone() {
        let mut song = Song::default();
        let target = synth(&song);
        let empty = song.clone();
        let points = [
            Point::new(0, 200.0),
            Point::new(100, 4_000.0).bent(0.5),
            Point::new(200, 300.0).held(),
        ];
        let undo = song
            .apply(Command::SetPoints(target, ALL, points.to_vec()))
            .unwrap();
        assert_eq!(undo, Command::SetPoints(target, ALL, vec![]));
        assert_eq!(song.line(target).unwrap().points(), points);
        let before = song.clone();
        // One point moves. The others stay.
        let moved = Command::SetPoints(target, 50..151, vec![Point::new(120, 5_000.0)]);
        let back = song.apply(moved).unwrap();
        assert_eq!(ticks(&song, target), [0, 120, 200]);
        assert_eq!(back, Command::SetPoints(target, 50..151, vec![points[1]]));
        song.apply(back).unwrap();
        assert_eq!(song, before);
        song.apply(undo).unwrap();
        assert_eq!(song.line(target), None);
        assert_eq!(song, empty);
    }

    #[test]
    fn the_mixer_uses_the_same_addresses_as_a_device() {
        let mut song = Song::default();
        let owner = Owner::Track(track(&song));
        for (control, good, bad) in [(VOLUME, -60.0, 6.1), (PAN, 1.0, -1.1)] {
            let target = Target::new(owner, control);
            let set = |value| Command::SetPoints(target, ALL, vec![Point::new(5, value)]);
            assert_eq!(song.apply(set(bad)), Err(EditError::BadPoints));
            song.apply(set(good)).unwrap();
            assert_eq!(song.line(target).unwrap().points()[0].value, good);
        }
        // A mixer has no other controls.
        let other = Target::new(owner, ControlId(99));
        let set = Command::SetPoints(other, ALL, vec![Point::new(5, 0.0)]);
        assert_eq!(song.apply(set), Err(EditError::BadPoints));
        let all: Vec<_> = song.all_lines().map(|(target, _)| target.control).collect();
        assert_eq!(all, [VOLUME, PAN]);
    }

    #[test]
    fn a_line_goes_and_comes_back_with_its_owner() {
        let mut song = Song::default();
        let filter = add_filter(&mut song);
        let target = Target::device(filter, ControlId(2));
        let set = Command::SetPoints(target, ALL, vec![Point::new(5, 900.0)]);
        song.apply(set).unwrap();
        assert_eq!(song.track_with(target.owner), Some(track(&song)));
        let before = song.clone();
        let undo = song.apply(Command::RemoveEffect(filter)).unwrap();
        assert_eq!(song.line(target), None);
        assert_eq!(song.all_lines().count(), 0);
        assert_eq!(song.track_with(target.owner), None);
        song.apply(undo).unwrap();
        assert_eq!(song, before);

        // The same for an instrument, and for a whole track.
        let synth = synth(&song);
        let set = Command::SetPoints(synth, ALL, vec![Point::new(5, 900.0)]);
        song.apply(set).unwrap();
        let before = song.clone();
        let other = Instrument {
            kind: Track::SYNTH.into(),
            sound: Sound::default(),
            zone: None,
            recorded: None,
        };
        let change =
            Command::SetInstrument(track(&song), song.new_device_id(), Box::new(other.clone()));
        let undo = song.apply(change).unwrap();
        assert_eq!(song.line(synth), None);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        let new = Track::new(song.new_track_info(), song.new_device_id());
        let id = song.new_track_id();
        song.apply(Command::AddTrack(id, 1, Box::new(new))).unwrap();
        let before = song.clone();
        let undo = song.apply(Command::RemoveTrack(track(&song))).unwrap();
        assert_eq!(song.all_lines().count(), 0);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn a_pad_has_lines_of_its_own() {
        let mut song = Song::default();
        let (rack, _) = crate::pad::tests::rack(&mut song);
        let id = song.new_pad_id();
        let pad = Pad::new(crate::pad::tests::info(36), song.new_device_id());
        song.apply(Command::AddPad(rack, id, Box::new(pad)))
            .unwrap();
        let target = Target::new(Owner::Pad(id), VOLUME);
        let points = vec![Point::new(0, -12.0), Point::new(bar_start(1), 0.0)];
        song.apply(Command::SetPoints(target, ALL, points)).unwrap();
        assert_eq!(song.track_with(target.owner), Some(rack));
        assert!(song.all_lines().eq([(target, song.line(target).unwrap())]));
        let before = song.clone();
        let undo = song.apply(Command::RemovePad(id)).unwrap();
        assert_eq!(song.line(target), None);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn what_is_not_allowed_changes_nothing() {
        let mut song = Song::default();
        let target = synth(&song);
        let before = song.clone();
        let point = Point::new(50, 1.0);
        let points = |points: &[Point]| Command::SetPoints(target, 0..100, points.to_vec());
        for bad in [
            points(&[Point::new(100, 1.0)]),
            points(&[point, point]),
            points(&[point, Point::new(20, 1.0)]),
            points(&[Point::new(5, f32::NAN)]),
            points(&[point.bent(1.01)]),
            points(&[point.bent(f32::NAN)]),
            Command::SetPoints(target, -1..100, vec![]),
            Command::SetPoints(target, Range { start: 9, end: 8 }, vec![]),
            Command::SetPoints(target, 0..Song::LONGEST + 2, vec![]),
        ] {
            assert_eq!(
                song.apply(bad.clone()),
                Err(EditError::BadPoints),
                "{bad:?}"
            );
        }
        for (owner, error) in [
            (Owner::Track(song.new_track_id()), EditError::MissingTrack),
            (Owner::Pad(song.new_pad_id()), EditError::MissingPad),
            (
                Owner::Device(song.new_device_id()),
                EditError::MissingDevice,
            ),
        ] {
            let missing = Command::SetPoints(Target::new(owner, VOLUME), ALL, vec![]);
            assert_eq!(song.apply(missing), Err(error));
        }
        assert_eq!(song, before);
    }

    #[test]
    fn a_full_song_refuses_only_more_points() {
        let mut song = Song::default();
        let target = synth(&song);
        let many = (0..Song::MOST_POINTS as i64).map(|tick| Point::new(tick, 1.0));
        let set = Command::SetPoints(target, ALL, many.collect());
        song.apply(set).unwrap();
        let pan = Target::new(Owner::Track(track(&song)), PAN);
        let more = Command::SetPoints(pan, ALL, vec![Point::new(0, 0.0)]);
        assert_eq!(song.apply(more.clone()), Err(EditError::TooManyPoints));
        let same = Command::SetPoints(target, 0..1, vec![Point::new(0, 2.0)]);
        song.apply(same).unwrap();
        song.apply(Command::SetPoints(target, 0..1, vec![]))
            .unwrap();
        song.apply(more).unwrap();
        // A whole track cannot bring more either.
        let mut track = song.tracks().next().unwrap().1.clone();
        (track.instrument_id, track.clips) = (song.new_device_id(), vec![]);
        let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
        assert_eq!(song.apply(add), Err(EditError::TooManyPoints));
    }

    #[test]
    fn one_drag_is_one_step_and_no_change_is_none() {
        let mut song = Song::default();
        let filter = add_filter(&mut song);
        let target = Target::device(filter, ControlId(2));
        let mut history = History::new(song);
        let before = history.song().clone();
        let set = |value| Command::SetPoints(target, 5..6, vec![Point::new(5, value)]);
        for value in [1.0, 2.0, 3.0] {
            history.apply(set(value)).unwrap();
        }
        history.end_step();
        history.apply(set(3.0)).unwrap();
        assert_eq!(history.take_changes().len(), 3);
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(!history.can_undo());
        assert!(history.redo());
        assert_eq!(history.song().line(target).unwrap().points()[0].value, 3.0);
    }

    #[test]
    fn a_line_knows_whether_it_changes_anything() {
        let flat = Line::new([Point::new(0, 1.0), Point::new(9, 1.0)]).unwrap();
        assert!(!flat.moves());
        let line = Line::new([Point::new(0, 1.0), Point::new(9, 1.5)]).unwrap();
        assert!(line.moves());
    }
}
