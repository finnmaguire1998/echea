//! Saves, opens and recovers the timing of clips.

mod common;

use std::fs;

use common::{Folder, Random, create, first_clip, open_text, text_of};
use fq_format::Project;
use fq_model::{
    Clip, ClipId, ClipTimes, Command, DeviceId, MoveKind, Note, NoteId, Song, Timing, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start, grid::GridSize};

fn timing(grid: GridSize, strength: u8) -> Option<Timing> {
    Some(Timing { grid, strength })
}

/// Three clips with two notes each: 75% to the sixteenths, as played, and 50% to triplets.
/// The first has movements too.
fn song() -> Song {
    let mut song = Song::default();
    let track = song.tracks().next().unwrap().0;
    song.apply(Command::RemoveClip(first_clip())).unwrap();
    let timings = [
        timing(GridSize::Sixteenth, 75),
        None,
        timing(GridSize::EighthTriplet, 50),
    ];
    for (i, timing) in (0..).zip(timings) {
        let notes = (0..2).map(|n| {
            let note = Note {
                pitch: 60 + 10 * i as u8,
                start: n * STEP + 700,
                length: 9_000,
                velocity: 100,
            };
            (NoteId::new((2 * i + n) as u64), note)
        });
        let clip = Clip::new(ClipTimes::new(bar_start(i), bar_start(1)))
            .with_moves(MoveKind::Pedal, (i == 0).then_some((5, 1)))
            .with_timing(timing)
            .with_notes(notes);
        let add = Command::AddClip(track, ClipId::new(4 + i as u64), Box::new(clip));
        song.apply(add).unwrap();
    }
    song
}

/// The start in bars, timing and pitches of each clip.
fn clips(song: &Song) -> Vec<(i64, Option<Timing>, Vec<u8>)> {
    let clips = song.tracks().flat_map(|(_, track)| track.clips());
    let clip = |(_, clip): (_, &Clip)| {
        let pitches = clip.notes().map(|(_, note)| note.pitch).collect();
        let start = clip.times().start / bar_start(1);
        (start, clip.timing(), pitches)
    };
    clips.map(clip).collect()
}

fn notes(song: &Song) -> Vec<(NoteId, Note)> {
    let mut notes: Vec<_> = song.notes().collect();
    notes.sort_by_key(|(id, _)| *id);
    notes
}

#[test]
fn timing_comes_back_from_the_file_and_the_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = song();
    let mut project = create(&path, &song).unwrap();
    let edits = [
        Command::SetTiming(ClipId::new(4), None),
        Command::SetTiming(ClipId::new(5), timing(GridSize::Bar, 1)),
        Command::SetTiming(ClipId::new(6), timing(GridSize::Sixteenth, 60)),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn timing_is_written_as_ticks_and_percent() {
    let song = song();
    let text = text_of(&song);
    let short: String = text.split_whitespace().collect();
    let first = "\"pedal\":[5,1],\"timing\":{\"grid\":20160,\"strength\":75},\"notes\":[";
    assert!(short.contains(first), "{text}");
    assert!(short.contains("\"loop_length\":322560,\"timing\":null,\"notes\":["));

    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song).unwrap();
    for new in [timing(GridSize::Sixteenth, 75), None] {
        let edit = Command::SetTiming(ClipId::new(4), new);
        project.record(&[edit]).unwrap();
    }
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let lines: Vec<_> = journal.lines().skip(1).collect();
    let expected = [
        r#"{"edits":[{"timing":[4,{"grid":20160,"strength":75}]}]}"#,
        r#"{"edits":[{"timing":[4,null]}]}"#,
    ];
    assert_eq!(lines, expected);
}

#[test]
fn every_grid_and_strength_comes_back() {
    let mut song = song();
    for grid in GridSize::ALL {
        for strength in [1, 50, 99, 100] {
            let set = Command::SetTiming(ClipId::new(5), timing(grid, strength));
            song.apply(set).unwrap();
            let opened = open_text(&text_of(&song)).unwrap();
            assert_eq!(opened.problems, [""; 0]);
            assert_eq!(opened.song, song, "{grid:?} {strength}");
        }
    }
}

const LOST: &str = "The timing of a clip in “Track 1” could not be read, so you now hear its notes \
                    as they were played.";

/// Puts this in place of the timing of the first clip, without its name.
fn with_timing(text: &str, new: &str) -> String {
    let start = text.find("\"timing\": {").unwrap() + "\"timing\": ".len();
    let end = start + text[start..].find('}').unwrap() + 1;
    format!("{}{new}{}", &text[..start], &text[end..])
}

#[test]
fn a_damaged_timing_means_as_played_and_keeps_every_note() {
    let song = song();
    let pretty = text_of(&song);
    let one_line = pretty.lines().map(str::trim_start).collect::<String>();
    let mut expected = clips(&song);
    expected[0].1 = None;
    for text in [pretty, one_line] {
        for (new, is_json) in [
            (r#"{"grid": 20161, "strength": 75}"#, true),
            (r#"{"grid": -20160, "strength": 75}"#, true),
            (r#"{"grid": "1/16", "strength": 75}"#, true),
            (r#"{"grid": 20160, "strength": 0}"#, true),
            (r#"{"grid": 20160, "strength": 101}"#, true),
            (r#"{"grid": 20160, "strength": 300}"#, true),
            (r#"{"grid": 20160, "strength": 7.5}"#, true),
            (r#"{"grid": 20160}"#, true),
            (r#"{"strength": 75}"#, true),
            ("{}", true),
            ("[]", true),
            ("75", true),
            ("false", true),
            (r#"{"grid": 20160, "strength": #}"#, false),
            (r#"{"grid" 20160, "strength": 75}"#, false),
            // Without one of its brackets, or without anything.
            (r#"#"grid": 20160, "strength": 75}"#, false),
            (r#"{"grid": 20160, "strength": 75"#, false),
            ("", false),
            ("nul", false),
        ] {
            let opened = open_text(&with_timing(&text, new)).unwrap();
            let context = format!("{new}: {:?}", opened.problems);
            assert!(opened.problems.iter().any(|p| p == LOST), "{context}");
            assert_eq!(opened.problems.len(), 2 - usize::from(is_json), "{context}");
            // The file itself must not be saved over.
            assert!(opened.project.is_none(), "{context}");
            assert_eq!(clips(&opened.song), expected, "{context}");
            assert_eq!(notes(&opened.song), notes(&song), "{context}");
            let clip = opened.song.clip(ClipId::new(4)).unwrap();
            assert!(clip.moves(MoveKind::Pedal).eq([(5, 1)]), "{context}");
        }
    }
}

#[test]
fn a_damaged_name_or_other_field_keeps_every_note() {
    let song = song();
    let text = text_of(&song);
    for (from, to) in [
        ("\"timing\": {", "\"timinx\": {"),
        ("\"timing\": {", "#timing\": {"),
        ("\"timing\": null", "\"timing\" null"),
        ("\"timing\": null", "timing\": null"),
        ("\"notes\"", "notes\""),
        ("\"start\": 0,\n", "\"start\": -1,\n"),
        ("\"start\": 0,\n", "\"start\": #,\n"),
    ] {
        assert!(text.contains(from), "{from}");
        let opened = open_text(&text.replacen(from, to, 1)).unwrap();
        let context = format!("{to}: {:?}", opened.problems);
        assert!(!opened.problems.is_empty() && opened.project.is_none());
        assert_eq!(notes(&opened.song), notes(&song), "{context}");
        // Notes of two clips are never in one.
        for (.., pitches) in clips(&opened.song) {
            assert!(pitches.windows(2).all(|p| p[0] == p[1]), "{context}");
        }
        // The other clips keep their timing.
        let last = opened.song.clip(ClipId::new(6)).unwrap();
        assert_eq!(last.timing(), timing(GridSize::EighthTriplet, 50));
    }
    // Rest of the file damaged, and the timing not.
    let opened = open_text(text.trim_end().strip_suffix('}').unwrap()).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert_eq!(opened.song, song);
}

/// The first clip is empty, so nothing but its empty list is between its timing and the next.
#[test]
fn a_damaged_clip_after_an_empty_one_keeps_its_notes_apart() {
    let id = ClipId::new(0);
    let mut song = Song::default();
    let command = Command::SetTiming(id, timing(GridSize::Sixteenth, 50));
    song.apply(command).unwrap();
    let (track, _) = song.tracks().next().unwrap();
    let note = Note {
        pitch: 60,
        start: 5,
        length: 10,
        velocity: 100,
    };
    let times = ClipTimes::new(bar_start(4), bar_start(1));
    let clip = Clip::new(times).with_notes([(song.new_note_id(), note)]);
    let add = Command::AddClip(track, song.new_clip_id(), Box::new(clip));
    song.apply(add).unwrap();
    let text = text_of(&song);
    let (before, after) = text.split_once("\"timing\": null").unwrap();
    let (start, end) = before.rsplit_once('{').unwrap();
    let opened = open_text(&format!("{start}#{end}\"timing\": null{after}")).unwrap();
    assert_eq!(notes(&opened.song).len(), 1);
    let first = opened.song.clip(id).unwrap();
    assert_eq!(first.notes().count(), 0, "{:?}", clips(&opened.song));
    assert_eq!(first.timing(), timing(GridSize::Sixteenth, 50));
}

#[test]
fn a_clip_that_has_to_move_takes_its_timing_along() {
    let song = song();
    let text = text_of(&song);
    let bad = text.replacen("\"start\": 645120", "\"start\": -1", 1);
    assert_ne!(bad, text);
    for bad in [&bad[..], bad.trim_end().strip_suffix('}').unwrap()] {
        let opened = open_text(bad).unwrap();
        assert!(!opened.problems.iter().any(|p| p == LOST));
        assert_eq!(clips(&opened.song), clips(&song));
    }
}

#[test]
fn a_song_cut_short_keeps_its_notes_in_the_right_clips() {
    let song = song();
    let text = text_of(&song);
    let mut most = 0;
    for cut in text.find("\"tracks\"").unwrap()..text.trim_end().len() {
        let opened = open_text(&text[..cut]).unwrap();
        let mut count = 0;
        for (id, clip) in opened.song.tracks().flat_map(|(_, track)| track.clips()) {
            for (note, _) in clip.notes() {
                let whole = song.clip(id).unwrap();
                assert!(whole.notes().any(|(other, _)| other == note), "{cut}");
                assert_eq!(clip.timing(), whole.timing(), "cut at {cut}");
                count += 1;
            }
        }
        assert!(count >= most && !opened.problems.is_empty(), "cut at {cut}");
        most = count;
    }
    assert_eq!(most, 6);
}

#[test]
fn a_copy_with_new_numbers_keeps_its_timing() {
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
    assert_eq!(clips(&opened.song), clips(&song));
}

#[test]
fn a_bad_timing_in_the_journal_is_not_used() {
    let folder = Folder::new();
    for (i, bad) in [
        r#"{"grid":20161,"strength":75}"#,
        r#"{"grid":20160,"strength":0}"#,
        r#"{"grid":20160,"strength":101}"#,
        "7",
    ]
    .into_iter()
    .enumerate()
    {
        let path = folder.join(&format!("{i}.echea"));
        let mut project = create(&path, &song()).unwrap();
        let edit = Command::SetTiming(ClipId::new(5), timing(GridSize::Sixteenth, 75));
        project.record(&[edit]).unwrap();
        drop(project);
        let journal = path.join("journal.log");
        let text = fs::read_to_string(&journal).unwrap();
        let damaged = text.replace(r#"{"grid":20160,"strength":75}"#, bad);
        assert_ne!(damaged, text);
        fs::write(&journal, damaged).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems.len(), 1, "{bad}");
        assert_eq!((opened.song, opened.unsaved), (song(), None), "{bad}");
    }
}

#[test]
fn random_timing_comes_back_from_every_clip() {
    let mut random = Random(0x1234_5678_9ABC_DEF1);
    let mut with = 0;
    for _ in 0..40 {
        let mut song = random.song();
        let ids: Vec<_> = (song.tracks().flat_map(|(_, track)| track.clips()))
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            let set = Command::SetTiming(id, random.timing());
            song.apply(set).unwrap();
        }
        with += clips(&song).iter().filter(|clip| clip.1.is_some()).count();
        let opened = open_text(&text_of(&song)).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!(opened.song, song);
    }
    assert!(with > 40, "{with}");
}
