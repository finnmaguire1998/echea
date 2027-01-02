//! Saves and opens drum rows that have their own length.

mod common;

use common::{first_clip, open_text, text_of};
use fq_model::{Command, Song};

#[test]
fn the_lengths_of_rows_come_back_from_the_file() {
    let mut song = Song::default();
    let seven = 7 * fq_time::TICKS_PER_SIXTEENTH;
    song.apply(Command::SetRowLength(first_clip(), 42, Some(seven)))
        .unwrap();
    song.apply(Command::SetKeepGoing(first_clip(), Some(0)))
        .unwrap();
    let opened = open_text(&text_of(&song)).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
}
