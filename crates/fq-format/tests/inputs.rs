//! What a sound track listens to, in a project folder.

mod common;

use common::{Folder, create, new_sound_track, open_text, text_of};
use fq_format::Project;
use fq_model::{Channels, Command, InputSettings, KnownInput, Listen, Song, TrackId};

fn track() -> TrackId {
    TrackId::new(1)
}

/// The name could be taken for something else in the file.
fn input(listen: Listen, channels: Channels) -> InputSettings {
    InputSettings {
        input: Some(KnownInput {
            id: "AppleUSBAudio:\"clips\": {1}".into(),
            name: "Mic {\"lanes\": [".into(),
        }),
        channels,
        armed: true,
        listen,
        with_effects: true,
        replaces: true,
    }
}

fn song(input: InputSettings) -> Song {
    let mut song = Song::default();
    let new = new_sound_track(&song);
    for command in [
        Command::AddTrack(track(), 1, Box::new(new)),
        Command::SetInput(track(), Box::new(input)),
    ] {
        song.apply(command).unwrap();
    }
    song
}

#[test]
fn inputs_come_back_exactly() {
    for listen in [Listen::Auto, Listen::Always, Listen::Off] {
        for channels in [Channels::Mono(0), Channels::Mono(7), Channels::Stereo(2)] {
            let song = song(input(listen, channels));
            let opened = open_text(&text_of(&song)).unwrap();
            assert_eq!((opened.song, opened.problems.len()), (song, 0));
        }
    }
    // Armed before anyone has chosen an input.
    let armed = song(InputSettings {
        armed: true,
        ..InputSettings::default()
    });
    let opened = open_text(&text_of(&armed)).unwrap();
    assert_eq!((opened.song, opened.problems.len()), (armed, 0));
}

#[test]
fn an_input_is_written_in_a_form_that_people_can_read() {
    let mut plain = input(Listen::Off, Channels::Stereo(2));
    plain.input = Some(KnownInput {
        id: "BuiltInMicrophoneDevice".into(),
        name: "Microphone".into(),
    });
    let text = text_of(&song(plain));
    let expected = r#"      "input": {
        "input_id": "BuiltInMicrophoneDevice",
        "input_name": "Microphone",
        "first_channel": 2,
        "stereo": true,
        "armed": true,
        "listen": "off",
        "with_effects": true,
        "replaces": true
      },"#;
    assert!(text.contains(expected), "{text}");
    // A track without one looks as it did.
    assert!(!text_of(&song(InputSettings::default())).contains("\"input\""));
}

#[test]
fn an_input_comes_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let before = song(InputSettings::default());
    let mut project = create(&path, &before).unwrap();
    let new = input(Listen::Always, Channels::Mono(1));
    let edit = Command::SetInput(track(), Box::new(new.clone()));
    project.record(&[edit]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!((opened.song, opened.unsaved), (before, Some(song(new))));
}

#[test]
fn a_damaged_input_is_explained_and_loses_only_that() {
    let whole = song(input(Listen::Auto, Channels::Mono(0)));
    let without = song(InputSettings::default());
    let text = text_of(&whole);
    for (from, to) in [
        ("\"first_channel\": 0", "\"first_channel\": -1"),
        ("\"first_channel\": 0", "\"first_channel\": 99999"),
        ("\"listen\": \"auto\"", "\"listen\": \"loudly\""),
        ("\"stereo\": false", "\"stereo\": <"),
        ("\"input_name\": \"Mic ", "\"input_name\": \"\\n"),
    ] {
        let damaged = text.replacen(from, to, 1);
        assert_ne!(damaged, text, "{from}");
        let opened = open_text(&damaged).unwrap();
        assert_eq!(opened.song, without, "{to}");
        let about = opened.problems.iter().filter(|p| p.contains("input"));
        assert_eq!(about.count(), 1, "{to}: {:?}", opened.problems);
    }
    // Only a sound track has one, so a track that lost its kind is one.
    let damaged = text.replacen("\"type\": \"freequency.sound\"", "\"type\": 5", 1);
    assert_eq!(open_text(&damaged).unwrap().song, whole);
    let damaged = text.replacen("freequency.sound", "freequency.synth", 1);
    let opened = open_text(&damaged).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
}

#[test]
fn a_file_that_is_cut_short_keeps_the_input() {
    let whole = song(input(Listen::Off, Channels::Mono(3)));
    let text = text_of(&whole);
    let cut = text.rfind("\"lanes\"").unwrap();
    for end in [cut, text.len() - 4] {
        let opened = open_text(&text[..end]).unwrap();
        let left = opened.song.track(track()).unwrap();
        assert_eq!(left.input(), whole.track(track()).unwrap().input());
        assert!(left.is_sound());
    }
}
