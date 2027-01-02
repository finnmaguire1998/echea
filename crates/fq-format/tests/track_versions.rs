//! Several versions of one track, in a project folder.

mod common;

use std::fs;

use common::{Folder, create, create_from, new_sound_track, open_text, sound, text_of};
use fq_format::Project;
use fq_model::{
    Clip, ClipId, ClipTimes, Command, Note, NoteId, Song, SoundClip, SoundTimes, TrackId, Version,
    VersionId,
};
use fq_time::bar_start;

fn track() -> TrackId {
    TrackId::new(0)
}

fn note(pitch: u8) -> Note {
    Note {
        pitch,
        start: 0,
        length: 20_160,
        velocity: 100,
    }
}

fn clip(bar: i64, id: u64, pitch: u8) -> Clip {
    Clip::new(ClipTimes::new(bar_start(bar), bar_start(1)))
        .with_notes([(NoteId::new(id), note(pitch))])
}

/// A track with three versions, of which the second plays, and a plain track below it.
fn song() -> Song {
    let mut song = Song::default();
    for command in [
        Command::RemoveClip(ClipId::new(0)),
        Command::AddClip(track(), ClipId::new(1), Box::new(clip(0, 1, 60))),
        Command::AddClip(track(), ClipId::new(2), Box::new(clip(2, 2, 61))),
        Command::AddVersion(
            track(),
            VersionId::new(1),
            Box::new(Version::new("Louder").with_clip(ClipId::new(3), clip(0, 3, 62))),
        ),
        Command::AddVersion(
            track(),
            VersionId::new(4),
            Box::new(Version::new("\"clips\": [{").with_clip(ClipId::new(4), clip(1, 4, 63))),
        ),
        Command::SwitchVersion(track(), VersionId::new(1)),
    ] {
        song.apply(command).unwrap();
    }
    let below = song.copy_track(track(), "Below".into()).unwrap();
    song.apply(below).unwrap();
    let below = song.tracks().nth(1).unwrap().0;
    for id in [0, 4] {
        let remove = Command::RemoveVersion(below, VersionId::new(id));
        song.apply(remove).unwrap();
    }
    song
}

/// The id and name of a version, whether it plays, and the pitches of its notes.
type Seen = (u64, String, bool, Vec<u8>);

/// Every version of each track.
fn versions(song: &Song) -> Vec<Vec<Seen>> {
    let pitches = |clips: Vec<&Clip>| {
        let notes = clips.into_iter().flat_map(|clip| clip.notes());
        notes.map(|(_, note)| note.pitch).collect()
    };
    let tracks = song.tracks().map(|(_, track)| {
        let all = track.versions().map(|(id, name)| {
            let other = track.other_versions().find(|(other, _)| *other == id);
            let clips = match other {
                Some((_, version)) => version.clips().map(|(_, clip)| clip).collect(),
                None => track.clips().map(|(_, clip)| clip).collect(),
            };
            let is_active = other.is_none();
            (id.number(), name.to_owned(), is_active, pitches(clips))
        });
        all.collect()
    });
    tracks.collect()
}

#[test]
fn every_version_comes_back_exactly() {
    let opened = open_text(&text_of(&song())).unwrap();
    assert_eq!(opened.problems, Vec::<String>::new());
    assert_eq!(opened.song, song());
}

#[test]
fn switching_away_and_back_leaves_the_file_as_it_was() {
    let mut song = song();
    // Each file has an ID of its own before this.
    let text_of = |song: &Song| text_of(song).split_once("\"tempo\"").unwrap().1.to_owned();
    let before = text_of(&song);
    let switch = Command::SwitchVersion(track(), VersionId::new(4));
    let back = song.apply(switch).unwrap();
    assert_ne!(text_of(&song), before);
    song.apply(back).unwrap();
    assert_eq!(text_of(&song), before);
}

#[test]
fn versions_are_written_in_a_form_that_people_can_read() {
    let text = text_of(&song());
    for expected in [
        "\"active_lane\": 1,",
        "\"id\": 0,\n          \"version_name\": \"Version 1\",\n          \"parked\": true,",
        "\"id\": 1,\n          \"version_name\": \"Louder\",\n          \"clips\": [",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    // A song without them looks as it did.
    assert!(!text_of(&Song::default()).contains("version_name"));
}

#[test]
fn edits_to_versions_come_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let before = song();
    let mut project = create(&path, &before).unwrap();
    let mut song = before.clone();
    let new = Version::new("New").with_clip(ClipId::new(50), clip(0, 50, 70));
    let edits = [
        Command::AddVersion(track(), VersionId::new(5), Box::new(new)),
        Command::RenameVersion(track(), VersionId::new(5), "Newer".into()),
        Command::SwitchVersion(track(), VersionId::new(5)),
        Command::RemoveVersion(track(), VersionId::new(1)),
    ];
    for edit in &edits {
        song.apply(edit.clone()).unwrap();
    }
    project.record(&edits).unwrap();
    let copy = song.copy_track(track(), "Copy".into()).unwrap();
    song.apply(copy.clone()).unwrap();
    project.record(&[copy]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, Vec::<String>::new());
    assert_eq!((opened.song, opened.unsaved), (before, Some(song)));
}

#[test]
fn a_damaged_version_is_explained_and_loses_only_that_part() {
    let text = text_of(&song());
    let whole = versions(&song());
    let damaged = |from: &str, to: &str| {
        let damaged = text.replacen(from, to, 1);
        assert_ne!(text, damaged, "{from}");
        let opened = open_text(&damaged).unwrap();
        assert!(!opened.problems.is_empty(), "{to}");
        versions(&opened.song)
    };
    // A name.
    let left = damaged("\"Louder\"", "5");
    assert_eq!(left[0][1].3, [62]);
    assert_eq!((left[0].len(), &left[1]), (3, &whole[1]));
    // Two with one number.
    let left = damaged(
        "\"id\": 4,\n          \"version",
        "\"id\": 1,\n          \"version",
    );
    assert_eq!((left[0].len(), &left[0][2].3), (3, &vec![63]));
    // Nobody knows which one played.
    let left = damaged("\"active_lane\": 1", "\"active_lane\": 7");
    assert_eq!(left[0].len(), 3);
    assert_eq!(left[0].iter().filter(|version| version.2).count(), 1);
    // The times of a clip that nobody sees.
    let left = damaged("\"offset\": 0", "\"offset\": -1");
    assert_eq!((left[0].len(), &left[0][0].3), (3, &vec![61, 60]));
}

#[test]
fn a_file_cut_short_keeps_every_note_in_its_own_version() {
    let text = text_of(&song());
    let whole = versions(&song());
    for cut in (text.find("\"tracks\"").unwrap()..text.len()).step_by(7) {
        let Ok(opened) = open_text(&text[..cut]) else {
            continue;
        };
        for (left, whole) in versions(&opened.song).iter().zip(&whole) {
            for version in left.iter().filter(|version| !version.3.is_empty()) {
                let same = whole.iter().find(|other| other.0 == version.0).unwrap();
                assert!(same.3.starts_with(&version.3), "{cut}: {left:?}");
                assert_eq!(same.1, version.1, "{cut}");
            }
        }
    }
    let last = versions(
        &open_text(text.trim_end().trim_end_matches('}'))
            .unwrap()
            .song,
    );
    assert_eq!(last, whole);
}

#[test]
fn a_track_with_far_too_many_versions_opens_with_some_of_them() {
    let text = text_of(&song());
    let lane = |id: u64| {
        format!("{{\"id\": {id}, \"version_name\": \"V\", \"parked\": true, \"clips\": []}},")
    };
    let many: String = (10..100).map(lane).collect();
    let damaged = text.replacen("\"lanes\": [", &format!("\"lanes\": [{many}"), 1);
    let opened = open_text(&damaged).unwrap();
    let left = versions(&opened.song);
    assert_eq!((left.len(), left[0].len()), (2, 32));
    assert!(opened.problems.iter().any(|p| p.contains("versions")));
}

/// A project never loses the sound of a version that nobody hears.
#[test]
fn the_files_of_every_version_go_along_when_a_song_is_copied() {
    let folder = Folder::new();
    let one = folder.join("One.echea");
    let mut project = create(&one, &Song::default()).unwrap();
    let files = [[7; 1_000], [8; 1_000]].map(|f| project.media().add(&f, "wav").unwrap());
    let mut song = Song::default();
    let track = song.new_track_id();
    song.apply(Command::AddTrack(
        track,
        1,
        Box::new(new_sound_track(&song)),
    ))
    .unwrap();
    let clip = |file: &String| {
        let sound = sound(file, 88_200);
        let times = SoundTimes::whole(0, &sound);
        SoundClip::new(sound, times)
    };
    let add = Command::AddSoundClip(track, song.new_clip_id(), Box::new(clip(&files[0])));
    song.apply(add).unwrap();
    let other = Version::new("Other").with_sound_clip(song.new_clip_id(), clip(&files[1]));
    song.apply(Command::AddVersion(
        track,
        VersionId::new(1),
        Box::new(other),
    ))
    .unwrap();
    project.follow_sounds(&song).unwrap();
    // Someone tidies up by hand, and saving puts both back.
    fs::remove_dir_all(one.join("media")).unwrap();
    project.save(&song).unwrap();
    let two = folder.join("Two.echea");
    drop(create_from(&two, &song, Some(&project)).unwrap());
    drop(project);
    fs::remove_dir_all(one).unwrap();
    let opened = Project::open(&two).unwrap();
    assert_eq!(opened.song, song);
    for (file, byte) in files.iter().zip([7, 8]) {
        assert_eq!(opened.media.read(file).unwrap(), [byte; 1_000]);
    }
}

/// Random songs, with versions among everything else.
#[test]
fn random_songs_come_back_exactly_at_every_step() {
    for seed in 1..60 {
        let mut random = common::Random(0x9E37_79B9 * seed);
        let mut history = fq_model::History::new(song());
        for step in 0..40 {
            random.edit(&mut history, 1);
            let changes = history.take_changes();
            let opened = open_text(&text_of(history.song())).unwrap();
            assert_eq!(opened.problems, Vec::<String>::new(), "{seed} {step}");
            assert!(opened.song == *history.song(), "{seed} {step}: {changes:?}");
        }
    }
}
