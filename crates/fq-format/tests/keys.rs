//! Saves, opens and recovers the key of a song and of its parts.

mod common;

use common::{Folder, create, first_clip, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Key, Note, NoteId, Scale, Song};

fn key(root: u8, scale: Scale) -> Option<Key> {
    Some(Key::new(root, scale))
}

fn song() -> Song {
    let mut song = Song::default();
    let note = Note {
        pitch: 61,
        start: 0,
        length: 9_000,
        velocity: 100,
    };
    for command in [
        Command::AddNote(first_clip(), NoteId::new(0), note),
        Command::SetKey(key(5, Scale::Major)),
        Command::SetPartKey(first_clip(), Some(key(2, Scale::HarmonicMinor))),
    ] {
        song.apply(command).unwrap();
    }
    song
}

#[test]
fn every_key_comes_back_from_the_file() {
    let mut song = song();
    for scale in Scale::ALL {
        for root in 0..12 {
            song.apply(Command::SetKey(key(root, scale))).unwrap();
            let own = Some(key(11 - root, scale));
            song.apply(Command::SetPartKey(first_clip(), own)).unwrap();
            let opened = open_text(&text_of(&song)).unwrap();
            assert_eq!(opened.problems, [""; 0]);
            assert_eq!(opened.song, song, "{root} {scale:?}");
        }
    }
    for own in [Some(None), None] {
        song.apply(Command::SetPartKey(first_clip(), own)).unwrap();
        assert_eq!(open_text(&text_of(&song)).unwrap().song, song, "{own:?}");
    }
}

#[test]
fn keys_come_back_from_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        Command::SetKey(None),
        Command::SetKey(key(9, Scale::Blues)),
        Command::SetPartKey(first_clip(), None),
        Command::SetPartKey(first_clip(), Some(None)),
        Command::SetPartKey(first_clip(), Some(key(1, Scale::MinorPentatonic))),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn a_file_without_keys_has_none() {
    let text = text_of(&Song::default());
    assert!(!text.contains("\"key"), "{text}");
    let older = text.replacen("\"version\": 16", "\"version\": 14", 1);
    assert_ne!(older, text);
    let opened = open_text(&older).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song.key(), None);
}

#[test]
fn a_damaged_key_is_left_out_and_said() {
    let song = song();
    let text = text_of(&song);
    let bad_song = text.replace("5 major", "5 majr");
    let opened = open_text(&bad_song).unwrap();
    assert_eq!(opened.song.key(), None);
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    let bad_part = text.replace("2 harmonic minor", "14 major");
    let opened = open_text(&bad_part).unwrap();
    assert_eq!(opened.song.clip(first_clip()).unwrap().own_key(), None);
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert_eq!(opened.song.notes().count(), 1);
}

#[test]
fn keys_survive_damage_elsewhere() {
    let song = song();
    // The file no longer reads as one thing.
    let whole = text_of(&song);
    let broken = whole.trim_end().strip_suffix('}').unwrap().to_owned();
    let cut = text_of(&song).replacen("\"pitch\"", "\"pitch", 1);
    for text in [broken, cut] {
        let opened = open_text(&text).unwrap();
        assert_eq!(opened.song.key(), song.key());
        let clip = opened.song.clip(first_clip()).unwrap();
        assert_eq!(clip.own_key(), Some(key(2, Scale::HarmonicMinor)));
    }
}
