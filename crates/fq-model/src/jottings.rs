//! What people write about a song: what it is, notes and things to do, and a note for a track
//! or a clip.

use std::{collections::BTreeMap, sync::Arc};

use crate::{ClipId, EditError, Song, TrackId};

/// One piece of writing in a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Jot {
    Title,
    Artist,
    Notes,
    /// One thing to do on each line.
    Tasks,
    Track(TrackId),
    Clip(ClipId),
}

impl Jot {
    /// The most characters it holds.
    pub fn most(self) -> usize {
        match self {
            Self::Title | Self::Artist => 200,
            Self::Notes | Self::Tasks => 10_000,
            Self::Track(_) | Self::Clip(_) => 500,
        }
    }

    fn takes_lines(self) -> bool {
        !matches!(self, Self::Title | Self::Artist)
    }

    /// Whether it may say this.
    pub fn allows(self, text: &str) -> bool {
        text.chars().count() <= self.most()
            && text
                .chars()
                .all(|c| !c.is_control() || (self.takes_lines() && matches!(c, '\n' | '\t')))
    }

    /// As much of what was typed as it may say.
    pub fn fitted(self, text: &str) -> String {
        let good = |c: &char| !c.is_control() || (self.takes_lines() && matches!(c, '\n' | '\t'));
        text.chars().filter(good).take(self.most()).collect()
    }
}

/// A change to one piece of writing: what is put where something else was. Typing one letter
/// is a small change, however long the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Retype {
    pub of: Jot,
    /// In bytes, as is `remove`.
    pub at: usize,
    pub remove: usize,
    pub insert: String,
}

impl Retype {
    /// The change that turns one text into another. `None` if they are the same.
    pub fn between(of: Jot, old: &str, new: &str) -> Option<Self> {
        if old == new {
            return None;
        }
        let same = |(a, b): &(char, char)| a == b;
        let bytes = |(a, _): (char, char)| a.len_utf8();
        let start: usize = old
            .chars()
            .zip(new.chars())
            .take_while(same)
            .map(bytes)
            .sum();
        let (old_rest, new_rest) = (&old[start..], &new[start..]);
        let end: usize = (old_rest.chars().rev())
            .zip(new_rest.chars().rev())
            .take_while(same)
            .map(bytes)
            .sum();
        Some(Self {
            of,
            at: start,
            remove: old_rest.len() - end,
            insert: new_rest[..new_rest.len() - end].to_owned(),
        })
    }
}

/// Every piece of writing that says something.
pub type Jottings = BTreeMap<Jot, String>;

impl Song {
    /// What this says. Empty if nobody has written it.
    pub fn jot(&self, of: Jot) -> &str {
        self.jottings.get(&of).map_or("", String::as_str)
    }

    pub fn jottings(&self) -> impl Iterator<Item = (Jot, &str)> + '_ {
        (self.jottings.iter()).map(|(of, text)| (*of, text.as_str()))
    }

    /// Makes a change, and returns the one that takes it back.
    pub(crate) fn retype(&mut self, change: Retype) -> Result<Retype, EditError> {
        let Retype {
            of,
            at,
            remove,
            insert,
        } = change;
        let old = self.jot(of);
        let end = at.checked_add(remove).ok_or(EditError::BadWords)?;
        let (Some(before), Some(removed), Some(after)) =
            (old.get(..at), old.get(at..end), old.get(end..))
        else {
            return Err(EditError::BadWords);
        };
        let new = [before, &insert, after].concat();
        if !of.allows(&new) {
            return Err(EditError::BadWords);
        }
        let back = Retype {
            of,
            at,
            remove: insert.len(),
            insert: removed.to_owned(),
        };
        let all = Arc::make_mut(&mut self.jottings);
        if new.is_empty() {
            all.remove(&of);
        } else {
            all.insert(of, new);
        }
        Ok(back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;

    fn write(song: &mut Song, of: Jot, text: &str) -> Result<Command, EditError> {
        let change = Retype::between(of, song.jot(of), text).expect("something is different");
        song.apply(Command::Jot(change))
    }

    #[test]
    fn what_is_written_can_be_taken_back() {
        let mut song = Song::default();
        let undo = write(&mut song, Jot::Notes, "Fix the “drop”\nat 1:23").unwrap();
        assert_eq!(song.jot(Jot::Notes), "Fix the “drop”\nat 1:23");
        assert_ne!(song, Song::default());
        let redo = song.apply(undo).unwrap();
        assert_eq!(song, Song::default());
        assert_eq!(song.jottings().count(), 0);
        song.apply(redo).unwrap();
        assert_eq!(song.jot(Jot::Notes), "Fix the “drop”\nat 1:23");
    }

    #[test]
    fn a_change_is_only_what_differs() {
        let change = Retype::between(Jot::Title, "Día one", "Día two one").unwrap();
        assert_eq!((change.at, change.remove, &*change.insert), (5, 0, "two "));
        // Letters that share their first byte are still different.
        let change = Retype::between(Jot::Title, "é", "è").unwrap();
        assert_eq!((change.at, change.remove, &*change.insert), (0, 2, "è"));
        assert_eq!(Retype::between(Jot::Title, "a", "a"), None);
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let mut song = Song::default();
        for (of, text) in [
            (Jot::Title, "two\nlines".to_owned()),
            (Jot::Artist, "x".repeat(201)),
            (Jot::Notes, "bell\u{7}".to_owned()),
        ] {
            assert_eq!(write(&mut song, of, &text), Err(EditError::BadWords));
            assert!(of.allows(&of.fitted(&text)));
        }
        let split = Retype {
            of: Jot::Notes,
            at: 1,
            remove: 0,
            insert: "x".into(),
        };
        assert_eq!(song.apply(Command::Jot(split)), Err(EditError::BadWords));
        assert_eq!(song, Song::default());
    }
}
