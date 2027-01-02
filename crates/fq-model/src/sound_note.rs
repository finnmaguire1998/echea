//! What someone types about a sound of their own: where it came from, and its licence.

use crate::{Command, EditError, Song, SoundFile};

/// Kept with the song, by the sound's name in `media/`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundNote {
    pub source: String,
    pub licence: String,
}

impl SoundNote {
    /// The most characters in either.
    pub const MOST: usize = 200;

    pub fn is_empty(&self) -> bool {
        self.source.is_empty() && self.licence.is_empty()
    }

    fn is_good(&self) -> bool {
        [&self.source, &self.licence]
            .iter()
            .all(|text| text.chars().count() <= Self::MOST && !text.chars().any(char::is_control))
    }
}

impl Song {
    /// The most sounds that can have a note.
    pub const MOST_SOUND_NOTES: usize = 2_048;

    /// What was typed about a file.
    pub fn sound_note(&self, file: &str) -> Option<&SoundNote> {
        self.sound_notes.get(file)
    }

    /// Every note, by file. Some may be about files that the song no longer uses, so that
    /// undo finds them again.
    pub fn sound_notes(&self) -> impl Iterator<Item = (&str, &SoundNote)> + '_ {
        self.sound_notes
            .iter()
            .map(|(file, note)| (file.as_str(), note))
    }

    pub(crate) fn set_sound_note(
        &mut self,
        file: String,
        note: SoundNote,
    ) -> Result<Command, EditError> {
        let is_new = !self.sound_notes.contains_key(&file);
        let is_full = is_new && self.sound_notes.len() >= Self::MOST_SOUND_NOTES;
        if !SoundFile::is_good_file(&file) || !note.is_good() || (is_full && !note.is_empty()) {
            return Err(EditError::BadSoundNote);
        }
        let old = if note.is_empty() {
            self.sound_notes.remove(&file)
        } else {
            self.sound_notes.insert(file.clone(), note)
        };
        Ok(Command::SetSoundNote(file, old.unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::History;

    const FILE: &str = "85944171f73967e8.wav";

    fn note(source: &str, licence: &str) -> SoundNote {
        SoundNote {
            source: source.into(),
            licence: licence.into(),
        }
    }

    #[test]
    fn a_note_is_kept_compared_and_taken_back() {
        let mut history = History::new(Song::default());
        let typed = note("My kitchen", "Mine");
        history
            .apply(Command::SetSoundNote(FILE.into(), typed.clone()))
            .unwrap();
        assert_eq!(history.song().sound_note(FILE), Some(&typed));
        assert_ne!(*history.song(), Song::default());
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song().sound_note(FILE), None);
        assert!(history.redo());
        assert_eq!(history.song().sound_note(FILE), Some(&typed));
    }

    #[test]
    fn an_empty_note_takes_it_away_and_a_bad_one_is_refused() {
        let mut song = Song::default();
        let set = |song: &mut Song, file: &str, note| {
            song.apply(Command::SetSoundNote(file.into(), note))
        };
        set(&mut song, FILE, note("a", "")).unwrap();
        set(&mut song, FILE, SoundNote::default()).unwrap();
        assert_eq!(song.sound_notes().count(), 0);
        let long = "a".repeat(SoundNote::MOST + 1);
        for (file, bad) in [
            ("../x.wav", note("a", "")),
            (FILE, note(&long, "")),
            (FILE, note("", "two\nlines")),
        ] {
            assert_eq!(set(&mut song, file, bad), Err(EditError::BadSoundNote));
        }
    }
}
