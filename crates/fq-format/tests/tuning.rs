//! Saves, opens and recovers the tuning of a song.

mod common;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Song};

fn song(hertz: f32) -> Song {
    let mut song = Song::default();
    song.apply(Command::SetTuning(hertz)).unwrap();
    song
}

#[test]
fn every_tuning_comes_back_from_the_file() {
    for hertz in [415.0, 432.0, 440.0, 442.5, 466.0, 434.37] {
        let song = song(hertz);
        let opened = open_text(&text_of(&song)).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!(opened.song, song, "{hertz}");
    }
}

#[test]
fn only_a_tuning_away_from_440_is_written() {
    assert!(!text_of(&Song::default()).contains("\"tuning\""));
    assert!(text_of(&song(442.0)).contains("\"tuning\": 442.0"));
}

#[test]
fn a_tuning_that_cannot_be_read_goes_back_to_440_and_says_so() {
    let text = text_of(&song(442.0));
    for bad in ["1000.0", "\"high\""] {
        let opened = open_text(&text.replace("\"tuning\": 442.0", &format!("\"tuning\": {bad}")));
        let opened = opened.unwrap();
        assert_eq!(opened.song.tuning(), 440.0, "{bad}");
        let problem = "The tuning could not be read, so it is now A = 440 Hz.";
        assert_eq!(opened.problems, [problem]);
    }
}

#[test]
fn a_file_cut_short_keeps_its_tuning() {
    let text = text_of(&song(442.0));
    let cut = &text[..text.find("\"tracks\"").unwrap()];
    assert_eq!(open_text(cut).unwrap().song.tuning(), 442.0);
}

#[test]
fn a_change_of_tuning_is_recovered_after_a_crash() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song(442.0)).unwrap();
    // As in a crash, nothing is saved after this.
    project.record(&[Command::SetTuning(432.0)]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song.tuning(), 442.0);
    assert_eq!(opened.unsaved.unwrap().tuning(), 432.0);
}
