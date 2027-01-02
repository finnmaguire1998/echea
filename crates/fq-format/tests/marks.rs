//! Saves, opens and recovers the marks of a song.

mod common;

use std::fs;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Mark, Song, Sounding};

fn mark() -> Mark {
    Mark {
        at: 40_000,
        words: "Too loud".into(),
        done: true,
        sounding: vec![Sounding {
            track: "Synth".into(),
            notes: vec![60, 64],
        }],
    }
}

fn song() -> Song {
    let mut song = Song::default();
    let plain = Mark {
        at: 80_000,
        ..Mark::default()
    };
    song.apply(Command::SetMarks(vec![mark(), plain])).unwrap();
    song
}

#[test]
fn marks_come_back_from_the_file_and_an_older_version_is_told() {
    let song = song();
    let text = text_of(&song);
    let short: String = text.split_whitespace().collect();
    // The list that older versions look at, and complain about when it is not empty.
    assert!(short.contains(r#""scenes":["marks"]"#), "{text}");
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    // A song without marks is written as before.
    let plain = text_of(&Song::default());
    assert!(!plain.contains("marks"), "{plain}");
}

#[test]
fn a_mark_survives_a_crash() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &Song::default()).unwrap();
    project
        .record(&[Command::SetMarks(song().marks().to_vec())])
        .unwrap();
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    assert!(journal.contains("\"marks\""), "{journal}");
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved.unwrap().marks(), song().marks());
}

#[test]
fn a_damaged_mark_is_left_out_and_said_so() {
    let text = text_of(&song()).replacen("40000", "-1", 1);
    let opened = open_text(&text).unwrap();
    let lost = "Some of the marks could not be read, so they were left out.";
    assert_eq!(opened.problems, [lost]);
    assert_eq!(opened.song.marks().len(), 1);
}
