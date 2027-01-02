//! Clips of sound, which play part of a sound file at its own speed.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use fq_time::Tempo;

use crate::{ClipId, Command, DeviceId, EditError, NoteId, Song, SoundFile, Track, TrackId};

/// Where a clip of sound starts, and which part of its file it plays. Past the end of the
/// file, it plays the file again from the beginning.
///
/// Where it ends in the song is not here, because that follows from the tempo: see
/// [`Track::sound_places`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundTimes {
    /// In ticks of the song.
    pub start: i64,
    /// The first sample of the file that it plays.
    pub from: u64,
    /// How many samples it plays, if nothing comes in its way. More than are left in the file
    /// after `from` repeats the file.
    pub length: u64,
    /// How much louder or quieter than its file it plays, in tenths of a decibel.
    pub level: i16,
}

impl SoundTimes {
    /// The quietest and the loudest that a clip may be, in tenths of a decibel.
    pub const QUIETEST: i16 = -600;
    pub const LOUDEST: i16 = 240;

    /// What each of the file's samples is multiplied by.
    pub fn gain(&self) -> f32 {
        10.0_f32.powf(f32::from(self.level) / 200.0)
    }

    /// No clip plays fewer samples than this, unless its whole file is shorter.
    pub const SHORTEST: u64 = 64;

    /// No clip repeats its file more often than this.
    pub const MOST_REPEATS: u64 = 4_096;

    /// All of a sound, from here on.
    pub fn whole(start: i64, sound: &SoundFile) -> Self {
        Self {
            start,
            from: 0,
            length: sound.frames,
            level: 0,
        }
    }

    /// These after its edges moved, from `place` to `to`, both in ticks, in a file of `frames`
    /// samples of which `per_tick` pass in a tick. The sound stays where it is in the song.
    /// An edge that goes past the file repeats it, on either side.
    ///
    /// If the end did not move, what a following clip hides stays as it was.
    pub fn with_edges(self, place: Range<i64>, to: Range<i64>, per_tick: f64, frames: u64) -> Self {
        let samples = |ticks: i64| (ticks as f64 * per_tick).round() as i64;
        let moved = samples(to.start - place.start);
        let from = self.after(moved, frames);
        let length = if to.end == place.end {
            (self.length as i64).saturating_sub(moved)
        } else {
            samples(to.end - to.start)
        };
        let shortest = Self::SHORTEST.min(frames);
        let longest = frames.saturating_mul(Self::MOST_REPEATS);
        Self {
            start: to.start,
            from,
            length: (length.max(0) as u64).clamp(shortest, longest),
            ..self
        }
    }

    /// The sample of the file that is heard this many samples after `from`, or before it if
    /// negative.
    pub fn after(&self, samples: i64, frames: u64) -> u64 {
        let frames = i64::try_from(frames.max(1)).unwrap_or(i64::MAX);
        let from = i64::try_from(self.from).unwrap_or(i64::MAX);
        from.saturating_add(samples).rem_euclid(frames) as u64
    }

    /// Whether a clip of this file may have these.
    fn are_allowed(&self, sound: &SoundFile) -> bool {
        (0..Song::LONGEST).contains(&self.start)
            && self.from < sound.frames.max(1)
            && self.length >= Self::SHORTEST.min(sound.frames)
            && self.length <= sound.frames.saturating_mul(Self::MOST_REPEATS)
            && (Self::QUIETEST..=Self::LOUDEST).contains(&self.level)
    }
}

/// Part of a sound file, somewhere on a sound track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundClip {
    pub sound: SoundFile,
    pub times: SoundTimes,
}

impl SoundClip {
    /// How many samples of its file pass in one tick of the song.
    pub(crate) fn samples_per_tick(&self, tempo: Tempo) -> f64 {
        tempo.samples_per_tick(self.sound.sample_rate.into())
    }

    /// The first tick after all of it has played, if nothing comes in its way. Never past the
    /// end of the longest song.
    pub fn whole_end(&self, tempo: Tempo) -> i64 {
        let ticks = (self.times.length as f64 / self.samples_per_tick(tempo)).ceil();
        let end = self.times.start.saturating_add((ticks as i64).max(1));
        end.min(Song::LONGEST)
    }

    /// Whether the song may have a clip like this.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        if self.sound.frames > Song::LONGEST_SOUND {
            return Err(EditError::SoundTooLong);
        }
        // A sound without samples would pass as whole.
        let good =
            self.sound.frames > 0 && self.sound.is_good() && self.times.are_allowed(&self.sound);
        good.then_some(()).ok_or(EditError::BadSoundClip)
    }
}

impl Track {
    /// Whether this is a sound track. It holds clips of sound instead of notes, and has no
    /// instrument.
    pub fn is_sound(&self) -> bool {
        self.kind == Self::SOUND
    }

    /// Adds a clip of sound. For new tracks, and for reading a saved song. Checked when the
    /// track joins a song.
    pub fn with_sound_clip(mut self, id: ClipId, clip: SoundClip) -> Self {
        self.insert_sound_clip(id, clip);
        self
    }

    fn insert_sound_clip(&mut self, id: ClipId, clip: SoundClip) {
        let start = clip.times.start;
        let place = self
            .sound_clips
            .partition_point(|(_, c)| c.times.start < start);
        self.sound_clips.insert(place, (id, clip));
    }

    /// In order of their start. Only a sound track has any.
    pub fn sound_clips(&self) -> impl Iterator<Item = (ClipId, &SoundClip)> + '_ {
        self.sound_clips.iter().map(|(id, clip)| (*id, clip))
    }

    /// Each clip of sound, with the ticks in which it is heard at this tempo. It stops early if
    /// the next one starts before it is over.
    pub fn sound_places(
        &self,
        tempo: Tempo,
    ) -> impl Iterator<Item = (ClipId, &SoundClip, Range<i64>)> + '_ {
        let next = self.sound_clips.iter().skip(1);
        let next = next.map(|(_, clip)| clip.times.start);
        let next = next.chain(std::iter::once(Song::LONGEST));
        self.sound_clips.iter().zip(next).map(move |(one, next)| {
            let (id, clip) = one;
            (*id, clip, clip.times.start..clip.whole_end(tempo).min(next))
        })
    }

    /// Whether it holds only what a track of its kind can.
    pub(crate) fn check_kind(&self) -> Result<(), EditError> {
        let good = if self.is_sound() {
            self.clips.is_empty()
                && self.pads.is_empty()
                && self.zone.is_none()
                && self.recorded.is_none()
                && self.sound == crate::Sound::default()
        } else {
            self.sound_clips.is_empty()
        };
        good.then_some(()).ok_or(EditError::NotesOrSound)
    }
}

impl Song {
    /// A clip of sound, wherever it is.
    pub fn sound_clip(&self, id: ClipId) -> Option<&SoundClip> {
        let (track, place) = self.find_sound_clip(id)?;
        Some(&self.tracks[track].1.sound_clips[place].1)
    }

    /// The file of every clip of sound. A damaged song can say two things about one file.
    pub fn all_timeline_files(&self) -> impl Iterator<Item = &SoundFile> + '_ {
        self.all_sound_clips().map(|(_, clip)| &clip.sound)
    }

    /// Every file that is on the timeline, once. They are not those of instruments.
    pub fn timeline_files(&self) -> impl Iterator<Item = &SoundFile> + '_ {
        let mut seen = BTreeSet::new();
        let sounds = self.all_sound_clips().map(|(_, clip)| &clip.sound);
        sounds.filter(move |sound| seen.insert(&sound.file))
    }

    pub(crate) fn all_sound_clips(&self) -> impl Iterator<Item = &(ClipId, SoundClip)> + '_ {
        self.tracks.iter().flat_map(|(_, track)| &track.sound_clips)
    }

    /// Where a clip's track is in the list, and where the clip is in that track.
    pub(crate) fn find_sound_clip(&self, id: ClipId) -> Option<(usize, usize)> {
        let mut tracks = self.tracks.iter().enumerate();
        tracks.find_map(|(i, (_, track))| {
            let place = track.sound_clips.iter().position(|(clip, _)| *clip == id)?;
            Some((i, place))
        })
    }

    pub(crate) fn add_sound_clip(
        &mut self,
        track: TrackId,
        id: ClipId,
        clip: SoundClip,
    ) -> Result<Command, EditError> {
        let track = self.index_of(track)?;
        if !self.tracks[track].1.is_sound() {
            return Err(EditError::NotesOrSound);
        }
        let new = [(id, clip)];
        let next = self.check_sound_clips(&new)?;
        let [(id, clip)] = new;
        self.check_start(track, clip.times.start, None)?;
        self.start_ids_at(TrackId(0), next, NoteId(0), DeviceId(0));
        self.tracks[track].1.insert_sound_clip(id, clip);
        Ok(Command::RemoveClip(id))
    }

    pub(crate) fn remove_sound_clip(&mut self, id: ClipId) -> Result<Command, EditError> {
        let (track, place) = self.find_sound_clip(id).ok_or(EditError::MissingClip)?;
        let (track, from) = &mut self.tracks[track];
        let (id, clip) = from.sound_clips.remove(place);
        Ok(Command::AddSoundClip(*track, id, Box::new(clip)))
    }

    pub(crate) fn change_sound_clip(
        &mut self,
        id: ClipId,
        track: TrackId,
        times: SoundTimes,
    ) -> Result<Command, EditError> {
        let (from, place) = self.find_sound_clip(id).ok_or(EditError::MissingClip)?;
        let to = self.index_of(track)?;
        if !self.tracks[to].1.is_sound() {
            return Err(EditError::NotesOrSound);
        }
        if !times.are_allowed(&self.tracks[from].1.sound_clips[place].1.sound) {
            return Err(EditError::BadSoundClip);
        }
        self.check_start(to, times.start, Some(id))?;
        let (id, mut clip) = self.tracks[from].1.sound_clips.remove(place);
        let old = std::mem::replace(&mut clip.times, times);
        self.tracks[to].1.insert_sound_clip(id, clip);
        Ok(Command::ChangeSoundClip(id, self.tracks[from].0, old))
    }

    /// Two clips of sound on one track never start together. They can otherwise run into each
    /// other, because a faster tempo makes each of them cover more bars.
    fn check_start(
        &self,
        track: usize,
        start: i64,
        except: Option<ClipId>,
    ) -> Result<(), EditError> {
        let mut clips = self.tracks[track].1.sound_clips.iter();
        if clips.any(|(id, clip)| Some(*id) != except && clip.times.start == start) {
            return Err(EditError::ClipOverlap);
        }
        Ok(())
    }

    /// Whether these clips could all join the song, wherever they are. Returns the id that the
    /// next clip may have.
    pub(crate) fn check_sound_clips(
        &self,
        clips: &[(ClipId, SoundClip)],
    ) -> Result<ClipId, EditError> {
        if clips.is_empty() {
            return Ok(ClipId(0));
        }
        if self.clip_count() + clips.len() > Self::MOST_CLIPS {
            return Err(EditError::TooManyClips);
        }
        let mut ids: BTreeSet<_> = self.clip_ids().collect();
        let mut next = 0;
        for (id, clip) in clips {
            if !ids.insert(*id) {
                return Err(EditError::IdInUse);
            }
            next = next.max(id.0.checked_add(1).ok_or(EditError::OutOfRange)?);
            clip.check()?;
        }
        let mut files = BTreeMap::new();
        for (_, clip) in self.all_sound_clips().chain(clips) {
            // A damaged song can say two things about one file.
            let frames = files.entry(clip.sound.file.as_str()).or_insert(0);
            *frames = clip.sound.frames.max(*frames);
        }
        if files.values().sum::<u64>() > Self::MOST_TIMELINE_SOUND {
            return Err(EditError::TooMuchSound);
        }
        let zones = self.zone_files().map(|sound| sound.file.as_str());
        let files: BTreeSet<_> = files.into_keys().chain(zones).collect();
        if files.len() > Self::MOST_SOUND_FILES {
            return Err(EditError::TooManySounds);
        }
        Ok(ClipId(next))
    }

    /// How many clips there are, of notes and of sound.
    pub(crate) fn clip_count(&self) -> usize {
        let counts = self.tracks.iter();
        counts
            .map(|(_, track)| track.clips.len() + track.sound_clips.len())
            .sum()
    }

    /// Those of clips of notes, then those of clips of sound.
    pub(crate) fn clip_ids(&self) -> impl Iterator<Item = ClipId> + '_ {
        let notes = self.all_clips().map(|(id, _)| *id);
        notes.chain(self.all_sound_clips().map(|(id, _)| *id))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tests::{CLIP, note};
    use crate::zone::tests::sound;
    use crate::{Clip, ClipTimes, Instrument, Sound, Zone};

    /// At 120 beats per minute, this is half a second, or 22,050 samples.
    const BEAT: i64 = fq_time::TICKS_PER_QUARTER;

    /// Adds an empty sound track below the others.
    pub fn sound_track(song: &mut Song) -> TrackId {
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::SOUND);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        id
    }

    /// All of a file with this many samples, from this beat on.
    pub fn clip(number: u64, beat: i64, frames: u64) -> SoundClip {
        let sound = sound(number, frames);
        SoundClip {
            times: SoundTimes::whole(beat * BEAT, &sound),
            sound,
        }
    }

    pub fn add(song: &mut Song, track: TrackId, clip: SoundClip) -> Result<ClipId, EditError> {
        let id = song.new_clip_id();
        song.apply(Command::AddSoundClip(track, id, Box::new(clip)))
            .map(|_| id)
    }

    fn places(song: &Song, track: TrackId) -> Vec<Range<i64>> {
        let track = song.track(track).unwrap();
        let places = track.sound_places(song.tempo());
        places.map(|(_, _, place)| place).collect()
    }

    #[test]
    fn each_command_returns_its_opposite() {
        let mut song = Song::default();
        let (first, second) = (sound_track(&mut song), sound_track(&mut song));
        let id = song.new_clip_id();
        let one = clip(1, 4, 44_100);
        let moved = SoundTimes {
            start: BEAT,
            from: 100,
            length: 1_000,
            level: 0,
        };
        let add = Command::AddSoundClip(first, id, Box::new(one.clone()));
        let empty = song.clone();
        let remove = song.apply(add.clone()).unwrap();
        assert_eq!(remove, Command::RemoveClip(id));
        assert_eq!(
            (song.sound_clip(id), song.track_of(id)),
            (Some(&one), Some(first))
        );
        assert_ne!(song, empty);
        // It is not a clip of notes.
        assert_eq!(song.clip(id), None);
        assert_ne!(song.new_clip_id(), id);

        let before = song.clone();
        let back = song
            .apply(Command::ChangeSoundClip(id, second, moved))
            .unwrap();
        assert_eq!(back, Command::ChangeSoundClip(id, first, one.times));
        assert_eq!(song.track_of(id), Some(second));
        assert_eq!(song.sound_clip(id).unwrap().times, moved);
        song.apply(back).unwrap();
        assert_eq!(song, before);
        assert_eq!(song.apply(remove).unwrap(), add);
        assert_eq!(song, empty);
    }

    #[test]
    fn a_clip_covers_more_bars_at_a_faster_tempo_and_never_changes() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        add(&mut song, track, clip(1, 0, 44_100)).unwrap();
        add(&mut song, track, clip(2, 3, 22_050)).unwrap();
        let before = song.clone();
        assert_eq!(places(&song, track), [0..2 * BEAT, 3 * BEAT..4 * BEAT]);
        assert_eq!(song.end(), fq_time::bar_start(2));
        let set = |song: &mut Song, bpm| {
            let tempo = Tempo::new(bpm).unwrap();
            song.apply(Command::SetTempo(tempo)).unwrap()
        };
        let back = set(&mut song, 240.0);
        // The first stops where the second starts.
        assert_eq!(places(&song, track), [0..3 * BEAT, 3 * BEAT..5 * BEAT]);
        set(&mut song, 60.0);
        assert_eq!(
            places(&song, track),
            [0..BEAT, 3 * BEAT..3 * BEAT + BEAT / 2]
        );
        song.apply(back).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn the_song_ends_after_its_last_sound() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        add(&mut song, track, clip(1, 20, 22_050)).unwrap();
        assert_eq!(song.end(), 21 * BEAT);
        // Even part of a tick counts.
        add(&mut song, track, clip(2, 30, 22_051)).unwrap();
        assert_eq!(song.end(), 31 * BEAT + 4);
        let last = Song::LONGEST / BEAT - 1;
        add(&mut song, track, clip(3, last, 441_000)).unwrap();
        assert_eq!(song.end(), Song::LONGEST);
    }

    #[test]
    fn a_track_holds_notes_or_sound_but_never_both() {
        let mut song = Song::default();
        let notes = TrackId(0);
        let track = sound_track(&mut song);
        let id = add(&mut song, track, clip(1, 0, 44_100)).unwrap();
        let before = song.clone();
        let free = song.new_clip_id();
        let part = Clip::new(ClipTimes::new(20 * BEAT, 4 * BEAT));
        let device = song.track(track).unwrap().instrument().0;
        let instrument = |kind: &str| {
            Box::new(Instrument {
                kind: kind.into(),
                sound: Sound::default(),
                zone: None,
                recorded: None,
            })
        };
        let new = song.new_device_id();
        let times = song.sound_clip(id).unwrap().times;
        for command in [
            Command::AddSoundClip(notes, free, Box::new(clip(1, 20, 44_100))),
            Command::ChangeSoundClip(id, notes, times),
            Command::AddClip(track, free, Box::new(part.clone())),
            Command::ChangeClip(CLIP, track, part.times()),
            // An instrument would have nothing to play, and the clips would be lost.
            Command::SetInstrument(track, new, instrument(Track::SYNTH)),
            Command::SetInstrument(notes, new, instrument(Track::SOUND)),
        ] {
            let result = song.apply(command.clone());
            assert_eq!(result, Err(EditError::NotesOrSound), "{command:?}");
        }
        // It has no instrument to change.
        for command in [
            Command::SetControl(device, crate::ControlId(1), Some(1.0)),
            Command::SetPreset(device, Some(crate::PresetId(1))),
            Command::SetZone(device, Some(Box::new(Zone::whole(sound(1, 500))))),
        ] {
            assert_eq!(song.apply(command), Err(EditError::MissingDevice));
        }
        let info = song.new_track_info();
        let track = || Track::new(info.clone(), new);
        let on = |track: Track| track.with_kind(Track::SOUND);
        let zone = Zone::whole(sound(1, 500));
        let mut set = Sound::default();
        set.set_preset(Some(crate::PresetId(1)));
        for bad in [
            track().with_sound_clip(free, clip(1, 0, 44_100)),
            on(track()).with_clip(free, part),
            on(track()).with_zone(Some(zone)),
            on(track()).with_sound(set),
        ] {
            let add = Command::AddTrack(song.new_track_id(), 1, Box::new(bad));
            assert_eq!(song.apply(add), Err(EditError::NotesOrSound));
        }
        assert_eq!(song, before);
    }

    #[test]
    fn past_its_end_a_file_plays_again() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let id = add(&mut song, track, clip(1, 0, 22_050)).unwrap();
        let times = SoundTimes {
            from: 11_025,
            length: 66_150,
            ..song.sound_clip(id).unwrap().times
        };
        song.apply(Command::ChangeSoundClip(id, track, times))
            .unwrap();
        assert_eq!(places(&song, track), [0..3 * BEAT]);
    }

    #[test]
    fn edges_move_and_the_sound_stays_where_it_is() {
        // 100 samples to a tick, in a file of 40,000.
        let times = SoundTimes {
            start: 100,
            from: 10_000,
            length: 20_000,
            level: 0,
        };
        let to = |start, end| times.with_edges(100..300, start..end, 100.0, 40_000);
        let of = |start, from, length| SoundTimes {
            start,
            from,
            length,
            level: 0,
        };
        assert_eq!(to(150, 300), of(150, 15_000, 15_000));
        assert_eq!(to(50, 300), of(50, 5_000, 25_000));
        assert_eq!(to(100, 250), of(100, 10_000, 15_000));
        // Past the end of the file, and before its start, it repeats.
        assert_eq!(to(100, 600), of(100, 10_000, 50_000));
        assert_eq!(to(0, 300), of(0, 0, 30_000));
        assert_eq!(to(-50, 300).from, 35_000);
        // It is never shorter than the shortest.
        assert_eq!(to(100, 100).length, SoundTimes::SHORTEST);
        // What the next clip hides stays as it was.
        let hidden = times.with_edges(100..200, 150..200, 100.0, 40_000);
        assert_eq!(hidden, of(150, 15_000, 15_000));
    }

    #[test]
    fn a_level_has_limits_and_a_cut_keeps_it() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let id = add(&mut song, track, clip(1, 0, 44_100)).unwrap();
        let times = |level| SoundTimes {
            level,
            ..clip(1, 0, 44_100).times
        };
        assert_eq!(times(0).gain(), 1.0);
        assert!((times(200).gain() - 10.0).abs() < 1e-5);
        for level in [SoundTimes::QUIETEST - 1, SoundTimes::LOUDEST + 1] {
            let change = Command::ChangeSoundClip(id, track, times(level));
            assert_eq!(song.apply(change), Err(EditError::BadSoundClip));
        }
        for level in [SoundTimes::QUIETEST, SoundTimes::LOUDEST, -35] {
            let change = Command::ChangeSoundClip(id, track, times(level));
            song.apply(change).unwrap();
        }
        let trimmed = times(-35).with_edges(0..BEAT, BEAT / 2..BEAT, 1.0, 44_100);
        assert_eq!(trimmed.level, -35);
    }

    #[test]
    fn a_bad_clip_changes_nothing() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let good = clip(1, 0, 44_100);
        let id = add(&mut song, track, good.clone()).unwrap();
        let before = song.clone();
        let with = |start, from, length| SoundTimes {
            start,
            from,
            length,
            level: 0,
        };
        for times in [
            with(-1, 0, 44_100),
            with(Song::LONGEST, 0, 44_100),
            with(i64::MAX, 0, 44_100),
            with(0, 44_100, 64),
            with(0, 0, 44_100 * SoundTimes::MOST_REPEATS + 1),
            with(0, 0, 0),
            with(0, 0, 63),
            with(0, u64::MAX, 64),
            with(0, 64, u64::MAX),
        ] {
            let change = Command::ChangeSoundClip(id, track, times);
            assert_eq!(
                song.apply(change),
                Err(EditError::BadSoundClip),
                "{times:?}"
            );
            let sound = good.sound.clone();
            let result = add(&mut song, track, SoundClip { sound, times });
            assert_eq!(result, Err(EditError::BadSoundClip), "{times:?}");
        }
        let mut named = good.clone();
        named.sound.file = "../../secret.wav".into();
        let mut no_rate = clip(1, 8, 44_100);
        no_rate.sound.sample_rate = 0;
        for bad in [named, no_rate, clip(1, 8, 0)] {
            assert_eq!(add(&mut song, track, bad), Err(EditError::BadSoundClip));
        }
        // Another that starts at the same place would hide it.
        let again = add(&mut song, track, clip(2, 0, 5_000));
        assert_eq!(again, Err(EditError::ClipOverlap));
        let taken = Command::AddSoundClip(track, CLIP, Box::new(clip(2, 8, 5_000)));
        assert_eq!(song.apply(taken), Err(EditError::IdInUse));
        let part = Box::new(Clip::new(ClipTimes::new(20 * BEAT, BEAT)));
        let taken = Command::AddClip(TrackId(0), id, part);
        assert_eq!(song.apply(taken), Err(EditError::IdInUse));
        let missing = Command::ChangeSoundClip(CLIP, track, good.times);
        assert_eq!(song.apply(missing), Err(EditError::MissingClip));
        assert_eq!(song, before);
        // A very short sound is used whole.
        add(&mut song, track, clip(3, 8, 1)).unwrap();
    }

    #[test]
    fn a_song_has_room_for_30_minutes_on_its_timeline() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let most = Song::LONGEST_SOUND;
        let long = add(&mut song, track, clip(1, 0, most + 1));
        assert_eq!(long, Err(EditError::SoundTooLong));
        for number in 0..3 {
            add(&mut song, track, clip(number, number as i64, most)).unwrap();
        }
        // Using a file again takes no more room, and instruments have room of their own.
        add(&mut song, track, clip(1, 10, most)).unwrap();
        let zone = Zone::whole(sound(9, Song::MOST_SOUND));
        song.apply(Command::SetZone(DeviceId(0), Some(Box::new(zone))))
            .unwrap();
        let before = song.clone();
        let more = add(&mut song, track, clip(4, 20, 64));
        assert_eq!(more, Err(EditError::TooMuchSound));
        let info = song.new_track_info();
        let other = Track::new(info, song.new_device_id())
            .with_kind(Track::SOUND)
            .with_sound_clip(song.new_clip_id(), clip(4, 20, 64));
        let add = Command::AddTrack(song.new_track_id(), 0, Box::new(other));
        assert_eq!(song.apply(add), Err(EditError::TooMuchSound));
        assert_eq!(song, before);
        let files = song.timeline_files().map(|sound| &sound.file);
        assert_eq!(files.count(), 3);
        assert_eq!(song.sound_files().count(), 4);
    }

    #[test]
    fn instruments_and_the_timeline_share_the_number_of_files() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let set = |song: &mut Song, number| {
            let zone = Box::new(Zone::whole(sound(number, 500)));
            song.apply(Command::SetZone(DeviceId(0), Some(zone)))
        };
        set(&mut song, 0).unwrap();
        for number in 1..Song::MOST_SOUND_FILES as i64 {
            add(&mut song, track, clip(number as u64, number, 500)).unwrap();
        }
        let more = add(&mut song, track, clip(500, 500, 500));
        assert_eq!(more, Err(EditError::TooManySounds));
        // One that both use counts once.
        add(&mut song, track, clip(0, 500, 500)).unwrap();
        assert_eq!(set(&mut song, 500), Err(EditError::TooManySounds));
        set(&mut song, 1).unwrap();
    }

    #[test]
    fn clips_of_notes_and_of_sound_share_their_number() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        for i in 1..Song::MOST_CLIPS as i64 {
            let mut clip = clip(1, 0, 500);
            clip.times.start = i;
            add(&mut song, track, clip).unwrap();
        }
        let more = add(&mut song, track, clip(1, 100, 500));
        assert_eq!(more, Err(EditError::TooManyClips));
        let part = Box::new(Clip::new(ClipTimes::new(20 * BEAT, BEAT)));
        let more = Command::AddClip(TrackId(0), song.new_clip_id(), part);
        assert_eq!(song.apply(more), Err(EditError::TooManyClips));
        assert_eq!(song.room_to_copy(track), Err(EditError::TooManyClips));
    }

    #[test]
    fn a_track_keeps_its_clips_when_it_goes_and_comes_back() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let id = add(&mut song, track, clip(1, 0, 44_100)).unwrap();
        add(&mut song, track, clip(2, 8, 44_100)).unwrap();
        let before = song.clone();
        let undo = song.apply(Command::RemoveTrack(track)).unwrap();
        assert_eq!(
            (song.sound_clip(id), song.timeline_files().count()),
            (None, 0)
        );
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        // Its id is still taken.
        let note = Command::AddNote(id, song.new_note_id(), note(60, 0, 1));
        assert_eq!(song.apply(note), Err(EditError::MissingClip));
    }

    #[test]
    fn a_copy_of_a_sound_track_has_the_same_sounds() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        add(&mut song, track, clip(1, 0, 44_100)).unwrap();
        add(&mut song, track, clip(2, 8, 44_100)).unwrap();
        let new = song.new_track_id();
        song.room_to_copy(track).unwrap();
        let copy = song.copy_track(track, "Copy".into()).unwrap();
        song.apply(copy).unwrap();
        let clips = |id| {
            let track = song.track(id).unwrap();
            let clips = track.sound_clips().map(|(id, clip)| (id, clip.clone()));
            clips.unzip::<_, _, Vec<_>, Vec<_>>()
        };
        let (old, copy) = (clips(track), clips(new));
        assert_eq!(old.1, copy.1);
        assert!(copy.0.iter().all(|id| !old.0.contains(id)));
    }
}
