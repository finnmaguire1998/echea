//! Saves, opens and recovers what is written about a song.

mod common;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{ClipId, Command, Jot, Retype, Song, TrackId};

fn write(song: &mut Song, of: Jot, text: &str) -> Command {
    let command = Command::Jot(Retype::between(of, song.jot(of), text).unwrap());
    song.apply(command.clone()).unwrap();
    command
}

fn song() -> Song {
    let mut song = Song::default();
    write(&mut song, Jot::Title, "Über den \"Wolken\"");
    write(&mut song, Jot::Artist, "Me");
    // It looks like parts of the file that mean other things.
    write(
        &mut song,
        Jot::Notes,
        "\"cut_by\": [\"note\": {\"tracks\": 1}\nat 1:23",
    );
    write(&mut song, Jot::Tasks, "✓ Bass\nDrums");
    write(&mut song, Jot::Track(TrackId::new(0)), "Too loud");
    write(&mut song, Jot::Clip(ClipId::new(0)), "Verse");
    song
}

#[test]
fn what_is_written_comes_back_from_the_file() {
    let song = song();
    let opened = open_text(&text_of(&song)).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
}

#[test]
fn a_song_with_nothing_written_says_nothing_of_it() {
    let text = text_of(&Song::default());
    assert!(!text.contains("jot"), "{text}");
}

#[test]
fn what_is_written_comes_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        write(&mut song, Jot::Notes, "Newer"),
        write(&mut song, Jot::Track(TrackId::new(0)), ""),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn damaged_writing_is_left_out_and_said() {
    let text = text_of(&song());
    let bad = text.replacen("\"written\": \"Me\"", "\"written\": 7", 1);
    assert_ne!(bad, text);
    let opened = open_text(&bad).unwrap();
    assert_eq!(
        opened.problems,
        ["Some of the song's notes could not be read, so they were left out."]
    );
    assert_eq!(opened.song.jot(Jot::Artist), "");
    assert_eq!(opened.song.jot(Jot::Tasks), "✓ Bass\nDrums");
}
