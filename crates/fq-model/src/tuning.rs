//! How the whole song is tuned: the frequency of the A above middle C.
//!
//! The notes stay where they are written. Every instrument with a pitch plays them a little
//! higher or lower, to match an old record or a piano that is flat.

use crate::{Command, EditError, Song};

impl Song {
    /// The usual A, in hertz.
    pub const USUAL_TUNING: f32 = 440.0;
    /// The lowest and the highest A, about a semitone either side of the usual one.
    pub const LOWEST_TUNING: f32 = 415.0;
    pub const HIGHEST_TUNING: f32 = 466.0;

    /// The frequency of A, in hertz.
    pub fn tuning(&self) -> f32 {
        self.tuning
    }

    /// See [`Command::SetTuning`].
    pub(crate) fn set_tuning(&mut self, hertz: f32) -> Result<Command, EditError> {
        if !(Self::LOWEST_TUNING..=Self::HIGHEST_TUNING).contains(&hertz) {
            return Err(EditError::BadTuning);
        }
        Ok(Command::SetTuning(std::mem::replace(
            &mut self.tuning,
            hertz,
        )))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Command, EditError, History, Song};

    #[test]
    fn a_song_starts_at_440_and_changes_only_within_its_limits() {
        let mut song = Song::default();
        assert_eq!(song.tuning(), 440.0);
        for bad in [414.9, 466.1, 0.0, f32::NAN, f32::INFINITY] {
            let refused = song.apply(Command::SetTuning(bad));
            assert_eq!(refused, Err(EditError::BadTuning), "{bad}");
        }
        assert_eq!(song, Song::default());
        for good in [415.0, 442.5, 466.0] {
            let undo = song.apply(Command::SetTuning(good)).unwrap();
            assert_eq!(song.tuning(), good);
            assert_ne!(song, Song::default());
            song.apply(undo).unwrap();
            assert_eq!(song, Song::default());
        }
    }

    #[test]
    fn a_change_of_tuning_is_one_step_to_undo() {
        let mut history = History::default();
        history.apply(Command::SetTuning(432.0)).unwrap();
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song().tuning(), 440.0);
        assert!(history.redo());
        assert_eq!(history.song().tuning(), 432.0);
    }
}
