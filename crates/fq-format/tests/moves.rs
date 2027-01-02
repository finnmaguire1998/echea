//! Saves, opens and recovers what the pedal and the wheels did.

mod common;

use std::{fs, ops::Range};

use common::{Folder, create, first_clip, open_text, text_of};
use fq_format::Project;
use fq_model::{
    Clip, ClipId, ClipTimes, Command, DeviceId, MoveKind, Note, NoteId, NoteMoveKind, NoteMoves,
    Song, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

fn set(clip: ClipId, kind: MoveKind, range: Range<i64>, moves: &[(i64, i16)]) -> Command {
    Command::SetMoves(clip, kind, range, moves.to_vec())
}

fn note(pitch: u8, start: i64) -> Note {
    Note {
        pitch,
        start: start * STEP,
        length: STEP,
        velocity: 100,
    }
}

/// Two clips with two notes each. The first uses every control, and the second one of them.
fn song() -> Song {
    let mut song = Song::default();
    let all = 0..bar_start(2);
    let second = song.new_clip_id();
    let clip = Clip::new(ClipTimes::new(bar_start(2), bar_start(1)));
    for command in [
        Command::AddClip(TrackId::new(0), second, Box::new(clip)),
        set(
            first_clip(),
            MoveKind::Pedal,
            all.clone(),
            &[(0, 1), (7, 0)],
        ),
        set(
            first_clip(),
            MoveKind::Bend,
            all.clone(),
            &[(5, -8192), (6, 8191), (7, 0)],
        ),
        set(first_clip(), MoveKind::Wheel, 0..3 * STEP, &[(9, 127)]),
        set(
            first_clip(),
            MoveKind::Pressure,
            0..3 * STEP,
            &[(3, 127), (4, 0)],
        ),
        set(
            first_clip(),
            MoveKind::Swell,
            all.clone(),
            &[(2, 0), (6, 16_129)],
        ),
        set(second, MoveKind::Bend, all, &[(1, 4), (2, 0)]),
    ] {
        song.apply(command).unwrap();
    }
    for (clip, pitch) in [(first_clip(), 60), (second, 70)] {
        for i in 0..2 {
            let add = Command::AddNote(clip, song.new_note_id(), note(pitch + i, 0));
            song.apply(add).unwrap();
        }
    }
    song
}

/// Every movement in every clip, with the number of the clip.
fn moves(song: &Song) -> Vec<(usize, MoveKind, i64, i16)> {
    let clips = song.tracks().flat_map(|(_, track)| track.clips());
    let moves = clips.enumerate().flat_map(|(number, (_, clip))| {
        MoveKind::ALL.into_iter().flat_map(move |kind| {
            let moves = clip.moves(kind);
            moves.map(move |(tick, value)| (number, kind, tick, value))
        })
    });
    moves.collect()
}

fn notes(song: &Song) -> Vec<(NoteId, Note)> {
    song.notes().collect()
}

#[test]
fn movements_come_back_from_the_file_and_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        set(first_clip(), MoveKind::Bend, 6..20, &[(8, 100)]),
        set(first_clip(), MoveKind::Pedal, 0..5, &[]),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    assert_eq!(moves(&song).len(), 13);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn an_edit_in_any_order_comes_back_after_a_crash() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
    // A song takes these in any order, so the journal has to as well.
    let edit = set(clip, MoveKind::Bend, 20..40, &[(35, 50), (22, 51), (25, 9)]);
    song.apply(edit.clone()).unwrap();
    project.record(&[edit]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn movements_are_written_in_a_form_that_people_can_read() {
    let text = text_of(&song());
    let short: String = text.split_whitespace().collect();
    let first = "\"loop_length\":645120,\"pedal\":[0,1,7,0],\"bend\":[5,-8192,6,8191,7,0],\
                 \"wheel\":[9,127,60480,0],\"pressure\":[3,127,4,0],\"swell\":[2,0,6,16129],\
                 \"timing\":null,\"notes\":[";
    assert!(short.contains(first), "{text}");
    assert!(
        short.contains("\"loop_length\":322560,\"bend\":[1,4,2,0],\"timing\":null,\"notes\":[")
    );

    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song()).unwrap();
    let edit = set(first_clip(), MoveKind::Wheel, 6..20, &[(8, 100), (10, 0)]);
    project.record(&[edit]).unwrap();
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let line = r#"{"edits":[{"set_moves":{"clip":0,"control":"wheel","start":6,"end":20,"moves":[8,100,10,0]}}]}"#;
    assert_eq!(journal.lines().nth(1), Some(line));
}

/// Only this makes an older version of the app say that it left something out. It does so for
/// anything in the list of scenes, and reads the rest of the song as before.
#[test]
fn a_song_says_if_it_has_pressure_or_swells() {
    let scenes = |song: &Song| {
        let short: String = text_of(song).split_whitespace().collect();
        let from = short.find("\"scenes\":").unwrap() + 9;
        short[from..=from + short[from..].find(']').unwrap()].to_owned()
    };
    let with = |kinds: &[MoveKind]| {
        let mut song = Song::default();
        for kind in kinds {
            let edit = set(first_clip(), *kind, 0..STEP, &[(5, 1)]);
            song.apply(edit).unwrap();
        }
        song
    };
    use MoveKind::{Bend, Pedal, Pressure, Swell, Wheel};
    for (song, expected) in [
        (Song::default(), "[]"),
        (with(&[Pedal, Bend, Wheel]), "[]"),
        (with(&[Pressure]), "[\"pressure\"]"),
        (with(&[Swell]), "[\"swells\"]"),
        (with(&[Swell, Pressure]), "[\"pressure\",\"swells\"]"),
    ] {
        assert_eq!(scenes(&song), expected);
        // This version knows both.
        assert_eq!(open_text(&text_of(&song)).unwrap().problems, [""; 0]);
    }
    let mut song = Song::default();
    let id = song.new_note_id();
    let moves = NoteMoves::default().with(NoteMoveKind::Pressure, vec![(0, 9)]);
    let add = Command::AddMovingNote(first_clip(), id, note(60, 0), Box::new(moves));
    song.apply(add).unwrap();
    assert_eq!(scenes(&song), "[\"pressure\"]");
    // What an even newer version added is still missed.
    let newer = text_of(&song).replace("\"pressure\"\n", "\"pressure\", \"more\"\n");
    assert_ne!(newer, text_of(&song));
    assert_eq!(open_text(&newer).unwrap().problems.len(), 1);
}

#[test]
fn a_song_without_movements_does_not_mention_them() {
    let text = text_of(&Song::default());
    for name in ["pedal", "bend", "wheel", "pressure", "swell"] {
        assert!(!text.contains(name));
    }
}

/// Replaces the first of these lists, which the file has over several lines.
fn with_list(text: &str, name: &str, new: &str) -> String {
    let start = text.find(&format!("\"{name}\": [")).unwrap();
    let end = start + text[start..].find(']').unwrap() + 1;
    format!("{}{new}{}", &text[..start], &text[end..])
}

#[test]
fn a_damaged_list_is_left_out_and_explained() {
    let song = song();
    let text = text_of(&song);
    for (kind, name, what) in [
        (MoveKind::Pedal, "pedal", "sustain pedal"),
        (MoveKind::Bend, "bend", "pitch wheel"),
        (MoveKind::Wheel, "wheel", "modulation wheel"),
        (MoveKind::Pressure, "pressure", "pressure"),
        (MoveKind::Swell, "swell", "swell"),
    ] {
        for (list, is_json) in [
            ("[0]", true),
            ("[0, 1, 5]", true),
            ("[0, 1, 0, 0]", true),
            ("[5, 1, 4, 0]", true),
            ("[0, 20000]", true),
            ("[0, 1000000]", true),
            ("[-1, 1]", true),
            ("[0, 0.5]", true),
            ("[0, \"1\"]", true),
            ("{}", true),
            ("null", true),
            ("7", true),
            ("[0, 1, 5, 0#]", false),
            ("[0, 1, , 0]", false),
            ("[0, 1, 5, 0", false),
        ] {
            let damaged = with_list(&text, name, &format!("\"{name}\": {list}"));
            assert_ne!(damaged, text);
            let opened = open_text(&damaged).unwrap();
            let context = format!("{name}: {list}: {:?}", opened.problems);
            let problem = format!(
                "The movements of the {what} in a clip of “Track 1” could not be read, so they \
                 were left out."
            );
            assert!(opened.problems.contains(&problem), "{context}");
            assert_eq!(opened.problems.len(), 2 - usize::from(is_json), "{context}");
            assert!(opened.project.is_none(), "{context}");
            assert_eq!(notes(&opened.song), notes(&song), "{context}");
            let mut expected = moves(&song);
            expected.retain(|(clip, other, ..)| (*clip, *other) != (0, kind));
            assert_eq!(moves(&opened.song), expected, "{context}");
            // Everything else about the clip is as before.
            let times = |song: &Song| song.clip(first_clip()).unwrap().times();
            assert_eq!(times(&opened.song), times(&song), "{context}");
        }
    }
}

#[test]
fn a_song_cut_short_keeps_its_notes_with_their_movements() {
    let song = song();
    let text = text_of(&song);
    let (all_notes, all_moves) = (notes(&song), moves(&song));
    let mut most = (0, 0);
    for cut in text.find("\"tracks\"").unwrap()..text.trim_end().len() {
        let opened = open_text(&text[..cut]).unwrap();
        let (notes, moves) = (notes(&opened.song), moves(&opened.song));
        assert_eq!(notes, all_notes[..notes.len()], "cut at {cut}");
        assert!(
            notes.len() >= most.0 && moves.len() >= most.1,
            "cut at {cut}"
        );
        // The movements of a clip come before its notes.
        let enough = [0, 11, 11, 13, 13][notes.len()];
        assert!(moves.len() >= enough, "cut at {cut}: {moves:?}");
        assert!(moves.iter().all(|m| all_moves.contains(m)), "cut at {cut}");
        assert!(!opened.problems.is_empty(), "cut at {cut}");
        most = (notes.len(), moves.len());
    }
    assert_eq!(most, (4, 13));
}

#[test]
fn a_clip_that_has_to_move_takes_its_movements_along() {
    let song = song();
    let text = text_of(&song);
    let start = format!("\"start\": {}", bar_start(2));
    assert_eq!(text.matches(&start).count(), 1);
    for damage in ["\"start\": 0", "\"start\": -5"] {
        let opened = open_text(&text.replace(&start, damage)).unwrap();
        assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
        assert_eq!(moves(&opened.song), moves(&song));
        assert_eq!(notes(&opened.song), notes(&song));
    }
}

#[test]
fn a_file_with_far_too_many_movements_opens_without_them() {
    let song = song();
    let text = text_of(&song);
    let many: Vec<_> = (0..=Song::MOST_MOVES)
        .map(|i| format!("{i},{}", 1 + i % 2))
        .collect();
    let many = with_list(&text, "bend", &format!("\"bend\": [{}]", many.join(",")));
    let opened = open_text(&many).unwrap();
    assert_eq!(
        opened.problems,
        [
            "The movements of the pitch wheel in a clip of “Track 1” were left out: the song has \
             no room for more pedal and wheel movements."
        ]
    );
    assert_eq!(notes(&opened.song), notes(&song));
}

#[test]
fn a_copy_with_new_numbers_keeps_its_movements() {
    let mut song = song();
    let high = 1 << 52;
    song.start_ids_at(
        TrackId::new(high),
        ClipId::new(high),
        NoteId::new(high),
        DeviceId::new(high),
    );
    let opened = open_text(&text_of(&song)).unwrap();
    assert!(opened.project.is_none());
    assert_eq!(moves(&opened.song), moves(&song));
}

#[test]
fn a_bad_edit_in_the_journal_is_not_made() {
    let folder = Folder::new();
    for (i, moves) in ["[0]", "[5,1,4,0]", "[0,40000]", "[0,9000]", "[90,1]"]
        .into_iter()
        .enumerate()
    {
        let path = folder.join(&format!("{i}.echea"));
        let mut project = create(&path, &song()).unwrap();
        let edit = set(first_clip(), MoveKind::Bend, 0..20, &[(8, 100)]);
        project.record(&[edit]).unwrap();
        drop(project);
        let journal = path.join("journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let damaged = text.replace("[8,100]", moves);
        assert_ne!(damaged, text);
        fs::write(&journal, damaged).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved, None, "{moves}");
        assert_eq!(opened.problems.len(), 1, "{moves}: {:?}", opened.problems);
    }
}
