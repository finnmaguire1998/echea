//! An instrument that is made of many recordings, such as a piano.

use crate::{EditError, MIDI_MAX, Song, SoundFile};

/// What an instrument made of many recordings plays. A song holds all of it, so that it opens
/// on a computer that does not have the instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    /// What it is called, such as "Concert grand". Only for showing.
    pub name: String,
    pub recordings: Vec<Recording>,
}

/// One recording of an instrument, and which notes play it.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub sound: SoundFile,
    /// The key that it was recorded at. Of the recordings that a note could play, it takes the
    /// nearest one.
    pub key: u8,
    /// The lowest and the highest key that may play it. In a whole section, each instrument
    /// has its own part of the keyboard.
    pub keys: (u8, u8),
    /// Whether it was played softly. Loud notes take loud recordings.
    pub soft: bool,
    /// How much too high it was recorded, in hundredths of a semitone.
    pub cents: f32,
    /// How much louder it is played.
    pub gain_db: f32,
    /// The part that goes round while a key is down: its first sample, and the first one after
    /// it. What comes after is never heard.
    pub repeat: Option<(u64, u64)>,
    /// It plays to its end, also after the key comes up, as a bell does.
    pub plays_on: bool,
}

impl Recording {
    /// The shortest loop, in samples.
    pub const SHORTEST_LOOP: u64 = 64;
    /// The most that it can be out of tune, either way.
    pub const MOST_CENTS: f32 = 1_200.0;
    /// The most that it can be made louder or quieter.
    pub const MOST_GAIN_DB: f32 = 60.0;

    /// How many samples of it can be heard.
    pub fn frames(&self) -> u64 {
        self.repeat.map_or(self.sound.frames, |(_, end)| end)
    }

    /// Whether an instrument may have a recording like this.
    pub fn is_good(&self) -> bool {
        let (low, high) = self.keys;
        let good_loop = self.repeat.is_none_or(|(start, end)| {
            let length = end.checked_sub(start);
            // A sound that goes round has no end to play to.
            !self.plays_on
                && end <= self.sound.frames
                && length.is_some_and(|length| length >= Self::SHORTEST_LOOP)
        });
        (1..=Song::MOST_SOUND).contains(&self.sound.counted())
            && self.sound.is_good()
            && self.key <= MIDI_MAX
            && low <= high
            && high <= MIDI_MAX
            // These also refuse what is not a number.
            && (-Self::MOST_CENTS..=Self::MOST_CENTS).contains(&self.cents)
            && (-Self::MOST_GAIN_DB..=Self::MOST_GAIN_DB).contains(&self.gain_db)
            && good_loop
    }
}

impl Recorded {
    /// The most recordings that one instrument can have.
    pub const MOST: usize = 256;

    /// Whether a track may have an instrument like this.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        let good = SoundFile::is_good_name(&self.name)
            && (1..=Self::MOST).contains(&self.recordings.len())
            && self.recordings.iter().all(Recording::is_good);
        good.then_some(()).ok_or(EditError::BadRecording)
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::tests::add_track;
    use crate::zone::tests::sound;
    use crate::{Command, DeviceId, Instrument, Sound, Track, TrackId, TrackInfo, Zone};

    pub fn recording(number: u64, frames: u64) -> Recording {
        Recording {
            sound: sound(number, frames),
            key: 60,
            keys: (0, 127),
            soft: false,
            cents: -3.5,
            gain_db: 1.5,
            repeat: None,
            plays_on: false,
        }
    }

    pub fn recorded(numbers: std::ops::Range<u64>, frames: u64) -> Arc<Recorded> {
        Arc::new(Recorded {
            name: "Concert grand".into(),
            recordings: numbers.map(|number| recording(number, frames)).collect(),
        })
    }

    fn set(song: &mut Song, track: TrackId, recorded: Arc<Recorded>) -> Result<Command, EditError> {
        let instrument = Instrument {
            kind: "freequency.recorded".into(),
            sound: Sound::default(),
            zone: None,
            recorded: Some(recorded),
        };
        song.apply(Command::SetInstrument(
            track,
            song.new_device_id(),
            Box::new(instrument),
        ))
    }

    #[test]
    fn a_track_gets_a_recorded_instrument_and_gives_it_back() {
        let mut song = Song::default();
        let empty = song.clone();
        let track = TrackId(0);
        let piano = recorded(1..4, 5_000);
        let undo = set(&mut song, track, piano.clone()).unwrap();
        assert_eq!(song.track(track).unwrap().recorded(), Some(&piano));
        assert_eq!(song.track(track).unwrap().zone(), None);
        assert_eq!(song.sound_files().count(), 3);
        let redo = song.apply(undo).unwrap();
        assert_eq!(song.tracks().next(), empty.tracks().next());
        song.apply(redo).unwrap();
        assert_eq!(song.track(track).unwrap().recorded(), Some(&piano));

        // It goes and comes back with its track.
        add_track(&mut song);
        let before = song.clone();
        let undo = song.apply(Command::RemoveTrack(track)).unwrap();
        assert_eq!(song.sound_files().count(), 0);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn a_bad_recording_changes_nothing() {
        let mut song = Song::default();
        let before = song.clone();
        let good = recording(1, 5_000);
        type Change = fn(&mut Recording);
        let bad: [Change; 19] = [
            |r| r.sound.file = "../../secret.wav".into(),
            |r| r.sound.name = String::new(),
            |r| r.sound.sample_rate = 0,
            |r| r.sound.frames = 0,
            |r| r.sound.frames = Song::MOST_SOUND + 1,
            |r| r.key = 128,
            |r| r.keys = (61, 60),
            |r| r.keys = (0, 128),
            |r| r.cents = f32::NAN,
            |r| r.cents = 1_201.0,
            |r| r.gain_db = f32::INFINITY,
            |r| r.gain_db = -61.0,
            |r| r.repeat = Some((100, 163)),
            |r| r.repeat = Some((200, 100)),
            |r| r.repeat = Some((100, 5_001)),
            |r| r.repeat = Some((u64::MAX, 100)),
            |r| r.repeat = Some((0, u64::MAX)),
            |r| r.repeat = Some((100, 100)),
            |r| (r.repeat, r.plays_on) = (Some((100, 5_000)), true),
        ];
        let mut list: Vec<Recorded> = bad
            .iter()
            .map(|change| {
                let mut recording = good.clone();
                change(&mut recording);
                Recorded {
                    name: "Piano".into(),
                    recordings: vec![good.clone(), recording],
                }
            })
            .collect();
        let named = |name: &str| Recorded {
            name: name.into(),
            recordings: vec![good.clone()],
        };
        list.extend([named(""), named("a\nb"), named(&"x".repeat(256))]);
        for count in [0, Recorded::MOST + 1] {
            list.push(Recorded {
                name: "Piano".into(),
                recordings: vec![good.clone(); count],
            });
        }
        for bad in list {
            let bad = Arc::new(bad);
            let found = set(&mut song, TrackId(0), bad.clone());
            assert_eq!(found, Err(EditError::BadRecording), "{bad:?}");
            let info = TrackInfo {
                name: "New".into(),
                ..song.track(TrackId(0)).unwrap().info().clone()
            };
            let track = Track::new(info, song.new_device_id()).with_recorded(Some(bad));
            let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
            assert_eq!(song.apply(add), Err(EditError::BadRecording));
            assert_eq!(song, before);
        }
        let mut good = good;
        good.repeat = Some((4_936, 5_000));
        good.keys = (60, 60);
        let good = Recorded {
            name: "Piano".into(),
            recordings: vec![good; Recorded::MOST],
        };
        set(&mut song, TrackId(0), Arc::new(good)).unwrap();
    }

    #[test]
    fn a_song_has_room_for_many_recorded_instruments_but_not_any_number() {
        // They take half as much room as the sounds of a sampler.
        let mut song = Song::default();
        set(
            &mut song,
            TrackId(0),
            recorded(0..100, Song::MOST_SOUND / 50),
        )
        .unwrap();
        // The same files take no more room.
        let (other, _) = add_track(&mut song);
        set(&mut song, other, recorded(0..100, Song::MOST_SOUND / 50)).unwrap();
        let before = song.clone();
        let found = set(&mut song, other, recorded(100..101, 2));
        assert_eq!(found, Err(EditError::TooMuchSound));
        let zone = Zone::whole(sound(200, 2));
        let found = song.apply(Command::SetZone(DeviceId(99), Some(Box::new(zone.clone()))));
        assert_eq!(found, Err(EditError::MissingDevice));
        let device = song.track(other).unwrap().instrument().0;
        let found = song.apply(Command::SetZone(device, Some(Box::new(zone))));
        assert_eq!(found, Err(EditError::TooMuchSound));
        // Each loop of a file is kept by itself.
        let mut looped = Recorded::clone(&recorded(0..1, Song::MOST_SOUND / 50));
        looped.recordings[0].repeat = Some((0, 1_000));
        let found = set(&mut song, other, Arc::new(looped));
        assert_eq!(found, Err(EditError::TooMuchSound));
        assert_eq!(song, before);

        let mut song = Song::default();
        for i in 0..4 {
            let (track, _) = add_track(&mut song);
            set(&mut song, track, recorded(i * 256..(i + 1) * 256, 500)).unwrap();
        }
        assert_eq!(song.sound_files().count(), Song::MOST_RECORDINGS);
        let found = set(&mut song, TrackId(0), recorded(5_000..5_001, 500));
        assert_eq!(found, Err(EditError::TooManySounds));
    }
}
