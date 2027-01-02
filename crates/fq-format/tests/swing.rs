//! Saves, opens and recovers the swing of a song.

mod common;

use std::fs;

use common::{Folder, create, first_clip, open_text, text_of};
use fq_format::Project;
use fq_model::{Command, Note, NoteId, Song, Swing};
use fq_time::grid::GridSize;

const MEDIUM: Swing = Swing {
    grid: GridSize::Sixteenth,
    late: 3_226,
};

fn song(swing: Swing) -> Song {
    let mut song = Song::default();
    let note = Note {
        pitch: 61,
        start: 0,
        length: 9_000,
        velocity: 100,
    };
    song.apply(Command::AddNote(first_clip(), NoteId::new(0), note))
        .unwrap();
    song.apply(Command::SetSwing(swing)).unwrap();
    song
}

#[test]
fn every_swing_comes_back_from_the_file() {
    for grid in [GridSize::Eighth, GridSize::Sixteenth] {
        for late in [0, 1, 3_226, grid.ticks() / 3, grid.ticks() / 2] {
            let song = song(Swing { grid, late });
            let opened = open_text(&text_of(&song)).unwrap();
            assert_eq!(opened.problems, [""; 0]);
            assert_eq!(opened.song, song, "{grid:?} {late}");
        }
    }
}

#[test]
fn it_is_written_as_ticks_before_the_tracks() {
    let song = song(MEDIUM);
    let text = text_of(&song);
    let short: String = text.split_whitespace().collect();
    let place = short.find(r#""swing":{"grid":20160,"late":3226},"#);
    assert!(
        place.unwrap() < short.find("\"tracks\":").unwrap(),
        "{text}"
    );

    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song).unwrap();
    let eighths = Swing {
        grid: GridSize::Eighth,
        late: 13_440,
    };
    let edits = [MEDIUM, eighths].map(Command::SetSwing);
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let expected =
        r#"{"edits":[{"swing":{"grid":20160,"late":3226}},{"swing":{"grid":40320,"late":13440}}]}"#;
    assert_eq!(journal.lines().nth(1), Some(expected));
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song.swing(), MEDIUM);
    assert_eq!(opened.unsaved.unwrap().swing(), eighths);
}

/// Puts this in place of the swing, without its name.
fn with_swing(text: &str, new: &str) -> String {
    let start = text.find("\"swing\": {").unwrap() + "\"swing\": ".len();
    let end = start + text[start..].find('}').unwrap() + 1;
    format!("{}{new}{}", &text[..start], &text[end..])
}

#[test]
fn an_older_file_is_straight_and_nothing_is_said() {
    let straight = song(Swing::STRAIGHT);
    let text = with_swing(&text_of(&straight), "0");
    let text = text.replacen("\"swing\": 0,", "", 1);
    assert!(!text.contains("swing"), "{text}");
    for version in 14..19 {
        let older = text.replacen("\"version\": 20", &format!("\"version\": {version}"), 1);
        assert_ne!(older, text);
        let opened = open_text(&older).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!(opened.song, straight);
    }
    // One of this version always has it.
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems, [LOST]);
    assert_eq!(opened.song, straight);
}

const LOST: &str = "The swing could not be read, so the song now plays straight.";

#[test]
fn a_damaged_swing_means_straight_and_keeps_everything_else() {
    let mut expected = song(MEDIUM);
    let text = text_of(&expected);
    expected.apply(Command::SetSwing(Swing::STRAIGHT)).unwrap();
    for (new, is_json) in [
        (r#"{"grid": 20161, "late": 3226}"#, true),
        (r#"{"grid": 80640, "late": 3226}"#, true),
        (r#"{"grid": 20160, "late": -1}"#, true),
        (r#"{"grid": 20160, "late": 10081}"#, true),
        (r#"{"grid": 20160, "late": 7.5}"#, true),
        (r#"{"grid": 20160, "late": 1e99}"#, true),
        (r#"{"grid": 20160}"#, true),
        (r#"{"late": 3226}"#, true),
        ("{}", true),
        ("[]", true),
        ("null", true),
        (r#"{"grid": 20160, "late": #}"#, false),
        (r#"{"grid" 20160, "late": 3226}"#, false),
        (r#"#"grid": 20160, "late": 3226}"#, false),
        // Without its last bracket, or without anything.
        (r#"{"grid": 20160, "late": 3226"#, false),
        ("", false),
    ] {
        let opened = open_text(&with_swing(&text, new)).unwrap();
        let context = format!("{new}: {:?}", opened.problems);
        assert!(opened.problems.iter().any(|p| p == LOST), "{context}");
        assert_eq!(opened.problems.len(), 2 - usize::from(is_json), "{context}");
        // The file itself must not be saved over.
        assert!(opened.project.is_none(), "{context}");
        assert_eq!(opened.song, expected, "{context}");
    }
}

#[test]
fn it_survives_damage_elsewhere() {
    let song = song(MEDIUM);
    let whole = text_of(&song);
    let broken = whole.trim_end().strip_suffix('}').unwrap().to_owned();
    let cut = whole[..whole.find("\"tracks\"").unwrap()].to_owned();
    for text in [broken, cut] {
        let opened = open_text(&text).unwrap();
        assert_eq!(opened.song.swing(), MEDIUM, "{:?}", opened.problems);
        assert!(!opened.problems.iter().any(|p| p == LOST));
    }
}

/// A song whose one track has a swing of its own.
fn own_swing(own: Option<Swing>) -> Song {
    let mut song = song(MEDIUM);
    let track = song.tracks().next().unwrap().0;
    song.apply(Command::SetTrackSwing(track, own)).unwrap();
    song
}

const EIGHTHS: Swing = Swing {
    grid: GridSize::Eighth,
    late: 13_440,
};

#[test]
fn a_swing_of_a_track_comes_back_from_the_file() {
    for own in [Swing::STRAIGHT, EIGHTHS] {
        let song = own_swing(Some(own));
        let text = text_of(&song);
        let opened = open_text(&text).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!(opened.song, song);
        // Older versions of the app read this as something that they do not know, and say
        // that some of the track was left out.
        let short: String = text.split_whitespace().collect();
        assert!(short.contains(r#""slots":["swing"]"#), "{text}");
    }
    let follows = text_of(&own_swing(None));
    let short: String = follows.split_whitespace().collect();
    assert!(short.contains(r#""slots":[]"#), "{follows}");
    assert_eq!(follows.matches("\"swing\"").count(), 1, "{follows}");
}

#[test]
fn a_swing_of_a_track_is_recovered() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &own_swing(None)).unwrap();
    let track = own_swing(None).tracks().next().unwrap().0;
    project
        .record(&[Command::SetTrackSwing(track, Some(EIGHTHS))])
        .unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved.unwrap(), own_swing(Some(EIGHTHS)));
}

#[test]
fn a_damaged_swing_of_a_track_follows_the_song() {
    let text = text_of(&own_swing(Some(EIGHTHS)));
    let damaged = text.replacen("13440", "99999", 1);
    let opened = open_text(&damaged).unwrap();
    assert_eq!(
        opened.problems,
        ["The swing of “Track 1” could not be read, so it now follows the song."]
    );
    assert_eq!(opened.song, own_swing(None));
}
