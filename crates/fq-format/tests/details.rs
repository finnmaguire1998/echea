//! A song's title, artist, album, year and cover, through saving and the journal.

mod common;

use std::{fs, time::SystemTime};

use common::Folder;
use fq_format::{Identity, Opened, Project};
use fq_model::{Command, Cover, Details, Song};

fn details(file: &str) -> Details {
    Details {
        title: "Évening, “late”".into(),
        artist: "Zoë".into(),
        album: "Début {1}".into(),
        year: "2027".into(),
        cover: Some(Cover {
            file: file.into(),
            cut: 0.25,
        }),
    }
}

fn with_details() -> Song {
    let mut song = Song::default();
    let set = Command::SetDetails(Box::new(details("0123456789abcdef.jpg")));
    song.apply(set).unwrap();
    song
}

/// Saves a song in a folder of its own, and returns the text of its file.
fn saved(folder: &Folder, song: &Song) -> String {
    let place = folder.join("Saved.echea");
    drop(Project::create(&place, song, &identity(), None).unwrap());
    fs::read_to_string(place.join("project.json")).unwrap()
}

/// Opens that song again, with this text in its file.
fn opened(folder: &Folder, text: &str) -> Opened {
    let place = folder.join("Saved.echea");
    fs::write(place.join("project.json"), text).unwrap();
    Project::open(&place).unwrap()
}

fn identity() -> Identity {
    Identity::new(SystemTime::now())
}

#[test]
fn details_are_saved_and_read_back() {
    let (folder, song) = (Folder::new(), with_details());
    let text = saved(&folder, &song);
    let found = opened(&folder, &text);
    assert_eq!(found.problems, Vec::<String>::new());
    assert_eq!(found.song, song);
    drop(found);
    // A file cut short still has them.
    let cut = &text[..text.find("\"tracks\"").unwrap()];
    assert_eq!(opened(&folder, cut).song.details(), song.details());
}

#[test]
fn a_song_without_details_says_nothing_about_them() {
    let text = saved(&Folder::new(), &Song::default());
    assert!(!text.contains("details"), "{text}");
}

#[test]
fn details_that_cannot_be_read_are_reported() {
    let folder = Folder::new();
    let bad = saved(&folder, &with_details()).replace("2027", "then");
    let found = opened(&folder, &bad);
    assert!(found.song.details().is_empty());
    assert_eq!(found.problems.len(), 1, "{:?}", found.problems);
}

#[test]
fn details_come_back_from_the_journal_with_their_cover() {
    let folder = Folder::new();
    let first = folder.join("First.echea");
    let mut song = Song::default();
    let project = Project::create(&first, &song, &identity(), None).unwrap();
    let file = project.media().add(b"a picture", "jpg").unwrap();
    drop(project);

    let mut opened = Project::open(&first).unwrap();
    let project = opened.project.as_mut().unwrap();
    let set = Command::SetDetails(Box::new(details(&file)));
    song.apply(set.clone()).unwrap();
    project.follow_sounds(&song).unwrap();
    project.record(&[set]).unwrap();
    drop(opened);

    let opened = Project::open(&first).unwrap();
    assert_eq!(opened.unsaved.as_ref(), Some(&song));

    // Saving the song somewhere else takes the picture along.
    let second = folder.join("Second.echea");
    let copy = Project::create(&second, &song, &identity(), Some(&opened.media)).unwrap();
    assert_eq!(copy.media().read(&file).unwrap(), b"a picture");
    assert!(fs::metadata(second.join("media").join(&file)).is_ok());
}
