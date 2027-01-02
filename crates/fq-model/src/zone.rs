//! The sound that an instrument plays, for those that need one.

use std::collections::BTreeMap;

use crate::{EditError, Recording, Song};

/// A sound file in the song's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundFile {
    /// Its name in `media/`, such as "85944171f73967e8.wav". Tracks and pads can share one.
    pub file: String,
    /// What the user called it, such as "Kick 04.wav". Only for showing.
    pub name: String,
    pub sample_rate: u32,
    pub frames: u64,
}

impl SoundFile {
    /// The most characters in a [`name`](Self::name).
    pub const MOST_NAME: usize = 255;

    /// The highest sample rate of a file that can be read.
    const HIGHEST_RATE: u32 = 192_000;

    /// How much of the limits on sound in a song this file takes: the samples that it would
    /// have at 48,000 a second, so that the limits are in minutes. Below that rate it is its own
    /// samples, as songs from before have more minutes of those than a song can be given now.
    pub fn counted(&self) -> u64 {
        self.count(self.frames)
    }

    /// How long it lasts.
    pub fn seconds(&self) -> f64 {
        self.time(self.frames)
    }

    /// How long this many samples of it last.
    fn time(&self, frames: u64) -> f64 {
        frames as f64 / f64::from(self.sample_rate.clamp(1, Self::HIGHEST_RATE))
    }

    /// The same for this many samples of it.
    pub fn count(&self, frames: u64) -> u64 {
        Self::count_at(self.sample_rate, frames)
    }

    /// The same at this sample rate.
    pub fn count_at(sample_rate: u32, frames: u64) -> u64 {
        // A damaged song must not be able to say that a huge file is short.
        let rate = u64::from(sample_rate.clamp(48_000, Self::HIGHEST_RATE));
        let counted = (u128::from(frames) * 48_000).div_ceil(u128::from(rate));
        u64::try_from(counted).unwrap_or(u64::MAX)
    }

    /// Whether a file in `media/` can have this name: 16 digits from 0 to 9 and a to f, a dot,
    /// and an ending of 1 to 5 lower-case letters or digits. So a name never leads out of the
    /// folder.
    pub fn is_good_file(file: &str) -> bool {
        let Some((digits, ending)) = file.split_once('.') else {
            return false;
        };
        digits.len() == 16
            && digits
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
            && (1..=5).contains(&ending.len())
            && ending
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'z'))
    }

    /// Whether a sound or a recorded instrument can be called this.
    pub fn is_good_name(name: &str) -> bool {
        !name.is_empty()
            && name.chars().count() <= Self::MOST_NAME
            && !name.chars().any(char::is_control)
    }

    pub(crate) fn is_good(&self) -> bool {
        Self::is_good_file(&self.file) && Self::is_good_name(&self.name) && self.sample_rate > 0
    }
}

/// Which part of a sound an instrument plays. Places are samples of the file itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zone {
    pub sound: SoundFile,
    pub start: u64,
    /// The first sample that is not played.
    pub end: u64,
    pub loop_start: u64,
    pub loop_end: u64,
}

impl Zone {
    /// No part or loop is shorter than this many samples, unless the whole sound is.
    pub const SHORTEST: u64 = 64;

    /// All of a sound. The loop is all of it too.
    pub fn whole(sound: SoundFile) -> Self {
        let frames = sound.frames;
        Self {
            sound,
            start: 0,
            end: frames,
            loop_start: 0,
            loop_end: frames,
        }
    }

    /// Whether an instrument may have a zone like this.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        let frames = self.sound.frames;
        let fits = |start: u64, end: u64| {
            let length = end.checked_sub(start);
            end <= frames && length.is_some_and(|length| length >= Self::SHORTEST.min(frames))
        };
        // A sound without samples would pass as whole.
        let good = frames > 0
            && self.sound.is_good()
            && fits(self.start, self.end)
            && fits(self.loop_start, self.loop_end);
        good.then_some(()).ok_or(EditError::BadZone)
    }
}

impl Song {
    /// How many seconds of sound the instruments hold, counting each file once. A recording
    /// counts as half, because it takes less than half the memory.
    pub fn instrument_seconds(&self) -> f64 {
        let mut files = BTreeMap::new();
        for sound in self.zone_files() {
            files.insert(sound.file.as_str(), sound.seconds());
        }
        let mut small = BTreeMap::new();
        let recorded = self.tracks().filter_map(|(_, track)| track.recorded());
        for recording in recorded.flat_map(|recorded| &recorded.recordings) {
            let sound = &recording.sound;
            let loops = (sound.file.as_str(), recording.repeat);
            small.insert(loops, sound.time(recording.frames()));
        }
        files.values().sum::<f64>() + small.values().sum::<f64>() / 2.0
    }
}

/// Whether a song can have all of these sounds together: those of zones, and recordings. Those
/// on the timeline only count as files, because they have room of their own.
pub(crate) fn check_total<'a>(
    sounds: impl Iterator<Item = &'a SoundFile>,
    recordings: impl Iterator<Item = &'a Recording>,
    timeline: impl Iterator<Item = &'a SoundFile>,
) -> Result<(), EditError> {
    let mut files = BTreeMap::new();
    for sound in sounds {
        // A damaged song can say two things about one file.
        let frames = files.entry(sound.file.as_str()).or_insert(0);
        *frames = sound.counted().max(*frames);
    }
    // Each loop of a recording is another sound in memory.
    let mut small = BTreeMap::new();
    for recording in recordings {
        let sound = (recording.sound.file.as_str(), recording.repeat);
        let frames = small.entry(sound).or_insert(0);
        *frames = recording.sound.count(recording.frames()).max(*frames);
    }
    // A recording takes less than half the memory, because it stays in 16 bits.
    let total = total_of(files.values()).saturating_add(total_of(small.values()).div_ceil(2));
    if total > Song::MOST_SOUND {
        return Err(EditError::TooMuchSound);
    }
    for sound in timeline {
        files.entry(sound.file.as_str()).or_insert(0);
    }
    if files.len() > Song::MOST_SOUND_FILES || small.len() > Song::MOST_RECORDINGS {
        return Err(EditError::TooManySounds);
    }
    Ok(())
}

fn total_of<'a>(frames: impl Iterator<Item = &'a u64>) -> u64 {
    frames.fold(0, |all, one| all.saturating_add(*one))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::tests::add_track;
    use crate::{Chain, Command, DeviceId, Effect, Track, TrackId};

    pub fn sound(number: u64, frames: u64) -> SoundFile {
        SoundFile {
            file: format!("{number:016x}.wav"),
            name: format!("Kick {number}.wav"),
            sample_rate: 44_100,
            frames,
        }
    }

    fn set(song: &mut Song, device: DeviceId, zone: Zone) -> Result<Command, EditError> {
        song.apply(Command::SetZone(device, Some(Box::new(zone))))
    }

    fn instrument(song: &Song, track: TrackId) -> DeviceId {
        song.track(track).unwrap().instrument().0
    }

    #[test]
    fn an_instrument_gets_a_sound_and_gives_it_back() {
        let mut song = Song::default();
        let empty = song.clone();
        let device = DeviceId(0);
        assert_eq!(song.zone(device), None);
        let kick = Zone::whole(sound(1, 5_000));
        assert_eq!((kick.start, kick.end), (0, 5_000));
        assert_eq!((kick.loop_start, kick.loop_end), (0, 5_000));
        let undo = set(&mut song, device, kick.clone()).unwrap();
        assert_eq!(undo, Command::SetZone(device, None));
        assert_eq!(song.zone(device), Some(&kick));
        assert_ne!(song, empty);

        let part = Zone {
            start: 100,
            end: 164,
            loop_start: 4_936,
            ..kick.clone()
        };
        let back = set(&mut song, device, part.clone()).unwrap();
        assert_eq!(back, Command::SetZone(device, Some(Box::new(kick.clone()))));
        assert_eq!(song.zone(device), Some(&part));
        song.apply(back).unwrap();
        assert_eq!(song.zone(device), Some(&kick));
        song.apply(undo).unwrap();
        assert_eq!(song, empty);
    }

    #[test]
    fn a_track_keeps_its_sound_when_it_goes_and_comes_back() {
        let mut song = Song::default();
        let (id, _) = add_track(&mut song);
        let device = instrument(&song, id);
        set(&mut song, device, Zone::whole(sound(1, 500))).unwrap();
        let before = song.clone();
        let undo = song.apply(Command::RemoveTrack(id)).unwrap();
        assert_eq!((song.zone(device), song.sound_files().count()), (None, 0));
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        assert!(song.zone(device).is_some());
    }

    #[test]
    fn a_bad_zone_changes_nothing() {
        let mut song = Song::default();
        let device = DeviceId(0);
        let good = Zone::whole(sound(1, 5_000));
        set(&mut song, device, good.clone()).unwrap();
        let before = song.clone();
        let mut bad = Vec::new();
        for file in [
            "",
            ".wav",
            "85944171f73967e8",
            "85944171f73967e8.",
            "85944171f73967e.wav",
            "85944171f73967e80.wav",
            "85944171F73967E8.wav",
            "85944171g73967e8.wav",
            "85944171f73967e8.WAV",
            "85944171f73967e8.toolon",
            "85944171f73967e8.w/v",
            "85944171f73967e8.a.b",
            "../../secret.wav",
            "/85944171f73967e.wav",
            "85944171f73967e8.é",
        ] {
            let mut zone = good.clone();
            zone.sound.file = file.into();
            bad.push(zone);
        }
        for name in ["", "Kick\n.wav", "a\0", &"é".repeat(256)] {
            let mut zone = good.clone();
            zone.sound.name = name.into();
            bad.push(zone);
        }
        let mut no_rate = good.clone();
        no_rate.sound.sample_rate = 0;
        bad.push(no_rate);
        bad.push(Zone::whole(sound(1, 0)));
        for (start, end) in [(0, 5_001), (0, 63), (64, 0), (200, 200), (u64::MAX, 0)] {
            let (loop_start, loop_end) = (start, end);
            bad.push(Zone {
                start,
                end,
                ..good.clone()
            });
            bad.push(Zone {
                loop_start,
                loop_end,
                ..good.clone()
            });
        }
        for zone in bad {
            let result = set(&mut song, device, zone.clone());
            assert_eq!(result, Err(EditError::BadZone), "{zone:?}");
            let info = song.new_track_info();
            let track = Track::new(info, song.new_device_id()).with_zone(Some(zone));
            let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
            assert_eq!(song.apply(add), Err(EditError::BadZone));
        }
        // An effect has no sound of its own, and neither has what is not there.
        let effect = song.new_device_id();
        let echo = Box::new(Effect::new("freequency.echo"));
        let undo = song.apply(Command::AddEffect(
            Chain::Track(TrackId(0)),
            effect,
            0,
            echo,
        ));
        for device in [effect, song.new_device_id()] {
            for zone in [Some(Box::new(good.clone())), None] {
                let result = song.apply(Command::SetZone(device, zone));
                assert_eq!(result, Err(EditError::MissingDevice));
            }
        }
        song.apply(undo.unwrap()).unwrap();
        assert_eq!(song, before);
        // The longest name is fine.
        let mut zone = good;
        zone.sound.name = "é".repeat(SoundFile::MOST_NAME);
        set(&mut song, device, zone).unwrap();
    }

    #[test]
    fn a_very_short_sound_is_used_whole() {
        let mut song = Song::default();
        for frames in [1, 63, 64] {
            let whole = Zone::whole(sound(1, frames));
            set(&mut song, DeviceId(0), whole.clone()).unwrap();
            let part = Zone { start: 1, ..whole };
            let result = set(&mut song, DeviceId(0), part);
            assert_eq!(result, Err(EditError::BadZone));
        }
    }

    #[test]
    fn a_song_has_room_for_15_minutes_of_sound() {
        let mut song = Song::default();
        let first = DeviceId(0);
        let track = add_track(&mut song).0;
        let second = instrument(&song, track);
        let most = Song::MOST_SOUND;
        set(&mut song, first, Zone::whole(sound(1, most))).unwrap();
        // Using the same file again takes no more room.
        set(&mut song, second, Zone::whole(sound(1, most))).unwrap();
        assert_eq!(song.sound_files().count(), 1);
        let before = song.clone();
        for frames in [1, u64::MAX] {
            let result = set(&mut song, second, Zone::whole(sound(2, frames)));
            assert_eq!(result, Err(EditError::TooMuchSound));
            let info = song.new_track_info();
            let zone = Zone::whole(sound(2, frames));
            let track = Track::new(info, song.new_device_id()).with_zone(Some(zone));
            let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
            assert_eq!(song.apply(add), Err(EditError::TooMuchSound));
        }
        assert_eq!(song, before);
        // The sound that is replaced makes room.
        song.apply(Command::SetZone(second, None)).unwrap();
        set(&mut song, first, Zone::whole(sound(2, most - 1))).unwrap();
        set(&mut song, second, Zone::whole(sound(3, 1))).unwrap();
        let files: Vec<_> = song.sound_files().map(|sound| &sound.file).collect();
        assert_eq!(files, [&sound(2, 1).file, &sound(3, 1).file]);
    }

    /// Adds a pad with a sound to a rack.
    fn add_pad(
        song: &mut Song,
        track: TrackId,
        note: u8,
        zone: Zone,
    ) -> Result<DeviceId, EditError> {
        let device = song.new_device_id();
        let pad = crate::pad::tests::pad(song, note).with_zone(Some(zone));
        let add = Command::AddPad(track, song.new_pad_id(), Box::new(pad));
        song.apply(add).map(|_| device)
    }

    #[test]
    fn a_pad_has_a_sound_of_its_own() {
        let mut song = Song::default();
        let track = crate::pad::tests::rack(&mut song).0;
        let kick = Zone::whole(sound(1, 1_000));
        let device = add_pad(&mut song, track, 36, kick.clone()).unwrap();
        assert_eq!(song.zone(device), Some(&kick));
        assert_eq!(song.sound_files().collect::<Vec<_>>(), [&kick.sound]);
        let before = song.clone();
        let snare = Zone::whole(sound(2, 500));
        let undo = set(&mut song, device, snare.clone()).unwrap();
        assert_eq!(song.zone(device), Some(&snare));
        song.apply(undo).unwrap();
        assert_eq!(song, before);
        // It goes and comes back with its pad.
        let id = song.track(track).unwrap().pads().next().unwrap().0;
        let undo = song.apply(Command::RemovePad(id)).unwrap();
        assert_eq!((song.zone(device), song.sound_files().count()), (None, 0));
        song.apply(undo).unwrap();
        assert_eq!(song, before);

        let bad = Zone { end: 2_000, ..kick };
        assert_eq!(set(&mut song, device, bad.clone()), Err(EditError::BadZone));
        assert_eq!(add_pad(&mut song, track, 37, bad), Err(EditError::BadZone));
        let long = Zone::whole(sound(3, Song::MOST_SOUND));
        assert_eq!(
            add_pad(&mut song, track, 37, long),
            Err(EditError::TooMuchSound)
        );
        assert_eq!(song, before);
    }

    #[test]
    fn a_song_has_room_for_128_files_however_many_pads_share_them() {
        let mut song = Song::default();
        let racks = [(); 4].map(|()| crate::pad::tests::rack(&mut song).0);
        let whole = |number| Zone::whole(sound(number, 1_000));
        let most = Song::MOST_SOUND_FILES as u64;
        let mut number = 0;
        for track in racks {
            for note in 0..Track::MOST_PADS as u8 {
                add_pad(&mut song, track, note, whole(number % most)).unwrap();
                number += 1;
            }
        }
        assert_eq!(number, Song::MOST_PADS as u64);
        assert_eq!(song.sound_files().count(), Song::MOST_SOUND_FILES);
        // A track counts too.
        let first = DeviceId(0);
        set(&mut song, first, whole(5)).unwrap();
        let before = song.clone();
        let result = set(&mut song, first, whole(most));
        assert_eq!(result, Err(EditError::TooManySounds));
        assert_eq!(song, before);
        // A whole rack is counted before it joins.
        let mut empty = Song::default();
        let info = empty.new_track_info();
        let mut rack = Track::new(info, DeviceId(1)).with_kind(Track::RACK);
        for number in 0..3 {
            let info = crate::pad::tests::info(number as u8);
            let long = Zone::whole(sound(number, Song::MOST_SOUND / 2));
            let pad = crate::Pad::new(info, DeviceId(2 + number)).with_zone(Some(long));
            rack = rack.with_pad(crate::PadId(number), pad);
        }
        let add = Command::AddTrack(empty.new_track_id(), 1, Box::new(rack));
        assert_eq!(empty.apply(add), Err(EditError::TooMuchSound));
    }
}

#[cfg(test)]
mod length_tests {
    use super::*;

    fn at(rate: u32, seconds: u64) -> SoundFile {
        SoundFile {
            sample_rate: rate,
            ..super::tests::sound(1, u64::from(rate) * seconds)
        }
    }

    #[test]
    fn a_high_rate_takes_no_more_of_the_limits_than_48_000() {
        for rate in [48_000, 96_000, 192_000] {
            assert_eq!(at(rate, 300).counted(), 300 * 48_000, "{rate}");
        }
        // Rounded up, so that nothing is ever counted as shorter than it is.
        let file = SoundFile {
            frames: 96_001,
            ..at(96_000, 1)
        };
        assert_eq!(file.counted(), 48_001);
    }

    /// Songs from before have these, and they must still open. The app counts the minutes of
    /// what is added now.
    #[test]
    fn a_low_rate_still_counts_its_samples() {
        assert_eq!(at(44_100, 10).counted(), 441_000);
        assert_eq!(at(8_000, 10).counted(), 80_000);
    }

    /// A damaged song must not be able to say that a huge file is short.
    #[test]
    fn a_rate_above_192_000_counts_as_192_000() {
        let file = SoundFile {
            sample_rate: u32::MAX,
            ..at(192_000, 10)
        };
        assert_eq!(file.counted(), 10 * 48_000);
    }
}
