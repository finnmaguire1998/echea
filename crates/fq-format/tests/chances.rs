//! Saves, opens and recovers the chance that a note has of playing.

mod common;

use std::fs;

use common::{Folder, create, first_clip, open_text, text_of};
use fq_format::{OpenError, Project};
use fq_model::{Command, Note, NoteId, NoteMoveKind, NoteMoves, Song};

const SEED: u32 = 4_000_000_001;

/// One note for each of these chances.
fn song(chances: &[u8]) -> Song {
    let mut song = Song::default();
    song.apply(Command::SetChanceSeed(SEED)).unwrap();
    for (i, chance) in chances.iter().enumerate() {
        let note = Note {
            pitch: 60 + i as u8,
            start: 0,
            length: 9_000,
            velocity: 100,
        };
        let id = NoteId::new(i as u64);
        song.apply(Command::AddNote(first_clip(), id, note))
            .unwrap();
        song.apply(Command::SetChance(id, *chance)).unwrap();
    }
    song
}

fn short(text: &str) -> String {
    text.split_whitespace().collect()
}

#[test]
fn every_chance_comes_back_from_the_file() {
    let every: Vec<_> = (0..=100).step_by(5).collect();
    let mut song = song(&every);
    // Beside everything else that a note can keep.
    song.apply(Command::SwitchNote(NoteId::new(3), false))
        .unwrap();
    let bend = Command::SetNoteMoves(NoteId::new(4), NoteMoveKind::Pitch, vec![(0, 5)]);
    song.apply(bend).unwrap();
    let opened = open_text(&text_of(&song)).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    assert_eq!(opened.song.chance_seed(), SEED);
}

/// An older app can open every song that does not need this.
#[test]
fn only_a_song_with_a_chance_needs_a_newer_app() {
    let without = text_of(&song(&[100, 100]));
    assert!(short(&without).contains(r#""version":20,"#), "{without}");
    assert!(!without.contains("\"chance\""), "{without}");
    assert_eq!(open_text(&without).unwrap().song, song(&[100, 100]));
    assert!(!text_of(&Song::default()).contains("chance"));

    let with = text_of(&song(&[100, 99]));
    assert!(short(&with).contains(r#""version":21,"#), "{with}");
    assert_eq!(with.matches("\"chance\": 99").count(), 1, "{with}");
    assert_eq!(with.matches("\"chance\"").count(), 1, "{with}");
    let seed = with.find(&format!("\"chance_seed\": {SEED}")).unwrap();
    assert!(seed < with.find("\"tracks\"").unwrap(), "{with}");

    // And once the last chance is gone, it is as before.
    let mut back = song(&[100, 99]);
    back.apply(Command::SetChance(NoteId::new(1), 100)).unwrap();
    let text = text_of(&back);
    assert!(short(&text).contains(r#""version":20,"#));
    // Undo can bring the chance back after that, and then the same notes must play.
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song.chance_seed(), SEED);
    // A later version is still refused.
    let newer = with.replacen("\"version\": 21", "\"version\": 22", 1);
    assert!(matches!(open_text(&newer), Err(OpenError::Newer)));
}

#[test]
fn an_older_song_opens_with_every_note_at_100_percent() {
    let text = text_of(&song(&[100, 100]));
    for version in 17..=20 {
        let older = text.replacen("\"version\": 20", &format!("\"version\": {version}"), 1);
        let opened = open_text(&older).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert!(!opened.song.has_chances());
    }
}

#[test]
fn the_journal_keeps_every_edit_of_a_chance() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song(&[100, 50]);
    let mut project = create(&path, &song).unwrap();
    let new = Note {
        pitch: 80,
        ..song.note(NoteId::new(0)).unwrap()
    };
    let moves = Box::new(NoteMoves::default().with_chance(30));
    let edits = [
        Command::SetChanceSeed(7),
        Command::SetChance(NoteId::new(0), 0),
        Command::SetChance(NoteId::new(1), 100),
        Command::AddMovingNote(first_clip(), NoteId::new(9), new, moves),
    ];
    project.record(&edits).unwrap();
    // As in a crash, nothing is saved after this.
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let entry = journal.lines().nth(1).unwrap();
    let start = r#"{"edits":[{"chance_seed":7},{"set_chance":{"note":0,"chance":0}},"#;
    assert!(entry.starts_with(start), "{entry}");
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song, "as it was saved");
    for edit in edits {
        song.apply(edit).unwrap();
    }
    let unsaved = opened.unsaved.unwrap();
    assert_eq!(unsaved, song);
    assert_eq!(unsaved.chance_seed(), 7);
}

#[test]
fn a_damaged_chance_means_always_and_keeps_everything_else() {
    let whole = song(&[40, 60]);
    let text = text_of(&whole);
    let mut expected = whole.clone();
    expected
        .apply(Command::SetChance(NoteId::new(0), 100))
        .unwrap();
    for damage in ["101", "-1", "4.5", "1e99", "null", "\"40\"", "[40]"] {
        let damaged = text.replacen("\"chance\": 40", &format!("\"chance\": {damage}"), 1);
        assert_ne!(damaged, text);
        let opened = open_text(&damaged).unwrap();
        assert_eq!(
            opened.problems,
            ["Note 1 of “Track 1” now always plays, because its chance could not be read."],
            "{damage}"
        );
        // The file itself must not be saved over.
        assert!(opened.project.is_none(), "{damage}");
        assert_eq!(opened.song, expected, "{damage}");
    }
}

#[test]
fn a_lost_seed_is_said_and_a_damaged_file_keeps_it() {
    let text = text_of(&song(&[40]));
    for damage in ["-1", "4294967296", "0.5", "null", "\"7\""] {
        let damaged = text.replacen(&SEED.to_string(), damage, 1);
        let opened = open_text(&damaged).unwrap();
        assert_eq!(opened.problems, [LOST], "{damage}");
        assert_eq!(opened.song.chance_seed(), 0);
        assert_eq!(opened.song.chance(NoteId::new(0)), 40);
    }
    // Damage elsewhere leaves both.
    let broken = text.trim_end().strip_suffix('}').unwrap();
    let opened = open_text(broken).unwrap();
    assert!(!opened.problems.iter().any(|problem| problem == LOST));
    assert_eq!(opened.song, song(&[40]));
}

const LOST: &str = "The number that decides which notes play by chance could not be read, so \
                    other notes may play now.";
