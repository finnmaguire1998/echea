//! The row of effects after a track's instrument.

use crate::track::is_good_kind;
use std::collections::BTreeSet;

use crate::{DeviceId, EditError, Song, Sound, Track};

/// One effect in a track's row.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub(crate) kind: String,
    pub(crate) sound: Sound,
    pub(crate) on: bool,
}

impl Effect {
    /// Switched on, with every control at its default. `kind` is a device's permanent ID.
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            sound: Sound::default(),
            on: true,
        }
    }

    /// Gives the effect these controls and this preset. For reading a saved song.
    pub fn with_sound(mut self, sound: Sound) -> Self {
        self.sound = sound;
        self
    }

    /// Switches the effect on or off. For reading a saved song.
    pub fn with_on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// The permanent ID of the device, which this version may not have.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// What it is set to.
    pub fn sound(&self) -> &Sound {
        &self.sound
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether it counts towards [`Song::MOST_ECHOES_AND_REVERBS`].
    pub fn is_echo_or_reverb(&self) -> bool {
        Self::kind_is_echo_or_reverb(&self.kind)
    }

    /// The same for a type of effect that no song has yet.
    pub fn kind_is_echo_or_reverb(kind: &str) -> bool {
        // The permanent IDs of the devices. The last three hold as much sound as these.
        matches!(
            kind,
            "freequency.echo"
                | "freequency.reverb"
                | "freequency.cloud"
                | "freequency.halo"
                | "freequency.smear"
        )
    }

    /// Whether a song may have an effect like this.
    pub(crate) fn check(&self) -> Result<(), EditError> {
        if is_good_kind(&self.kind) {
            Ok(())
        } else {
            Err(EditError::BadDevice)
        }
    }
}

/// How many of these count towards [`Song::MOST_ECHOES_AND_REVERBS`].
fn count<'a>(effects: impl Iterator<Item = (DeviceId, &'a Effect)>) -> usize {
    effects
        .filter(|(_, effect)| effect.is_echo_or_reverb())
        .count()
}

impl Track {
    /// Its echoes and reverbs, with those of its pads.
    pub(crate) fn echoes_and_reverbs(&self) -> usize {
        let pads = self.pads().map(|(_, pad)| count(pad.effects()));
        count(self.effects()) + pads.sum::<usize>()
    }
}

impl Song {
    /// How many it has, on all of the tracks and pads.
    pub fn echoes_and_reverbs(&self) -> usize {
        let tracks = self.tracks().map(|(_, track)| track);
        let main = count(self.main_effects());
        tracks.map(Track::echoes_and_reverbs).sum::<usize>() + main
    }

    /// The echoes and reverbs after the first [`Song::MOST_ECHOES_AND_REVERBS`], which are
    /// not heard. Only a song from a file that was changed by hand, or from an earlier
    /// version, has any.
    pub fn silent_effects(&self) -> BTreeSet<DeviceId> {
        let all = self.rows().flat_map(|(_, row)| row).map(|(id, e)| (*id, e));
        all.filter(|(_, effect)| effect.is_echo_or_reverb())
            .skip(Self::MOST_ECHOES_AND_REVERBS)
            .map(|(id, _)| id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Chain, Command, Pad, PadId, PadInfo, TrackId};

    const ECHO: &str = "freequency.echo";

    fn add(song: &mut Song, chain: Chain, kind: &str) -> DeviceId {
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(kind));
        song.apply(Command::AddEffect(chain, id, usize::MAX, effect))
            .unwrap();
        id
    }

    /// A drum rack with this many pads, each with eight reverbs.
    fn add_rack(song: &mut Song, pads: u8) -> PadId {
        let id = song.new_track_id();
        let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::RACK);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        let mut last = song.new_pad_id();
        for note in 0..pads {
            last = song.new_pad_id();
            let info = PadInfo {
                note,
                name: "Pad".into(),
                color: 1,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                cut_by: BTreeSet::new(),
            };
            let pad = Box::new(Pad::new(info, song.new_device_id()));
            song.apply(Command::AddPad(id, last, pad)).unwrap();
            for _ in 0..Track::MOST_EFFECTS {
                add(song, Chain::Pad(last), "freequency.reverb");
            }
        }
        last
    }

    fn first(song: &Song) -> TrackId {
        song.tracks().next().unwrap().0
    }

    #[test]
    fn every_effect_that_holds_a_lot_of_sound_counts() {
        let mut song = Song::default();
        let track = Chain::Track(first(&song));
        for (kind, count) in [
            (ECHO, 1),
            ("freequency.reverb", 2),
            ("freequency.cloud", 3),
            ("freequency.halo", 4),
            ("freequency.smear", 5),
            ("freequency.compressor", 5),
        ] {
            add(&mut song, track, kind);
            assert_eq!(song.echoes_and_reverbs(), count, "{kind}");
        }
    }

    #[test]
    fn a_track_can_be_copied_only_if_its_echoes_and_reverbs_fit() {
        let mut song = Song::default();
        let track = first(&song);
        add(&mut song, Chain::Track(track), "freequency.filter");
        add_rack(&mut song, 14);
        assert_eq!(song.echoes_and_reverbs(), 112);
        // A filter keeps no sound, so it does not count.
        assert_eq!(song.room_to_copy(track), Ok(()));
        let echoes: Vec<_> = (0..7)
            .map(|_| add(&mut song, Chain::Track(track), ECHO))
            .collect();
        assert_eq!(song.echoes_and_reverbs(), 119);
        assert_eq!(song.room_to_copy(track), Ok(()));
        add_rack(&mut song, 1);
        assert_eq!(song.echoes_and_reverbs(), 127);
        assert_eq!(
            song.room_to_copy(track),
            Err(EditError::TooManyEchoesAndReverbs)
        );
        // One with none can still be copied when the song is full.
        song.apply(Command::RemoveEffect(echoes[0])).unwrap();
        let plain = song.new_track_id();
        let new = Track::new(song.new_track_info(), song.new_device_id());
        song.apply(Command::AddTrack(plain, usize::MAX, Box::new(new)))
            .unwrap();
        assert_eq!(song.room_to_copy(plain), Ok(()));
    }

    #[test]
    fn a_song_keeps_more_than_it_plays() {
        // So that a file with more opens with all of them, and undo never fails.
        let mut song = Song::default();
        let pad = add_rack(&mut song, 16);
        assert!(song.silent_effects().is_empty());
        let track = first(&song);
        let early = add(&mut song, Chain::Track(track), ECHO);
        assert_eq!(song.echoes_and_reverbs(), 129);
        // The last in the song is not heard: a track's effects come before its pads', and
        // tracks come in their order.
        let last = song.pad(pad).unwrap().effects().last().unwrap().0;
        assert_eq!(song.silent_effects(), BTreeSet::from([last]));
        song.apply(Command::RemoveEffect(early)).unwrap();
        assert!(song.silent_effects().is_empty());
    }
}

#[cfg(test)]
mod main_tests {
    use crate::{Chain, Command, DeviceId, EditError, Effect, History, Song, Track};

    fn add(kind: &str, song: &Song) -> (DeviceId, Command) {
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(kind));
        (id, Command::AddEffect(Chain::Main, id, usize::MAX, effect))
    }

    #[test]
    fn the_whole_song_has_effects_as_a_track_does() {
        let mut history = History::new(Song::default());
        let mut ids = Vec::new();
        for _ in 0..Track::MOST_EFFECTS {
            let (id, command) = add("freequency.filter", history.song());
            history.apply(command).unwrap();
            ids.push(id);
        }
        let (_, one_more) = add("freequency.filter", history.song());
        assert_eq!(history.apply(one_more), Err(EditError::TooManyEffects));
        assert!(history.song().effect(ids[0]).is_some());
        assert!(history.song().sound(ids[0]).is_some());
        history.apply(Command::MoveEffect(ids[0], 3)).unwrap();
        history.apply(Command::SwitchEffect(ids[1], false)).unwrap();
        history.apply(Command::SwitchMainEffects(false)).unwrap();
        assert!(!history.song().main_effects_on());
        history.apply(Command::RemoveEffect(ids[2])).unwrap();
        assert_ne!(*history.song(), Song::default());
        while history.undo() {}
        assert_eq!(*history.song(), Song::default());
    }

    #[test]
    fn its_echoes_count_towards_the_most_in_a_song() {
        let mut song = Song::default();
        let (id, command) = add("freequency.echo", &song);
        song.apply(command).unwrap();
        assert_eq!(song.echoes_and_reverbs(), 1);
        assert!(!song.silent_effects().contains(&id));
    }
}
