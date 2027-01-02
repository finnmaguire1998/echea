//! What a sound track listens to, and how it records.

use crate::{Command, EditError, Song, SoundFile, Track, TrackId};

/// An input that a track remembers, connected or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownInput {
    /// The lasting id that the system gives it. Never its place in a list.
    pub id: String,
    /// What it was called when it was last seen, to show while it is away.
    pub name: String,
}

/// Which channels of an input a track listens to. The first is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    Mono(u32),
    /// This one and the next.
    Stereo(u32),
}

/// When people hear the input through the song.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Listen {
    /// While the track is armed and the song is stopped or records. Otherwise its clips.
    #[default]
    Auto,
    Always,
    Off,
}

/// What a sound track listens to, and how it records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSettings {
    /// `None` until one has been chosen.
    pub input: Option<KnownInput>,
    pub channels: Channels,
    /// Recording records it.
    ///
    /// A song keeps this, and songs come from strangers. So whoever opens one must ask before
    /// listening to anything.
    pub armed: bool,
    pub listen: Listen,
    /// The effects of the track are recorded too, instead of being added when it plays.
    pub with_effects: bool,
    /// A new recording takes the place of what is there, instead of becoming another take.
    pub replaces: bool,
}

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            input: None,
            channels: Channels::Mono(0),
            armed: false,
            listen: Listen::Auto,
            with_effects: false,
            replaces: false,
        }
    }
}

impl InputSettings {
    /// The most characters in the id of an input.
    pub const MOST_ID: usize = 1_000;
    /// The most channels that an input can have.
    pub const MOST_CHANNELS: u32 = 1_024;

    fn check(&self) -> Result<(), EditError> {
        let has_good_input = self.input.as_ref().is_none_or(|input| {
            let length = input.id.chars().count();
            (1..=Self::MOST_ID).contains(&length) && SoundFile::is_good_name(&input.name)
        });
        let last = match self.channels {
            Channels::Mono(first) => first,
            Channels::Stereo(first) => first.saturating_add(1),
        };
        let good = has_good_input && last < Self::MOST_CHANNELS;
        good.then_some(()).ok_or(EditError::BadInput)
    }
}

impl Track {
    /// What it listens to, and how it records. Only a sound track can have anything but the
    /// usual.
    pub fn input(&self) -> &InputSettings {
        &self.input
    }

    /// For reading a saved song, and for new tracks. Checked when the track joins a song.
    pub fn with_input(mut self, input: InputSettings) -> Self {
        self.input = input;
        self
    }

    pub(crate) fn check_input(&self) -> Result<(), EditError> {
        self.input.check()?;
        if !self.is_sound() && self.input != InputSettings::default() {
            return Err(EditError::NotesOrSound);
        }
        Ok(())
    }
}

impl Song {
    /// The tracks that recording records.
    pub fn armed(&self) -> impl Iterator<Item = TrackId> + '_ {
        let armed = self.tracks().filter(|(_, track)| track.input.armed);
        armed.map(|(id, _)| id)
    }

    /// The commands that arm a track, and disarm all others unless `with_others`. None for
    /// what is so already.
    pub fn arm(&self, id: TrackId, with_others: bool) -> Result<Vec<Command>, EditError> {
        let track = self.track(id).ok_or(EditError::MissingTrack)?;
        if !track.is_sound() {
            return Err(EditError::NotesOrSound);
        }
        let set = |id, track: &Track, armed| {
            let input = InputSettings {
                armed,
                ..track.input.clone()
            };
            Command::SetInput(id, Box::new(input))
        };
        let changes = self.tracks().filter(|(other, track)| {
            let stays = with_others && *other != id;
            !stays && track.input.armed != (*other == id)
        });
        Ok(changes.map(|(o, track)| set(o, track, o == id)).collect())
    }

    pub(crate) fn set_input(
        &mut self,
        id: TrackId,
        input: InputSettings,
    ) -> Result<Command, EditError> {
        let place = self.index_of(id)?;
        if !self.tracks[place].1.is_sound() {
            return Err(EditError::NotesOrSound);
        }
        input.check()?;
        let old = std::mem::replace(&mut self.tracks[place].1.input, input);
        Ok(Command::SetInput(id, Box::new(old)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::History;
    use crate::sound_clip::tests::sound_track;

    fn microphone() -> InputSettings {
        InputSettings {
            input: Some(KnownInput {
                id: "BuiltInMicrophoneDevice".into(),
                name: "MacBook Air Microphone".into(),
            }),
            channels: Channels::Stereo(2),
            armed: true,
            listen: Listen::Always,
            with_effects: true,
            replaces: true,
        }
    }

    fn set(id: TrackId, input: InputSettings) -> Command {
        Command::SetInput(id, Box::new(input))
    }

    #[test]
    fn a_track_remembers_its_input_and_gives_back_the_old_one() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let before = song.clone();
        let back = song.apply(set(track, microphone())).unwrap();
        assert_eq!(back, set(track, InputSettings::default()));
        assert_eq!(song.track(track).unwrap().input(), &microphone());
        song.apply(back).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn only_a_sound_track_can_listen() {
        let mut song = Song::default();
        let notes = song.tracks().next().unwrap().0;
        let result = song.apply(set(notes, InputSettings::default()));
        assert_eq!(result, Err(EditError::NotesOrSound));
        assert_eq!(song.arm(notes, false), Err(EditError::NotesOrSound));
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let track = track.with_input(microphone());
        let add = Command::AddTrack(song.new_track_id(), 0, Box::new(track));
        assert_eq!(song.apply(add), Err(EditError::NotesOrSound));
    }

    #[test]
    fn inputs_that_are_not_allowed_change_nothing() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let before = song.clone();
        let named = |id: &str, name: &str| {
            let (id, name) = (id.to_owned(), name.to_owned());
            InputSettings {
                input: Some(KnownInput { id, name }),
                ..microphone()
            }
        };
        let on = |channels| InputSettings {
            channels,
            ..microphone()
        };
        for input in [
            named("", "Name"),
            named(&"x".repeat(InputSettings::MOST_ID + 1), "Name"),
            named("id", ""),
            named("id", "a\nb"),
            on(Channels::Mono(1_024)),
            on(Channels::Stereo(1_023)),
            on(Channels::Stereo(u32::MAX)),
        ] {
            let result = song.apply(set(track, input.clone()));
            assert_eq!(result, Err(EditError::BadInput), "{input:?}");
            assert_eq!(song, before);
        }
    }

    #[test]
    fn arming_a_track_disarms_the_others_unless_asked() {
        let mut song = Song::default();
        let (one, two) = (sound_track(&mut song), sound_track(&mut song));
        let arm = |song: &mut Song, id, with_others| {
            let commands = song.arm(id, with_others).unwrap();
            let count = commands.len();
            for command in commands {
                song.apply(command).unwrap();
            }
            (count, song.armed().collect::<Vec<_>>())
        };
        assert_eq!(arm(&mut song, one, false), (1, vec![one]));
        assert_eq!(arm(&mut song, one, false), (0, vec![one]));
        assert_eq!(arm(&mut song, two, true), (1, vec![one, two]));
        assert_eq!(arm(&mut song, two, false), (1, vec![two]));
        assert_eq!(arm(&mut song, one, false), (2, vec![one]));
    }

    #[test]
    fn a_copied_track_has_the_same_input_but_is_not_armed() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        song.apply(set(track, microphone())).unwrap();
        let copy = song.copy_track(track, "Copy".into()).unwrap();
        song.apply(copy).unwrap();
        let (_, copy) = song.tracks().last().unwrap();
        let expected = InputSettings {
            armed: false,
            ..microphone()
        };
        assert_eq!(copy.input(), &expected);
    }

    #[test]
    fn input_settings_are_undone_like_anything_else() {
        let mut song = Song::default();
        let track = sound_track(&mut song);
        let mut history = History::new(song.clone());
        history.apply(set(track, microphone())).unwrap();
        history.end_step();
        history.apply(set(track, microphone())).unwrap();
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song(), &song);
        assert!(!history.can_undo());
    }
}
