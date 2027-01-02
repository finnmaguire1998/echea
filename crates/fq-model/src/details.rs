//! What a song is called and who made it, for the files that are exported from it.

/// The most characters in the title, the artist or the album.
pub const MOST_CHARACTERS: usize = 200;
/// A year has up to this many digits.
const YEAR_DIGITS: usize = 4;

/// What someone has said about a song. Everything can be left empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub cover: Option<Cover>,
}

/// A picture for the song, which is shown as a square.
#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    /// Its name in the song's `media/` folder.
    pub file: String,
    /// Where the square is cut from a picture that is not square: 0 is the left or the top,
    /// 1 the right or the bottom, and 0.5 the middle.
    pub cut: f32,
}

impl Details {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a song can have these. A text has no control characters, such as line breaks.
    pub fn is_allowed(&self) -> bool {
        let text_is_good = |text: &String| {
            text.chars().count() <= MOST_CHARACTERS && !text.chars().any(char::is_control)
        };
        let year = &self.year;
        let year_is_good = year.len() <= YEAR_DIGITS && year.bytes().all(|b| b.is_ascii_digit());
        let cover_is_good = self.cover.as_ref().is_none_or(|cover| {
            crate::SoundFile::is_good_file(&cover.file) && (0.0..=1.0).contains(&cover.cut)
        });
        [&self.title, &self.artist, &self.album]
            .into_iter()
            .all(text_is_good)
            && year_is_good
            && cover_is_good
    }
}

#[cfg(test)]
mod tests {
    use crate::{Command, Cover, Details, EditError, History, Song};

    fn details() -> Details {
        Details {
            title: "Évening – “one”".into(),
            artist: "Zoë".into(),
            album: "Début".into(),
            year: "2027".into(),
            cover: Some(Cover {
                file: "0123456789abcdef.jpg".into(),
                cut: 0.5,
            }),
        }
    }

    #[test]
    fn details_are_part_of_the_song_and_can_be_undone() {
        let mut history = History::new(Song::default());
        assert!(history.song().details().is_empty());
        history
            .apply_to(None, &[Command::SetDetails(Box::new(details()))])
            .unwrap();
        assert_eq!(history.song().details(), &details());
        assert_ne!(history.song(), &Song::default());
        assert!(history.undo());
        assert!(history.song().details().is_empty());
    }

    #[test]
    fn what_a_song_cannot_have_is_refused() {
        let mut song = Song::default();
        let long = "é".repeat(super::MOST_CHARACTERS + 1);
        let cover = |file: &str, cut| Details {
            cover: Some(Cover {
                file: file.into(),
                cut,
            }),
            ..details()
        };
        for bad in [
            Details {
                title: long,
                ..details()
            },
            Details {
                artist: "two\nlines".into(),
                ..details()
            },
            Details {
                album: "nul\0".into(),
                ..details()
            },
            Details {
                year: "20270".into(),
                ..details()
            },
            Details {
                year: "MMII".into(),
                ..details()
            },
            cover("../secret.jpg", 0.5),
            cover("0123456789abcdef.jpg", 1.5),
            cover("0123456789abcdef.jpg", f32::NAN),
        ] {
            let refused = song.apply(Command::SetDetails(Box::new(bad.clone())));
            assert_eq!(refused, Err(EditError::BadDetails), "{bad:?}");
        }
        assert_eq!(song, Song::default());
        let longest = Details {
            title: "é".repeat(super::MOST_CHARACTERS),
            ..Details::default()
        };
        song.apply(Command::SetDetails(Box::new(longest))).unwrap();
    }
}
