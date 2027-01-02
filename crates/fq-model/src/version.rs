//! Several versions of one track, such as another chorus to compare with the first. Only one
//! of them plays, and the others wait as they are.
//!
//! The clips of the one that plays are the track's own. So nothing else has to know about
//! versions, and no edit can reach into one that nobody sees. The limits of a song count them
//! all, which is why switching can never fail.

use crate::arrange::NewIds;
use crate::{Clip, ClipId, Command, EditError, Song, SoundClip, SoundFile, Track, TrackId};

/// Identifies a version among those of its track. The first one of a track is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VersionId(pub(crate) u64);

impl VersionId {
    /// The id with this number, for reading a saved song.
    pub fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// What one version of a track plays. The sound, effects and mix belong to the whole track.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    pub(crate) name: String,
    /// In order of their start. In a song, they do not overlap.
    pub(crate) clips: Vec<(ClipId, Clip)>,
    /// In order of their start, which all differ. Only a sound track has any.
    pub(crate) sound_clips: Vec<(ClipId, SoundClip)>,
}

impl Version {
    /// What the first version of a track is called.
    pub const FIRST: &str = "Version 1";

    /// A version without clips. Checked when it joins a song.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            clips: Vec::new(),
            sound_clips: Vec::new(),
        }
    }

    pub fn with_clip(mut self, id: ClipId, clip: Clip) -> Self {
        let start = clip.times.start;
        let place = self.clips.partition_point(|(_, c)| c.times.start < start);
        self.clips.insert(place, (id, clip));
        self
    }

    pub fn with_sound_clip(mut self, id: ClipId, clip: SoundClip) -> Self {
        let start = clip.times.start;
        let clips = &mut self.sound_clips;
        let place = clips.partition_point(|(_, c)| c.times.start < start);
        clips.insert(place, (id, clip));
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// In order of their start.
    pub fn clips(&self) -> impl Iterator<Item = (ClipId, &Clip)> + '_ {
        self.clips.iter().map(|(id, clip)| (*id, clip))
    }

    /// In order of their start. Only a sound track has any.
    pub fn sound_clips(&self) -> impl Iterator<Item = (ClipId, &SoundClip)> + '_ {
        self.sound_clips.iter().map(|(id, clip)| (*id, clip))
    }
}

/// The versions of a track.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Versions {
    /// The one that plays. Its clips are those of the track.
    active: VersionId,
    name: String,
    /// In order of their ids.
    pub(crate) others: Vec<(VersionId, Version)>,
}

impl Default for Versions {
    fn default() -> Self {
        Self {
            active: VersionId(0),
            name: Version::FIRST.into(),
            others: Vec::new(),
        }
    }
}

impl Versions {
    /// The same one playing, without the others.
    pub(crate) fn only_active(self) -> Self {
        Self {
            others: Vec::new(),
            ..self
        }
    }

    fn place_of(&self, id: VersionId) -> Result<usize, EditError> {
        let place = self.others.binary_search_by_key(&id, |(id, _)| *id);
        place.map_err(|_| EditError::MissingVersion)
    }

    fn has(&self, id: VersionId) -> bool {
        self.active == id || self.place_of(id).is_ok()
    }

    /// Whether a track may have these.
    pub(crate) fn check(&self, is_sound: bool) -> Result<(), EditError> {
        if self.others.len() >= Track::MOST_VERSIONS {
            return Err(EditError::TooManyVersions);
        }
        if !SoundFile::is_good_name(&self.name) {
            return Err(EditError::BadVersion);
        }
        let has_twins = self.others.windows(2).any(|pair| pair[0].0 >= pair[1].0);
        if has_twins || self.others.iter().any(|(id, _)| *id == self.active) {
            return Err(EditError::IdInUse);
        }
        let mut others = self.others.iter();
        others.try_for_each(|(_, version)| version.check(is_sound))
    }
}

impl Version {
    /// Whether a track could have this, apart from what the clips are.
    fn check(&self, is_sound: bool) -> Result<(), EditError> {
        if !SoundFile::is_good_name(&self.name) {
            return Err(EditError::BadVersion);
        }
        let fits = if is_sound {
            self.clips.is_empty()
        } else {
            self.sound_clips.is_empty()
        };
        if !fits {
            return Err(EditError::NotesOrSound);
        }
        check_order(&self.clips, &self.sound_clips)
    }
}

/// Whether these, which are in order, can be together on one track.
pub(crate) fn check_order(
    clips: &[(ClipId, Clip)],
    sounds: &[(ClipId, SoundClip)],
) -> Result<(), EditError> {
    let mut clips = clips.windows(2);
    let mut sounds = sounds.windows(2);
    let is_bad = clips.any(|pair| pair[0].1.times.overlap(&pair[1].1.times))
        || sounds.any(|pair| pair[0].1.times.start == pair[1].1.times.start);
    (!is_bad).then_some(()).ok_or(EditError::ClipOverlap)
}

impl Track {
    pub const MOST_VERSIONS: usize = 32;

    /// The version that plays, and that every edit to the clips changes.
    pub fn version(&self) -> VersionId {
        self.versions.active
    }

    /// Every version with its name, in the order they were made.
    pub fn versions(&self) -> impl Iterator<Item = (VersionId, &str)> + '_ {
        let Versions {
            active,
            name,
            others,
        } = &self.versions;
        let others = || others.iter().map(|(id, version)| (*id, version.name()));
        let before = others().take_while(|(id, _)| id < active);
        let after = others().skip_while(|(id, _)| id < active);
        before.chain([(*active, name.as_str())]).chain(after)
    }

    /// Those that do not play.
    pub fn other_versions(&self) -> impl Iterator<Item = (VersionId, &Version)> + '_ {
        self.versions.others.iter().map(|(id, v)| (*id, v))
    }

    /// An id that no version of this track has.
    pub fn new_version_id(&self) -> VersionId {
        let last = self.versions().last().map_or(0, |(id, _)| id.0);
        VersionId(last.saturating_add(1))
    }

    /// A name that no version of this track has, such as "Version 2".
    pub fn new_version_name(&self) -> String {
        let is_free = |name: &String| self.versions().all(|(_, other)| other != name);
        let mut names = (self.versions().count() + 1..).map(|n| format!("Version {n}"));
        names.find(is_free).unwrap_or_default()
    }

    /// Says which version the track's own clips are. For reading a saved song.
    pub fn with_version(mut self, id: VersionId, name: impl Into<String>) -> Self {
        (self.versions.active, self.versions.name) = (id, name.into());
        self
    }

    /// Adds a version that does not play. For reading a saved song. Checked when the track
    /// joins a song.
    pub fn with_other_version(mut self, id: VersionId, version: Version) -> Self {
        let others = &mut self.versions.others;
        let place = others.partition_point(|(other, _)| *other < id);
        others.insert(place, (id, version));
        self
    }

    /// The clips of every version.
    pub(crate) fn every_clip(&self) -> impl Iterator<Item = &(ClipId, Clip)> + Clone + '_ {
        let others = self.versions.others.iter();
        let others = others.flat_map(|(_, version)| &version.clips);
        self.clips.iter().chain(others)
    }

    /// The same for clips of sound.
    pub(crate) fn every_sound_clip(
        &self,
    ) -> impl Iterator<Item = &(ClipId, SoundClip)> + Clone + '_ {
        let others = self.versions.others.iter();
        let others = others.flat_map(|(_, version)| &version.sound_clips);
        self.sound_clips.iter().chain(others)
    }
}

impl Song {
    /// Whether a clip of notes or of sound has this id, in any version of any track.
    pub fn has_clip(&self, id: ClipId) -> bool {
        self.clip_ids().any(|other| other == id)
    }

    /// The commands that add a copy of the version that plays, and switch to it.
    pub fn copy_version(&self, id: TrackId, name: String) -> Result<Vec<Command>, EditError> {
        let track = self.track(id).ok_or(EditError::MissingTrack)?;
        let mut ids = NewIds::new(self);
        let mut version = Version::new(name);
        for (_, clip) in track.clips() {
            let copy = ids.copy(clip, clip.times())?;
            version.clips.push((ids.next_clip()?, copy));
        }
        for (_, clip) in track.sound_clips() {
            version.sound_clips.push((ids.next_clip()?, clip.clone()));
        }
        let new = track.new_version_id();
        Ok(vec![
            Command::AddVersion(id, new, Box::new(version)),
            Command::SwitchVersion(id, new),
        ])
    }

    /// The commands that remove a version. If it plays, the one before it does instead, or the
    /// one after it if it is the first.
    pub fn without_version(
        &self,
        id: TrackId,
        version: VersionId,
    ) -> Result<Vec<Command>, EditError> {
        let track = self.track(id).ok_or(EditError::MissingTrack)?;
        let all: Vec<_> = track.versions().map(|(id, _)| id).collect();
        let place = all.iter().position(|other| *other == version);
        let place = place.ok_or(EditError::MissingVersion)?;
        let mut commands = Vec::new();
        if track.version() == version {
            let next = if place > 0 { place - 1 } else { 1 };
            let next = *all.get(next).ok_or(EditError::LastVersion)?;
            commands.push(Command::SwitchVersion(id, next));
        }
        commands.push(Command::RemoveVersion(id, version));
        Ok(commands)
    }

    pub(crate) fn add_version(
        &mut self,
        track: TrackId,
        id: VersionId,
        version: Version,
    ) -> Result<Command, EditError> {
        let place = self.index_of(track)?;
        let on = &self.tracks[place].1;
        if on.versions.has(id) {
            return Err(EditError::IdInUse);
        }
        // So that there is always an id for the next one.
        if id.0 == u64::MAX {
            return Err(EditError::OutOfRange);
        }
        if on.versions.others.len() + 1 >= Track::MOST_VERSIONS {
            return Err(EditError::TooManyVersions);
        }
        version.check(on.is_sound())?;
        let (next_clip, next_note) = self.check_clips(version.clips.iter())?;
        let next_sound = self.check_sound_clips(version.sound_clips.iter(), None)?;
        let none = (TrackId(0), crate::DeviceId(0));
        self.start_ids_at(none.0, next_clip.max(next_sound), next_note, none.1);
        for (clip, contents) in &version.clips {
            let notes = contents.notes().map(|(note, _)| (note, *clip));
            self.clip_of.extend(notes);
        }
        let others = &mut self.tracks[place].1.versions.others;
        let at = others.partition_point(|(other, _)| *other < id);
        others.insert(at, (id, version));
        Ok(Command::RemoveVersion(track, id))
    }

    pub(crate) fn remove_version(
        &mut self,
        track: TrackId,
        id: VersionId,
    ) -> Result<Command, EditError> {
        let place = self.index_of(track)?;
        let versions = &mut self.tracks[place].1.versions;
        if versions.active == id {
            return Err(EditError::LastVersion);
        }
        let at = versions.place_of(id)?;
        let (_, version) = versions.others.remove(at);
        for (note, _) in version.clips().flat_map(|(_, clip)| clip.notes()) {
            self.clip_of.remove(&note);
        }
        Ok(Command::AddVersion(track, id, Box::new(version)))
    }

    pub(crate) fn switch_version(
        &mut self,
        track: TrackId,
        id: VersionId,
    ) -> Result<Command, EditError> {
        let place = self.index_of(track)?;
        let on = &mut self.tracks[place].1;
        let old = on.versions.active;
        if old == id {
            return Ok(Command::SwitchVersion(track, id));
        }
        let at = on.versions.place_of(id)?;
        let (_, new) = on.versions.others.remove(at);
        let before = Version {
            name: std::mem::replace(&mut on.versions.name, new.name),
            clips: std::mem::replace(&mut on.clips, new.clips),
            sound_clips: std::mem::replace(&mut on.sound_clips, new.sound_clips),
        };
        on.versions.active = id;
        let others = &mut on.versions.others;
        let at = others.partition_point(|(other, _)| *other < old);
        others.insert(at, (old, before));
        Ok(Command::SwitchVersion(track, old))
    }

    pub(crate) fn rename_version(
        &mut self,
        track: TrackId,
        id: VersionId,
        name: String,
    ) -> Result<Command, EditError> {
        let place = self.index_of(track)?;
        let versions = &mut self.tracks[place].1.versions;
        let old = if versions.active == id {
            &mut versions.name
        } else {
            let at = versions.place_of(id)?;
            &mut versions.others[at].1.name
        };
        if !SoundFile::is_good_name(&name) {
            return Err(EditError::BadVersion);
        }
        let old = std::mem::replace(old, name);
        Ok(Command::RenameVersion(track, id, old))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound_clip::tests::{add as add_sound, clip as sound, sound_track};
    use crate::tests::{CLIP, note};
    use crate::{ClipTimes, History, NoteId, SoundTimes};

    const TRACK: TrackId = TrackId(0);
    const SECOND: VersionId = VersionId(1);

    fn add_note(song: &mut Song, pitch: u8) -> NoteId {
        let id = song.new_note_id();
        let clip = song.first_clip(TRACK).unwrap().0;
        song.apply(Command::AddNote(clip, id, note(pitch, 0, 1)))
            .unwrap();
        id
    }

    fn apply(song: &mut Song, commands: Vec<Command>) -> Vec<Command> {
        let undo = commands.into_iter().map(|c| song.apply(c).unwrap());
        let mut undo: Vec<_> = undo.collect();
        undo.reverse();
        undo
    }

    fn pitches(song: &Song) -> Vec<u8> {
        song.notes().map(|(_, note)| note.pitch).collect()
    }

    fn names(song: &Song, track: TrackId) -> Vec<(u64, &str)> {
        let versions = song.track(track).unwrap().versions();
        versions.map(|(id, name)| (id.0, name)).collect()
    }

    /// A song whose first track has a second version, which plays, with one more note.
    fn two_versions() -> Song {
        let mut song = Song::default();
        add_note(&mut song, 60);
        let copy = song.copy_version(TRACK, "Louder".into()).unwrap();
        apply(&mut song, copy);
        add_note(&mut song, 64);
        song
    }

    #[test]
    fn a_track_starts_with_one_version() {
        let song = Song::default();
        assert_eq!(names(&song, TRACK), [(0, "Version 1")]);
        let track = song.track(TRACK).unwrap();
        assert_eq!(track.version(), VersionId(0));
        assert_eq!(track.new_version_name(), "Version 2");
    }

    #[test]
    fn a_copy_can_change_without_the_original() {
        let mut song = two_versions();
        assert_eq!(names(&song, TRACK), [(0, "Version 1"), (1, "Louder")]);
        assert_eq!(pitches(&song), [60, 64]);
        song.apply(Command::SwitchVersion(TRACK, VersionId(0)))
            .unwrap();
        assert_eq!(pitches(&song), [60]);
    }

    #[test]
    fn switching_away_and_back_changes_nothing() {
        let mut song = two_versions();
        let before = song.clone();
        let back = song.apply(Command::SwitchVersion(TRACK, VersionId(0)));
        let back = back.unwrap();
        assert_eq!(back, Command::SwitchVersion(TRACK, SECOND));
        assert_ne!(song, before);
        song.apply(back).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn each_command_returns_its_opposite() {
        let mut song = two_versions();
        let clip = Clip::new(ClipTimes::new(0, 100_000)).with_notes([(NoteId(50), note(60, 0, 1))]);
        let empty = Version::new("Third").with_clip(ClipId(40), clip);
        for command in [
            Command::AddVersion(TRACK, VersionId(7), Box::new(empty)),
            Command::RenameVersion(TRACK, VersionId(7), "Another".into()),
            Command::RenameVersion(TRACK, SECOND, "Mine".into()),
            Command::SwitchVersion(TRACK, VersionId(7)),
            Command::RemoveVersion(TRACK, SECOND),
        ] {
            let before = song.clone();
            let back = song.apply(command.clone()).unwrap();
            let after = song.clone();
            assert_ne!(after, before, "{command:?}");
            assert_eq!(song.apply(back).unwrap(), command);
            assert_eq!(song, before);
            song.apply(command).unwrap();
        }
        assert_eq!(song.track(TRACK).unwrap().new_version_id(), VersionId(8));
        assert_eq!((song.new_clip_id(), song.new_note_id().0), (ClipId(41), 51));
    }

    #[test]
    fn bad_commands_change_nothing() {
        let mut song = two_versions();
        let sounds = sound_track(&mut song);
        let before = song.clone();
        let add = |track, id, version| Command::AddVersion(track, VersionId(id), Box::new(version));
        let empty = || Version::new("New");
        let clip = |id, start| {
            let clip = Clip::new(ClipTimes::new(start, 100_000));
            (ClipId(id), clip)
        };
        let with = |clips: Vec<(ClipId, Clip)>| Version { clips, ..empty() };
        let with_sound = empty().with_sound_clip(ClipId(90), sound(1, 0, 1_000));
        let missing = TrackId(99);
        use EditError::*;
        for (command, error) in [
            (add(missing, 5, empty()), MissingTrack),
            (add(TRACK, 0, empty()), IdInUse),
            (add(TRACK, 1, empty()), IdInUse),
            (add(TRACK, u64::MAX, empty()), OutOfRange),
            (add(TRACK, 5, Version::new("")), BadVersion),
            (add(TRACK, 5, Version::new("a\nb")), BadVersion),
            (add(TRACK, 5, with(vec![clip(0, 0)])), IdInUse),
            (add(TRACK, 5, with(vec![clip(1, 0)])), IdInUse),
            (
                add(TRACK, 5, with(vec![clip(90, 0), clip(91, 50_000)])),
                ClipOverlap,
            ),
            (add(TRACK, 5, with_sound), NotesOrSound),
            (add(sounds, 5, with(vec![clip(90, 0)])), NotesOrSound),
            (Command::RemoveVersion(TRACK, SECOND), LastVersion),
            (Command::RemoveVersion(TRACK, VersionId(5)), MissingVersion),
            (Command::SwitchVersion(TRACK, VersionId(5)), MissingVersion),
            (Command::SwitchVersion(missing, SECOND), MissingTrack),
            (
                Command::RenameVersion(TRACK, VersionId(5), "A".into()),
                MissingVersion,
            ),
            (
                Command::RenameVersion(TRACK, SECOND, String::new()),
                BadVersion,
            ),
        ] {
            assert_eq!(song.apply(command.clone()), Err(error), "{command:?}");
            assert_eq!(song, before);
        }
        for id in 2..Track::MOST_VERSIONS as u64 {
            song.apply(add(TRACK, id, empty())).unwrap();
        }
        let more = song.apply(add(TRACK, 99, empty()));
        assert_eq!(more, Err(TooManyVersions));
    }

    #[test]
    fn nothing_reaches_into_a_version_that_does_not_play() {
        let mut song = two_versions();
        // The first note is in the version that waits.
        let (first, moved) = (NoteId(0), ClipTimes::new(0, 100_000));
        assert_eq!(song.note(first), None);
        assert!(song.clip(CLIP).is_none());
        for (command, error) in [
            (Command::RemoveNote(first), EditError::MissingNote),
            (
                Command::ChangeNote(first, note(1, 0, 1)),
                EditError::MissingNote,
            ),
            (Command::RemoveClip(CLIP), EditError::MissingClip),
            (
                Command::ChangeClip(CLIP, TRACK, moved),
                EditError::MissingClip,
            ),
            // Its ids are still taken, because it can come back.
            (
                Command::AddNote(ClipId(1), first, note(70, 0, 1)),
                EditError::IdInUse,
            ),
        ] {
            assert_eq!(song.apply(command.clone()), Err(error), "{command:?}");
        }
    }

    #[test]
    fn removing_the_version_that_plays_switches_to_its_neighbour() {
        let mut song = two_versions();
        let without = song.without_version(TRACK, SECOND).unwrap();
        let undo = apply(&mut song, without);
        assert_eq!(names(&song, TRACK), [(0, "Version 1")]);
        assert_eq!(pitches(&song), [60]);
        let last = song.without_version(TRACK, VersionId(0));
        assert_eq!(last, Err(EditError::LastVersion));
        apply(&mut song, undo);
        assert_eq!(song, two_versions());
        song.apply(Command::SwitchVersion(TRACK, VersionId(0)))
            .unwrap();
        let without = song.without_version(TRACK, VersionId(0)).unwrap();
        apply(&mut song, without);
        assert_eq!(names(&song, TRACK), [(1, "Louder")]);
    }

    #[test]
    fn the_files_of_every_version_belong_to_the_song() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        add_sound(&mut song, track, sound(1, 0, 1_000)).unwrap();
        let other = VersionId(1);
        let version = Version::new("Other").with_sound_clip(ClipId(30), sound(2, 0, 1_000));
        song.apply(Command::AddVersion(track, other, Box::new(version)))
            .unwrap();
        let count = |song: &Song| (song.sound_files().count(), song.timeline_files().count());
        assert_eq!(count(&song), (2, 2));
        song.apply(Command::SwitchVersion(track, other)).unwrap();
        assert_eq!(count(&song), (2, 2));
        // And so does what they take from the song's room.
        let most = Song::MOST_TIMELINE_SOUND - 2_000;
        for (number, frames) in [(3, Song::LONGEST_SOUND), (4, Song::LONGEST_SOUND)] {
            add_sound(&mut song, track, sound(number, 100 * number as i64, frames)).unwrap();
        }
        let left = most - 2 * Song::LONGEST_SOUND;
        let too_much = add_sound(&mut song, track, sound(5, 900, left + 1));
        assert_eq!(too_much, Err(EditError::TooMuchSound));
        add_sound(&mut song, track, sound(5, 900, left)).unwrap();
    }

    #[test]
    fn a_copied_track_keeps_its_versions_with_ids_of_their_own() {
        let mut song = two_versions();
        let copy = song.copy_track(TRACK, "Copy".into()).unwrap();
        song.apply(copy).unwrap();
        let (id, track) = song.tracks().nth(1).unwrap();
        assert_eq!(names(&song, id), names(&song, TRACK));
        let notes = |track: &Track| {
            let clips = track.every_clip();
            let notes = clips.map(|(_, clip)| clip.notes().map(|(_, n)| n.pitch).collect());
            notes.collect::<Vec<Vec<u8>>>()
        };
        assert_eq!(notes(track), notes(song.track(TRACK).unwrap()));
        assert_eq!(notes(track), [vec![60, 64], vec![60]]);
    }

    #[test]
    fn a_removed_track_takes_its_versions_along_and_brings_them_back() {
        let mut song = two_versions();
        sound_track(&mut song);
        let before = song.clone();
        let back = song.apply(Command::RemoveTrack(TRACK)).unwrap();
        assert!(song.clip_of.is_empty());
        song.apply(back).unwrap();
        assert_eq!(song, before);
        assert_eq!(song.clip_of, before.clip_of);
    }

    #[test]
    fn versions_are_undone_like_anything_else() {
        let mut history = History::new(two_versions());
        let before = history.song().clone();
        let switch = |id| Command::SwitchVersion(TRACK, VersionId(id));
        history.apply(switch(0)).unwrap();
        history.end_step();
        // It is so already.
        history.apply(switch(0)).unwrap();
        history.end_step();
        assert_eq!(history.take_changes(), [switch(0)]);
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(!history.can_undo());
    }

    /// Two clips of sound of different versions can be at the same place.
    #[test]
    fn versions_do_not_get_in_each_others_way() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let id = add_sound(&mut song, track, sound(1, 0, 1_000)).unwrap();
        let copy = song.copy_version(track, "Copy".into()).unwrap();
        apply(&mut song, copy);
        let (copied, _) = song.track(track).unwrap().sound_clips().next().unwrap();
        assert_ne!(copied, id);
        let times = SoundTimes {
            start: 5,
            from: 0,
            length: 500,
        };
        song.apply(Command::ChangeSoundClip(copied, track, times))
            .unwrap();
        song.apply(Command::SwitchVersion(track, VersionId(0)))
            .unwrap();
        assert_eq!(song.sound_clip(id).unwrap().times.length, 1_000);
    }
}
