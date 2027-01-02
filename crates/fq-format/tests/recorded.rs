//! Instruments made of many recordings, in a project folder.

mod common;

use std::{fs, sync::Arc};

use common::{Folder, create, create_from, open_text, saved, text_of};
use fq_format::{Media, Project};
use fq_model::{Command, Instrument, Recorded, Recording, Song, Sound, SoundFile, Track, TrackId};
use serde_json::Value;

fn recording(file: &str, key: u8) -> Recording {
    Recording {
        sound: SoundFile {
            file: file.into(),
            name: format!("Grand {key}.ogg"),
            sample_rate: 44_100,
            frames: 5_000,
        },
        key,
        keys: (21, 108),
        soft: key % 2 == 0,
        cents: -3.25,
        gain_db: 1.5,
        repeat: (key > 60).then_some((1_000, 4_000)),
        plays_on: key < 60,
    }
}

fn piano(files: impl IntoIterator<Item = String>) -> Recorded {
    let recordings = files.into_iter().zip(59..);
    Recorded {
        name: "Concert grand".into(),
        recordings: recordings
            .map(|(file, key)| recording(&file, key))
            .collect(),
    }
}

fn set(song: &Song, recorded: Recorded) -> Command {
    let instrument = Instrument {
        kind: Track::RECORDED.into(),
        sound: Sound::default(),
        zone: None,
        recorded: Some(Arc::new(recorded)),
    };
    Command::SetInstrument(TrackId::new(0), song.new_device_id(), Box::new(instrument))
}

fn with(recorded: Recorded) -> Song {
    let mut song = Song::default();
    song.apply(set(&song, recorded)).unwrap();
    song
}

fn names(count: u64) -> Vec<String> {
    (0..count)
        .map(|number| format!("{number:016x}.ogg"))
        .collect()
}

/// How many recordings its first track has, and what the instrument is called.
fn found(song: &Song) -> Option<(usize, String)> {
    let recorded = song.tracks().next()?.1.recorded()?;
    Some((recorded.recordings.len(), recorded.name.clone()))
}

fn add(media: &Media, number: u8) -> String {
    media.add_recording(&[number; 1_000], "ogg").unwrap()
}

#[test]
fn a_song_takes_its_recordings_along() {
    let folder = Folder::new();
    let project = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let files: Vec<_> = (0..3).map(|i| add(&project.media(), i)).collect();
    let song = with(piano(files.clone()));

    let path = folder.join("Two.echea");
    drop(create_from(&path, &song, Some(&project)).unwrap());
    drop(project);
    // As on another computer.
    fs::remove_dir_all(folder.join("One.echea")).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!((&opened.song, opened.problems.len()), (&song, 0));
    for (i, file) in files.iter().enumerate() {
        assert_eq!(opened.media.read(file).unwrap(), [i as u8; 1_000]);
    }
}

#[test]
fn recordings_survive_when_the_open_project_is_moved_or_deleted() {
    for (deleted, reopened) in [(true, true), (true, false), (false, true), (false, false)] {
        let folder = Folder::new();
        let path = folder.join("One.echea");
        let mut project = create(&path, &Song::default()).unwrap();
        let files: Vec<_> = (0..3).map(|i| add(&project.media(), i)).collect();
        let song = with(piano(files.clone()));
        project.save(&song).unwrap();
        if reopened {
            drop(project);
            project = Project::open(&path).unwrap().project.unwrap();
        }
        // Undo may have left out some of them for a while.
        project.follow_sounds(&song).unwrap();
        if deleted {
            fs::remove_dir_all(&path).unwrap();
        } else {
            fs::rename(&path, folder.join("Moved.echea")).unwrap();
        }
        let copy = create_from(&folder.join("Two.echea"), &song, Some(&project)).unwrap();
        for (i, file) in files.iter().enumerate() {
            assert_eq!(copy.media().read(file).unwrap(), [i as u8; 1_000]);
        }
    }
}

#[test]
fn a_deleted_recording_is_written_back_with_the_next_save() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &Song::default()).unwrap();
    let files: Vec<_> = (0..3).map(|i| add(&project.media(), i)).collect();
    let song = with(piano(files.clone()));
    project.save(&song).unwrap();
    fs::remove_dir_all(path.join("media")).unwrap();
    project.save(&song).unwrap();
    assert!(files.iter().all(|file| project.media().has(file)));
}

/// macOS lets an app have 256 files open.
#[test]
fn recordings_do_not_stay_open() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let project = create(&path, &Song::default()).unwrap();
    let files: Vec<_> = (0..200).map(|i| add(&project.media(), i)).collect();
    drop(project);
    let song = with(piano(files[..40].to_vec()));
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.save(&song).unwrap();
    let open = fs::read_dir("/dev/fd").unwrap();
    // Those of other tests in this process count too.
    assert!(open.count() < 40);
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.song, song);
    assert!(opened.media.has(&files[0]));
}

#[test]
fn a_recorded_instrument_comes_back_from_the_journal() {
    let folder = Folder::new();
    let path = saved(&folder, &Song::default());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut expected = Song::default();
    let edit = set(&expected, piano(names(4)));
    expected.apply(edit.clone()).unwrap();
    project.record(&[edit]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.as_ref(), Some(&expected));
}

#[test]
fn a_song_from_before_recordings_still_opens() {
    let song = common::song_with_sound("85944171f73967e8.wav");
    let text = text_of(&song);
    assert!(!text.contains("record"), "most songs say nothing of them");
    let older = text.replacen("\"version\": 18", "\"version\": 15", 1);
    assert_ne!(older, text);
    let opened = open_text(&older).unwrap();
    assert_eq!((opened.song, opened.problems.len()), (song, 0));
}

#[test]
fn a_damaged_recording_is_left_out_and_the_rest_stays() {
    let text = text_of(&with(piano(names(3))));
    for (from, to) in [
        ("\"recorded_key\": 60", "\"recorded_key\": 200"),
        ("\"recorded_key\": 60", "\"recorded_key\": \"C\""),
        ("0000000000000001.ogg", "../../secret.ogg"),
        // No longer JSON.
        ("\"recorded_key\": 60", "\"recorded_key\": "),
    ] {
        let damaged = text.replacen(from, to, 1);
        assert_ne!(damaged, text);
        let opened = open_text(&damaged).unwrap();
        assert_eq!(found(&opened.song), Some((2, "Concert grand".into())));
        let why = "Some of the recordings of “Track 1” could not be read, so they were left out.";
        assert!(opened.problems.iter().any(|problem| problem == why));
        assert_eq!(
            opened.song.tracks().next().unwrap().1.kind(),
            Track::RECORDED
        );
    }
}

#[test]
fn a_file_cut_short_keeps_the_recordings_before_the_cut() {
    let text = text_of(&with(piano(names(3))));
    for (count, name) in (0..3).zip(names(3)) {
        let cut = text.find(&name).unwrap();
        let opened = open_text(&text[..cut]).unwrap();
        let expected = (count > 0).then(|| (count, "Concert grand".into()));
        assert_eq!(found(&opened.song), expected);
    }
}

#[test]
fn recordings_that_there_is_no_room_for_are_left_out() {
    let text = text_of(&with(piano_of(names(3))));
    let large = text.replace("\"frames\": 5000", "\"frames\": 43000000");
    assert_ne!(large, text);
    let opened = open_text(&large).unwrap();
    assert_eq!(found(&opened.song), None);
    assert_eq!(opened.song.tracks().count(), 1);
    let why = "The recordings of “Track 1” were left out, because the song has too much sound.";
    assert_eq!(opened.problems, [why]);
}

/// This version gives pads none.
#[test]
fn a_pad_with_recordings_loses_only_those() {
    let mut song = Song::default();
    let rack = common::new_track(&song).with_kind(Track::RACK);
    let track = song.new_track_id();
    song.apply(Command::AddTrack(track, 1, Box::new(rack)))
        .unwrap();
    let info = fq_model::PadInfo {
        note: 36,
        name: "Kick".into(),
        color: 0,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: Default::default(),
    };
    let pad = fq_model::Pad::new(info, song.new_device_id());
    song.apply(Command::AddPad(track, song.new_pad_id(), Box::new(pad)))
        .unwrap();
    let mut value: Value = serde_json::from_str(&text_of(&song)).unwrap();
    let other: Value = serde_json::from_str(&text_of(&with(piano(names(1))))).unwrap();
    value["tracks"][1]["pads"][0]["instrument"]["recordings"] =
        other["tracks"][0]["instrument"]["recordings"].clone();
    let changed = value.to_string();
    let opened = open_text(&changed).unwrap();
    assert_eq!(opened.song, song);
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
}

#[test]
fn only_so_many_recordings_are_read() {
    let files = names(Recorded::MOST as u64);
    let song = with(piano_of(files));
    let text = text_of(&song);
    let mut value: Value = serde_json::from_str(&text).unwrap();
    let list = &mut value["tracks"][0]["instrument"]["recordings"];
    let more = list[0].clone();
    list.as_array_mut().unwrap().push(more);
    let opened = open_text(&value.to_string()).unwrap();
    assert_eq!(opened.song, song);
    assert_eq!(opened.problems.len(), 1);
}

/// As [`piano`], with any number of recordings.
fn piano_of(files: Vec<String>) -> Recorded {
    Recorded {
        name: "Many".into(),
        recordings: files.iter().map(|file| recording(file, 60)).collect(),
    }
}
