//! A frozen track keeps what it sounds like as a sound file, and plays that instead of its
//! notes, instrument and effects. Nothing of the track is lost, so it can be unfrozen.

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::{ClipId, Song, SoundClip, SoundFile, SoundTimes, Track, TrackId};

/// What a frozen track plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frozen {
    /// The sound of the track after its effects, before its volume and pan.
    pub sound: SoundFile,
    /// Where it starts, in ticks.
    pub start: i64,
    /// [`Song::fingerprint`] of the track when it was made, to tell whether it is out of date.
    pub fingerprint: u64,
}

impl Frozen {
    pub(crate) fn is_good(&self) -> bool {
        (0..Song::LONGEST).contains(&self.start)
            && self.sound.is_good()
            && (1..=Song::LONGEST_SOUND).contains(&self.sound.frames)
    }
}

impl Track {
    /// What it plays while it is frozen.
    pub fn frozen(&self) -> Option<&Frozen> {
        self.frozen.as_deref()
    }

    /// Freezes it with this sound, or unfreezes it with `None`. For new tracks, and for
    /// reading a saved song. Checked when the track joins a song.
    pub fn with_frozen(mut self, frozen: Option<Frozen>) -> Self {
        self.frozen = frozen.map(Box::new);
        self
    }
}

impl Song {
    /// A number for everything in the song that decides what this track sounds like, apart
    /// from its volume, pan and mute. It is not the same from one version of Echea to the
    /// next if that version keeps other things about a track.
    pub fn fingerprint(&self, id: TrackId) -> u64 {
        self.track(id).map_or(0, |track| self.fingerprint_of(track))
    }

    /// The same for a track that is in this song, or about to join it.
    pub(crate) fn fingerprint_of(&self, track: &Track) -> u64 {
        let mut hash = Fnv::new();
        // Writing to a hash never fails.
        let _ = write!(
            hash,
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            self.tempo(),
            self.swing(),
            track.kind(),
            track.instrument().1,
            track.zone(),
            track.recorded(),
            track.effects,
            track.clips,
            (&track.sound_clips, &track.pads),
        );
        hash.0
    }

    /// Whether the song has changed in a way that a frozen track would sound different.
    pub fn is_stale(&self, id: TrackId) -> bool {
        let frozen = self.track(id).and_then(Track::frozen);
        frozen.is_some_and(|frozen| frozen.fingerprint != self.fingerprint(id))
    }

    /// The song with this track unfrozen, to render it from its notes and effects.
    pub fn thawed(&self, id: TrackId) -> Cow<'_, Song> {
        if self.track(id).and_then(Track::frozen).is_none() {
            return Cow::Borrowed(self);
        }
        let mut song = self.clone();
        for (_, track) in song.tracks.iter_mut().filter(|(other, _)| *other == id) {
            track.frozen = None;
        }
        Cow::Owned(song)
    }

    /// The song as it is played: each frozen track is a sound track that plays its file.
    pub fn playable(&self) -> Cow<'_, Song> {
        if self.tracks.iter().all(|(_, track)| track.frozen.is_none()) {
            return Cow::Borrowed(self);
        }
        let mut song = self.clone();
        for (id, track) in &mut song.tracks {
            let Some(frozen) = track.frozen.take() else {
                continue;
            };
            track.kind = Track::SOUND.into();
            track.sound = Default::default();
            track.zone = None;
            track.recorded = None;
            track.effects.clear();
            track.clips.clear();
            track.pads.clear();
            let clip = SoundClip {
                times: SoundTimes::whole(frozen.start, &frozen.sound),
                sound: frozen.sound,
            };
            // No clip of a song has an id this high.
            track.sound_clips = vec![(ClipId(u64::MAX - id.number()), clip)];
        }
        Cow::Owned(song)
    }

    /// The files of frozen tracks.
    pub(crate) fn frozen_files(&self) -> impl Iterator<Item = &SoundFile> + '_ {
        let frozen = self.tracks.iter().filter_map(|(_, track)| track.frozen());
        frozen.map(|frozen| &frozen.sound)
    }
}

/// FNV-1a, which needs no more than a few lines and is the same on every computer.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl std::fmt::Write for Fnv {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for byte in text.bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, EditError, Note, TrackInfo};

    fn frozen(song: &Song, id: TrackId) -> Frozen {
        Frozen {
            sound: SoundFile {
                file: "0123456789abcdef.wav".into(),
                name: "Track 1".into(),
                sample_rate: 48_000,
                frames: 96_000,
            },
            start: 0,
            fingerprint: song.fingerprint(id),
        }
    }

    /// The song with its first track frozen.
    fn with_frozen() -> (Song, TrackId) {
        let mut song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        let track = track.clone().with_frozen(Some(frozen(&song, id)));
        song = Song::with_track(id, track).unwrap();
        (song, id)
    }

    fn add_note(song: &mut Song) {
        let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
        let note = Note {
            pitch: 60,
            start: 0,
            length: 100,
            velocity: 100,
        };
        let id = song.new_note_id();
        song.apply(Command::AddNote(clip, id, note)).unwrap();
    }

    #[test]
    fn a_frozen_track_plays_its_file_and_keeps_everything_else() {
        let (song, id) = with_frozen();
        let original = song.track(id).unwrap();
        assert!(original.frozen().is_some() && original.clips().count() == 1);
        let heard = song.playable();
        let track = heard.track(id).unwrap();
        assert!(track.is_sound() && track.frozen().is_none());
        assert_eq!(track.clips().count(), 0);
        let (_, clip) = track.sound_clips().next().unwrap();
        assert_eq!((clip.times.start, clip.times.length), (0, 96_000));
        assert!(matches!(Song::default().playable(), Cow::Borrowed(_)));
        let files: Vec<_> = song.timeline_files().map(|s| s.file.as_str()).collect();
        assert_eq!(files, ["0123456789abcdef.wav"]);
    }

    #[test]
    fn a_change_to_what_it_sounds_like_makes_it_out_of_date() {
        let (mut song, id) = with_frozen();
        assert!(!song.is_stale(id));
        // Volume, pan and mute are after the sound that was kept.
        let info = TrackInfo {
            volume_db: -6.0,
            pan: 0.5,
            muted: true,
            ..song.track(id).unwrap().info().clone()
        };
        song.apply(Command::ChangeTrack(id, info)).unwrap();
        assert!(!song.is_stale(id));
        let mut changed = song.clone();
        add_note(&mut changed);
        assert!(changed.is_stale(id));
        let mut changed = song.clone();
        let tempo = fq_time::Tempo::new(90.0).unwrap();
        changed.apply(Command::SetTempo(tempo)).unwrap();
        assert!(changed.is_stale(id));
    }

    #[test]
    fn a_frozen_sound_that_no_file_can_have_is_refused() {
        let song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        let mut bad = frozen(&song, id);
        bad.sound.file = "../x.wav".into();
        let track = track.clone().with_frozen(Some(bad));
        assert_eq!(Song::with_track(id, track), Err(EditError::BadSoundClip));
    }
    #[test]
    fn a_copy_of_a_frozen_track_is_as_up_to_date_as_its_source() {
        let mut song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        let frozen = Frozen {
            sound: SoundFile {
                file: "0123456789abcdef.wav".into(),
                name: "Bounce".into(),
                sample_rate: 48_000,
                frames: 48_000,
            },
            start: 0,
            fingerprint: song.fingerprint(id),
        };
        let track = track.clone().with_frozen(Some(frozen));
        let other = song.new_track_id();
        let stand_in = Track::new(song.new_track_info(), song.new_device_id());
        for command in [
            Command::AddTrack(other, 1, Box::new(stand_in)),
            Command::RemoveTrack(id),
            Command::AddTrack(id, 0, Box::new(track)),
            Command::RemoveTrack(other),
        ] {
            song.apply(command).unwrap();
        }
        let copy = song.new_track_id();
        song.apply(song.copy_track(id, "Copy".into()).unwrap())
            .unwrap();
        assert!(!song.is_stale(id) && !song.is_stale(copy));
    }
}
