//! Saves, opens and recovers the words of a song.

mod common;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Song, Swing, WordLine, words::Splice};
use fq_time::{bar_start, grid::GridSize};

fn splice(at: usize, remove: usize, insert: Vec<WordLine>) -> Command {
    Command::SpliceWords(Splice { at, remove, insert })
}

fn lines() -> Vec<WordLine> {
    vec![
        WordLine::new("Über den \"Wolken\"", Some(bar_start(4))),
        WordLine::new("", None),
        // It looks like parts of the file that mean other things.
        WordLine::new("\"cut_by\": [\"note\": {\"tracks\": 1}", Some(0)),
    ]
}

fn song() -> Song {
    let mut song = Song::default();
    song.apply(splice(0, 0, lines())).unwrap();
    song
}

#[test]
fn the_words_come_back_from_the_file() {
    let song = song();
    let opened = open_text(&text_of(&song)).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    let many = vec![WordLine::new("é".repeat(WordLine::LONGEST), Some(0)); WordLine::MOST];
    let mut song = Song::default();
    song.apply(splice(0, 0, many)).unwrap();
    assert_eq!(open_text(&text_of(&song)).unwrap().song, song);
}

#[test]
fn a_song_without_words_says_nothing_of_them() {
    let text = text_of(&Song::default());
    assert!(!text.contains("\"words\""), "{text}");
    let older = text.replacen("\"version\": 20", "\"version\": 19", 1);
    assert_ne!(older, text);
    let opened = open_text(&older).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song.words(), []);
}

#[test]
fn words_come_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        splice(1, 1, vec![WordLine::new("la", Some(bar_start(9)))]),
        splice(0, 1, Vec::new()),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn damaged_words_are_left_out_and_said() {
    let text = text_of(&song());
    let bad = text.replacen("\"line\": \"\"", "\"line\": 7", 1);
    assert_ne!(bad, text);
    let opened = open_text(&bad).unwrap();
    assert_eq!(
        opened.problems,
        ["Some of the words could not be read, so they were left out."]
    );
    assert_eq!(opened.song.words().len(), 2);
}

#[test]
fn a_file_cut_short_keeps_the_words_that_are_whole() {
    let text = text_of(&song());
    let cut = &text[..text.find("\"tracks\": [").unwrap()];
    let opened = open_text(cut).unwrap();
    assert_eq!(opened.song.words(), lines());
}

#[test]
fn a_song_saved_with_swing_before_there_were_words_keeps_its_swing() {
    let mut song = Song::default();
    song.apply(Command::SetSwing(Swing {
        grid: GridSize::Sixteenth,
        late: 3_226,
    }))
    .unwrap();
    // Version 19 added the swing, and version 20 the words.
    let older = text_of(&song).replacen("\"version\": 20", "\"version\": 19", 1);
    let opened = open_text(&older).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
}
