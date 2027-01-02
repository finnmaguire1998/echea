//! Bringing a track in from another song, and giving a sound another file.

use crate::{Command, EditError, Jot, Retype, Song, SoundFile, Track, TrackId, Zone};

impl Song {
    /// The commands that add a copy of a track of another song at the bottom of this one, with
    /// its clips, effects, pads and notes. Everything in the copy has an id of its own. The
    /// tempo and the key of this song stay. Nothing changes until they are applied, all in one
    /// step.
    pub fn bring_track(&self, from: &Song, id: TrackId) -> Result<Vec<Command>, EditError> {
        let track = from.track(id).ok_or(EditError::MissingTrack)?;
        if self.tracks().count() >= Self::MOST_TRACKS {
            return Err(EditError::TooManyTracks);
        }
        let mut new = track.clone();
        new.locked = false;
        new.info.name = self.free_name(&track.info().name);
        let old_clips: Vec<_> = new.clip_ids().collect();
        let new = self.with_new_ids(&new)?;
        let to = self.new_track_id();
        let jots = (old_clips.into_iter().zip(new.clip_ids()))
            .map(|(old, new)| (Jot::Clip(old), Jot::Clip(new)))
            .chain([(Jot::Track(id), Jot::Track(to))]);
        let jots: Vec<_> = jots
            .filter_map(|(old, new)| {
                Retype::between(new, self.jot(new), from.jot(old)).map(Command::Jot)
            })
            .collect();
        let mut commands = vec![Command::AddTrack(to, usize::MAX, Box::new(new))];
        commands.extend(jots);
        Ok(commands)
    }

    /// This name, or it with a number if a track has it already.
    fn free_name(&self, name: &str) -> String {
        let taken = |name: &str| self.tracks().any(|(_, track)| track.info().name == name);
        if !taken(name) {
            return name.to_owned();
        }
        (2..)
            .map(|number| {
                let number = format!(" {number}");
                let room = crate::TrackInfo::MOST_NAME - number.len();
                let start: String = name.chars().take(room).collect();
                start + &number
            })
            .find(|name| !taken(name))
            .expect("there are more numbers than tracks")
    }

    /// The commands that make every sampler and clip of sound that plays one file play another
    /// with the same length and sample rate instead. Instruments made of many recordings are
    /// left as they are.
    pub fn replace_sound_file(&self, old: &str, new: &str) -> Vec<Command> {
        let mut commands = Vec::new();
        let renamed = |sound: &SoundFile| SoundFile {
            file: new.to_owned(),
            ..sound.clone()
        };
        for (id, track) in self.tracks() {
            let pads = track
                .pads()
                .map(|(_, pad)| (pad.instrument().0, pad.zone()));
            let zones = std::iter::once((track.instrument().0, track.zone())).chain(pads);
            for (device, zone) in zones {
                if let Some(zone) = zone.filter(|zone| zone.sound.file == old) {
                    let zone = Zone {
                        sound: renamed(&zone.sound),
                        ..zone.clone()
                    };
                    commands.push(Command::SetZone(device, Some(Box::new(zone))));
                }
            }
            for (clip_id, clip) in track.sound_clips() {
                if clip.sound.file == old {
                    let mut clip = clip.clone();
                    clip.sound = renamed(&clip.sound);
                    commands.push(Command::RemoveClip(clip_id));
                    commands.push(Command::AddSoundClip(id, clip_id, Box::new(clip)));
                }
            }
        }
        commands
    }
}

impl Track {
    fn clip_ids(&self) -> impl Iterator<Item = crate::ClipId> + '_ {
        let clips = self.clips.iter().map(|(id, _)| *id);
        clips.chain(self.sound_clips.iter().map(|(id, _)| *id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, ClipTimes, History, Note};

    fn write(song: &mut Song, of: Jot, text: &str) {
        let change = Retype::between(of, song.jot(of), text).unwrap();
        song.apply(Command::Jot(change)).unwrap();
    }

    /// A song whose one track has a note, and notes about the track and its clip.
    fn other() -> (Song, TrackId) {
        let mut song = Song::default();
        let (id, track) = song.tracks().next().unwrap();
        let (clip, _) = track.clips().next().unwrap();
        let note = Note {
            pitch: 64,
            start: 0,
            length: ClipTimes::SHORTEST,
            velocity: 90,
        };
        song.apply(Command::AddNote(clip, song.new_note_id(), note))
            .unwrap();
        write(&mut song, Jot::Track(id), "Warm");
        write(&mut song, Jot::Clip(clip), "Verse");
        (song, id)
    }

    #[test]
    fn a_track_comes_in_whole_and_goes_with_one_undo() {
        let (from, id) = other();
        let mut history = History::new(Song::default());
        let commands = history.song().bring_track(&from, id).unwrap();
        history.apply_to(None, &commands).unwrap();
        let song = history.song().clone();
        let (new, track) = song.tracks().nth(1).unwrap();
        let (clip, notes): (_, &Clip) = track.clips().next().unwrap();
        assert_eq!(track.info().name, "Track 1 2");
        assert_eq!(notes.notes().count(), 1);
        assert_eq!(
            (song.jot(Jot::Track(new)), song.jot(Jot::Clip(clip))),
            ("Warm", "Verse")
        );
        assert!(history.undo());
        assert_eq!(*history.song(), Song::default());
    }

    #[test]
    fn the_same_track_can_come_in_twice() {
        let (from, id) = other();
        let mut song = Song::default();
        for _ in 0..2 {
            for command in song.bring_track(&from, id).unwrap() {
                song.apply(command).unwrap();
            }
        }
        let names: Vec<_> = (song.tracks())
            .map(|(_, track)| track.info().name.clone())
            .collect();
        assert_eq!(names, ["Track 1", "Track 1 2", "Track 1 3"]);
        let mut notes: Vec<_> = song.notes().map(|(id, _)| id).collect();
        notes.sort();
        notes.dedup();
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn a_full_song_takes_no_more() {
        let (from, id) = other();
        let mut song = Song::default();
        while song.tracks().count() < Song::MOST_TRACKS {
            for command in song.bring_track(&from, id).unwrap() {
                song.apply(command).unwrap();
            }
        }
        assert_eq!(song.bring_track(&from, id), Err(EditError::TooManyTracks));
    }
}
