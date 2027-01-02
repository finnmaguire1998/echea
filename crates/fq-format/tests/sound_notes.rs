//! Saves, opens and recovers what was typed about a song's own sounds.

mod common;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Details, Song, SoundNote};

const KICK: &str = "85944171f73967e8.wav";

fn note(source: &str, licence: &str) -> SoundNote {
    SoundNote {
        source: source.into(),
        licence: licence.into(),
    }
}

fn song() -> Song {
    let mut song = Song::default();
    let typed = note("Recorded \"at home\"", "Mine");
    song.apply(Command::SetSoundNote(KICK.into(), typed))
        .unwrap();
    song
}

#[test]
fn a_note_comes_back_from_the_file() {
    let opened = open_text(&text_of(&song())).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song());
}

#[test]
fn without_notes_the_file_is_as_before() {
    let text = text_of(&Song::default());
    assert!(text.contains("\"scenes\": [],"), "{text}");
}

/// An older version only knows an empty list, and says so about any other, so the notes go
/// there.
#[test]
fn notes_are_where_an_older_version_says_that_it_left_something_out() {
    let text = text_of(&song());
    assert!(!text.contains("\"scenes\": [],"), "{text}");
}

/// An older version refuses a file with a newer number, and so could not say that it left
/// the notes out. Only what an older version cannot hold, the song's details, moves it on.
#[test]
fn only_song_details_give_the_file_a_number_that_older_versions_refuse() {
    let mut song = song();
    assert!(text_of(&song).contains("\"version\": 20,"));
    assert!(text_of(&Song::default()).contains("\"version\": 20,"));
    let details = Details {
        artist: "Someone".into(),
        ..Details::default()
    };
    song.apply(Command::SetDetails(Box::new(details))).unwrap();
    assert!(text_of(&song).contains("\"version\": 21,"));
    assert_eq!(open_text(&text_of(&song)).unwrap().song, song);
}

#[test]
fn a_note_that_cannot_be_read_is_left_out_and_said() {
    let text = text_of(&song()).replace(KICK, "../etc/passwd");
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.song, Song::default());
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
}

#[test]
fn a_note_is_found_in_a_file_that_is_cut_short() {
    let text = text_of(&song());
    let end = text.find("\"tracks\"").unwrap() + 400;
    let opened = open_text(&text[..end.min(text.len() - 3)]).unwrap();
    assert_eq!(opened.song.sound_note(KICK), song().sound_note(KICK));
}

#[test]
fn notes_come_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        Command::SetSoundNote(KICK.into(), SoundNote::default()),
        Command::SetSoundNote(KICK.into(), note("A friend", "")),
    ];
    for edit in &edits {
        song.apply(edit.clone()).unwrap();
    }
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved, Some(song));
}
