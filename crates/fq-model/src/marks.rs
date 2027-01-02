//! Marks of things that bothered someone while listening, with what was sounding then.

use std::sync::Arc;

use crate::{EditError, Song, Track, TrackId};

/// One thing to come back to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// Where it was made, in ticks from the start of the song.
    pub at: i64,
    /// What was wrong, in a few words. It may be empty.
    pub words: String,
    /// It has been dealt with.
    pub done: bool,
    /// What was sounding when it was made. It stays as it was, whatever changes later.
    pub sounding: Vec<Sounding>,
}

/// A track that was sounding, and its notes. A track of sound has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sounding {
    pub track: String,
    /// The pitches, from the lowest.
    pub notes: Vec<u8>,
}

impl Mark {
    /// The most marks that a song keeps.
    pub const MOST: usize = 500;
    /// The most characters in its words.
    pub const LONGEST: usize = 200;

    /// Whether a song can have this mark.
    pub fn is_allowed(&self) -> bool {
        let text = |text: &str, most: usize| {
            text.chars().count() <= most && !text.chars().any(char::is_control)
        };
        (0..Song::LONGEST).contains(&self.at)
            && text(&self.words, Self::LONGEST)
            && self.sounding.len() <= Song::MOST_TRACKS
            && self.sounding.iter().all(|one| {
                text(&one.track, crate::TrackInfo::MOST_NAME)
                    && one.notes.len() <= 128
                    && one.notes.iter().all(|pitch| *pitch < 128)
            })
    }
}

impl Song {
    /// The marks, from the start of the song on.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// Returns the marks that there were.
    pub(crate) fn set_marks(&mut self, mut marks: Vec<Mark>) -> Result<Vec<Mark>, EditError> {
        if marks.len() > Mark::MOST || !marks.iter().all(Mark::is_allowed) {
            return Err(EditError::BadMarks);
        }
        marks.sort_by_key(|mark| mark.at);
        let old = std::mem::replace(&mut self.marks, Arc::new(marks));
        Ok(Arc::unwrap_or_clone(old))
    }

    /// The tracks that `heard` lets through which have something sounding at this tick, and
    /// the notes of each.
    pub fn sounding_at(&self, at: i64, heard: impl Fn(TrackId, &Track) -> bool) -> Vec<Sounding> {
        let mut all = Vec::new();
        for (id, track) in self.tracks() {
            if !heard(id, track) {
                continue;
            }
            let mut notes = Vec::new();
            for (_, clip) in track.clips() {
                let Some(content) = clip.times().content_at(at) else {
                    continue;
                };
                let on = clip.heard_notes().into_iter();
                let on = on.filter(|(_, note)| (note.start..note.end()).contains(&content));
                notes.extend(on.map(|(_, note)| note.pitch));
            }
            let mut sounds = track.sound_places(self.tempo());
            let has_sound = sounds.any(|(.., place)| (place.start..place.end).contains(&at));
            if notes.is_empty() && !has_sound {
                continue;
            }
            notes.sort_unstable();
            notes.dedup();
            all.push(Sounding {
                track: track.info().name.clone(),
                notes,
            });
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, ClipId, ClipTimes, Command, History, Note, NoteId};
    use fq_time::{TICKS_PER_QUARTER as BEAT, bar_start};

    fn mark(at: i64) -> Mark {
        Mark {
            at,
            ..Mark::default()
        }
    }

    #[test]
    fn marks_are_kept_in_order_and_are_one_undo_step() {
        let mut history = History::new(Song::default());
        let marks = vec![mark(bar_start(2)), mark(bar_start(1))];
        history.apply(Command::SetMarks(marks)).unwrap();
        history.end_step();
        let at: Vec<_> = history.song().marks().iter().map(|m| m.at).collect();
        assert_eq!(at, [bar_start(1), bar_start(2)]);
        history.undo();
        assert!(history.song().marks().is_empty());
    }

    #[test]
    fn a_mark_out_of_the_song_or_with_too_many_words_is_refused() {
        let mut song = Song::default();
        let long = Mark {
            words: "a".repeat(Mark::LONGEST + 1),
            ..Mark::default()
        };
        for bad in [mark(-1), mark(Song::LONGEST), long] {
            let refused = song.apply(Command::SetMarks(vec![bad]));
            assert_eq!(refused, Err(EditError::BadMarks));
        }
    }

    #[test]
    fn what_sounds_is_each_heard_track_and_its_notes_then() {
        let mut song = Song::default();
        let track = song.tracks().next().unwrap().0;
        let mut clip = Clip::new(ClipTimes::new(bar_start(4), bar_start(1)));
        let note = |pitch, start| {
            let note = Note {
                pitch,
                velocity: 100,
                start,
                length: BEAT,
            };
            (NoteId::new(u64::from(pitch)), note)
        };
        clip = clip.with_notes([note(64, 0), note(60, 0), note(67, BEAT)]);
        let clip_id = ClipId::new(1);
        song.apply(Command::AddClip(track, clip_id, Box::new(clip)))
            .unwrap();
        let sounding = song.sounding_at(bar_start(4) + BEAT / 2, |_, _| true);
        assert_eq!(sounding.len(), 1);
        assert_eq!(sounding[0].notes, [60, 64]);
        assert_eq!(
            sounding[0].track,
            song.tracks().next().unwrap().1.info().name
        );
        assert!(song.sounding_at(0, |_, _| true).is_empty());
        assert!(song.sounding_at(bar_start(4), |_, _| false).is_empty());
    }
}
