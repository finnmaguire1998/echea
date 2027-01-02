//! A part that is kept to use in other songs. It travels as a very small song: one track
//! with its instrument, sounds and effects, and one clip at the start.

use crate::{ClipId, ClipTimes, Command, EditError, Song, Track, TrackId};

impl Song {
    /// A song that holds only this part: the clip, and what its track sounds like. It
    /// keeps the tempo and the key. `None` for a clip of sound, or one that is not there.
    pub fn part(&self, clip: ClipId) -> Option<Song> {
        let track = self.track(self.track_of(clip)?)?;
        let mut kept = self.clip(clip)?.clone();
        kept.times.start = 0;
        // With no key anywhere, it goes on following the song it is in.
        let key = self.key_of(clip).map(Some).or(kept.own_key());
        let kept = kept.with_key(key);
        let mut track = track.clone();
        track.clips = vec![(clip, kept)];
        track.info.muted = false;
        let mut part = Song::with_track(TrackId::new(0), track).ok()?;
        for command in [Command::SetTempo(self.tempo()), Command::SetKey(self.key())] {
            part.apply(command).ok()?;
        }
        Some(part)
    }

    /// The track of a song that holds a part, and its clip. `None` if there is no clip.
    pub fn part_of(&self) -> Option<(&Track, ClipId, ClipTimes)> {
        self.tracks().find_map(|(_, track)| {
            let (id, clip) = track.clips().next()?;
            Some((track, id, clip.times()))
        })
    }

    /// The command that adds the track of a part below all the others, under this name,
    /// with its clip at this tick. Nothing changes until it is applied.
    pub fn add_part(&self, part: &Song, at: i64, name: String) -> Result<Command, EditError> {
        let (track, clip, _) = part.part_of().ok_or(EditError::MissingClip)?;
        let mut track = track.clone();
        track.clips.retain(|(id, _)| *id == clip);
        track.clips[0].1.times.start = at;
        let mut new = self.renumbered(&track)?;
        new.info.name = name;
        new.info.color = self.new_track_info().color;
        let place = self.tracks().count();
        Ok(Command::AddTrack(self.new_track_id(), place, Box::new(new)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{
        Chain, Effect, Key, Scale, TrackInfo,
        tests::{CLIP, note},
    };

    fn kept_song() -> Song {
        let mut song = Song::default();
        let track = song.tracks().next().unwrap().0;
        for pitch in [60, 64] {
            let add = Command::AddNote(CLIP, song.new_note_id(), note(pitch, 0, 240));
            song.apply(add).unwrap();
        }
        let effect = Box::new(Effect::new("freequency.echo"));
        let add = Command::AddEffect(Chain::Track(track), song.new_device_id(), 0, effect);
        song.apply(add).unwrap();
        let info = TrackInfo {
            volume_db: -6.0,
            muted: true,
            ..song.track(track).unwrap().info().clone()
        };
        song.apply(Command::ChangeTrack(track, info)).unwrap();
        song
    }

    #[test]
    fn a_part_holds_one_clip_with_its_sound_at_the_start() {
        let mut song = kept_song();
        let key = Some(Key::new(2, Scale::Major));
        song.apply(Command::SetKey(key)).unwrap();
        let part = song.part(CLIP).unwrap();
        assert_eq!(part.tracks().count(), 1);
        let (track, clip, times) = part.part_of().unwrap();
        assert_eq!(times.start, 0);
        assert_eq!(part.clip(clip).unwrap().notes().count(), 2);
        assert_eq!(track.effects().count(), 1);
        assert_eq!(track.info().volume_db, -6.0);
        assert!(!track.info().muted, "a kept part is never silent");
        assert_eq!(part.key_of(clip), key);
        assert_eq!(part.tempo(), song.tempo());
        assert_eq!(song.part(ClipId::new(99)), None);
    }

    #[test]
    fn adding_a_part_gives_everything_a_new_id_in_one_command() {
        let part = kept_song().part(CLIP).unwrap();
        let mut song = kept_song();
        let before = song.clone();
        let add = song.add_part(&part, 960, "Beat".into()).unwrap();
        let undo = song.apply(add).unwrap();
        assert_eq!(song.tracks().count(), 2);
        let (_, new) = song.tracks().last().unwrap();
        assert_eq!(new.info().name, "Beat");
        let (clip, added) = new.clips().next().unwrap();
        assert_ne!(clip, CLIP);
        assert_eq!(added.times().start, 960);
        let devices: BTreeSet<_> = song
            .tracks()
            .flat_map(|(_, track)| {
                let effects = track.effects().map(|(id, _)| id);
                std::iter::once(track.instrument().0).chain(effects)
            })
            .collect();
        assert_eq!(devices.len(), 4);
        let notes: BTreeSet<_> = song.notes().map(|(id, _)| id).collect();
        assert_eq!(notes.len(), 4);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn a_part_from_a_song_with_no_key_follows_the_key_of_the_next_one() {
        let part = kept_song().part(CLIP).unwrap();
        let (_, clip, _) = part.part_of().unwrap();
        assert_eq!(part.clip(clip).unwrap().own_key(), None);
    }
}
