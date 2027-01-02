//! Saves, opens and recovers the three dials of a whole drum kit.

mod common;

use std::{fs, path::Path};

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, History, Instrument, KitDials, Song, Track, TrackId};

const TURNED: KitDials = KitDials {
    pitch: -3.5,
    length: 0.5,
    punch: 0.25,
};

fn rack_song() -> (Song, TrackId) {
    let mut song = Song::default();
    let id = song.new_track_id();
    let rack = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::RACK);
    song.apply(Command::AddTrack(id, usize::MAX, Box::new(rack)))
        .unwrap();
    (song, id)
}

fn turned() -> (Song, TrackId) {
    let (mut song, track) = rack_song();
    song.apply(Command::SetKitDials(track, TURNED)).unwrap();
    (song, track)
}

fn open(path: &Path) -> Song {
    let opened = Project::open(path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    opened.unsaved.unwrap_or(opened.song)
}

#[test]
fn the_dials_come_back_from_the_file() {
    let (song, _) = turned();
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    create(&path, &song).unwrap().close().unwrap();
    assert_eq!(open(&path), song);
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let squeezed = text.split_whitespace().collect::<String>();
    let part = r#""kit":{"pitch":-3.5,"length":0.5,"punch":0.25}"#;
    assert!(squeezed.contains(part), "{text}");
}

#[test]
fn a_song_with_its_dials_in_the_middle_is_written_as_before() {
    let (song, _) = rack_song();
    let text = text_of(&song);
    assert!(!text.contains("\"kit\""), "{text}");
    assert!(text.contains("\"scenes\": []"), "{text}");
}

#[test]
fn the_dials_come_back_from_the_journal() {
    let (song, track) = rack_song();
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song).unwrap();
    let mut history = History::new(song);
    history.apply(Command::SetKitDials(track, TURNED)).unwrap();
    project.record(&history.take_changes()).unwrap();
    drop(project);
    assert_eq!(&open(&path), history.song());
}

#[test]
fn an_older_version_is_told_that_the_dials_were_left_out() {
    // Older versions say this of any song whose list of scenes is not empty, and they have
    // never heard of the field that holds the dials.
    let (song, _) = turned();
    let text = text_of(&song);
    let squeezed = text.split_whitespace().collect::<String>();
    assert!(squeezed.contains(r#""scenes":["kit-dials"]"#), "{text}");
    // This version knows it, so it says nothing.
    assert_eq!(open_text(&text).unwrap().problems, [""; 0]);
    let unknown = text.replacen("kit-dials", "something-newer", 1);
    let problems = open_text(&unknown).unwrap().problems;
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn damaged_dials_are_left_out_and_said() {
    let (song, track) = turned();
    let text = text_of(&song);
    for (good, bad) in [
        ("\"length\": 0.5", "\"length\": 40"),
        ("\"punch\": 0.25", "\"punch\": \"x\""),
    ] {
        let damaged = text.replacen(good, bad, 1);
        assert_ne!(damaged, text);
        let opened = open_text(&damaged).unwrap();
        assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
        let track = opened.song.track(track).unwrap();
        assert_eq!(track.kit(), KitDials::default());
        assert_eq!(track.kind(), Track::RACK);
    }
}

#[test]
fn dials_of_a_track_that_has_no_pads_any_more_are_not_saved() {
    let (mut song, track) = turned();
    let synth = Instrument {
        kind: Track::SYNTH.into(),
        sound: Default::default(),
        zone: None,
        recorded: None,
    };
    let device = song.new_device_id();
    song.apply(Command::SetInstrument(track, device, Box::new(synth)))
        .unwrap();
    let text = text_of(&song);
    assert!(!text.contains("\"kit\""), "{text}");
    assert!(text.contains("\"scenes\": []"), "{text}");
}

#[test]
fn a_song_with_locks_and_turned_dials_opens_without_a_word() {
    let (mut song, track) = turned();
    song.apply(Command::LockTrack(track, true)).unwrap();
    let text = text_of(&song);
    let squeezed = text.split_whitespace().collect::<String>();
    assert!(
        squeezed.contains(r#""scenes":["locks","kit-dials"]"#),
        "{text}"
    );
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
}
