//! Saves, opens and recovers how early or late each track is.

mod common;

use std::fs;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Song, TrackId, TrackInfo};

fn change(song: &Song, late: i16) -> Command {
    let (id, track) = song.tracks().next().unwrap();
    let info = track.info().clone();
    Command::ChangeTrack(id, TrackInfo { late, ..info })
}

fn song(late: i16) -> Song {
    let mut song = Song::default();
    song.apply(change(&song, late)).unwrap();
    song
}

fn late(song: &Song) -> i16 {
    song.track(TrackId::new(0)).unwrap().info().late
}

#[test]
fn it_comes_back_from_the_file_exactly() {
    for late in [-1_000, -1, 0, 1, 123, 1_000] {
        let song = song(late);
        let text = text_of(&song);
        assert_eq!(text.contains("late_tenths_of_ms"), late != 0);
        let opened = open_text(&text).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!(opened.song, song);
    }
}

#[test]
fn it_is_recovered_after_a_crash() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song(0)).unwrap();
    project.record(&[change(&song(0), -123)]).unwrap();
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    assert!(journal.contains("\"late_tenths_of_ms\":-123"), "{journal}");
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(late(&opened.song), 0);
    assert_eq!(late(&opened.unsaved.unwrap()), -123);
}

#[test]
fn an_older_file_is_on_time_and_nothing_is_said() {
    let text = text_of(&song(0)).replacen("\"version\": 21", "\"version\": 20", 1);
    assert!(text.contains("\"version\": 20"));
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(late(&opened.song), 0);
}

#[test]
fn a_damaged_one_is_on_time_and_says_so() {
    let text = text_of(&song(123));
    for bad in ["1001", "-1001", "99999999", "1.5", "null", "\"1\""] {
        let text = text.replacen("_of_ms\": 123", &format!("_of_ms\": {bad}"), 1);
        let opened = open_text(&text).unwrap();
        assert_eq!(late(&opened.song), 0, "{bad}");
        assert_eq!(
            opened.problems,
            ["“Track 1” is missing its early or late setting, so it has the usual one."]
        );
    }
}
