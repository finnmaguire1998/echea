//! Sound tracks and their clips, in a project folder.

mod common;

use std::fs;

use common::{Folder, create, create_from, new_sound_track, open_text, sound, text_of};
use fq_format::{OpenError, Project};
use fq_model::{
    Clip, ClipId, ClipTimes, Command, Song, SoundClip, SoundFile, SoundTimes, Track, TrackId,
};
use fq_time::bar_start;

const FILE: &str = "85944171f73967e8.wav";

fn add_clip(song: &mut Song, track: TrackId, clip: SoundClip) -> ClipId {
    let id = song.new_clip_id();
    song.apply(Command::AddSoundClip(track, id, Box::new(clip)))
        .unwrap();
    id
}

/// Part of a file, in this bar.
fn clip(file: &str, bar: i64) -> SoundClip {
    SoundClip {
        sound: sound(file, 88_200),
        times: SoundTimes {
            start: bar_start(bar),
            from: 100,
            length: 44_100,
            level: 0,
        },
    }
}

/// A song with a sound track below its first one, and two clips on it.
fn song() -> (Song, TrackId) {
    let mut song = Song::default();
    let track = song.new_track_id();
    let add = Command::AddTrack(track, 1, Box::new(new_sound_track(&song)));
    song.apply(add).unwrap();
    add_clip(&mut song, track, clip(FILE, 0));
    add_clip(&mut song, track, clip("0000000000000001.flac", 4));
    (song, track)
}

/// What is left of a song after its file was changed like this, and what the user reads.
fn repaired(from: &str, to: &str) -> (Song, Vec<String>) {
    let text = text_of(&song().0);
    let damaged = text.replacen(from, to, 1);
    assert_ne!(text, damaged, "{from}");
    let opened = open_text(&damaged).unwrap();
    (opened.song, opened.problems)
}

fn count(song: &Song) -> usize {
    song.tracks().map(|(_, t)| t.sound_clips().count()).sum()
}

#[test]
fn sound_tracks_come_back_exactly_and_take_their_files_along() {
    let folder = Folder::new();
    let project = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let file = project.media().add(&[7; 1_000], "wav").unwrap();
    let (mut song, track) = song();
    add_clip(&mut song, track, clip(&file, 8));
    let path = folder.join("Two.echea");
    drop(create_from(&path, &song, Some(&project)).unwrap());
    drop(project);
    // As on another computer.
    fs::remove_dir_all(folder.join("One.echea")).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!((&opened.song, opened.problems.len()), (&song, 0));
    assert_eq!(opened.media.read(&file).unwrap(), [7; 1_000]);
}

#[test]
fn clips_are_written_in_a_form_that_people_can_read() {
    let text = text_of(&song().0);
    let expected = r#"          "sounds": [
            {
              "id": 1,
              "start": 0,
              "sound_file": "85944171f73967e8.wav",
              "name": "Kick 04.wav",
              "sample_rate": 44100,
              "frames": 88200,
              "first_sample": 100,
              "samples": 44100
            },"#;
    assert!(text.contains(expected), "{text}");
    // A song without them looks as it did.
    assert!(!text_of(&Song::default()).contains("\"sounds\""));
}

#[test]
fn edits_come_back_from_the_journal() {
    let folder = Folder::new();
    let (before, track) = song();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &before).unwrap();
    let mut song = before.clone();
    let id = song.new_clip_id();
    let times = SoundTimes {
        start: 5,
        from: 64,
        length: 128,
        level: 0,
    };
    let edits = [
        Command::AddSoundClip(track, id, Box::new(clip(FILE, 2))),
        Command::ChangeSoundClip(id, track, times),
        Command::RemoveClip(ClipId::new(1)),
    ];
    for edit in &edits {
        song.apply(edit.clone()).unwrap();
    }
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!((opened.song, opened.unsaved), (before, Some(song)));
}

#[test]
fn a_song_from_before_sound_tracks_still_opens() {
    let text = text_of(&Song::default());
    let older = text.replacen("\"version\": 21", "\"version\": 17", 1);
    assert_ne!(text, older);
    let opened = open_text(&older).unwrap();
    assert_eq!((opened.song, opened.problems.len()), (Song::default(), 0));
}

#[test]
fn a_damaged_clip_is_left_out_with_a_message() {
    for (from, to) in [
        (
            "\"start\": 0,\n              \"sound_file\"",
            "\"start\": -1,\n\"sound_file\"",
        ),
        (
            "\"first_sample\": 100",
            "\"first_sample\": 18446744073709551615",
        ),
        ("\"first_sample\": 100", "\"first_sample\": -1"),
        ("\"samples\": 44100", "\"samples\": 18446744073709551615"),
        ("\"samples\": 44100", "\"samples\": 0"),
        ("\"frames\": 88200", "\"frames\": 999999999999"),
        ("\"sample_rate\": 44100", "\"sample_rate\": 0"),
        ("\"sample_rate\": 44100", "\"sample_rate\": \"fast\""),
        (FILE, "../../../secret.wav"),
        ("Kick 04.wav", ""),
        ("\"samples\": 44100", "\"length\": 44100"),
    ] {
        let (left, problems) = repaired(from, to);
        assert_eq!(count(&left), 1, "{to}");
        let [problem] = &problems[..] else {
            panic!("{to}: {problems:?}");
        };
        assert!(problem.contains("“Track 2”"), "{problem}");
        assert!(problem.contains("left out"), "{problem}");
    }
    // Two cannot start together.
    let second = format!("\"start\": {}", bar_start(4));
    let (left, problems) = repaired(&second, "\"start\": 0");
    assert_eq!((count(&left), problems.len()), (1, 1));
}

#[test]
fn a_clip_with_a_damaged_number_gets_a_new_one() {
    let sound = "\n              \"start\": 0,\n              \"sound_file\"";
    for id in ["0", "-1", "null", "18446744073709551615"] {
        let from = format!("\"id\": 1,{sound}");
        let (left, problems) = repaired(&from, &format!("\"id\": {id},{sound}"));
        assert_eq!((count(&left), problems.len()), (2, 1), "{id}");
        assert!(problems[0].contains("new one"), "{problems:?}");
    }
}

#[test]
fn a_sound_track_that_lost_its_kind_is_still_one() {
    let (song, _) = song();
    for to in ["\"type\": \"\"", "\"type\": 5", "\"nothing\": 0"] {
        let (left, problems) = repaired("\"type\": \"freequency.sound\"", to);
        assert_eq!((&left, problems.len()), (&song, 1), "{to}");
    }
}

#[test]
fn a_track_never_gets_both_notes_and_sound() {
    // The clips of sound are left out, because their track has an instrument.
    let (left, problems) = repaired("freequency.sound", "freequency.synth");
    assert_eq!((count(&left), problems.len()), (0, 2));
    assert!(problems[0].contains("notes or sound"), "{problems:?}");

    // The notes are, and so is the instrument's sound.
    let mut notes = Song::default();
    let times = ClipTimes::new(bar_start(4), bar_start(1));
    let add = Command::AddClip(
        TrackId::new(0),
        notes.new_clip_id(),
        Box::new(Clip::new(times)),
    );
    notes.apply(add).unwrap();
    notes.apply(common::set_sound(FILE)).unwrap();
    let text = text_of(&notes).replacen("freequency.synth", Track::SOUND, 1);
    let opened = open_text(&text).unwrap();
    let (_, track) = opened.song.tracks().next().unwrap();
    assert!(track.is_sound() && track.zone().is_none());
    assert_eq!(track.clips().count(), 0);
    assert_eq!(opened.problems.len(), 3, "{:?}", opened.problems);
}

#[test]
fn a_file_cut_short_gives_up_the_clips_that_are_whole() {
    let (song, _) = song();
    let text = text_of(&song);
    let second = text.rfind("\"sound_file\"").unwrap();
    for cut in [second, second + 40, text.rfind("\"samples\"").unwrap() + 20] {
        let left = open_text(&text[..cut]).unwrap().song;
        assert_eq!(count(&left), 1);
        let clips = |song: &Song| {
            let (_, track) = song.tracks().nth(1).unwrap();
            assert!(track.is_sound());
            track.sound_clips().next().map(|(id, c)| (id, c.clone()))
        };
        assert_eq!(clips(&left), clips(&song));
    }
}

#[test]
fn a_file_with_far_too_much_sound_opens_with_some_of_it() {
    let (mut song, track) = song();
    for number in 2..4 {
        let sound = SoundFile {
            file: format!("{number:016x}.wav"),
            name: "Long".into(),
            sample_rate: 48_000,
            frames: Song::LONGEST_SOUND,
        };
        let times = SoundTimes::whole(bar_start(8 + number), &sound);
        add_clip(&mut song, track, SoundClip { sound, times });
    }
    let text = text_of(&song);
    let long = format!("\"frames\": {}", Song::LONGEST_SOUND);
    // The first two become long, so the last has no room.
    let damaged = text.replace("\"frames\": 88200", &long);
    let opened = open_text(&damaged).unwrap();
    assert_eq!((count(&opened.song), opened.problems.len()), (3, 1));
    assert!(opened.problems[0].contains("no room for more sound"));
}

#[test]
fn a_song_made_by_a_newer_version_is_refused() {
    let text = text_of(&song().0).replacen("\"version\": 21", "\"version\": 22", 1);
    assert!(matches!(open_text(&text), Err(OpenError::Newer)));
}
