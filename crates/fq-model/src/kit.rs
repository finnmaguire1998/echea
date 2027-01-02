//! The three dials that change every pad of a drum rack together. They are kept apart from the
//! pads' own settings, so that nothing is lost by trying them.

use crate::EditError;

/// Where the dials above the pads are. The default is the middle, which changes nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KitDials {
    /// In semitones, from -[`MOST_PITCH`](Self::MOST_PITCH) up to as far the other way.
    pub pitch: f32,
    /// How many times longer each pad is, from [`SHORTEST`](Self::SHORTEST) to
    /// [`LONGEST`](Self::LONGEST).
    pub length: f32,
    /// How much sharper the start of each hit is, from -1, which is softer, to 1.
    pub punch: f32,
}

impl Default for KitDials {
    fn default() -> Self {
        Self {
            pitch: 0.0,
            length: 1.0,
            punch: 0.0,
        }
    }
}

impl KitDials {
    pub const MOST_PITCH: f32 = 12.0;
    pub const SHORTEST: f32 = 0.25;
    pub const LONGEST: f32 = 4.0;

    /// Whether they are all in the middle.
    pub fn is_middle(self) -> bool {
        self == Self::default()
    }

    /// Whether a track may have these.
    pub fn is_good(self) -> bool {
        self.checked().is_ok()
    }

    /// The same, if a track may be like this.
    pub(crate) fn checked(mut self) -> Result<Self, EditError> {
        let pitch = -Self::MOST_PITCH..=Self::MOST_PITCH;
        let length = Self::SHORTEST..=Self::LONGEST;
        // These also refuse what is not a number.
        let good = pitch.contains(&self.pitch)
            && length.contains(&self.length)
            && (-1.0..=1.0).contains(&self.punch);
        if !good {
            return Err(EditError::BadTrack);
        }
        // Turns -0.0 into 0.0, so that equal songs are saved alike.
        self.pitch += 0.0;
        self.punch += 0.0;
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pad::tests::rack;
    use crate::{Command, History, Song, Track, TrackId};

    const LOW: KitDials = KitDials {
        pitch: -5.0,
        length: 0.5,
        punch: 1.0,
    };

    #[test]
    fn a_rack_keeps_its_dials_and_undo_puts_them_back() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let dials = |song: &Song| song.track(track).unwrap().kit();
        assert_eq!(dials(&song), KitDials::default());
        assert!(dials(&song).is_middle());
        let before = song.clone();
        let undo = song.apply(Command::SetKitDials(track, LOW)).unwrap();
        assert_eq!(undo, Command::SetKitDials(track, KitDials::default()));
        assert_eq!(dials(&song), LOW);
        song.apply(undo).unwrap();
        assert_eq!(song, before);
    }

    #[test]
    fn one_movement_is_one_step() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let mut history = History::new(song.clone());
        for length in [0.9, 0.7, 0.5] {
            let dials = KitDials {
                length,
                ..KitDials::default()
            };
            history.apply(Command::SetKitDials(track, dials)).unwrap();
        }
        history.end_step();
        assert!(history.undo());
        assert_eq!(*history.song(), song);
        assert!(!history.can_undo());
    }

    #[test]
    fn only_a_rack_takes_dials_and_only_good_ones() {
        let mut song = Song::default();
        let first = song.tracks().next().unwrap().0;
        let refused = song.apply(Command::SetKitDials(first, LOW));
        assert_eq!(refused, Err(EditError::BadTrack));
        let (track, _) = rack(&mut song);
        let before = song.clone();
        let middle = KitDials::default();
        for bad in [
            KitDials {
                pitch: 12.5,
                ..middle
            },
            KitDials {
                length: 0.2,
                ..middle
            },
            KitDials {
                length: 4.5,
                ..middle
            },
            KitDials {
                punch: f32::NAN,
                ..middle
            },
        ] {
            let refused = song.apply(Command::SetKitDials(track, bad));
            assert_eq!(refused, Err(EditError::BadTrack), "{bad:?}");
        }
        let missing = song.apply(Command::SetKitDials(TrackId::new(99), LOW));
        assert_eq!(missing, Err(EditError::MissingTrack));
        assert_eq!(song, before);
        let bad = Track::new(song.new_track_info(), song.new_device_id())
            .with_kind(Track::RACK)
            .with_kit(KitDials {
                length: 9.0,
                ..middle
            });
        let id = song.new_track_id();
        let refused = song.apply(Command::AddTrack(id, usize::MAX, Box::new(bad)));
        assert_eq!(refused, Err(EditError::BadTrack));
    }

    #[test]
    fn a_pad_that_moves_to_its_own_track_takes_the_dials_with_it() {
        let mut song = Song::default();
        let (track, _) = rack(&mut song);
        let id = song.new_pad_id();
        let pad = crate::pad::tests::pad(&song, 36);
        song.apply(Command::AddPad(track, id, Box::new(pad)))
            .unwrap();
        song.apply(Command::SetKitDials(track, LOW)).unwrap();
        for keep in [false, true] {
            let mut song = song.clone();
            for command in song.pad_to_track(id, keep, "Kick".into()).unwrap() {
                song.apply(command).unwrap();
            }
            let new = song.tracks().last().unwrap().1;
            assert_eq!(new.kit(), LOW);
        }
    }
}
