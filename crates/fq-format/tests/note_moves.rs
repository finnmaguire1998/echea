//! Saves, opens and recovers how single notes move by themselves.

mod common;

use std::fs;

use common::{Folder, create, first_clip, open_text, text_of};
use fq_format::Project;
use fq_model::{ClipId, Command, DeviceId, Note, NoteId, NoteMoveKind, NoteMoves, Song, TrackId};
use fq_time::TICKS_PER_SIXTEENTH as STEP;

const PITCH: NoteMoveKind = NoteMoveKind::Pitch;
const BRIGHTNESS: NoteMoveKind = NoteMoveKind::Brightness;
const LOUDNESS: NoteMoveKind = NoteMoveKind::Loudness;

fn note(pitch: u8) -> Note {
    Note {
        pitch,
        start: 0,
        length: STEP,
        velocity: 100,
    }
}

/// A chord. Its first note uses every kind of movement, the second none, and the third one.
fn song() -> Song {
    let mut song = Song::default();
    let every = NoteMoves::default()
        .with(PITCH, vec![(0, 0), (90, -4_800), (100, 200)])
        .with(BRIGHTNESS, vec![(5, 100)])
        .with(LOUDNESS, vec![(0, -100), (60, 100)])
        .with(NoteMoveKind::Pressure, vec![(0, 0), (9, 127)]);
    let one = NoteMoves::default().with(PITCH, vec![(7, 1), (8, 2)]);
    for (id, moves) in [every, NoteMoves::default(), one].into_iter().enumerate() {
        let (id, note) = (NoteId::new(id as u64), note(60 + id as u8));
        let add = Command::AddMovingNote(first_clip(), id, note, Box::new(moves));
        song.apply(add).unwrap();
    }
    song
}

fn notes(song: &Song) -> Vec<(NoteId, Note)> {
    song.notes().collect()
}

/// Every point, with the pitch of its note.
fn points(song: &Song) -> Vec<(u8, NoteMoveKind, i64, i16)> {
    let notes = song.notes().flat_map(|(id, note)| {
        let moves = song.note_moves(id).cloned().unwrap_or_default();
        NoteMoveKind::ALL.into_iter().flat_map(move |kind| {
            let points = moves.points(kind).to_vec();
            (points.into_iter()).map(move |(tick, value)| (note.pitch, kind, tick, value))
        })
    });
    notes.collect()
}

/// Replaces the first of these lists, which the file has over many lines.
fn with_list(text: &str, name: &str, new: &str) -> String {
    let start = text.find(&format!("\"{name}\": [")).unwrap();
    let mut depth = 0;
    let end = text[start..].find(|c| {
        depth += i32::from(c == '[') - i32::from(c == ']');
        c == ']' && depth == 0
    });
    let end = start + end.unwrap() + 1;
    format!("{}\"{name}\": {new}{}", &text[..start], &text[end..])
}

#[test]
fn movements_come_back_from_the_file_and_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let new = NoteMoves::default().with(LOUDNESS, vec![(3, 50)]);
    let edits = [
        Command::SetNoteMoves(NoteId::new(1), BRIGHTNESS, vec![(0, -100), (9, 7)]),
        Command::SetNoteMoves(NoteId::new(0), PITCH, vec![]),
        Command::AddMovingNote(first_clip(), NoteId::new(9), note(80), Box::new(new)),
        Command::RemoveNote(NoteId::new(2)),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    assert_eq!(points(&song).len(), 10);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn movements_are_written_in_a_form_that_people_can_read() {
    let song = song();
    let text = text_of(&song);
    let lines: Vec<_> = text.lines().map(str::trim_start).collect();
    let first = "\"velocity\": 100,\n\"pitch_moves\": [\n[0, 0],\n[90, -4800],\n[100, 200]\n],\n\
                 \"brightness_moves\": [\n[5, 100]\n],\n\
                 \"loudness_moves\": [\n[0, -100],\n[60, 100]\n],\n\
                 \"pressure_moves\": [\n[0, 0],\n[9, 127]\n]\n},\n";
    assert!(lines.join("\n").contains(first), "{text}");

    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song).unwrap();
    let points = vec![(0, 0), (50, -200)];
    let edit = Command::SetNoteMoves(NoteId::new(1), PITCH, points);
    project.record(&[edit]).unwrap();
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let line =
        r#"{"edits":[{"set_note_moves":{"note":1,"control":"pitch","points":[[0,0],[50,-200]]}}]}"#;
    assert_eq!(journal.lines().nth(1), Some(line));
}

#[test]
fn a_song_without_movements_does_not_mention_them() {
    let mut song = song();
    for id in [0, 2] {
        for kind in NoteMoveKind::ALL {
            let clear = Command::SetNoteMoves(NoteId::new(id), kind, vec![]);
            song.apply(clear).unwrap();
        }
    }
    assert!(!text_of(&song).contains("moves"));
}

#[test]
fn a_damaged_point_is_left_out_and_the_rest_is_kept() {
    let song = song();
    let text = text_of(&song);
    // The list, the points that stay in it, how many do not, and whether it is still JSON.
    type Case = (&'static str, &'static [(i64, i16)], usize, bool);
    let cases: [Case; 14] = [
        ("[[0, 0], [9], [20, 5]]", &[(0, 0), (20, 5)], 1, true),
        ("[[0, 0], [9, 1, 2], [20, 5]]", &[(0, 0), (20, 5)], 1, true),
        ("[[0, 0], [9, 4801], [20, 5]]", &[(0, 0), (20, 5)], 1, true),
        ("[[0, 0], [9, 90000], [20, 5]]", &[(0, 0), (20, 5)], 1, true),
        ("[[0, 0], [9, 0.5], [20, 5]]", &[(0, 0), (20, 5)], 1, true),
        ("[[0, 0], [9, \"1\"], [20, 5]]", &[(0, 0), (20, 5)], 1, true),
        ("[[0, 0], null, 7, [20, 5]]", &[(0, 0), (20, 5)], 2, true),
        // One that is not later than the one before.
        (
            "[[5, 0], [5, 1], [4, 2], [20, 5]]",
            &[(5, 0), (20, 5)],
            2,
            true,
        ),
        ("[[-1, 0], [20, 5]]", &[(20, 5)], 1, true),
        ("[[9223372036854775807, 0]]", &[], 1, true),
        ("null", &[], 1, true),
        ("{}", &[], 1, true),
        ("[[0, 0], [9, #1], [20, 5]]", &[(0, 0), (20, 5)], 1, false),
        ("[[0, 0], [9, , 1], [20, 5]]", &[(0, 0), (20, 5)], 1, false),
    ];
    for (list, stays, damaged, is_json) in cases {
        let opened = open_text(&with_list(&text, "pitch_moves", list)).unwrap();
        let context = format!("{list}: {:?}", opened.problems);
        let left_out = match damaged {
            1 => "1 point in the movements of note 1 of “Track 1” could not be read, so it was \
                  left out."
                .to_owned(),
            _ => format!(
                "{damaged} points in the movements of note 1 of “Track 1” could not be read, so \
                 they were left out."
            ),
        };
        assert!(opened.problems.contains(&left_out), "{context}");
        assert_eq!(opened.problems.len(), 2 - usize::from(is_json), "{context}");
        // The file itself must not be saved over.
        assert!(opened.project.is_none(), "{context}");
        assert_eq!(notes(&opened.song), notes(&song), "{context}");
        let mut expected: Vec<_> = (stays.iter())
            .map(|(tick, value)| (60, PITCH, *tick, *value))
            .collect();
        expected.extend(points(&song).into_iter().skip(3));
        assert_eq!(points(&opened.song), expected, "{context}");
    }
}

#[test]
fn a_damaged_note_goes_without_its_points() {
    let song = song();
    let text = text_of(&song).replacen("\"velocity\": 100", "\"velocity\": 400", 1);
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert_eq!(notes(&opened.song), notes(&song)[1..]);
    assert_eq!(points(&opened.song), points(&song)[8..]);
}

#[test]
fn a_song_cut_short_keeps_the_notes_and_points_before_the_cut() {
    let song = song();
    let text = text_of(&song);
    let (all_notes, all_points) = (notes(&song), points(&song));
    let mut most = (0, 0);
    let first = text.find("\"tracks\"").unwrap();
    for cut in first..text.trim_end().len() {
        let opened = open_text(&text[..cut]).unwrap();
        let (notes, points) = (notes(&opened.song), points(&opened.song));
        let context = format!("cut at {cut}: {:?}", opened.problems);
        assert_eq!(notes, all_notes[..notes.len()], "{context}");
        // A number cut short can look whole, but it is always the last.
        let whole = points.len().saturating_sub(1);
        assert_eq!(points[..whole], all_points[..whole], "{context}");
        assert!(notes.len() >= most.0 && points.len() >= most.1, "{context}");
        // The points of a note come before the next note.
        assert!(points.len() >= [0, 0, 8, 8][notes.len()], "{context}");
        assert!(!opened.problems.is_empty(), "{context}");
        most = (notes.len(), points.len());
    }
    assert_eq!(most, (3, 10));
}

#[test]
fn a_file_with_far_too_many_points_opens_without_them() {
    let song = song();
    let many: Vec<_> = (0..=NoteMoves::MOST)
        .map(|i| format!("[{i},{}]", i % 2))
        .collect();
    let many = format!("[{}]", many.join(","));
    let opened = open_text(&with_list(&text_of(&song), "pitch_moves", &many)).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    let start = "Some movements of note 1 of “Track 1” were left out: ";
    assert!(
        opened.problems[0].starts_with(start),
        "{:?}",
        opened.problems
    );
    assert_eq!(notes(&opened.song), notes(&song));
    assert_eq!(points(&opened.song), points(&song)[3..]);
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
    let moves = NoteMoves::default().with(PITCH, vec![(4, 5)]);
    let add = Command::AddMovingNote(first_clip(), song.new_note_id(), note(90), Box::new(moves));
    song.apply(add).unwrap();
    let opened = open_text(&text_of(&song)).unwrap();
    assert!(opened.project.is_none());
    assert_eq!(points(&opened.song), points(&song));
}

#[test]
fn a_bad_edit_in_the_journal_is_not_made() {
    let folder = Folder::new();
    for (i, damage) in [
        "[[8]]",
        "[[5,1],[4,0]]",
        "[[0,4801]]",
        "[[0,90000]]",
        "[[-1,1]]",
        "[8,100]",
    ]
    .into_iter()
    .enumerate()
    {
        let path = folder.join(&format!("{i}.echea"));
        let mut project = create(&path, &song()).unwrap();
        let edit = Command::SetNoteMoves(NoteId::new(1), PITCH, vec![(8, 100)]);
        project.record(&[edit]).unwrap();
        drop(project);
        let journal = path.join("journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let damaged = text.replace("[[8,100]]", damage);
        assert_ne!(damaged, text);
        fs::write(&journal, damaged).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved, None, "{damage}");
        assert_eq!(opened.problems.len(), 1, "{damage}: {:?}", opened.problems);
    }
}

#[test]
fn an_off_note_is_saved_as_off_and_the_journal_keeps_the_switch() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    song.apply(Command::SwitchNote(NoteId::new(1), false))
        .unwrap();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        Command::SwitchNote(NoteId::new(1), true),
        Command::SwitchNote(NoteId::new(0), false),
    ];
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert!(!opened.song.is_on(NoteId::new(1)), "as it was saved");
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn a_file_says_nothing_of_notes_that_are_on() {
    let text = text_of(&song());
    assert!(!text.contains("\"off\""), "{text}");
    let mut off = song();
    off.apply(Command::SwitchNote(NoteId::new(1), false))
        .unwrap();
    let text = text_of(&off);
    assert_eq!(text.matches("\"off\": true").count(), 1, "{text}");
    assert_eq!(open_text(&text).unwrap().song, off);
}
