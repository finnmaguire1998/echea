//! Saves, opens and recovers whole projects.

mod common;

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use common::{
    EFFECTS, Folder, KINDS, Random, contents, create, first_clip, first_synth, new_track,
    open_text, saved, text_of,
};
use fq_format::{Identity, OpenError, Opened, Project};
use fq_model::{
    Chain, Clip, ClipId, ClipTimes, Command, ControlId, DeviceId, Effect, History, Instrument,
    LoopRange, MoveKind, Note, NoteId, NoteMoveKind, NoteMoves, Pad, PadId, PadInfo, PresetId,
    Song, Sound, SoundClip, SoundTimes, Track, TrackId, TrackInfo, Zone,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo, bar_start};

fn note(pitch: u8, start: i64) -> Note {
    Note {
        pitch,
        start: start * STEP,
        length: STEP,
        velocity: 100,
    }
}

/// A song with three notes, at 90 beats per minute.
fn song() -> Song {
    let mut song = Song::default();
    song.apply(Command::SetTempo(Tempo::new(90.0).unwrap()))
        .unwrap();
    for (i, pitch) in [60, 62, 64].into_iter().enumerate() {
        let id = song.new_note_id();
        song.apply(Command::AddNote(first_clip(), id, note(pitch, i as i64)))
            .unwrap();
    }
    song
}

#[test]
fn a_song_comes_back_exactly() {
    let mut random = Random(0x1234_5678_9ABC_DEF1);
    let folder = Folder::new();
    let (mut notes, mut tracks, mut effects) = (0, 0, 0);
    for i in 0..60 {
        let song = random.song();
        notes += song.notes().count();
        tracks += song.tracks().count();
        effects += song.tracks().flat_map(|(_, track)| track.effects()).count();
        let path = folder.join(&format!("{i}.echea"));
        create(&path, &song).unwrap().close().unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.song, song);
        // New notes must not get the ids of notes that were deleted.
        assert_eq!(opened.song.new_note_id(), song.new_note_id());
        assert_eq!(opened.song.new_track_id(), song.new_track_id());
        assert_eq!(opened.song.new_clip_id(), song.new_clip_id());
        assert_eq!(opened.song.new_device_id(), song.new_device_id());
        assert_eq!(opened.unsaved, None);
        assert_eq!(opened.problems, [""; 0]);
        assert!(opened.project.is_some());
    }
    assert!(
        notes > 200 && tracks > 80 && effects > 50,
        "{notes} notes and {effects} effects in {tracks} tracks"
    );
}

#[test]
fn the_file_can_be_read_and_compared() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let identity = Identity::new(UNIX_EPOCH + Duration::from_secs(1_798_571_825));
    let project = Project::create(&path, &song(), &identity, None).unwrap();
    project.close().unwrap();
    let names: Vec<_> = contents(&path).into_iter().map(|(path, _)| path).collect();
    assert_eq!(names, [path.join("project.json")], "nothing else is left");
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let expected = r#"{
  "format": "freequency",
  "version": 18,
  "song_id": "ID",
  "created": 1798571825,
  "made_from": null,
  "tempo": 90.0,
  "main_volume_db": 0.0,
  "next_track_id": 1,
  "next_clip_id": 1,
  "next_note_id": 3,
  "next_device_id": 1,
  "loop": {
    "start": 0,
    "length": 645120,
    "on": true
  },
  "scenes": [],
  "tracks": [
    {
      "id": 0,
      "name": "Track 1",
      "color": 0,
      "volume_db": 0.0,
      "pan": 0.0,
      "muted": false,
      "output": "main",
      "instrument": {
        "id": 0,
        "type": "freequency.synth",
        "preset": null,
        "controls": {},
        "zones": []
      },
      "effects": [],
      "parent": null,
      "active_lane": 0,
      "lanes": [
        {
          "id": 0,
          "clips": [
            {
              "id": 0,
              "start": 0,
              "length": 645120,
              "offset": 0,
              "loop_start": 0,
              "loop_length": 645120,
              "timing": null,
              "notes": [
                {
                  "id": 0,
                  "pitch": 60,
                  "start": 0,
                  "length": 20160,
                  "velocity": 100
                },
"#;
    let expected = expected.replacen("ID", &identity.id.to_string(), 1);
    assert!(text.starts_with(&expected), "{text}");
    assert!(text.ends_with("}\n"), "{text}");
}

#[test]
fn edits_since_the_last_save_are_recovered() {
    let mut random = Random(0xFEDC_BA98_7654_3211);
    let folder = Folder::new();
    for i in 0..20 {
        let path = folder.join(&format!("{i}.echea"));
        let before = random.song();
        let mut project = create(&path, &before).unwrap();
        let mut history = History::new(before.clone());
        random.edit(&mut history, 40);
        project.record(&history.take_changes()).unwrap();
        // Dropping it without closing it is what a crash looks like.
        drop(project);

        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.song, before);
        assert_eq!(opened.unsaved.as_ref(), Some(history.song()));
        assert_eq!(opened.problems, [""; 0]);

        // The recovered edits stay safe, and more can follow.
        let mut project = opened.project.unwrap();
        project.keep_unsaved().unwrap();
        random.edit(&mut history, 10);
        project.record(&history.take_changes()).unwrap();
        drop(project);
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved.as_ref(), Some(history.song()));

        // Saving puts them in the project, and leaves nothing to recover.
        let mut project = opened.project.unwrap();
        project.keep_unsaved().unwrap();
        project.save(history.song()).unwrap();
        drop(project);
        let opened = Project::open(&path).unwrap();
        assert_eq!(&opened.song, history.song());
        assert_eq!(opened.unsaved, None);
    }
}

#[test]
fn the_journal_can_start_again_from_the_last_save() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let remove = |id| Command::RemoveNote(NoteId::new(id));
    // Either with nothing in it yet, or with edits that no longer count.
    for (first, then) in [(0, 1), (2, 0)] {
        project.record_again(&[remove(first)]).unwrap();
        project.record(&[remove(then)]).unwrap();
        drop(project);
        let opened = Project::open(&path).unwrap();
        let mut expected = song();
        expected.apply(remove(first)).unwrap();
        expected.apply(remove(then)).unwrap();
        assert_eq!(opened.unsaved, Some(expected));
        assert_eq!(opened.problems, [""; 0]);
        project = opened.project.unwrap();
    }
}

#[test]
fn a_file_with_far_too_many_notes_opens_with_some_of_them() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    fs::create_dir(&path).unwrap();
    let notes: Vec<_> = (0..100_000)
        .map(|i| {
            let (pitch, start) = (i % 128, i / 128);
            format!(r#"{{"id":{i},"pitch":{pitch},"start":{start},"length":1,"velocity":1}}"#)
        })
        .collect();
    let notes = notes.join(",");
    let text = format!(
        r#"{{"format":"freequency","version":1,"tempo":120,"next_note_id":100000,"notes":[{notes}]}}"#
    );
    // Both whole and cut short.
    for text in [&text[..], &text[..text.len() - 1]] {
        fs::write(path.join("project.json"), text).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.song.notes().count(), Song::MOST_NOTES);
        assert!(opened.problems.len() <= 2, "{}", opened.problems.len());
        let problem = opened.problems.last().unwrap();
        assert!(problem.contains("83616"), "{problem}");
        assert!(opened.project.is_none(), "the original is not replaced");
    }
}

/// A project with these for its file and its journal, and the folder that it is in.
fn project_with([project, journal]: [&str; 2]) -> (Folder, PathBuf) {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("project.json"), project).unwrap();
    fs::write(path.join("journal.log"), journal).unwrap();
    (folder, path)
}

/// The same, for a project that an older app wrote with these versions of the two.
fn old_project([version, journal]: [u32; 2], texts: [&str; 2]) -> (Folder, PathBuf) {
    assert!(texts[0].contains(&format!("\"version\": {version},")));
    assert!(texts[1].contains(&format!("\"journal\":{journal},")));
    project_with(texts)
}

/// Checks that a project holds this song, and that these edits were not saved. Gives the song
/// with the edits too.
fn opens_with(
    path: &Path,
    mut song: Song,
    edits: impl IntoIterator<Item = Command>,
) -> (Opened, Song) {
    let opened = Project::open(path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved.as_ref(), Some(&song));
    (opened, song)
}

/// Checks that a project that was not saved holds this song, and that it saves again.
fn recovers_and_saves(path: &Path, song: Song) {
    let opened = Project::open(path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved.as_ref(), Some(&song));
    let mut project = opened.project.unwrap();
    project.save(&song).unwrap();
    drop(project);
    let opened = Project::open(path).unwrap();
    assert_eq!((opened.song, opened.unsaved), (song, None));
}

/// A project with one more line in its journal, which someone added by hand.
fn with_journal_line(folder: &Folder, line: &str) -> PathBuf {
    let path = saved(folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let nothing = Command::SetTempo(song().tempo());
    project.record(&[nothing]).unwrap();
    drop(project);
    let journal = path.join("journal.log");
    let text = fs::read_to_string(&journal).unwrap() + line;
    fs::write(journal, text).unwrap();
    path
}

/// Adds notes in several saves, crashing after each and opening again. Every
/// note must survive, even if the song becomes a copy on the way.
fn nothing_is_lost_from(mut path: PathBuf, folder: &Folder) {
    let pitches = |song: &Song| -> Vec<_> { song.notes().map(|(_, note)| note).collect() };
    let mut copies = 0;
    let mut expected: Option<Vec<Note>> = None;
    for round in 0..4 {
        let opened = Project::open(&path).unwrap();
        let mut edited = opened.unsaved.unwrap_or(opened.song);
        if let Some(expected) = &expected {
            assert_eq!(&pitches(&edited), expected, "round {round}");
        }
        let mut project = match opened.project {
            Some(mut project) => {
                project.keep_unsaved().unwrap();
                project
            }
            None => {
                assert!(!opened.problems.is_empty());
                copies += 1;
                path = folder.join(&format!("Copy {copies}.echea"));
                create(&path, &edited).unwrap()
            }
        };
        for start in 0..4 {
            let edit =
                Command::AddNote(first_clip(), edited.new_note_id(), note(100 + round, start));
            edited.apply(edit.clone()).unwrap();
            project.record(&[edit]).unwrap();
            if start == 1 {
                project.save(&edited).unwrap();
            }
        }
        expected = Some(pitches(&edited));
    }
    // A copy has low ids, so that is needed only once.
    assert!(copies <= 1);
}

#[test]
fn very_high_ids_never_lose_a_note() {
    let limit = 1_u64 << 53;
    for high in [
        limit / 2 - 2,
        limit / 2 - 1,
        limit / 2,
        limit - 2,
        limit - 1,
        u64::MAX - 1,
        u64::MAX,
    ] {
        let next = |text: String| {
            let to = format!(r#""next_note_id": {high}"#);
            text.replacen(r#""next_note_id": 3"#, &to, 1)
        };
        let folder = Folder::new();
        let path = saved(&folder, &song());
        let file = path.join("project.json");
        fs::write(&file, next(fs::read_to_string(&file).unwrap())).unwrap();
        nothing_is_lost_from(path, &folder);
        if high >= limit {
            continue;
        }

        let folder = Folder::new();
        let path = saved(&folder, &song());
        let file = path.join("project.json");
        let text = fs::read_to_string(&file).unwrap();
        let text = text.replacen(r#""id": 1,"#, &format!(r#""id": {high},"#), 1);
        fs::write(&file, text).unwrap();
        assert_eq!(Project::open(&path).unwrap().song.notes().count(), 3);
        nothing_is_lost_from(path, &folder);

        let added = format!(
            "{{\"add\":{{\"id\":{high},\"pitch\":80,\"start\":0,\"length\":9,\"velocity\":9}}}}\n"
        );
        let folder = Folder::new();
        let path = with_journal_line(&folder, &added);
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved.unwrap().notes().count(), 4);
        drop(opened.project);
        nothing_is_lost_from(path, &folder);
    }
}

/// These would take minutes or hours if the work grew with the square of the
/// size. The limit is generous, because the computer may be busy.
#[test]
fn files_made_to_be_slow_still_open() {
    let quick = |open: &dyn Fn()| {
        let started = Instant::now();
        open();
        assert!(started.elapsed() < Duration::from_secs(20));
    };
    let start = r#"{"format":"freequency","version":1,"tempo":120,"x":"#;
    let track = r#"{"id":1,"name":"{","lanes":[{"id":0,"clips":[{"id":1,"loop_length":9,"notes":["#;
    for part in [
        r#"{"a":"#,
        r#"{"a":[],"#,
        "{",
        r#"{"id":1,"#,
        r#"{"lanes":"#,
        r#""\"#,
        track,
    ] {
        let text = start.to_owned() + &part.repeat((1 << 20) / part.len());
        quick(&|| assert!(open_text(&text).unwrap().project.is_none()));
    }

    let folder = Folder::new();
    let mut full = Song::default();
    for i in 0..Song::MOST_NOTES as i64 {
        let mut note = note((i % 128) as u8, 0);
        (note.start, note.length) = (i / 128, 1);
        full.apply(Command::AddNote(first_clip(), full.new_note_id(), note))
            .unwrap();
    }
    let path = saved(&folder, &full);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let tempo = |bpm| Command::SetTempo(Tempo::new(bpm).unwrap());
    project.record(&[tempo(121.0)]).unwrap();
    project.record_again(&[tempo(122.0)]).unwrap();
    drop(project);
    let journal = path.join("journal.log");
    let text = fs::read_to_string(&journal).unwrap();
    let edit = text.lines().nth(1).unwrap();
    let again = text.lines().last().unwrap();
    let (_, follows) = again.split_once("\"follows\":").unwrap();
    let marker = format!("{{\"saved\":{}}}", &follows[..18]);
    // The last of its edits is refused, so all of them are taken back.
    let refused = again.replacen("]}}", ",{\"remove\":99999}]}}", 1);
    assert!(edit.contains("121.0") && refused != again);
    for (pair, is_damaged) in [
        (format!("{edit}\n{marker}\n"), false),
        (format!("{edit}\n{again}\n"), false),
        (format!("{edit}\n{refused}\n"), true),
    ] {
        let many = pair.repeat((30 << 20) / pair.len());
        fs::write(&journal, format!("{text}{many}{edit}\n")).unwrap();
        quick(&|| {
            let opened = Project::open(&path).unwrap();
            assert_eq!(opened.unsaved.unwrap().tempo().bpm(), 121.0);
            assert_eq!(!opened.problems.is_empty(), is_damaged);
        });
    }
}

#[test]
fn a_song_that_was_never_saved_survives_a_damaged_song_file() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let start = Song::default();
    let edit = Command::AddNote(first_clip(), NoteId::new(0), note(60, 0));
    let identity = Identity::new(SystemTime::now());
    let mut project = Project::create(&path, &start, &identity, None).unwrap();
    project.record(std::slice::from_ref(&edit)).unwrap();
    drop(project);
    let file = path.join("project.json");
    let length = fs::metadata(&file).unwrap().len() as usize;
    let mut expected = start.clone();
    expected.apply(edit).unwrap();
    // Only its ID is damaged, which nothing else would notice.
    let id = fs::read_to_string(&file).unwrap();
    let id = id.replacen("song_id", "song_#d", 1).into_bytes();
    for damage in [
        Some(id),
        Some(vec![0; length]),
        Some(b"{\"format\": \"freequency\"".to_vec()),
        None,
    ] {
        match damage {
            Some(damage) => fs::write(&file, damage).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        let opened = Project::open_made_with(&path, &start).unwrap();
        assert_eq!(opened.unsaved.as_ref(), Some(&expected));
        assert_eq!(opened.identity, identity);
        assert_eq!(opened.problems, [""; 0]);
    }
}

#[cfg(unix)]
#[test]
fn a_project_knows_when_it_has_been_moved_or_replaced() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let project = Project::open(&path).unwrap().project.unwrap();
    assert!(project.is_in_place());
    fs::rename(&path, folder.join("Moved.echea")).unwrap();
    assert!(!project.is_in_place());
    let mut other = create(&path, &song()).unwrap();
    other
        .record(&[Command::RemoveNote(NoteId::new(0))])
        .unwrap();
    assert!(!project.is_in_place());
    // Closing the one that was moved leaves the new one's edits alone.
    project.close().unwrap();
    assert!(other.is_in_place());
    drop(other);
    assert!(Project::open(&path).unwrap().unsaved.is_some());
}

#[test]
fn unsaved_edits_can_be_discarded() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project
        .record(&[Command::RemoveNote(NoteId::new(0))])
        .unwrap();
    drop(project);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.discard_unsaved().unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!((opened.song, opened.unsaved), (song(), None));
}

#[test]
fn a_journal_cut_short_anywhere_loses_only_what_was_cut() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let journal = path.join("journal.log");
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut history = History::new(song());
    let mut states = vec![song()];
    let mut ends = vec![0];
    for step in 5..12 {
        let id = history.song().new_note_id();
        let add = Command::AddNote(first_clip(), id, note(70, step));
        history.apply(add).unwrap();
        project.record(&history.take_changes()).unwrap();
        states.push(history.song().clone());
        ends.push(fs::metadata(&journal).unwrap().len() as usize);
    }
    drop(project);
    let whole = fs::read(&journal).unwrap();
    for cut in 0..=whole.len() {
        fs::write(&journal, &whole[..cut]).unwrap();
        let opened = Project::open(&path).unwrap();
        let kept = ends.iter().filter(|end| **end <= cut).count() - 1;
        let expected = (kept > 0).then(|| states[kept].clone());
        assert_eq!(opened.unsaved, expected, "cut at {cut}");
        assert_eq!(opened.problems, [""; 0], "cut at {cut}");
        // What follows must not run into the line that was cut.
        let mut project = opened.project.unwrap();
        project.keep_unsaved().unwrap();
        let tempo = Command::SetTempo(Tempo::new(150.0).unwrap());
        project.record(std::slice::from_ref(&tempo)).unwrap();
        drop(project);
        let mut expected = states[kept].clone();
        expected.apply(tempo).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved, Some(expected), "cut at {cut}");
        assert_eq!(opened.problems, [""; 0], "cut at {cut}");
    }
}

/// Several edits that one event makes, and the song after them.
fn action() -> ([Command; 3], Song) {
    let action = [
        Command::RemoveNote(NoteId::new(0)),
        Command::RemoveNote(NoteId::new(1)),
        Command::SetTempo(Tempo::new(150.0).unwrap()),
    ];
    let mut after = song();
    for command in action.clone() {
        after.apply(command).unwrap();
    }
    (action, after)
}

#[test]
fn a_journal_cut_short_never_keeps_part_of_an_action() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let (action, after) = action();
    project.record(&action).unwrap();
    drop(project);
    let journal = path.join("journal.log");
    let whole = fs::read(&journal).unwrap();
    for cut in 0..=whole.len() {
        fs::write(&journal, &whole[..cut]).unwrap();
        let opened = Project::open(&path).unwrap();
        let expected = (cut == whole.len()).then(|| after.clone());
        assert_eq!(opened.unsaved, expected, "cut at {cut}");
        assert_eq!(opened.problems, [""; 0], "cut at {cut}");
    }
}

#[test]
fn starting_the_journal_again_loses_nothing_if_it_is_cut_short() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let journal = path.join("journal.log");
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let faster = Command::SetTempo(Tempo::new(120.0).unwrap());
    let mut before = song();
    before.apply(faster.clone()).unwrap();
    project.record(&[faster]).unwrap();
    let from = fs::metadata(&journal).unwrap().len() as usize;
    let (action, after) = action();
    project.record_again(&action).unwrap();
    drop(project);
    let whole = fs::read(&journal).unwrap();
    for cut in from..=whole.len() {
        fs::write(&journal, &whole[..cut]).unwrap();
        let opened = Project::open(&path).unwrap();
        let expected = if cut == whole.len() { &after } else { &before };
        assert_eq!(opened.unsaved.as_ref(), Some(expected), "cut at {cut}");
        assert_eq!(opened.problems, [""; 0], "cut at {cut}");
    }
}

#[test]
fn an_entry_that_is_refused_is_taken_back_whole() {
    const REFUSED: &str = concat!(
        r#"{"edits":[{"remove":1},{"add":{"clip":0,"id":7,"pitch":80,"start":0,"length":9,"#,
        r#""velocity":9}},{"add_effect":{"track":0,"at":0,"effect":{"id":9,"type":"a.b","on":true,"#,
        r#""preset":null,"controls":{}}}},{"tempo":70.0},LAST]}"#
    );
    for last in [
        r#"{"remove":99}"#,
        r#"{"tempo":0.0}"#,
        r#"{"saved":"0"}"#,
        r#"{"edits":[]}"#,
    ] {
        let folder = Folder::new();
        let path = saved(&folder, &song());
        let mut project = Project::open(&path).unwrap().project.unwrap();
        let remove = Command::RemoveNote(NoteId::new(0));
        project.record(std::slice::from_ref(&remove)).unwrap();
        drop(project);
        let journal = path.join("journal.log");
        let good = fs::read_to_string(&journal).unwrap();
        let refused = REFUSED.replacen("LAST", last, 1);
        // What follows it is lost too.
        let later = r#"{"edits":[{"tempo":60.0}]}"#;
        fs::write(&journal, format!("{good}{refused}\n{later}\n")).unwrap();
        let mut expected = song();
        expected.apply(remove).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved.as_ref(), Some(&expected), "{last}");
        let problem = "The journal is damaged, so the last 2 unsaved changes are missing.";
        assert_eq!(opened.problems, [problem], "{last}");
        opened.project.unwrap().keep_unsaved().unwrap();
        assert_eq!(fs::read_to_string(&journal).unwrap(), good);
    }
}

#[test]
fn starting_the_journal_again_leaves_damage_behind() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let journal = path.join("journal.log");
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let remove = Command::RemoveNote(NoteId::new(2));
    project.record(&[remove]).unwrap();
    let first = fs::read_to_string(&journal).unwrap();
    let (action, after) = action();
    project.record_again(&action).unwrap();
    drop(project);
    let text = fs::read_to_string(&journal).unwrap();
    let again = &text[first.len()..];
    let open = |text: String| {
        fs::write(&journal, text).unwrap();
        let opened = Project::open(&path).unwrap();
        (opened.unsaved, opened.problems)
    };
    let nothing: Vec<String> = Vec::new();
    assert_eq!(
        open(format!("{first}#damage\n{again}")),
        (Some(after.clone()), nothing.clone())
    );
    // Even the first line may be damaged.
    assert_eq!(open(format!("#\n{again}")), (Some(after.clone()), nothing));

    // One that cannot be used whole is only another damaged entry.
    let mut before = song();
    before.apply(Command::RemoveNote(NoteId::new(2))).unwrap();
    let (_, fingerprint) = again.split_once("\"follows\":\"").unwrap();
    let fingerprint = &fingerprint[..16];
    for bad in [
        again.replacen("150.0", "0.0", 1),
        again.replacen("remove\":1", "remove\":99", 1),
        again.replacen(fingerprint, "0123456789abcdef", 1),
        again.replacen("edits", "ed#ts", 1),
    ] {
        assert_ne!(bad, again);
        let (unsaved, problems) = open(format!("{first}{bad}"));
        assert_eq!(unsaved.as_ref(), Some(&before), "{bad}");
        let problem = "The journal is damaged, so the last unsaved change is missing.";
        assert_eq!(problems, [problem], "{bad}");
        // A good one before or after it still counts.
        assert_eq!(
            open(format!("{first}{bad}{again}")).0.as_ref(),
            Some(&after)
        );
        assert_eq!(
            open(format!("{first}{again}{bad}")).0.as_ref(),
            Some(&after)
        );
    }
}

#[test]
fn the_journal_is_written_in_a_form_that_people_can_read() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let identity = Identity::new(UNIX_EPOCH + Duration::from_secs(1_798_571_825));
    let identity = identity.copy(SystemTime::now());
    let mut project = Project::create(&path, &song(), &identity, None).unwrap();
    let (action, _) = action();
    project.record(&action[1..]).unwrap();
    project.record_again(&action[..1]).unwrap();
    let text = fs::read_to_string(path.join("journal.log")).unwrap();
    let (_, follows) = text.split_once("\"follows\":\"").unwrap();
    let follows = &follows[..16];
    let (id, made_from) = (identity.id, identity.made_from.unwrap());
    let expected = [
        format!(
            "{{\"journal\":20,\"follows\":\"{follows}\",\"song_id\":\"{id}\",\
             \"created\":1798571825,\"made_from\":\"{made_from}\"}}\n"
        ),
        "{\"edits\":[{\"remove\":1},{\"tempo\":150.0}]}\n".into(),
        format!("{{\"again\":{{\"follows\":\"{follows}\",\"edits\":[{{\"remove\":0}}]}}}}\n"),
    ];
    assert_eq!(text, expected.concat());
}

#[test]
fn a_crash_at_any_moment_of_a_save_is_harmless() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let identity = Identity::new(SystemTime::now());
    let project = Project::create(&path, &song(), &identity, None).unwrap();
    project.close().unwrap();
    let (file, journal) = (path.join("project.json"), path.join("journal.log"));
    let old = fs::read(&file).unwrap();
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut history = History::new(song());
    let remove = Command::RemoveNote(NoteId::new(0));
    history.apply(remove.clone()).unwrap();
    project.record(&history.take_changes()).unwrap();
    // Block the rename, so that the save stops half way.
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(project.save(history.song()).is_err());
    fs::remove_dir(&file).unwrap();
    fs::write(&file, &old).unwrap();
    // Windows lets nobody else read the journal while it is open.
    drop(project);
    let half_way = fs::read(&journal).unwrap();

    // Before the rename: the old file, with everything still in the journal.
    let mut project = Project::open(&path).unwrap().project.unwrap();
    // The user carries on after the failure, and nothing is lost.
    let tempo = Command::SetTempo(Tempo::new(150.0).unwrap());
    history.apply(tempo).unwrap();
    project.record(&history.take_changes()).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.song, song());
    assert_eq!(opened.unsaved.as_ref(), Some(history.song()));
    drop(opened);

    // After the rename: the new file already has the edits in the journal.
    let mut without = song();
    without.apply(remove).unwrap();
    let copy = folder.join("Copy.echea");
    Project::create(&copy, &without, &identity, None)
        .unwrap()
        .close()
        .unwrap();
    fs::copy(copy.join("project.json"), &file).unwrap();
    fs::write(&journal, &half_way).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.song, without);
    assert_eq!(opened.unsaved, None);
    assert_eq!(opened.problems, [""; 0]);
}

#[test]
fn a_journal_for_another_version_of_the_file_is_kept_but_not_used() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project
        .record(&[Command::RemoveNote(NoteId::new(0))])
        .unwrap();
    drop(project);
    let journal = fs::read(path.join("journal.log")).unwrap();
    // For example, Git brought back an older project.
    let file = path.join("project.json");
    let text = fs::read_to_string(&file).unwrap().replace("90.0", "91.0");
    fs::write(&file, text).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.song.tempo().bpm(), 91.0);
    assert_eq!(opened.unsaved, None);
    let problem = "There is 1 unsaved change that belongs to another version of the song.";
    assert_eq!(opened.problems, [problem]);
    let mut project = opened.project.unwrap();
    project.discard_unsaved().unwrap();
    project.close().unwrap();
    let kept = fs::read(path.join("journal-unused.log")).unwrap();
    assert_eq!(kept, journal);
}

#[test]
fn a_damaged_journal_is_used_up_to_the_damage_and_kept() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let journal = path.join("journal.log");
    let mut project = Project::open(&path).unwrap().project.unwrap();
    for id in 0..3 {
        project
            .record(&[Command::RemoveNote(NoteId::new(id))])
            .unwrap();
    }
    drop(project);
    let text = fs::read_to_string(&journal).unwrap();
    let damaged = text.replace(r#"{"remove":1}"#, r#"{"rem?ve":1}"#);
    assert_ne!(text, damaged);
    fs::write(&journal, &damaged).unwrap();
    let opened = Project::open(&path).unwrap();
    // Later edits may depend on the damaged one.
    assert_eq!(opened.unsaved.unwrap().notes().count(), 2);
    let problem = "The journal is damaged, so the last 2 unsaved changes are missing.";
    assert_eq!(opened.problems, [problem]);
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    drop(project);
    let kept = fs::read_to_string(path.join("journal-unused.log")).unwrap();
    assert_eq!(kept, damaged);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.unwrap().notes().count(), 2);
    assert_eq!(opened.problems, [""; 0]);
}

/// The line of the journal that has these edits.
fn entry(edits: &[&str]) -> String {
    format!(r#"{{"edits":[{}]}}"#, edits.join(","))
}

/// The text of a saved project.
fn text() -> String {
    let folder = Folder::new();
    fs::read_to_string(saved(&folder, &song()).join("project.json")).unwrap()
}

#[test]
fn a_damaged_project_loads_what_is_valid_and_is_not_touched() {
    let text = text();
    let pitch = |value: &str| text.replacen(r#""pitch": 62"#, value, 1);
    // One bad note is skipped.
    for bad in [
        pitch(r#""pitch": 200"#),
        pitch(r#""pitch": -1"#),
        pitch(r#""pitch": "D4""#),
        pitch(r#""colour": 62"#),
        text.replacen(r#""id": 1,"#, r#""id": 0,"#, 1),
        text.replacen(r#""id": 1,"#, r#""id": 18446744073709551615,"#, 1),
        text.replacen(r#""start": 20160"#, r#""start": 1e99"#, 1),
        text.replacen(r#""start": 20160"#, r#""start": 9223372036854775807"#, 1),
    ] {
        assert_ne!(bad, text);
        let opened = open_text(&bad).unwrap();
        let notes: Vec<_> = opened.song.notes().map(|(_, n)| n.pitch).collect();
        assert_eq!(notes, [60, 64], "{bad}");
        assert_eq!(opened.song.tempo().bpm(), 90.0);
        assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
        assert!(opened.project.is_none(), "it must not be saved over");
    }
    // A bad tempo is replaced.
    for bad in ["0.0", "1e999", "\"fast\"", "null"] {
        let bad = text.replacen("90.0", bad, 1);
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.song.tempo(), Song::default().tempo());
        assert_eq!(opened.song.notes().count(), 3);
        assert!(!opened.problems.is_empty());
        assert!(opened.project.is_none());
    }
}

#[test]
fn a_project_cut_short_still_gives_its_whole_notes() {
    let text = text();
    let mut most = 0;
    for cut in 0..text.trim_end().len() {
        match open_text(&text[..cut]) {
            Ok(opened) => {
                let count = opened.song.notes().count();
                assert!(count >= most, "cut at {cut}");
                most = count;
                assert!(!opened.problems.is_empty(), "cut at {cut}");
                assert!(opened.project.is_none(), "cut at {cut}");
            }
            // Too little is left to tell what it is.
            Err(error) => {
                assert!(matches!(error, OpenError::NotAProject), "{error}");
                assert_eq!(most, 0, "cut at {cut}");
            }
        }
    }
    assert_eq!(most, 3);
}

#[test]
fn a_newer_project_is_refused_and_left_alone() {
    for version in ["20", "999999999999999999999999", "19.5"] {
        let newer = text().replacen(r#""version": 18"#, &format!(r#""version": {version}"#), 1);
        // Even if the rest cannot be understood.
        for text in [newer.clone(), newer.replace("\"notes\": [", "\"notes\": <")] {
            let error = open_text(&text).err().unwrap();
            assert!(matches!(error, OpenError::Newer), "{version}: {error}");
        }
    }
    let error = OpenError::Newer.to_string();
    assert!(error.contains("newer version of Echea"), "{error}");
}

#[test]
fn a_newer_journal_is_kept_but_not_used() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project
        .record(&[Command::RemoveNote(NoteId::new(0))])
        .unwrap();
    drop(project);
    let journal = path.join("journal.log");
    let text = fs::read_to_string(&journal).unwrap();
    fs::write(&journal, text.replacen(":20,", ":21,", 1)).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved, None);
    assert!(
        opened.problems[0].contains("newer"),
        "{:?}",
        opened.problems
    );
}

#[test]
fn other_things_are_not_projects() {
    let folder = Folder::new();
    let missing = Project::open(&folder.join("Nothing.echea"));
    assert!(matches!(missing, Err(OpenError::NotAProject)));
    let empty = folder.join("Empty.echea");
    fs::create_dir(&empty).unwrap();
    assert!(matches!(Project::open(&empty), Err(OpenError::NotAProject)));
    assert_eq!(contents(&empty), [], "looking must not leave files behind");
    for text in ["", "[]", "{}", "null", "hello", r#"{"version": 1}"#] {
        let opened = open_text(text);
        assert!(matches!(opened, Err(OpenError::NotAProject)), "{text}");
    }
}

#[test]
fn a_project_can_only_be_open_once() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let first = Project::open(&path).unwrap();
    assert!(matches!(Project::open(&path), Err(OpenError::InUse)));
    let again = create(&path, &song());
    assert!(matches!(again, Err(OpenError::InUse)));
    // A copy of the file, for writing to the disk, does not keep it open.
    let project = first.project.unwrap();
    let copy = project.journal().unwrap();
    project.close().unwrap();
    assert!(Project::open(&path).is_ok());
    drop(copy);
}

#[test]
fn saving_over_another_project_replaces_it() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project
        .record(&[Command::RemoveNote(NoteId::new(0))])
        .unwrap();
    drop(project);
    let new = Random(99).song();
    drop(create(&path, &new).unwrap());
    let opened = Project::open(&path).unwrap();
    assert_eq!((opened.song, opened.unsaved), (new, None));
}

#[cfg(unix)]
#[test]
fn a_project_that_cannot_be_written_is_opened_as_a_copy() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mode = |mode| fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
    mode(0o555);
    let probe = fs::write(path.join("probe"), "");
    let opened = Project::open(&path);
    mode(0o755);
    if probe.is_ok() {
        return; // This user may write anywhere.
    }
    let opened = opened.unwrap();
    assert_eq!(opened.song, song());
    assert!(opened.project.is_none());
    assert_eq!(opened.problems.len(), 1);
}

#[cfg(unix)]
#[test]
fn unsaved_edits_are_found_where_nothing_can_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let edit = Command::RemoveNote(NoteId::new(0));
    project.record(std::slice::from_ref(&edit)).unwrap();
    drop(project);
    let mode = |file, folder| {
        let mode = fs::Permissions::from_mode;
        fs::set_permissions(path.join("journal.log"), mode(file)).unwrap();
        fs::set_permissions(&path, mode(folder)).unwrap();
    };
    mode(0o444, 0o555);
    let probe = fs::write(path.join("probe"), "");
    let opened = Project::open(&path);
    mode(0o644, 0o755);
    if probe.is_ok() {
        return; // This user may write anywhere.
    }
    let opened = opened.unwrap();
    assert!(opened.project.is_none());
    let mut edited = song();
    edited.apply(edit).unwrap();
    assert_eq!((opened.song, opened.unsaved), (song(), Some(edited)));
}

/// Changes a few bytes in ways that files really get damaged.
fn damage(random: &mut Random, bytes: &mut Vec<u8>) {
    for _ in 0..=random.below(4) {
        if bytes.is_empty() {
            return;
        }
        let at = random.below(bytes.len() as u64) as usize;
        let end = (at + random.below(40) as usize).min(bytes.len());
        match random.below(6) {
            0 => bytes[at] = random.below(256) as u8,
            1 => bytes[at] = b"0123456789-+.eE\"{}[]:,\n"[random.below(23) as usize],
            2 => drop(bytes.drain(at..end)),
            3 => bytes[at..end].fill(0),
            4 => {
                let piece = bytes[at..end].to_vec();
                let to = random.below(bytes.len() as u64) as usize;
                bytes.splice(to..to, piece);
            }
            _ => bytes.truncate(at),
        }
    }
}

#[test]
fn random_damage_never_breaks_anything() {
    let mut random = Random(0xABCD_EF01_2345_6789);
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (file, journal) = (path.join("project.json"), path.join("journal.log"));
    let mut recovered = 0;
    for round in 0..3000 {
        if round % 50 == 0 {
            let _ = fs::remove_dir_all(&path);
            let song = random.song();
            let mut project = create(&path, &song).unwrap();
            let mut history = History::new(song);
            random.edit(&mut history, 20);
            project.record(&history.take_changes()).unwrap();
        }
        let (good_file, good_journal) = (fs::read(&file).unwrap(), fs::read(&journal).unwrap());
        let (mut bad_file, mut bad_journal) = (good_file.clone(), good_journal.clone());
        match round % 3 {
            0 => damage(&mut random, &mut bad_file),
            1 => damage(&mut random, &mut bad_journal),
            _ => {
                damage(&mut random, &mut bad_file);
                damage(&mut random, &mut bad_journal);
            }
        }
        fs::write(&file, &bad_file).unwrap();
        fs::write(&journal, &bad_journal).unwrap();
        if let Ok(opened) = Project::open(&path) {
            recovered += 1;
            for song in [Some(opened.song), opened.unsaved].into_iter().flatten() {
                // Whatever was loaded can be edited and saved again. Saving
                // waits for the disk, so only some are saved.
                let mut edited = song.clone();
                let id = edited.new_note_id();
                let clip = edited.new_clip_id();
                let times = ClipTimes::new(Song::LONGEST - STEP, STEP);
                let new = Clip::new(times).with_notes([(id, note(127, 0))]);
                let (id, track) = edited.tracks().next().unwrap();
                let add = if track.is_sound() {
                    let sound = common::sound("85944171f73967e8.wav", 64);
                    let times = SoundTimes::whole(Song::LONGEST - 1, &sound);
                    Command::AddSoundClip(id, clip, Box::new(SoundClip { sound, times }))
                } else {
                    Command::AddClip(id, clip, Box::new(new))
                };
                edited.apply(add).unwrap();
                if round % 30 > 2 {
                    continue;
                }
                let copy = folder.join("Copy.echea");
                create(&copy, &edited).unwrap().close().unwrap();
                assert_eq!(Project::open(&copy).unwrap().song, edited);
            }
        }
        assert_eq!(fs::read(&file).unwrap(), bad_file, "opening changed it");
        assert_eq!(fs::read(&journal).unwrap(), bad_journal);
        fs::write(&file, good_file).unwrap();
        fs::write(&journal, good_journal).unwrap();
    }
    assert!(recovered > 1000, "{recovered}");
}

/// Every file in a folder and what is in it, without following links.
#[cfg(unix)]
fn files_and_links(folder: &Path) -> Vec<(String, Option<Vec<u8>>)> {
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let plain = entry.file_type().unwrap().is_file();
            let name = entry.file_name().into_string().unwrap();
            (name, plain.then(|| fs::read(entry.path()).unwrap()))
        })
        .collect();
    files.sort();
    files
}

#[cfg(unix)]
#[test]
fn links_in_a_project_are_refused_and_what_they_lead_to_is_untouched() {
    use std::os::unix::fs::symlink;
    let project_text = {
        let folder = Folder::new();
        fs::read(saved(&folder, &song()).join("project.json")).unwrap()
    };
    // Without a line break, with some, and a real song.
    for text in [&b"My diary"[..], b"My\ndiary\n", b"", &project_text] {
        for name in ["project.json", "journal.log"] {
            let folder = Folder::new();
            let path = saved(&folder, &song());
            let diary = folder.join("diary.txt");
            fs::write(&diary, text).unwrap();
            let _ = fs::remove_file(path.join(name));
            symlink(&diary, path.join(name)).unwrap();
            let before = files_and_links(&path);

            let message = Project::open(&path).err().unwrap().to_string();
            assert!(message.contains(name), "{message}");
            assert!(message.contains("not an ordinary file"), "{message}");
            let _ = Project::open_made_with(&path, &Song::default());
            assert_eq!(files_and_links(&path), before);
            assert_eq!(fs::read(&diary).unwrap(), text);

            // Saving over it is refused, or replaces only the link.
            let _ = create(&path, &song());
            assert_eq!(fs::read(&diary).unwrap(), text);
        }

        let folder = Folder::new();
        let path = saved(&folder, &song());
        let diary = folder.join("diary.txt");
        fs::write(&diary, text).unwrap();
        symlink(&diary, path.join("project.json.new")).unwrap();
        let mut project = Project::open(&path).unwrap().project.unwrap();
        let mut edited = song();
        edited.apply(Command::RemoveNote(NoteId::new(0))).unwrap();
        project.save(&edited).unwrap();
        project.close().unwrap();
        assert_eq!(fs::read(&diary).unwrap(), text);
        assert!(
            fs::symlink_metadata(path.join("project.json"))
                .unwrap()
                .is_file()
        );
        assert_eq!(Project::open(&path).unwrap().song, edited);
    }
}

/// A hard link is an ordinary file, but writing to it would change the other one.
#[cfg(unix)]
#[test]
fn a_journal_that_is_also_another_file_is_refused() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let diary = folder.join("diary.txt");
    fs::write(&diary, "My diary").unwrap();
    fs::hard_link(&diary, path.join("journal.log")).unwrap();
    let message = Project::open(&path).err().unwrap().to_string();
    assert!(message.contains("journal.log"), "{message}");
    assert!(Project::open_made_with(&path, &song()).is_err());
    assert!(create(&path, &Song::default()).is_err());
    assert_eq!(fs::read(&diary).unwrap(), b"My diary");

    // The song itself is only ever read or replaced, so a backup made of hard
    // links can be opened, and is not changed by saving the original.
    fs::remove_file(path.join("journal.log")).unwrap();
    let backup = folder.join("backup.json");
    fs::hard_link(path.join("project.json"), &backup).unwrap();
    let before = fs::read(&backup).unwrap();
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.save(&Song::default()).unwrap();
    assert_eq!(fs::read(&backup).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn a_link_to_nothing_is_refused_too() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let target = folder.join("new.txt");
    std::os::unix::fs::symlink(&target, path.join("journal.log")).unwrap();
    assert!(Project::open(&path).is_err());
    assert!(!target.exists());
    assert!(fs::symlink_metadata(path.join("journal.log")).is_ok());
}

#[cfg(unix)]
#[test]
fn a_named_pipe_does_not_make_anyone_wait() {
    for name in ["project.json", "journal.log", "project.json.new"] {
        let folder = Folder::new();
        let path = saved(&folder, &song());
        let _ = fs::remove_file(path.join(name));
        let made = std::process::Command::new("mkfifo")
            .arg(path.join(name))
            .status();
        assert!(made.unwrap().success());
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let opened = Project::open(&path);
            let saved = opened.map(|opened| opened.project.unwrap().save(&song()));
            done.send(matches!(saved, Ok(Ok(())))).unwrap();
        });
        let worked = wait.recv_timeout(std::time::Duration::from_secs(10));
        // The last is only a leftover, so it is replaced.
        assert_eq!(worked, Ok(name == "project.json.new"), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_to_a_project_can_be_opened() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let link = folder.join("Link.echea");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let opened = Project::open(&link).unwrap();
    assert_eq!(opened.song, song());
    assert!(opened.project.unwrap().is_in_place());
}

#[test]
fn files_that_are_far_too_big_are_refused_and_left_alone() {
    for (name, megabytes) in [("project.json", 65), ("journal.log", 33)] {
        let folder = Folder::new();
        let path = saved(&folder, &song());
        // This takes no space on most disks.
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join(name))
            .unwrap();
        file.set_len(megabytes << 20).unwrap();
        let message = Project::open(&path).err().unwrap().to_string();
        assert!(message.contains(name), "{message}");
        assert!(message.contains("too big"), "{message}");
        assert_eq!(file.metadata().unwrap().len(), megabytes << 20);
    }
}

#[test]
fn a_journal_cannot_add_far_too_many_notes() {
    let folder = Folder::new();
    let path = saved(&folder, &Song::default());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let edits: Vec<_> = (0..20_000)
        .map(|i| {
            let mut note = note((i % 100) as u8, 0);
            (note.start, note.length) = (i / 100, 1);
            Command::AddNote(first_clip(), NoteId::new(i as u64), note)
        })
        .collect();
    for edit in edits.chunks(4) {
        project.record(edit).unwrap();
    }
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.unwrap().notes().count(), Song::MOST_NOTES);
    assert!(
        opened.problems[0].contains(" 904 "),
        "{:?}",
        opened.problems
    );
    opened.project.unwrap().keep_unsaved().unwrap();
    assert!(path.join("journal-unused.log").exists());
}

#[test]
fn an_endless_journal_stops_before_it_cannot_be_read() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let tempo = |bpm: f64| Command::SetTempo(Tempo::new(bpm).unwrap());
    let edits: Vec<_> = (0..100_000)
        .map(|i| tempo(100.123_456_789 + f64::from(i % 90)))
        .collect();
    let refused = (0..100).any(|_| project.record(&edits).is_err());
    assert!(refused);
    // Saving still works, and makes room again.
    let mut edited = song();
    edited.apply(tempo(150.0)).unwrap();
    project.save(&edited).unwrap();
    project.record(&[tempo(151.0)]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.song, edited);
    assert_eq!(opened.unsaved.unwrap().tempo().bpm(), 151.0);
}

/// What a list from the first version of the app says: the tempo, the next note
/// id, then every note.
fn listed(song: &Song) -> String {
    let next = song.new_note_id().number();
    let mut text = format!("{} {next}\n", song.tempo().bpm());
    for (id, n) in song.notes() {
        let id = id.number();
        text += &format!("{id} {} {} {} {}\n", n.pitch, n.start, n.length, n.velocity);
    }
    text
}

/// `version-1` was written by the last version of the app without tracks,
/// commit 1bd9fa0. The project crashed with unsaved edits, and the lists say what
/// it held.
#[test]
fn a_project_from_before_tracks_still_opens() {
    const PROJECT: &str = include_str!("version-1/Song.freeq/project.json");
    const JOURNAL: &str = include_str!("version-1/Song.freeq/journal.log");
    let (_folder, path) = project_with([PROJECT, JOURNAL]);

    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    let mut song = opened.unsaved.unwrap();
    assert_eq!(listed(&opened.song), include_str!("version-1/saved.txt"));
    assert_eq!(listed(&song), include_str!("version-1/unsaved.txt"));
    let tracks: Vec<_> = song.tracks().collect();
    let empty = Song::default();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].0, TrackId::new(0));
    assert_eq!(tracks[0].1.info(), empty.tracks().next().unwrap().1.info());

    // New edits of every kind follow the old ones in the same journal.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    let (id, clip) = (song.new_track_id(), song.new_clip_id());
    let track = new_track(&song);
    for edit in [
        Command::AddTrack(id, 0, Box::new(track)),
        Command::AddNote(clip, song.new_note_id(), note(60, 0)),
        Command::MoveTrack(id, 1),
        Command::SetControl(first_synth(), ControlId(30), Some(800.0)),
        Command::SetPreset(first_synth(), Some(PresetId(2))),
    ] {
        project.record(std::slice::from_ref(&edit)).unwrap();
        song.apply(edit).unwrap();
    }
    drop(project);
    let text = fs::read_to_string(path.join("journal.log")).unwrap();
    assert!(text.starts_with(JOURNAL), "the old lines are still there");
    assert_eq!(
        fs::read_to_string(path.join("project.json")).unwrap(),
        PROJECT,
        "only saving changes the file"
    );
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved.as_ref(), Some(&song));

    let mut project = opened.project.unwrap();
    project.save(&song).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!((opened.song, opened.unsaved), (song, None));
}

#[test]
fn every_volume_comes_back_exactly() {
    let mut random = Random(0x0F1E_2D3C_4B5A_6978);
    let folder = Folder::new();
    let path = saved(&folder, &Song::default());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut history = History::default();
    let mut volumes = Vec::new();
    for _ in 0..100_000 {
        // Any bits that make a volume.
        let volume_db = loop {
            let volume = f32::from_bits(random.below(1 << 32) as u32);
            if (TrackInfo::SILENT_DB..=TrackInfo::LOUDEST_DB).contains(&volume) {
                break volume;
            }
        };
        volumes.push(volume_db + 0.0);
        let song = history.song();
        let info = song.track(TrackId::new(0)).unwrap().info().clone();
        let change = Command::ChangeTrack(TrackId::new(0), TrackInfo { volume_db, ..info });
        history.apply(change).unwrap();
    }
    let read = |song: &Song| -> Vec<u32> {
        let volumes = song.tracks().map(|(_, track)| track.info().volume_db);
        volumes.map(f32::to_bits).collect()
    };
    // Through the journal, by looking at each line as if it were the last.
    project.record(&history.take_changes()).unwrap();
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let written = journal.split("\"volume_db\":").skip(1);
    assert_eq!(written.clone().count(), volumes.len());
    for (text, volume) in written.zip(&volumes) {
        let (text, _) = text.split_once(',').unwrap();
        let read: f32 = serde_json::from_str(text).unwrap();
        assert_eq!(read.to_bits(), volume.to_bits(), "{text}");
    }
    let opened = Project::open(&path).unwrap();
    let last = volumes.last().unwrap().to_bits();
    assert_eq!(read(&opened.unsaved.unwrap()), [last]);

    // Through the file, as many at a time as a song can have.
    let path = folder.join("Volumes.echea");
    for volumes in volumes.chunks(Song::MOST_TRACKS).take(40) {
        let tracks = volumes.iter().zip(0..).map(|(volume_db, number)| {
            let info = TrackInfo {
                name: "Track".into(),
                color: 0,
                volume_db: *volume_db,
                pan: 0.0,
                muted: false,
                output: 0,
            };
            (
                TrackId::new(number),
                Track::new(info, DeviceId::new(number)),
            )
        });
        let mut tracks = tracks.collect::<Vec<_>>().into_iter();
        let (id, first) = tracks.next().unwrap();
        let mut song = Song::with_track(id, first).unwrap();
        for (id, track) in tracks {
            let add = Command::AddTrack(id, usize::MAX, Box::new(track));
            song.apply(add).unwrap();
        }
        let _ = fs::remove_dir_all(&path);
        create(&path, &song).unwrap().close().unwrap();
        let bits: Vec<_> = volumes.iter().map(|volume| volume.to_bits()).collect();
        assert_eq!(read(&Project::open(&path).unwrap().song), bits);
    }
}

/// Three tracks with two notes each. Each track's notes have a pitch of 10 times
/// its number, an instrument of its own, and names that look like parts of the file.
fn three_tracks() -> Song {
    let mut song = Song::default();
    let names = ["{\"lanes\": [{", "}]\\\"} \"notes\"", "Süß \"loop_length\""];
    for ((number, name), kind) in (0..).zip(names).zip(KINDS) {
        if number > 0 {
            let track = new_track(&song).with_kind(kind);
            let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
            song.apply(add).unwrap();
        }
        let (id, track) = song.tracks().last().unwrap();
        let clip = track.clips().next().unwrap().0;
        let info = TrackInfo {
            name: name.into(),
            volume_db: -1.5,
            pan: 0.25,
            muted: number == 1,
            ..track.info().clone()
        };
        let synth = track.instrument().0;
        song.apply(Command::ChangeTrack(id, info)).unwrap();
        for control in 0..2 {
            let value = Some(f32::from(number) + 0.5);
            song.apply(Command::SetControl(synth, ControlId(control), value))
                .unwrap();
        }
        let preset = PresetId(number.into());
        song.apply(Command::SetPreset(synth, Some(preset))).unwrap();
        // None on the first track, one on the second, and two on the last.
        for (kind, on) in EFFECTS
            .into_iter()
            .zip([number == 1, false])
            .take(number.into())
        {
            let effect = song.new_device_id();
            let new = Box::new(Effect::new(kind).with_on(on));
            for command in [
                Command::AddEffect(Chain::Track(id), effect, usize::MAX, new),
                Command::SetControl(effect, ControlId(3), Some(45.0)),
                Command::SetPreset(effect, Some(preset)),
            ] {
                song.apply(command).unwrap();
            }
        }
        for start in 0..2 {
            let id = song.new_note_id();
            let note = note(10 * number, start);
            song.apply(Command::AddNote(clip, id, note)).unwrap();
        }
    }
    song
}

#[test]
fn a_song_cut_short_keeps_its_notes_in_the_right_tracks() {
    let folder = Folder::new();
    let song = three_tracks();
    let pretty = fs::read_to_string(saved(&folder, &song).join("project.json")).unwrap();
    let one_line = pretty.lines().map(str::trim_start).collect::<String>();
    let usual = Sound::default();
    for text in [pretty, one_line] {
        let (mut most, mut controls, mut effects) = (0, 0, 0);
        for cut in (0..text.trim_end().len()).filter(|cut| text.is_char_boundary(*cut)) {
            let Ok(opened) = open_text(&text[..cut]) else {
                assert_eq!(most, 0, "cut at {cut}");
                continue;
            };
            assert!(opened.project.is_none(), "cut at {cut}");
            let mut count = 0;
            let mut whole_effects = 0;
            for (id, track) in opened.song.tracks() {
                for (effect_id, effect) in track.effects() {
                    let mut others = song.track(id).unwrap().effects();
                    let other = others.find(|(other, _)| *other == effect_id).unwrap().1;
                    assert_eq!(
                        (effect.kind(), effect.is_on()),
                        (other.kind(), other.is_on())
                    );
                    assert_eq!(effect.sound().preset(), other.sound().preset());
                    if effect == other {
                        whole_effects += 1;
                    } else {
                        assert_eq!(effect.sound().controls().count(), 0, "cut at {cut}");
                    }
                }
                let sound = track.instrument().1;
                let whole = song.track(id).unwrap().instrument().1;
                assert!(
                    sound == whole || sound.controls().count() == 0,
                    "cut at {cut}"
                );
                let kind = song.track(id).unwrap().kind();
                assert!(
                    track.kind() == kind || (track.kind(), sound) == (Track::SYNTH, &usual),
                    "cut at {cut}"
                );
                controls = controls.max(id.number() * 2 + sound.controls().count() as u64);
                let notes = track.clips().flat_map(|(_, clip)| clip.notes());
                for (_, note) in notes {
                    assert_eq!(u64::from(note.pitch), 10 * id.number(), "cut at {cut}");
                    assert_eq!(track.info(), song.track(id).unwrap().info());
                    count += 1;
                }
            }
            assert!(count >= most && whole_effects >= effects, "cut at {cut}");
            (most, effects) = (count, whole_effects);
        }
        assert_eq!((most, controls, effects), (6, 6, 3));
        // Only the ending is missing.
        let opened = open_text(text.trim_end().strip_suffix('}').unwrap()).unwrap();
        assert_eq!(opened.song, song);
    }
}

fn kinds(song: &Song) -> Vec<&str> {
    song.tracks().map(|(_, track)| track.kind()).collect()
}

fn sounds(song: &Song) -> Vec<&Sound> {
    song.tracks().map(|(_, t)| t.instrument().1).collect()
}

#[test]
fn damage_to_a_sound_is_explained_and_loses_only_that_part() {
    let folder = Folder::new();
    let song = three_tracks();
    let text = fs::read_to_string(saved(&folder, &song).join("project.json")).unwrap();
    let first = sounds(&song)[0];
    let without = |control: Option<u32>, preset: bool| {
        let mut sound = first.clone();
        if let Some(control) = control {
            sound.set_control(ControlId(control), None).unwrap();
        }
        if preset {
            sound.set_preset(None);
        }
        sound
    };
    let mut no_controls = without(Some(0), false);
    no_controls.set_control(ControlId(1), None).unwrap();
    // Each is only changed in the first track.
    for (good, bad, problem, left) in [
        (
            r#""preset": 0"#,
            r#""preset": -1"#,
            "preset",
            without(None, true),
        ),
        (
            r#""preset": 0"#,
            r#""preset": 4294967296"#,
            "preset",
            without(None, true),
        ),
        (
            r#""preset": 0"#,
            r#""reset": 0"#,
            "preset",
            without(None, true),
        ),
        (
            r#""1": 0.5"#,
            r#""1": 1e39"#,
            "1 control",
            without(Some(1), false),
        ),
        (
            r#""1": 0.5"#,
            r#""1": null"#,
            "1 control",
            without(Some(1), false),
        ),
        (
            r#""1": 0.5"#,
            r#""1": "a""#,
            "1 control",
            without(Some(1), false),
        ),
        (
            r#""1": 0.5"#,
            r#""one": 0.5"#,
            "1 control",
            without(Some(1), false),
        ),
        (
            r#""1": 0.5"#,
            r#""-1": 0.5"#,
            "1 control",
            without(Some(1), false),
        ),
        (
            r#""controls": {"#,
            r#""control": {"#,
            "controls",
            no_controls,
        ),
        (
            r#""freequency.synth""#,
            r#""""#,
            "instrument",
            Sound::default(),
        ),
        (
            r#""freequency.synth""#,
            r#""two\nlines""#,
            "instrument",
            Sound::default(),
        ),
        (r#""freequency.synth""#, "5", "instrument", Sound::default()),
        (r#""type""#, r#""kind""#, "instrument", Sound::default()),
        (r#""instrument""#, r#""piano""#, "missing", Sound::default()),
    ] {
        let bad = text.replacen(good, bad, 1);
        assert_ne!(bad, text, "{good}");
        let opened = open_text(&bad).unwrap();
        let problems = &opened.problems;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(problem), "{problems:?}");
        assert!(opened.project.is_none(), "it must not be saved over");
        let sounds = sounds(&opened.song);
        assert_eq!(sounds[0], &left, "{bad}");
        assert_eq!(sounds[1..], self::sounds(&song)[1..]);
        assert_eq!(kinds(&opened.song), KINDS, "{bad}");
        assert!(opened.song.notes().eq(song.notes()), "{bad}");
    }
    // Far more controls than a sound can have.
    let many: Vec<_> = (0..5_000).map(|id| format!("\"{id}\": 1")).collect();
    let many = format!("\"controls\": {{ {}, ", many.join(","));
    let opened = open_text(&text.replacen(r#""controls": {"#, &many, 1)).unwrap();
    assert_eq!(
        sounds(&opened.song)[0].controls().count(),
        Sound::MOST_CONTROLS
    );
    assert_eq!(opened.problems.len(), 1);
}

/// Turns what version 3 wrote into what the app wrote when it had tracks, but did not
/// store how they sound.
fn without_sounds(text: &str) -> String {
    let text = text.replacen("\"version\": 3", "\"version\": 2", 1);
    let mut lines = text.lines().peekable();
    let mut old = String::new();
    while let Some(line) = lines.next() {
        if line.contains("\"instrument\": {") {
            while lines.next_if(|line| !line.contains("\"parent\"")).is_some() {}
        } else if !line.contains("\"next_device_id\"") {
            old += line;
            old += "\n";
        }
    }
    assert!(!old.contains("controls"), "{old}");
    old
}

#[test]
fn a_project_from_before_sounds_still_opens() {
    let old = without_sounds(include_str!("version-3/Song.freeq/project.json"));
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("project.json"), &old).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(sounds(&opened.song), [&Sound::default(); 2]);
    assert_eq!(kinds(&opened.song), [Track::SYNTH; 2]);
    let (expected, edits) = song_from_version_3();
    assert!(opened.song.notes().eq(expected.notes()));
    assert_eq!(opened.song.loop_range(), Song::default().loop_range());

    // Its journal also has a track without a sound.
    let mut song = opened.song;
    let mut project = opened.project.unwrap();
    let nothing = Command::SetTempo(song.tempo());
    project.record(&[nothing]).unwrap();
    drop(project);
    let journal = path.join("journal.log");
    let text = fs::read_to_string(&journal).unwrap();
    let start = text.lines().next().unwrap().replacen(":8,", ":2,", 1);
    let mut lines = include_str!("version-3/Song.freeq/journal.log")
        .lines()
        .skip(1);
    let (add_track, add_note) = (lines.next().unwrap(), lines.next().unwrap());
    let from = add_track.find("\"instrument\":").unwrap();
    let to = add_track.find("\"parent\"").unwrap();
    let add_track = format!("{}{}", &add_track[..from], &add_track[to..]);
    fs::write(&journal, format!("{start}\n{add_track}\n{add_note}\n")).unwrap();
    let synth = song.new_device_id();
    for edit in edits.into_iter().take(2) {
        song.apply(edit).unwrap();
    }
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved.as_ref(), Some(&song));

    // New edits follow in the same journal, and use that track's instrument.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    for edit in [
        Command::SetControl(synth, ControlId(30), Some(800.0)),
        Command::SetPreset(synth, Some(PresetId(2))),
    ] {
        song.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
    }
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved, Some(song));

    // Cut short, it says nothing of sounds or the loop, because it never had them.
    let opened = open_text(old.trim_end().strip_suffix('}').unwrap()).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert_eq!(opened.song.tracks().count(), 2);
}

#[test]
fn sounds_are_written_in_a_form_that_people_can_read() {
    let mut song = Song::default();
    let edits = [
        Command::SetControl(first_synth(), ControlId(30), Some(800.0)),
        Command::SetControl(first_synth(), ControlId(13), Some(-3.1)),
        Command::SetPreset(first_synth(), Some(PresetId(2))),
        Command::SetControl(first_synth(), ControlId(7), None),
        Command::SetPreset(first_synth(), None),
    ];
    let folder = Folder::new();
    let path = saved(&folder, &song);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.record(&edits).unwrap();
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let lines: Vec<_> = journal.lines().skip(1).collect();
    assert_eq!(
        lines,
        [entry(&[
            r#"{"control":[0,30,800.0]}"#,
            r#"{"control":[0,13,-3.1]}"#,
            r#"{"preset":[0,2]}"#,
            r#"{"control":[0,7,null]}"#,
            r#"{"preset":[0,null]}"#,
        ])]
    );
    for edit in edits.into_iter().take(3) {
        song.apply(edit).unwrap();
    }
    let path = folder.join("Other.echea");
    create(&path, &song).unwrap().close().unwrap();
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let expected = r#""preset": 2,
        "controls": {
          "13": -3.1,
          "30": 800.0
        }"#;
    assert!(text.contains(expected), "{text}");
}

#[test]
fn every_control_value_comes_back_exactly() {
    let mut random = Random(0x1122_3344_5566_7788);
    let folder = Folder::new();
    let path = saved(&folder, &Song::default());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut value = || loop {
        let value = f32::from_bits(random.below(1 << 32) as u32);
        if value.is_finite() {
            return value + 0.0;
        }
    };
    let bits = |song: &Song| -> Vec<u32> {
        let controls = sounds(song).into_iter().flat_map(Sound::controls);
        controls.map(|(_, value)| value.to_bits()).collect()
    };
    let mut song = Song::default();
    let copy = folder.join("Copy.echea");
    // As many as a sound can have, 100 times.
    for round in 0..100 {
        let edits = (0..Sound::MOST_CONTROLS as u32)
            .map(|id| Command::SetControl(first_synth(), ControlId(id), Some(value())));
        let edits: Vec<_> = edits.collect();
        for edit in &edits {
            song.apply(edit.clone()).unwrap();
        }
        project.record(&edits).unwrap();
        let _ = fs::remove_dir_all(&copy);
        create(&copy, &song).unwrap().close().unwrap();
        let opened = Project::open(&copy).unwrap();
        assert!(bits(&opened.song) == bits(&song), "round {round}");
        assert_eq!(opened.problems, [""; 0]);
        // The journal only ever leads to its last values, so look at each round.
        let journal = fs::read_to_string(path.join("journal.log")).unwrap();
        let last = journal.lines().last().unwrap().rsplit("{\"control\":");
        let last = last.take(edits.len()).map(|text| {
            let text = text.split_once(']').unwrap().0.rsplit_once(',').unwrap().1;
            serde_json::from_str::<f32>(text).unwrap().to_bits()
        });
        let last: Vec<_> = last.collect();
        assert!(last.iter().rev().eq(&bits(&song)), "round {round}");
    }
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert!(bits(&opened.unsaved.unwrap()) == bits(&song));
}

#[test]
fn damage_to_a_track_never_loses_its_notes() {
    let folder = Folder::new();
    let song = three_tracks();
    let text = fs::read_to_string(saved(&folder, &song).join("project.json")).unwrap();
    // Each is only changed in the first track, unless it says otherwise.
    for (good, bad, problem) in [
        (r#""name": "{"#, r#""name": 5, "x": "{"#, "name"),
        (r#""name": "{"#, r#""name": "\n{"#, "name"),
        (r#""color": 0"#, r#""color": 8"#, "colour"),
        (r#""color": 0"#, r#""color": -1"#, "colour"),
        (r#""volume_db": -1.5"#, r#""volume_db": 7"#, "volume"),
        (r#""volume_db": -1.5"#, r#""volume_db": 1e99"#, "volume"),
        (r#""volume_db": -1.5"#, r#""volume_db": null"#, "volume"),
        (r#""pan": 0.25"#, r#""pan": 1.5"#, "pan"),
        (r#""pan": 0.25"#, r#""pan": null"#, "pan"),
        (r#""pan": 0.25"#, r#""pam": 0.25"#, "pan"),
        (r#""muted": false"#, r#""muted": "no""#, "mute"),
        (r#""parent": null"#, r#""parent": 1"#, "not known"),
        (r#""output": "main""#, r#""output": "drums""#, "not known"),
        (r#""active_lane": 0"#, r#""active_lane": 1"#, "not known"),
        (r#""slots": []"#, r#""slots": [{}]"#, "not known"),
        (r#""scenes": []"#, r#""scenes": [{}]"#, "not known"),
        (
            r#""loop_length": 645120"#,
            r#""loop_length": 1"#,
            "damaged times",
        ),
    ] {
        let bad = text.replacen(good, bad, 1);
        assert_ne!(bad, text, "{good}");
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
        assert!(
            opened.problems[0].contains(problem),
            "{:?}",
            opened.problems
        );
        assert!(opened.project.is_none(), "it must not be saved over");
        assert_eq!(opened.song.tracks().count(), 3);
        assert!(opened.song.notes().eq(song.notes()), "{bad}");
        assert_eq!(sounds(&opened.song), sounds(&song), "{bad}");
        assert_eq!(kinds(&opened.song), KINDS, "{bad}");
    }
    // Numbers that are missing or used twice, of a track, an instrument and a clip.
    for indent in [6, 8, 14] {
        let id = |number| format!("\n{}\"id\": {number},", " ".repeat(indent));
        for bad in [id("0"), id("-1"), id("9007199254740992"), id("null")] {
            let bad = text.replacen(&id("1"), &bad, 1);
            assert_ne!(bad, text);
            let opened = open_text(&bad).unwrap();
            assert!(
                opened.problems[0].contains("damaged number"),
                "{:?}",
                opened.problems
            );
            assert!(opened.project.is_none());
            assert_eq!(opened.song.tracks().count(), 3);
            assert!(opened.song.notes().eq(song.notes()), "{bad}");
            assert_eq!(sounds(&opened.song), sounds(&song), "{bad}");
            assert_eq!(kinds(&opened.song), KINDS, "{bad}");
        }
    }
    // The start of the second track, so that where it begins is hard to see.
    let second = text.match_indices("\n    {\n").nth(1).unwrap().0 + 5;
    let lanes = text.match_indices("\"lanes\": ").nth(1).unwrap().0;
    for at in [second, lanes] {
        let mut bad = text.clone();
        bad.replace_range(at..=at, "#");
        let opened = open_text(&bad).unwrap();
        assert!(opened.project.is_none());
        let pitches = opened.song.tracks().map(|(_, track)| {
            let notes = track.clips().flat_map(|(_, clip)| clip.notes());
            notes.map(|(_, note)| note.pitch).collect::<Vec<_>>()
        });
        let pitches: Vec<_> = pitches.collect();
        assert_eq!(pitches, [[0, 0], [10, 10], [20, 20]], "{bad}");
        assert_eq!(sounds(&opened.song), sounds(&song), "{bad}");
        assert_eq!(kinds(&opened.song), KINDS, "{bad}");
    }
    // Without any tracks at all.
    for bad in [
        r#"{"format":"freequency","version":5,"tempo":90,"loop":L}"#,
        r#"{"format":"freequency","version":5,"tempo":90,"loop":L,"scenes":[],"tracks":[]}"#,
        r#"{"format":"freequency","version":5,"tempo":90,"loop":L,"scenes":[],"tracks":5}"#,
    ] {
        let bad = &bad.replace('L', r#"{"start":0,"length":645120,"on":true}"#);
        let opened = open_text(bad).unwrap();
        assert_eq!(opened.song.tracks().count(), 1);
        assert_eq!(opened.problems.len(), 1, "{bad}: {:?}", opened.problems);
        assert!(opened.project.is_none());
    }
}

#[test]
fn a_file_with_far_too_many_tracks_opens_with_some_of_them() {
    let folder = Folder::new();
    let path = saved(&folder, &Song::default());
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let text = text.lines().map(str::trim_start).collect::<String>();
    let start = text.find(r#"{"id""#).unwrap();
    let (before, track) = text.split_at(start);
    let track = track.strip_suffix("]}").unwrap();
    let tracks: Vec<_> = (0..2_000)
        .map(|id| {
            let note = format!(r#"{{"id":{id},"pitch":60,"start":0,"length":1,"velocity":1}}"#);
            let track = track.replace(r#""notes": []"#, &format!(r#""notes": [{note}]"#));
            let track = track.replacen(r#""id": 0"#, &format!(r#""id": {id}"#), 1);
            let clip = format!(r#""clips": [{{"id": {id}"#);
            let instrument = format!(r#""instrument": {{"id": {id}"#);
            let track = track.replacen(r#""instrument": {"id": 0"#, &instrument, 1);
            track.replacen(r#""clips": [{"id": 0"#, &clip, 1)
        })
        .collect();
    let text = format!("{before}{}]}}", tracks.join(","));
    for text in [&text[..], &text[..text.len() - 1]] {
        let opened = open_text(text).unwrap();
        assert_eq!(opened.song.tracks().count(), Song::MOST_TRACKS);
        assert_eq!(opened.song.notes().count(), Song::MOST_TRACKS);
        assert!(opened.problems.len() <= 2, "{}", opened.problems.len());
        let problem = opened.problems.last().unwrap();
        let left_out = (2_000 - Song::MOST_TRACKS).to_string();
        assert!(problem.contains(&left_out), "{problem}");
        assert!(opened.project.is_none(), "the original is not replaced");
    }
}

#[test]
fn tracks_with_very_high_ids_open_as_a_copy() {
    for (name, next) in [
        ("next_track_id", 3),
        ("next_clip_id", 3),
        ("next_device_id", 6),
    ] {
        for high in [1_u64 << 52, (1 << 53) - 1, u64::MAX] {
            let folder = Folder::new();
            let song = three_tracks();
            let text = fs::read_to_string(saved(&folder, &song).join("project.json")).unwrap();
            let bad = text.replacen(
                &format!("\"{name}\": {next}"),
                &format!("\"{name}\": {high}"),
                1,
            );
            assert_ne!(bad, text);
            let opened = open_text(&bad).unwrap();
            assert!(opened.project.is_none());
            assert_eq!(opened.problems.len(), 1);
            // This compares the instruments and effects too.
            assert_eq!(opened.song, song, "only the next ids were high");
            assert_eq!(opened.song.new_track_id(), TrackId::new(3));
            assert_eq!(opened.song.new_clip_id(), ClipId::new(3));
            assert_eq!(opened.song.new_device_id(), DeviceId::new(6));
        }
    }
}

#[test]
fn an_empty_track_does_not_take_the_notes_of_a_damaged_one() {
    let mut song = three_tracks();
    let second = song.tracks().nth(1).unwrap().1.clips().next().unwrap().1;
    let notes: Vec<_> = second.notes().map(|(id, _)| id).collect();
    for id in notes {
        song.apply(Command::RemoveNote(id)).unwrap();
    }
    let folder = Folder::new();
    let text = fs::read_to_string(saved(&folder, &song).join("project.json")).unwrap();
    // The start of the third track, and then the name of its lanes.
    let third = text.match_indices("\n    {\n").nth(2).unwrap().0 + 5;
    let lanes = text.match_indices("\"lanes\": ").nth(2).unwrap().0;
    for at in [third, lanes] {
        let mut bad = text.clone();
        bad.replace_range(at..=at, "#");
        let opened = open_text(&bad).unwrap();
        assert!(opened.project.is_none());
        let counts = opened.song.tracks().map(|(_, track)| {
            let clips = track.clips();
            clips.map(|(_, clip)| clip.notes().count()).sum::<usize>()
        });
        assert_eq!(counts.collect::<Vec<_>>(), [2, 0, 2], "{bad}");
    }
    // Without its last bracket, only the ending is damaged.
    let opened = open_text(text.trim_end().strip_suffix('}').unwrap()).unwrap();
    assert_eq!(opened.song, song);
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    let clips = |song: &Song| -> Vec<_> {
        let clips = song.tracks().flat_map(|(_, track)| track.clips());
        clips.map(|(id, _)| id).collect()
    };
    assert_eq!(clips(&opened.song), clips(&song));
}

/// The song in `version-3`, and the edits that followed its last save.
fn song_from_version_3() -> (Song, Vec<Command>) {
    let mut song = song();
    let (id, synth) = (song.new_track_id(), song.new_device_id());
    let add = Command::AddTrack(id, 0, Box::new(new_track(&song)));
    for command in [
        add,
        Command::SetControl(synth, ControlId(30), Some(800.0)),
        Command::SetPreset(synth, Some(PresetId(2))),
        Command::SetControl(first_synth(), ControlId(13), Some(-3.1)),
    ] {
        song.apply(command).unwrap();
    }
    let (id, clip) = (song.new_track_id(), song.new_clip_id());
    let another = song.new_device_id();
    let edits = vec![
        Command::AddTrack(id, 9, Box::new(new_track(&song))),
        Command::AddNote(clip, song.new_note_id(), note(48, 4)),
        Command::SetControl(another, ControlId(20), Some(0.25)),
        Command::SetPreset(another, Some(PresetId(5))),
        Command::SetControl(synth, ControlId(30), None),
    ];
    (song, edits)
}

/// `version-3` was written by the last version of the app that only had synths, commit
/// d5c8b75, by saving the song and then recording the edits. Then it crashed.
#[test]
fn a_project_from_before_other_instruments_still_opens() {
    let (_folder, path) = old_project(
        [3, 3],
        [
            include_str!("version-3/Song.freeq/project.json"),
            include_str!("version-3/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_3();
    let (opened, mut song) = opens_with(&path, song, edits);
    assert_eq!(kinds(&song), [Track::SYNTH; 3]);

    // A track with another instrument can follow in the same journal.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    let kit = new_track(&song).with_kind(KINDS[1]);
    let add = Command::AddTrack(song.new_track_id(), 0, Box::new(kit));
    song.apply(add.clone()).unwrap();
    project.record(&[add]).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved, Some(song));
}

#[test]
fn an_unknown_instrument_is_kept_with_everything_in_it() {
    let folder = Folder::new();
    let song = three_tracks();
    assert_eq!(kinds(&song), KINDS);
    let path = saved(&folder, &song);
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let again = folder.join("Again.echea");
    let copy = Project::create(&again, &opened.song, &opened.identity, None).unwrap();
    copy.close().unwrap();
    let copy = fs::read_to_string(again.join("project.json")).unwrap();
    assert_eq!(copy, text, "saving it again writes the same");
}

/// `version-4` was written by the last version of the app with one clip in each track, at
/// 8282ba3. It crashed after some edits.
#[test]
fn a_project_from_before_clips_still_opens() {
    let (_folder, path) = old_project(
        [4, 4],
        [
            include_str!("version-4/Song.freeq/project.json"),
            include_str!("version-4/Song.freeq/journal.log"),
        ],
    );

    let (mut song, _) = song_from_version_3();
    let add_track = |song: &mut Song, place, kind| {
        let track = new_track(song).with_kind(kind);
        let add = Command::AddTrack(song.new_track_id(), place, Box::new(track));
        song.apply(add).unwrap();
    };
    let clip = song.new_clip_id();
    add_track(&mut song, 9, KINDS[1]);
    song.apply(Command::AddNote(clip, song.new_note_id(), note(36, 31)))
        .unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);

    let (id, clip, organ) = (
        song.new_track_id(),
        song.new_clip_id(),
        song.new_device_id(),
    );
    add_track(&mut song, 1, KINDS[2]);
    for edit in [
        Command::AddNote(clip, song.new_note_id(), note(48, 4)),
        Command::SetControl(organ, ControlId(20), Some(0.25)),
        Command::SetPreset(organ, Some(PresetId(5))),
        Command::MoveTrack(id, 0),
    ] {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved.as_ref(), Some(&song));

    // Edits to clips can follow in the same journal, and it saves again.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    for edit in clip_edits(&song, id, clip) {
        song.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
    }
    drop(project);
    recovers_and_saves(&path, song);
}

/// One of each edit to clips and the loop. `clip` is the only one in `track`.
fn clip_edits(song: &Song, track: TrackId, clip: ClipId) -> [Command; 4] {
    let new = song.new_clip_id();
    let filled = Clip::new(ClipTimes::new(bar_start(2), bar_start(1)));
    let filled = filled.with_notes([(song.new_note_id(), note(50, 0))]);
    let moved = ClipTimes {
        start: bar_start(4),
        length: bar_start(3),
        offset: STEP,
        loop_start: 0,
        loop_length: bar_start(1),
    };
    [
        Command::AddClip(track, new, Box::new(filled)),
        Command::ChangeClip(new, track, moved),
        Command::RemoveClip(clip),
        Command::SetLoop(LoopRange {
            start: bar_start(1),
            length: bar_start(2),
            on: false,
        }),
    ]
}

#[test]
fn edits_to_clips_are_written_in_a_form_that_people_can_read() {
    let folder = Folder::new();
    let path = saved(&folder, &Song::default());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let track = TrackId::new(0);
    project
        .record(&clip_edits(&Song::default(), track, first_clip()))
        .unwrap();
    drop(project);
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let lines: Vec<_> = journal.lines().skip(1).collect();
    assert_eq!(
        lines,
        [entry(&[
            concat!(
                r#"{"add_clip":{"track":0,"clip":{"id":1,"start":645120,"length":322560,"#,
                r#""offset":0,"loop_start":0,"loop_length":322560,"timing":null,"notes":[{"id":0,"pitch":50,"#,
                r#""start":0,"length":20160,"velocity":100}]}}}"#
            ),
            concat!(
                r#"{"change_clip":{"track":0,"id":1,"start":1290240,"length":967680,"#,
                r#""offset":20160,"loop_start":0,"loop_length":322560}}"#
            ),
            r#"{"remove_clip":0}"#,
            r#"{"loop":{"start":322560,"length":645120,"on":false}}"#,
        ])]
    );
}

/// The clips of a track: the start and end of each in bars, and the pitches in it.
fn clips(song: &Song, track: usize) -> Vec<(i64, i64, Vec<u8>)> {
    let (_, track) = song.tracks().nth(track).unwrap();
    let clips = track.clips().map(|(_, clip)| {
        let times = clip.times();
        let pitches = clip.notes().map(|(_, note)| note.pitch).collect();
        (
            fq_time::bar_at(times.start),
            fq_time::bar_at(times.end()),
            pitches,
        )
    });
    clips.collect()
}

/// Two tracks. The first has three clips of two bars with one bar between them, and two
/// notes in each. The second has one clip.
fn many_clips() -> Song {
    let mut song = Song::default();
    let first = TrackId::new(0);
    song.apply(Command::RemoveClip(first_clip())).unwrap();
    let add = |song: &mut Song, track, start: i64, pitch| {
        let id = song.new_note_id().number();
        let notes = (0..2).map(|i| (NoteId::new(id + i), note(pitch, i as i64)));
        let clip = Clip::new(ClipTimes::new(bar_start(start), bar_start(2)));
        let clip = Box::new(clip.with_notes(notes));
        let command = Command::AddClip(track, song.new_clip_id(), clip);
        song.apply(command).unwrap();
    };
    add(&mut song, first, 0, 10);
    add(&mut song, first, 3, 20);
    add(&mut song, first, 6, 30);
    let second = song.new_track_id();
    let track = Track::new(song.new_track_info(), song.new_device_id());
    song.apply(Command::AddTrack(second, 1, Box::new(track)))
        .unwrap();
    add(&mut song, second, 1, 40);
    song.apply(Command::SetLoop(LoopRange {
        start: bar_start(1),
        length: bar_start(3),
        on: false,
    }))
    .unwrap();
    song
}

#[test]
fn damage_to_a_clip_never_loses_its_notes() {
    let song = many_clips();
    let text = text_of(&song);
    let (ten, thirty) = ((0, 2, vec![10, 10]), (6, 8, vec![30, 30]));
    let after = |pitch| (8, 9, vec![pitch; 2]);
    // Each is only changed in the second clip.
    let place = |name: &str, value: i64| format!("\n              \"{name}\": {value},");
    let (start, length) = (bar_start(3), bar_start(2));
    let id = text.find(&place("id", 2)).unwrap();
    for (name, good, bad) in [
        ("start", start, "-1"),
        ("start", start, "null"),
        ("start", start, "9223372036854775807"),
        ("start", start, "0.5"),
        ("length", length, "20159"),
        ("length", length, "-645120"),
        ("offset", 0, "645120"),
        ("offset", 0, "-1"),
        ("loop_start", 0, "-1"),
        ("loop_length", length, "0"),
        ("loop_length", length, "322560001"),
        ("loop_length", length, "\"long\""),
    ] {
        let good = place(name, good);
        let bad = format!("\n              \"{name}\": {bad},");
        let bad = text[..id].to_owned() + &text[id..].replacen(&good, &bad, 1);
        assert_ne!(bad, text);
        // Both whole, and without its last bracket.
        for bad in [&bad[..], bad.trim_end().strip_suffix('}').unwrap()] {
            let opened = open_text(bad).unwrap();
            let problem = opened.problems.last().unwrap();
            assert!(problem.contains("damaged times"), "{problem}");
            assert!(opened.project.is_none());
            let expected = [ten.clone(), thirty.clone(), after(20)];
            assert_eq!(clips(&opened.song, 0), expected, "{bad}");
            assert_eq!(clips(&opened.song, 1), clips(&song, 1));
            assert!(
                opened.song.clip(ClipId::new(2)).is_some(),
                "it keeps its id"
            );
            assert_eq!(opened.song.loop_range(), song.loop_range());
        }
    }

    // In the way of the one before. The ones after it are not affected.
    let bad = text.replacen(&place("start", start), &place("start", bar_start(1)), 1);
    let opened = open_text(&bad).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert!(opened.problems[0].contains("in the way"));
    let expected = [ten.clone(), thirty.clone(), after(20)];
    assert_eq!(clips(&opened.song, 0), expected);

    // The clip that takes its notes is as long as they need, from the next bar on.
    let short = text.replacen(
        &place("length", bar_start(2)),
        &place("length", bar_start(2) - 5),
        3,
    );
    let bad = short.replacen(&place("start", start), &place("start", -1), 1);
    let far = "\"start\": 20160,\n                  \"length\": 645121,";
    let near = "\"start\": 20160,\n                  \"length\": 20160,";
    let at = bad.find(&place("id", 2)).unwrap();
    let bad = bad[..at].to_owned() + &bad[at..].replacen(near, far, 1);
    let opened = open_text(&bad).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    let (_, last) = opened
        .song
        .tracks()
        .next()
        .unwrap()
        .1
        .clips()
        .last()
        .unwrap();
    assert_eq!(last.times(), ClipTimes::new(bar_start(8), bar_start(3)));

    // Without any room after the others.
    let last = place("start", Song::LONGEST - bar_start(2));
    let bad = text.replacen(&place("start", start), &place("start", -1), 1);
    let bad = bad.replacen(&place("start", bar_start(6)), &last, 1);
    let opened = open_text(&bad).unwrap();
    assert_eq!(opened.problems.len(), 1);
    assert!(
        opened.problems[0].contains("no room"),
        "{:?}",
        opened.problems
    );
    assert_eq!(clips(&opened.song, 0).len(), 2);
}

#[test]
fn a_damaged_bracket_or_name_keeps_notes_out_of_other_clips() {
    let song = many_clips();
    let text = text_of(&song);
    let one_line = text.lines().map(str::trim_start).collect::<String>();
    for (text, is_one_line) in [(text, false), (one_line, true)] {
        let mut starts = text.match_indices("\"offset\"").map(|(at, _)| at);
        for pitch in [10, 20, 30, 40] {
            let within = starts.next().unwrap();
            let bracket = text[..within].rfind('{').unwrap();
            let notes = within + text[within..].find("\"notes\"").unwrap();
            // Only a new line shows where a name without its first quote ends.
            let damaged = [bracket, notes]
                .into_iter()
                .take(2 - usize::from(is_one_line));
            for at in damaged {
                let mut bad = text.clone();
                bad.replace_range(at..=at, "#");
                let opened = open_text(&bad).unwrap();
                assert!(opened.project.is_none());
                let mut found = Vec::new();
                for (track, _) in song.tracks().enumerate() {
                    for (_, _, pitches) in clips(&opened.song, track) {
                        assert!(pitches.iter().all(|other| *other == pitches[0]), "{bad}");
                        assert_eq!(track == 1, pitches[0] == 40, "{pitch}: {bad}");
                        found.extend(pitches);
                    }
                }
                found.sort();
                assert_eq!(found, [10, 10, 20, 20, 30, 30, 40, 40], "{pitch}: {bad}");
            }
        }
    }
}

#[test]
fn a_song_cut_short_keeps_its_notes_in_the_right_clips() {
    let song = many_clips();
    let pretty = text_of(&song);
    let one_line = pretty.lines().map(str::trim_start).collect::<String>();
    for text in [pretty, one_line] {
        let mut most = (0, 0);
        for cut in (0..text.trim_end().len()).filter(|cut| text.is_char_boundary(*cut)) {
            let Ok(opened) = open_text(&text[..cut]) else {
                assert_eq!(most, (0, 0), "cut at {cut}");
                continue;
            };
            assert!(opened.project.is_none(), "cut at {cut}");
            let mut count = (0, 0);
            for (id, track) in opened.song.tracks() {
                for (clip_id, clip) in track.clips() {
                    let is_new = clip.times() == ClipTimes::new(0, bar_start(2));
                    if is_new && clip.notes().next().is_none() {
                        // A track gets one like this if its own are missing.
                        continue;
                    }
                    count.0 += 1;
                    assert_eq!(song.track_of(clip_id), Some(id), "cut at {cut}");
                    let whole = song.clip(clip_id).unwrap();
                    assert_eq!(clip.times(), whole.times(), "cut at {cut}");
                    for (id, note) in clip.notes() {
                        let mut notes = whole.notes();
                        assert!(notes.any(|other| other == (id, note)), "cut at {cut}");
                        count.1 += 1;
                    }
                }
            }
            assert!(count >= most, "cut at {cut}");
            most = count;
            if count.1 > 0 {
                assert_eq!(opened.song.loop_range(), song.loop_range());
            }
        }
        assert_eq!(most, (4, 8));
    }
}

#[test]
fn a_track_without_clips_and_an_odd_loop_are_not_damage() {
    let mut song = three_tracks();
    let second = song.tracks().nth(1).unwrap().1.clips().next().unwrap().0;
    song.apply(Command::RemoveClip(second)).unwrap();
    let range = LoopRange {
        start: 5,
        length: STEP + 1,
        on: false,
    };
    song.apply(Command::SetLoop(range)).unwrap();
    let text = text_of(&song);
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song);
    let cut = open_text(text.trim_end().strip_suffix('}').unwrap()).unwrap();
    assert_eq!(cut.song, song);
    assert_eq!(cut.problems.len(), 1, "{:?}", cut.problems);
}

#[test]
fn a_damaged_loop_becomes_the_usual_one() {
    let song = many_clips();
    let text = text_of(&song);
    let start = format!("\"start\": {},", bar_start(1));
    for (good, bad) in [
        (&start[..], "\"start\": -1,"),
        (&start, "\"start\": \"a\","),
        ("\"on\": false", "\"on\": 0"),
        ("\"on\": false", "\"off\": false"),
        ("\"loop\": {", "\"lo?p\": {"),
        ("\"length\": 967680", "\"length\": 20159"),
    ] {
        let bad = text.replacen(good, bad, 1);
        assert_ne!(bad, text, "{good}");
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
        assert!(opened.problems[0].contains("loop"), "{:?}", opened.problems);
        assert!(opened.project.is_none());
        assert_eq!(opened.song.loop_range(), Song::default().loop_range());
        assert_eq!(clips(&opened.song, 0), clips(&song, 0));
    }
}

#[test]
fn a_file_with_far_too_many_clips_opens_with_some_of_them() {
    let text = text_of(&Song::default());
    let text = text.lines().map(str::trim_start).collect::<String>();
    let clips: Vec<_> = (0..3_000)
        .map(|id| {
            let start = id * STEP;
            format!(
                r#"{{"id":{id},"start":{start},"length":{STEP},"offset":0,"loop_start":0,"loop_length":{STEP},"timing":null,"notes":[{{"id":{id},"pitch":1,"start":0,"length":1,"velocity":1}}]}}"#
            )
        })
        .collect();
    let from = text.find(r#""clips": ["#).unwrap() + r#""clips": ["#.len();
    let to = from + text[from..].find("]}]").unwrap();
    let text = format!("{}{}{}", &text[..from], clips.join(","), &text[to..]);
    // Both whole and cut short.
    for text in [&text[..], &text[..text.len() - 1]] {
        let opened = open_text(text).unwrap();
        let track = opened.song.tracks().next().unwrap().1;
        assert_eq!(track.clips().count(), Song::MOST_CLIPS);
        assert_eq!(opened.song.notes().count(), Song::MOST_CLIPS);
        assert!(opened.problems.len() <= 2, "{:?}", opened.problems);
        let problem = opened.problems.last().unwrap();
        assert!(problem.contains("1976 were skipped"), "{problem}");
        assert!(opened.project.is_none());
    }
}

/// As many of everything as a song can have, with numbers as long as they can be.
fn largest_song() -> Song {
    const HIGH: u64 = (1 << 52) - 100_000;
    let info = TrackInfo {
        name: "é".repeat(TrackInfo::MOST_NAME),
        color: 0,
        volume_db: -12.345_678,
        pan: -0.123_456_78,
        muted: false,
        output: 0,
    };
    let mut song = None::<Song>;
    let per_track = Song::MOST_CLIPS / Song::MOST_TRACKS;
    let per_clip = Song::MOST_NOTES / Song::MOST_CLIPS;
    for number in 0..Song::MOST_TRACKS as u64 {
        let mut sound = Sound::default();
        for id in 0..Sound::MOST_CONTROLS as u32 {
            let value = Some(-1.234_567_8e-30);
            sound.set_control(ControlId(u32::MAX - id), value).unwrap();
        }
        let device = |place| DeviceId::new(HIGH + number * 9 + place);
        let mut track = Track::new(info.clone(), device(0)).with_sound(sound.clone());
        for place in 1..=Track::MOST_EFFECTS as u64 {
            let effect = Effect::new("e".repeat(Track::MOST_KIND));
            track = track.with_effect(device(place), effect.with_sound(sound.clone()));
        }
        for clip in 0..per_track as u64 {
            let id = HIGH + number * per_track as u64 + clip;
            let last = Song::LONGEST - (clip as i64 + 1) * bar_start(1);
            // Eight sixteenths that repeat once.
            let times = ClipTimes::new(last, 8 * STEP);
            let times = times.with_edges(last, last + bar_start(1)).unwrap();
            let notes = (0..per_clip as u64).map(|i| {
                let mut note = note(100 + i as u8, 0);
                note.start = Song::LONGEST - STEP;
                (NoteId::new(HIGH + (id - HIGH) * per_clip as u64 + i), note)
            });
            let count = (Song::MOST_MOVES / Song::MOST_CLIPS) as i64;
            let moves = (0..count).map(|i| {
                let value = -8_191 - (i % 2) as i16;
                (Song::LONGEST - count + i, value)
            });
            let clip = Clip::new(times).with_moves(MoveKind::Bend, moves);
            let mut clip = clip.with_notes(notes);
            let count = (Song::MOST_NOTE_MOVES / Song::MOST_CLIPS) as i64;
            let first = clip.notes().next();
            if let Some((note, _)) = first {
                let points =
                    (0..count).map(|i| (Song::LONGEST - count + i, -4_799 - (i % 2) as i16));
                let moves = NoteMoves::default().with(NoteMoveKind::Pitch, points.collect());
                clip = clip.with_note_moves(note, moves);
            }
            track = track.with_clip(ClipId::new(id), clip);
        }
        let id = TrackId::new(HIGH + number);
        match &mut song {
            Some(song) => {
                let add = Command::AddTrack(id, usize::MAX, Box::new(track));
                song.apply(add).unwrap();
            }
            None => song = Some(Song::with_track(id, track).unwrap()),
        }
    }
    song.unwrap()
}

/// Reports the time with and without keeping the earlier save. Run with
/// `--release -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn how_long_saving_the_largest_song_takes() {
    let folder = Folder::new();
    let song = largest_song();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song).unwrap();
    let mut other = song.clone();
    let tempo = Command::SetTempo(Tempo::new(99.0).unwrap());
    other.apply(tempo).unwrap();
    // Every other save changes nothing, so it keeps no copy.
    let mut times = [Vec::new(), Vec::new()];
    for round in 0..40 {
        let keeps = round % 2 == 0;
        let next = if (round / 2) % 2 == 0 { &other } else { &song };
        let start = Instant::now();
        project.save(next).unwrap();
        times[usize::from(keeps)].push(start.elapsed());
    }
    for (name, mut times) in ["without", "with"].into_iter().zip(times) {
        times.sort();
        println!(
            "{name} a copy: median {:?}, slowest {:?}",
            times[10], times[19]
        );
    }
}

#[test]
fn the_largest_song_can_be_saved_and_opened() {
    let folder = Folder::new();
    let song = largest_song();
    let count = |song: &Song| {
        let clips = song.tracks().map(|(_, track)| track.clips().count());
        (song.tracks().count(), clips.sum(), song.notes().count())
    };
    let most = (Song::MOST_TRACKS, Song::MOST_CLIPS, Song::MOST_NOTES);
    assert_eq!(count(&song), most);
    let started = Instant::now();
    let path = saved(&folder, &song);
    let saving = started.elapsed();
    let bytes = fs::metadata(path.join("project.json")).unwrap().len();
    let started = Instant::now();
    let opened = Project::open(&path).unwrap();
    println!(
        "{bytes} bytes, saved in {saving:?}, opened in {:?}",
        started.elapsed()
    );
    assert!(opened.project.is_some(), "{:?}", opened.problems);
    assert_eq!(opened.problems, [""; 0]);
    assert!(opened.song == song);
    // The app refuses to read more.
    assert!(bytes < 64 << 20, "{bytes} bytes");

    // It also comes back from a journal.
    let edits: Vec<_> = song
        .tracks()
        .flat_map(|(id, track)| {
            let first = track.clips().next().unwrap();
            let (clip, times) = (first.0, first.1.times());
            [
                Command::RemoveClip(clip),
                Command::AddClip(id, clip, Box::new(first.1.clone())),
                Command::ChangeClip(
                    clip,
                    id,
                    ClipTimes {
                        length: STEP,
                        ..times
                    },
                ),
            ]
        })
        .collect();
    let mut expected = song;
    let mut project = opened.project.unwrap();
    project.record(&edits).unwrap();
    drop(project);
    for edit in edits {
        expected.apply(edit).unwrap();
    }
    assert!(Project::open(&path).unwrap().unsaved == Some(expected));
}

#[test]
fn a_song_with_very_high_ids_keeps_its_clips_as_a_copy() {
    let song = many_clips();
    let text = text_of(&song);
    let bad = text.replacen(
        "\"next_clip_id\": 5",
        "\"next_clip_id\": 4503599627370496",
        1,
    );
    assert_ne!(bad, text);
    let opened = open_text(&bad).unwrap();
    assert!(opened.project.is_none());
    for track in 0..2 {
        assert_eq!(clips(&opened.song, track), clips(&song, track));
    }
    assert_eq!(opened.song.loop_range(), song.loop_range());
    let ids = opened.song.tracks().flat_map(|(_, track)| track.clips());
    let ids: Vec<_> = ids.map(|(id, _)| id.number()).collect();
    assert_eq!(ids, [0, 1, 2, 3]);
    assert_eq!(opened.song.new_clip_id(), ClipId::new(4));
}

#[test]
fn a_damaged_clip_with_impossible_notes_keeps_the_others() {
    let text = text_of(&many_clips());
    let from = text.find("\"loop_length\"").unwrap();
    let bad = text[from..].replacen("\"loop_length\": 645120", "\"loop_length\": 0", 1);
    for (name, value) in [
        ("start", i64::MAX),
        ("length", i64::MAX),
        ("start", i64::MIN),
    ] {
        // Only the clip's second note.
        let good = "\"start\": 20160,\n                  \"length\": 20160";
        let new = good.replacen(
            &format!("\"{name}\": 20160"),
            &format!("\"{name}\": {value}"),
            1,
        );
        let bad = text[..from].to_owned() + &bad.replacen(good, &new, 1);
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.problems.len(), 2, "{:?}", opened.problems);
        let expected = [(3, 5, vec![20, 20]), (6, 8, vec![30, 30]), (8, 9, vec![10])];
        assert_eq!(clips(&opened.song, 0), expected);
    }
}

#[test]
fn names_that_look_like_parts_of_the_file_do_not_confuse_it() {
    let words = [
        "clips",
        "notes",
        "loop_length",
        "instrument",
        "lanes",
        "controls",
        "\"clips\":",
        "{\"notes\": [",
    ];
    for word in words {
        let mut song = many_clips();
        let tracks: Vec<_> = song
            .tracks()
            .map(|(id, t)| (id, t.info().clone()))
            .collect();
        for (id, info) in tracks {
            let name = word.into();
            song.apply(Command::ChangeTrack(id, TrackInfo { name, ..info }))
                .unwrap();
        }
        let text = text_of(&song);
        let cut = text.trim_end().strip_suffix('}').unwrap();
        let opened = open_text(cut).unwrap();
        assert_eq!(opened.problems.len(), 1, "{word}: {:?}", opened.problems);
        assert_eq!(opened.song, song, "{word}");
    }
}

/// Without a clip, there would be nowhere to draw.
#[test]
fn a_track_that_lost_its_only_clip_gets_an_empty_one() {
    let mut song = Song::default();
    let volume = TrackInfo {
        volume_db: -7.0,
        ..song.tracks().next().unwrap().1.info().clone()
    };
    song.apply(Command::ChangeTrack(TrackId::new(0), volume))
        .unwrap();
    let text = text_of(&song);
    let lanes = text.find("\"lanes\"").unwrap();
    for bad in [
        text[..lanes].to_owned(),
        text.replacen("\"lanes\": [", "\"lames\": [", 1),
        text.replacen("\"clips\": [", "\"chips\": [", 1),
        text.replacen("\"offset\": 0", "\"offset\": -1", 1),
    ] {
        let opened = open_text(&bad).unwrap();
        assert!(!opened.problems.is_empty());
        assert_eq!(clips(&opened.song, 0), [(0, 2, vec![])], "{bad}");
        let info = opened.song.tracks().next().unwrap().1.info();
        assert_eq!(info.volume_db, -7.0);
    }
}

/// The song in `version-5`, and the edits that followed its last save.
fn song_from_version_5() -> (Song, Vec<Command>) {
    let mut song = many_clips();
    let organ = song.new_device_id();
    let track = new_track(&song).with_kind(KINDS[2]);
    for command in [
        Command::AddTrack(song.new_track_id(), 1, Box::new(track)),
        Command::SetControl(organ, ControlId(30), Some(800.0)),
        Command::SetPreset(organ, Some(PresetId(2))),
    ] {
        song.apply(command).unwrap();
    }
    let (id, clip) = (song.new_track_id(), song.new_clip_id());
    let kit = song.new_device_id();
    let mut edits = vec![
        Command::AddTrack(id, 9, Box::new(new_track(&song).with_kind(KINDS[1]))),
        Command::SetControl(kit, ControlId(20), Some(0.25)),
        Command::MoveTrack(id, 0),
        Command::RemoveNote(NoteId::new(0)),
    ];
    let mut edited = song.clone();
    for edit in &edits {
        edited.apply(edit.clone()).unwrap();
    }
    edits.extend(clip_edits(&edited, id, clip));
    (song, edits)
}

/// `version-5` was written by the last version of the app without effects, at 7d0df4d. It
/// crashed after some edits.
#[test]
fn a_project_from_before_effects_still_opens() {
    let (_folder, path) = old_project(
        [5, 5],
        [
            include_str!("version-5/Song.freeq/project.json"),
            include_str!("version-5/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_5();
    let (opened, mut song) = opens_with(&path, song, edits);

    // Edits to effects can follow in the same journal, and it saves again.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    for edit in effect_edits(&song) {
        song.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
    }
    drop(project);
    recovers_and_saves(&path, song);
}

/// Two new effects on the first track, and one of each other edit.
fn effect_edits(song: &Song) -> [Command; 7] {
    let track = song.tracks().next().unwrap().0;
    let first = song.new_device_id();
    let second = DeviceId::new(first.number() + 1);
    let new = |kind: &str| Box::new(Effect::new(kind));
    [
        Command::AddEffect(Chain::Track(track), first, 0, new("freequency.echo")),
        Command::AddEffect(Chain::Track(track), second, 0, new("someone.fuzz")),
        Command::MoveEffect(first, 0),
        Command::SwitchEffect(first, false),
        Command::SetControl(first, ControlId(3), Some(45.0)),
        Command::SetPreset(first, Some(PresetId(2))),
        Command::RemoveEffect(second),
    ]
}

#[test]
fn effects_are_written_in_a_form_that_people_can_read() {
    let folder = Folder::new();
    let mut song = Song::default();
    let path = saved(&folder, &song);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let edits = effect_edits(&song);
    project.record(&edits).unwrap();
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let lines: Vec<_> = journal.lines().skip(1).collect();
    assert_eq!(
        lines,
        [entry(&[
            concat!(
                r#"{"add_effect":{"track":0,"at":0,"effect":{"id":1,"type":"freequency.echo","#,
                r#""on":true,"preset":null,"controls":{}}}}"#
            ),
            concat!(
                r#"{"add_effect":{"track":0,"at":0,"effect":{"id":2,"type":"someone.fuzz","#,
                r#""on":true,"preset":null,"controls":{}}}}"#
            ),
            r#"{"move_effect":[1,0]}"#,
            r#"{"switch_effect":[1,false]}"#,
            r#"{"control":[1,3,45.0]}"#,
            r#"{"preset":[1,2]}"#,
            r#"{"remove_effect":2}"#,
        ])]
    );
    for edit in edits {
        song.apply(edit).unwrap();
    }
    project.save(&song).unwrap();
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let effects = r#"
      "effects": [
        {
          "id": 1,
          "type": "freequency.echo",
          "on": false,
          "preset": 2,
          "controls": {
            "3": 45.0
          }
        }
      ],
"#;
    assert!(text.contains(effects), "{text}");
}

/// Each effect of a track.
fn effects(song: &Song, track: usize) -> Vec<Effect> {
    let (_, track) = song.tracks().nth(track).unwrap();
    track.effects().map(|(_, effect)| effect.clone()).collect()
}

#[test]
fn damage_to_an_effect_is_explained_and_loses_only_that_part() {
    let song = three_tracks();
    let text = text_of(&song);
    let whole = effects(&song, 2);
    let from = text.rfind("\"effects\"").unwrap();
    let preset = whole[0].sound().preset();
    let sound = |control: Option<f32>, preset| {
        let mut sound = Sound::default();
        sound.set_control(ControlId(3), control).unwrap();
        sound.set_preset(preset);
        sound
    };
    let changed = |sound| vec![whole[0].clone().with_sound(sound), whole[1].clone()];
    let skipped = whole[1..].to_vec();
    // Each is only changed in the first effect of the last track.
    for (good, bad, problem, left) in [
        ("\"on\": false", "\"on\": 0", "switch", {
            vec![whole[0].clone().with_on(true), whole[1].clone()]
        }),
        ("\"on\": false", "\"no\": false", "switch", {
            vec![whole[0].clone().with_on(true), whole[1].clone()]
        }),
        (
            "\"preset\": 2",
            "\"preset\": -1",
            "preset",
            changed(sound(Some(45.0), None)),
        ),
        (
            "\"3\": 45.0",
            "\"3\": null",
            "1 control",
            changed(sound(None, preset)),
        ),
        (
            "\"controls\"",
            "\"control\"",
            "controls",
            changed(sound(None, preset)),
        ),
        ("\"type\"", "\"kind\"", "Effect 1", skipped.clone()),
        (
            "\"type\": \"",
            "\"type\": \"\\n",
            "Effect 1",
            skipped.clone(),
        ),
        ("\"id\": 4", "\"id\": -4", "number", whole.clone()),
        // The instrument of the first track, and then of this one.
        ("\"id\": 4", "\"id\": 0", "number", whole.clone()),
        ("\"id\": 4", "\"id\": 3", "number", whole.clone()),
        // The other effect.
        ("\"id\": 4", "\"id\": 5", "number", whole.clone()),
        ("\"effects\"", "\"affects\"", "missing", vec![]),
    ] {
        assert!(
            text[from..].contains(good),
            "{good} is not in {}",
            &text[from..]
        );
        let bad = text[..from].to_owned() + &text[from..].replacen(good, bad, 1);
        let opened = open_text(&bad).unwrap();
        let problems = &opened.problems;
        // Two effects with one number are both good, and only the second gets a new one.
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(problem), "{problems:?}");
        assert!(opened.project.is_none(), "it must not be saved over");
        assert_eq!(effects(&opened.song, 2), left, "{bad}");
        for track in 0..2 {
            assert_eq!(effects(&opened.song, track), effects(&song, track));
        }
        assert_eq!(sounds(&opened.song), sounds(&song));
        assert_eq!(kinds(&opened.song), KINDS);
        assert!(opened.song.notes().eq(song.notes()), "{bad}");
    }
}

#[test]
fn a_track_with_far_too_many_effects_opens_with_some_of_them() {
    let mut song = Song::default();
    let track = song.tracks().next().unwrap().0;
    let add = Command::AddEffect(
        Chain::Track(track),
        song.new_device_id(),
        0,
        Box::new(Effect::new("freequency.echo")),
    );
    song.apply(add).unwrap();
    song.apply(Command::AddNote(first_clip(), NoteId::new(0), note(60, 0)))
        .unwrap();
    let text = text_of(&song);
    let from = text.find("\"effects\": [").unwrap() + "\"effects\": [".len();
    let to = from + text[from..].find(']').unwrap();
    let one = text[from..to].trim();
    let many: Vec<_> = (1..=1_000)
        .map(|id| one.replacen("\"id\": 1", &format!("\"id\": {id}"), 1))
        .collect();
    let bad = format!("{}{}{}", &text[..from], many.join(","), &text[to..]);
    // The second was also cut short.
    for text in [&bad[..], bad.trim_end().strip_suffix('}').unwrap()] {
        let opened = open_text(text).unwrap();
        assert_eq!(effects(&opened.song, 0).len(), Track::MOST_EFFECTS);
        let problem = opened.problems.last().unwrap();
        assert!(problem.contains("992 were skipped"), "{problem}");
        assert_eq!(opened.song.notes().count(), 1);
        assert!(opened.project.is_none());
    }
}

/// If one bracket or name in the row is lost, everything else stays where it was.
#[test]
fn a_damaged_row_of_effects_never_moves_notes_to_another_track() {
    let song = three_tracks();
    let text = text_of(&song);
    let cut = text.trim_end().strip_suffix('}').unwrap();
    let from = cut.rfind("\"effects\"").unwrap();
    let to = from + cut[from..].find("\"parent\"").unwrap();
    for at in from..to {
        if !cut.is_char_boundary(at) || !cut.is_char_boundary(at + 1) {
            continue;
        }
        let bad = format!("{}#{}", &cut[..at], &cut[at + 1..]);
        let opened = open_text(&bad).unwrap();
        for (id, track) in opened.song.tracks() {
            for (_, clip) in track.clips() {
                for (_, note) in clip.notes() {
                    assert_eq!(
                        u64::from(note.pitch),
                        10 * id.number(),
                        "{}",
                        &bad[from..to]
                    );
                }
            }
        }
        assert_eq!(opened.song.notes().count(), 6, "{}", &bad[from..to]);
        assert_eq!(opened.song.tracks().count(), 3, "{}", &bad[from..to]);
    }
}

/// The song in `version-6`, and the edits that followed its last save, with one of every
/// kind.
fn song_from_version_6() -> (Song, Vec<Command>) {
    let (mut song, edits) = song_from_version_5();
    for edit in edits {
        song.apply(edit).unwrap();
    }
    for edit in effect_edits(&song) {
        song.apply(edit).unwrap();
    }
    let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    let mixed = |song: &Song, id, volume_db, muted| {
        let info = song.track(id).unwrap().info().clone();
        let info = TrackInfo {
            volume_db,
            muted,
            ..info
        };
        Command::ChangeTrack(id, info)
    };
    for change in [
        mixed(&song, ids[0], -7.25, false),
        mixed(&song, ids[1], 2.5, true),
    ] {
        song.apply(change).unwrap();
    }
    let edits = edits_from_version_6(&song);
    (song, edits)
}

/// One of every kind of edit that version 6 had, for a song with at least three tracks.
fn edits_from_version_6(song: &Song) -> Vec<Command> {
    let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    let info = song.track(ids[2]).unwrap().info().clone();
    let mixed = TrackInfo {
        volume_db: -12.5,
        muted: true,
        ..info
    };
    let (id, clip) = (song.new_track_id(), song.new_clip_id());
    let device = song.new_device_id();
    let (first, second) = (song.new_note_id().number(), song.new_note_id().number() + 1);
    let (first, second) = (NoteId::new(first), NoteId::new(second));
    let mut edits = vec![
        Command::SetTempo(Tempo::new(133.7).unwrap()),
        Command::ChangeTrack(ids[2], mixed),
        Command::AddTrack(id, 1, Box::new(new_track(song).with_kind(KINDS[1]))),
        Command::AddNote(clip, first, note(36, 0)),
        Command::AddNote(clip, second, note(38, 2)),
        Command::ChangeNote(first, note(37, 1)),
        Command::RemoveNote(second),
        Command::SetControl(device, ControlId(20), Some(0.25)),
        Command::SetPreset(device, Some(PresetId(3))),
        Command::MoveTrack(id, 0),
        Command::RemoveTrack(ids[1]),
    ];
    let mut edited = song.clone();
    for edit in &edits {
        edited.apply(edit.clone()).unwrap();
    }
    let more = clip_edits(&edited, id, clip);
    for edit in &more {
        edited.apply(edit.clone()).unwrap();
    }
    edits.extend(more);
    edits.extend(effect_edits(&edited));
    edits
}

/// `version-6` was written by the last version of the app without pan or a main volume, at
/// e2696d1. It crashed after some edits.
#[test]
fn a_project_from_before_pan_still_opens() {
    let (_folder, path) = old_project(
        [6, 6],
        [
            include_str!("version-6/Song.freeq/project.json"),
            include_str!("version-6/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_6();
    let (opened, mut song) = opens_with(&path, song, edits);

    // Pan and the main volume can follow in the same journal, and it saves again.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    for edit in pan_edits(&song) {
        song.apply(edit.clone()).unwrap();
        project.record(&[edit]).unwrap();
    }
    drop(project);
    recovers_and_saves(&path, song);
}

/// A pan for the first track, and a main volume.
fn pan_edits(song: &Song) -> [Command; 2] {
    let (id, track) = song.tracks().next().unwrap();
    let info = TrackInfo {
        pan: -0.35,
        ..track.info().clone()
    };
    [Command::ChangeTrack(id, info), Command::SetMainVolume(-3.0)]
}

#[test]
fn pan_and_the_main_volume_are_written_in_a_form_that_people_can_read() {
    let folder = Folder::new();
    let mut song = song();
    let path = saved(&folder, &song);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let edits = pan_edits(&song);
    project.record(&edits).unwrap();
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let lines: Vec<_> = journal.lines().skip(1).collect();
    assert_eq!(
        lines,
        [entry(&[
            concat!(
                r#"{"change_track":{"id":0,"name":"Track 1","color":0,"volume_db":0.0,"#,
                r#""pan":-0.35,"muted":false,"output":"main"}}"#
            ),
            r#"{"main_volume":-3.0}"#,
        ])]
    );
    for edit in edits {
        song.apply(edit).unwrap();
    }
    project.save(&song).unwrap();
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    assert!(text.contains("\n  \"main_volume_db\": -3.0,\n"), "{text}");
    assert!(text.contains("\n      \"pan\": -0.35,\n"), "{text}");
}

#[test]
fn the_outputs_of_a_track_come_back_from_the_file_and_the_journal() {
    let folder = Folder::new();
    let mut song = three_tracks();
    let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
    let path = saved(&folder, &song);
    let edits: Vec<_> = [1, 31]
        .iter()
        .zip(&ids)
        .map(|(output, id)| {
            let mut info = song.track(*id).unwrap().info().clone();
            info.output = *output;
            Command::ChangeTrack(*id, info)
        })
        .collect();
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.record(&edits).unwrap();
    drop(project);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.as_ref(), Some(&song));
    opened.project.unwrap().save(&song).unwrap();
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    for output in ["3-4", "63-64", "main"] {
        let line = format!("\n      \"output\": \"{output}\",\n");
        assert_eq!(text.matches(&line).count(), 1, "{text}");
    }
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert!(opened.song == song);

    // Only a song that uses other outputs is closed to versions that know of none.
    assert!(text.contains("\"version\": 19,"), "{text}");
    assert!(text_of(&three_tracks()).contains("\"version\": 18,"));

    // A pair that no song can have becomes Main, and the rest stays.
    let damaged = open_text(&text.replacen("\"63-64\"", "\"65-66\"", 1)).unwrap();
    assert_eq!(damaged.problems.len(), 1);
    let outputs: Vec<_> = damaged
        .song
        .tracks()
        .map(|(_, t)| t.info().output)
        .collect();
    assert_eq!(outputs, [1, 0, 0]);
}

#[test]
fn a_damaged_main_volume_becomes_0_db() {
    let mut song = three_tracks();
    // A name must not be taken for the volume.
    let info = TrackInfo {
        name: "\"main_volume_db\": 5,".into(),
        ..song.new_track_info()
    };
    let track = Box::new(Track::new(info, song.new_device_id()));
    song.apply(Command::AddTrack(song.new_track_id(), 0, track))
        .unwrap();
    song.apply(Command::SetMainVolume(-4.5)).unwrap();
    let text = text_of(&song);
    // The last is no longer valid JSON, and that is its other problem.
    for (bad, count) in [
        (r#""main_volume_db": 6.5"#, 1),
        (r#""main_volume_db": 1e99"#, 1),
        (r#""main_volume_db": null"#, 1),
        (r#""main_volume_db": "loud""#, 1),
        (r#""main_volume": -4.5"#, 1),
        (r##""main_vol#me_db": -4.5,"##, 2),
    ] {
        let bad = text.replacen(r#""main_volume_db": -4.5"#, bad, 1);
        assert_ne!(bad, text);
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.song.tracks().count(), 4);
        assert!(opened.song.notes().eq(song.notes()), "{bad}");
        assert!(opened.project.is_none(), "it must not be saved over");
        assert_eq!(opened.problems.len(), count, "{:?}", opened.problems);
        assert_eq!(opened.song.main_volume_db(), 0.0, "{bad}");
        let problem = opened.problems.last().unwrap();
        assert!(problem.contains("main volume"), "{problem}");
    }
    // Damage somewhere else keeps it, and the pan.
    let bad = text.replacen("\"tracks\": [", "\"tracks\": #", 1);
    assert_ne!(bad, text);
    let opened = open_text(&bad).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert_eq!(opened.song.main_volume_db(), -4.5);
    let pans = opened.song.tracks().map(|(_, track)| track.info().pan);
    assert_eq!(pans.collect::<Vec<_>>(), [0.0, 0.25, 0.25, 0.25]);
}

/// The song in `version-7`, and the edits that followed its last save, with one of every
/// kind.
fn song_from_version_7() -> (Song, Vec<Command>) {
    let (mut song, edits) = song_from_version_6();
    for edit in edits {
        song.apply(edit).unwrap();
    }
    for edit in pan_edits(&song) {
        song.apply(edit).unwrap();
    }
    let mut edits = edits_from_version_6(&song);
    let mut edited = song.clone();
    for edit in &edits {
        edited.apply(edit.clone()).unwrap();
    }
    edits.extend(pan_edits(&edited));
    (song, edits)
}

/// `version-7` was written by the last version of the app without song IDs, at c0a0940. It
/// crashed after some edits.
#[test]
fn a_project_from_before_song_ids_still_opens() {
    const PROJECT: &str = include_str!("version-7/Song.freeq/project.json");
    const JOURNAL: &str = include_str!("version-7/Song.freeq/journal.log");
    let (_folder, path) = old_project([7, 7], [PROJECT, JOURNAL]);

    let (song, edits) = song_from_version_7();
    let (opened, _) = opens_with(&path, song, edits);
    assert_eq!(
        (opened.identity.created, opened.identity.made_from),
        (None, None)
    );

    // Saving without the edits adds the ID, room for sound files and that clips are heard as
    // they were played. It changes nothing else.
    let identity = opened.identity;
    let mut project = opened.project.unwrap();
    project.discard_unsaved().unwrap();
    project.save(&opened.song).unwrap();
    drop(project);
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let lines = format!(
        "\"version\": 18,\n  \"song_id\": \"{}\",\n  \"created\": null,\n  \"made_from\": null,",
        identity.id
    );
    let text = text.replace(",\n        \"zones\": []", "");
    let text = text.replace("\"timing\": null,\n              ", "");
    // A track's outputs have moved to the things that people can change.
    let without = |text: &str| text.replace("\n      \"output\": \"main\",", "");
    let older = PROJECT.replacen("\"version\": 7,", &lines, 1);
    assert_eq!(without(&text), without(&older));
    assert_eq!(Project::open(&path).unwrap().identity, identity);
}

/// Version 7 had one edit on each line. A crash can leave both kinds in one journal.
#[test]
fn whole_actions_can_follow_older_lines_in_one_journal() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    fs::create_dir(&path).unwrap();
    let project = include_str!("version-7/Song.freeq/project.json");
    let old = include_str!("version-7/Song.freeq/journal.log");
    fs::write(path.join("project.json"), project).unwrap();
    let journal = path.join("journal.log");
    fs::write(&journal, old).unwrap();
    let opened = Project::open(&path).unwrap();
    let before = opened.unsaved.unwrap();
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    let edits = effect_edits(&before);
    project.record(&edits).unwrap();
    drop(project);
    let mut after = before.clone();
    for edit in edits {
        after.apply(edit).unwrap();
    }
    let whole = fs::read_to_string(&journal).unwrap();
    assert!(whole.starts_with(old), "the old lines are still there");
    assert_eq!(whole.lines().count(), old.lines().count() + 1);
    for cut in old.len()..=whole.len() {
        fs::write(&journal, &whole[..cut]).unwrap();
        let opened = Project::open(&path).unwrap();
        let expected = if cut == whole.len() { &after } else { &before };
        assert_eq!(opened.unsaved.as_ref(), Some(expected), "cut at {cut}");
        assert_eq!(opened.problems, [""; 0], "cut at {cut}");
    }
}

/// The song in `version-8`, and the edits that followed its last save, with one of every
/// kind.
fn song_from_version_8() -> (Song, Vec<Command>) {
    let (mut song, edits) = song_from_version_7();
    for edit in edits {
        song.apply(edit).unwrap();
    }
    let mut edits = edits_from_version_6(&song);
    let mut edited = song.clone();
    for edit in &edits {
        edited.apply(edit.clone()).unwrap();
    }
    edits.extend(pan_edits(&edited));
    (song, edits)
}

/// `version-8` was written by the last version of the app without sound files, at 7852f74. It
/// crashed after some edits, which came in groups of up to three.
#[test]
fn a_project_from_before_sound_files_still_opens() {
    const PROJECT: &str = include_str!("version-8/Song.freeq/project.json");
    const JOURNAL: &str = include_str!("version-8/Song.freeq/journal.log");
    let (_folder, path) = old_project([8, 8], [PROJECT, JOURNAL]);

    let (song, edits) = song_from_version_8();
    let (opened, mut song) = opens_with(&path, song, edits);
    let id = opened.identity.id.to_string();
    assert!(PROJECT.contains(&id) && JOURNAL.contains(&id));

    // A sound can follow in the same journal, and it saves again.
    let mut project = opened.project.unwrap();
    project.keep_unsaved().unwrap();
    let file = project.media().add(b"a sound", "wav").unwrap();
    let device = song.tracks().next().unwrap().1.instrument().0;
    let zone = Zone::whole(common::sound(&file, 1_000));
    let edit = Command::SetZone(device, Some(Box::new(zone)));
    song.apply(edit.clone()).unwrap();
    project.record(&[edit]).unwrap();
    drop(project);
    recovers_and_saves(&path, song);
}

const KICK: &str = "85944171f73967e8.wav";

#[test]
fn sound_files_are_written_in_a_form_that_people_can_read() {
    let folder = Folder::new();
    let mut song = song();
    let path = saved(&folder, &song);
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut zone = Zone::whole(common::sound(KICK, 52_123));
    zone.start = 100;
    let edits = [
        Command::SetZone(first_synth(), Some(Box::new(zone.clone()))),
        Command::SetZone(first_synth(), None),
    ];
    project.record(&edits).unwrap();
    let journal = fs::read_to_string(path.join("journal.log")).unwrap();
    let lines: Vec<_> = journal.lines().skip(1).collect();
    assert_eq!(
        lines,
        [entry(&[
            concat!(
                r#"{"zone":[0,{"file":"85944171f73967e8.wav","name":"Kick 04.wav","#,
                r#""sample_rate":44100,"frames":52123,"start":100,"end":52123,"#,
                r#""loop_start":0,"loop_end":52123}]}"#
            ),
            r#"{"zone":[0,null]}"#,
        ])]
    );
    song.apply(edits[0].clone()).unwrap();
    project.save(&song).unwrap();
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    let expected = r#"
        "controls": {},
        "zones": [
          {
            "file": "85944171f73967e8.wav",
            "name": "Kick 04.wav",
            "sample_rate": 44100,
            "frames": 52123,
            "start": 100,
            "end": 52123,
            "loop_start": 0,
            "loop_end": 52123
          }
        ]
      },
"#;
    assert!(text.contains(expected), "{text}");
}

/// Three tracks, each with its own sound file.
fn three_sounds() -> Song {
    let mut song = three_tracks();
    let devices: Vec<_> = song.tracks().map(|(_, t)| t.instrument().0).collect();
    for (number, device) in (1..).zip(devices) {
        let zone = Zone::whole(common::sound(&format!("{number:016x}.wav"), 1_000 * number));
        song.apply(Command::SetZone(device, Some(Box::new(zone))))
            .unwrap();
    }
    song
}

fn zones(song: &Song) -> Vec<Option<&Zone>> {
    song.tracks().map(|(_, track)| track.zone()).collect()
}

#[test]
fn damage_to_a_sound_file_is_explained_and_loses_only_that() {
    let song = three_sounds();
    let text = text_of(&song);
    let whole = zones(&song);
    assert_eq!(whole.iter().flatten().count(), 3);
    let second = text.match_indices("\"zones\": [").nth(1).unwrap().0;
    // Each is only changed in the second track.
    for (good, bad) in [
        ("0000000000000002.wav", "../../secret.wav"),
        ("0000000000000002.wav", "/etc/passwd"),
        ("0000000000000002.wav", "0000000000000002"),
        ("\"Kick 04.wav\"", "\"\""),
        ("\"Kick 04.wav\"", "5"),
        ("\"file\"", "\"fil\""),
        ("\"loop_end\"", "\"loop\""),
        ("\"start\": 0", "\"start\": -1"),
        ("\"start\": 0", "\"start\": 1999"),
        ("\"end\": 2000", "\"end\": 2001"),
        ("\"loop_start\": 0", "\"loop_start\": 0.5"),
        ("\"loop_start\": 0", "\"loop_start\": 18446744073709551615"),
        ("\"frames\": 2000", "\"frames\": 99999999999999999999"),
        ("\"frames\": 2000", "\"frames\": 43200001"),
        ("\"sample_rate\": 44100", "\"sample_rate\": 0"),
        // The last two are no longer valid JSON.
        ("\"start\": 0", "\"start\": #"),
        ("\"loop_end\": 2000", "\"loop_end\": "),
    ] {
        let (before, after) = text.split_at(second);
        let bad = before.to_owned() + &after.replacen(good, bad, 1);
        assert_ne!(bad, text, "{good}");
        let is_json = !bad.contains('#') && !bad.contains("\"loop_end\": \n");
        let opened = open_text(&bad).unwrap();
        let problems = &opened.problems;
        assert_eq!(problems.len(), 2 - usize::from(is_json), "{problems:?}");
        let last = problems.last().unwrap();
        assert!(last.contains("sound file of “"), "{problems:?}");
        assert!(opened.project.is_none(), "it must not be saved over");
        assert_eq!(zones(&opened.song), [whole[0], None, whole[2]], "{bad}");
        assert_eq!(sounds(&opened.song), sounds(&song));
        assert_eq!(kinds(&opened.song), KINDS);
        assert!(opened.song.notes().eq(song.notes()));
    }
    // Damage somewhere else keeps them all.
    for (good, bad, count) in [
        ("\"tracks\": [", "\"tracks\": #", 1),
        ("\"freequency.synth\"", "5", 1),
        ("\"instrument\": {", "\"instrument\": ", 2),
    ] {
        let bad = text.replacen(good, bad, 1);
        assert_ne!(bad, text);
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.problems.len(), count, "{:?}", opened.problems);
        assert_eq!(zones(&opened.song), whole, "{bad}");
        assert!(opened.song.notes().eq(song.notes()));
    }
}

#[test]
fn the_first_of_several_sound_files_is_kept() {
    let song = three_sounds();
    let text = text_of(&song);
    let start = text.find("\"zones\": [").unwrap() + 10;
    let end = start + text[start..].find("}\n").unwrap() + 1;
    let zone = &text[start..end];
    let other = zone
        .trim_start_matches(": [")
        .replace("0001.wav", "0009.wav");
    let two = format!("{}{zone},{other}{}", &text[..start], &text[end..]);
    for (text, count) in [
        (two.clone(), 1),
        (two.replacen("\"scenes\": []", "\"scenes\": #", 1), 2),
    ] {
        let opened = open_text(&text).unwrap();
        assert_eq!(opened.problems.len(), count, "{:?}", opened.problems);
        let last = opened.problems.last().unwrap();
        assert!(last.contains("several sound files"), "{last}");
        assert_eq!(opened.song, song);
    }
    // Something else in its place is damage, and nothing at all is not.
    let whole = format!("{}{}", &text[start - 9..end], "\n        ]");
    for (bad, count) in [("zones\": {}", 1), ("zones\": null", 1), ("zone\": []", 0)] {
        let bad = text.replacen(&whole, bad, 1);
        assert_ne!(bad, text);
        let opened = open_text(&bad).unwrap();
        assert_eq!(opened.problems.len(), count, "{:?}", opened.problems);
        assert_eq!(zones(&opened.song)[1..], zones(&song)[1..]);
        assert_eq!(zones(&opened.song)[0], None);
    }
}

#[test]
fn a_song_with_far_too_much_sound_keeps_its_tracks() {
    let song = three_sounds();
    let mut text = text_of(&song);
    for frames in [1_000, 2_000] {
        text = text.replace(&format!("\"frames\": {frames},"), "\"frames\": 20000000,");
    }
    let text = text.replace("\"frames\": 3000", "\"frames\": 4000000");
    let opened = open_text(&text).unwrap();
    assert_eq!(opened.problems.len(), 1, "{:?}", opened.problems);
    assert!(
        opened.problems[0].contains("too much sound"),
        "{:?}",
        opened.problems
    );
    let there: Vec<_> = zones(&opened.song).iter().map(Option::is_some).collect();
    assert_eq!(there, [true, true, false]);
    assert!(opened.song.notes().eq(song.notes()));
}

#[test]
fn a_song_with_sounds_cut_short_anywhere_never_mixes_them_up() {
    let song = three_sounds();
    let text = text_of(&song);
    let whole = zones(&song);
    let mut most = 0;
    for (cut, _) in text.trim_end().char_indices() {
        let Ok(opened) = open_text(&text[..cut]) else {
            assert_eq!(most, 0);
            continue;
        };
        let found = zones(&opened.song);
        let count = found.iter().flatten().count();
        assert!(count >= most, "cut at {cut}");
        most = count;
        for (found, whole) in found.iter().zip(&whole) {
            assert!(found.is_none() || found == whole, "cut at {cut}");
        }
        assert!(!opened.problems.is_empty() && opened.project.is_none());
    }
    assert_eq!(most, 3);
}

#[test]
fn a_copy_with_new_numbers_keeps_its_sound_files() {
    let mut song = three_sounds();
    let high = 1 << 52;
    song.start_ids_at(
        TrackId::new(high),
        ClipId::new(high),
        NoteId::new(high),
        DeviceId::new(high),
    );
    let opened = open_text(&text_of(&song)).unwrap();
    assert!(opened.project.is_none());
    assert_eq!(zones(&opened.song), zones(&song));
}

/// The song in `version-9`, and the edits that followed its last save, in the groups that
/// they came in.
fn song_from_version_9() -> (Song, Vec<Vec<Command>>) {
    let (mut song, edits) = song_from_version_8();
    for edit in edits {
        song.apply(edit).unwrap();
    }
    let (track, first) = song.tracks().next().unwrap();
    let device = first.instrument().0;
    let zone = Zone::whole(common::sound("f2bef514389110bb.wav", 1_000));
    let new = song.new_device_id();
    let effect = Box::new(Effect::new("freequency.echo"));
    let edits = vec![
        vec![Command::SetZone(device, Some(Box::new(zone)))],
        vec![
            Command::AddEffect(Chain::Track(track), new, 0, effect),
            Command::SetControl(new, ControlId(1), Some(0.5)),
        ],
        vec![
            Command::SwitchEffect(new, false),
            Command::SetMainVolume(-6.0),
        ],
    ];
    (song, edits)
}

/// `version-9` was written by the last version of the app without drum pads, at 62569b4. It
/// crashed after some edits.
#[test]
fn a_project_from_before_drum_pads_still_opens() {
    let (_folder, path) = old_project(
        [9, 9],
        [
            include_str!("version-9/Song.freeq/project.json"),
            include_str!("version-9/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_9();
    opens_with(&path, song, edits.into_iter().flatten());
}

/// The song in `version-10`, and the edits that followed its last save, in the groups that
/// they came in.
fn song_from_version_10() -> (Song, Vec<Vec<Command>>) {
    let (mut song, edits) = song_from_version_9();
    for edit in edits.into_iter().flatten() {
        song.apply(edit).unwrap();
    }
    let kick = |note| PadInfo {
        note,
        name: "Kick".into(),
        color: 3,
        volume_db: -2.5,
        pan: 0.25,
        muted: false,
        cut_by: BTreeSet::new(),
    };
    let rack = common::new_track(&song).with_kind(Track::RACK);
    let (track, clip) = (song.new_track_id(), song.new_clip_id());
    song.apply(Command::AddTrack(track, 1, Box::new(rack)))
        .unwrap();
    let pad = Pad::new(kick(36), song.new_device_id()).with_kind("freequency.drum-kit");
    song.apply(Command::AddPad(track, song.new_pad_id(), Box::new(pad)))
        .unwrap();
    let hit = Command::AddNote(clip, song.new_note_id(), note(36, 0));
    song.apply(hit).unwrap();
    let new = song.new_clip_id();
    let filled = Clip::new(ClipTimes::new(bar_start(4), bar_start(1)));
    let filled = filled.with_notes([(song.new_note_id(), note(38, 2))]);
    let edits = vec![
        vec![
            Command::AddClip(track, new, Box::new(filled)),
            Command::ChangePad(PadId::new(0), kick(38)),
        ],
        vec![Command::RemoveClip(clip)],
    ];
    (song, edits)
}

/// `version-10` was written by the last version of the app without movements of the pedal and
/// the wheels. It crashed after some edits.
#[test]
fn a_project_from_before_movements_still_opens() {
    let (_folder, path) = old_project(
        [10, 10],
        [
            include_str!("version-10/Song.freeq/project.json"),
            include_str!("version-10/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_10();
    opens_with(&path, song, edits.into_iter().flatten());
}

/// What `version-11` holds: its song, and the edits that were not saved. Each inner list was
/// written at once.
fn song_from_version_11() -> (Song, Vec<Vec<Command>>) {
    let (mut song, edits) = song_from_version_10();
    for edit in edits.into_iter().flatten() {
        song.apply(edit).unwrap();
    }
    let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
    let bar = 0..bar_start(1);
    for (kind, moves) in [
        (MoveKind::Pedal, vec![(0, 1), (STEP, 0)]),
        (MoveKind::Bend, vec![(5, -8_192), (STEP, 0)]),
    ] {
        let set = Command::SetMoves(clip, kind, bar.clone(), moves);
        song.apply(set).unwrap();
    }
    let edits = vec![
        vec![
            Command::SetMoves(clip, MoveKind::Wheel, bar, vec![(7, 90)]),
            Command::AddNote(clip, song.new_note_id(), note(90, 5)),
        ],
        vec![Command::SetMoves(clip, MoveKind::Pedal, 0..STEP, vec![])],
    ];
    (song, edits)
}

/// `version-11` was written by the last version of the app in which no pad had a sound file.
/// It crashed after some edits.
#[test]
fn a_project_from_before_pads_had_sounds_still_opens() {
    let (_folder, path) = old_project(
        [11, 12],
        [
            include_str!("version-11/Song.freeq/project.json"),
            include_str!("version-11/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_11();
    opens_with(&path, song, edits.into_iter().flatten());
}

/// What `version-12` holds: its song, and the edits that were not saved. Each inner list was
/// written at once.
fn song_from_version_12() -> (Song, Vec<Vec<Command>>) {
    let (mut song, edits) = song_from_version_11();
    for edit in edits.into_iter().flatten() {
        song.apply(edit).unwrap();
    }
    let rack = song.tracks().find(|(_, track)| track.kind() == Track::RACK);
    let track = rack.unwrap().0;
    let zone = |frames| Zone::whole(common::sound("f2bef514389110bb.wav", frames));
    let info = |note: u8| PadInfo {
        note,
        name: "Own".into(),
        color: 1,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: BTreeSet::new(),
    };
    let device = song.new_device_id();
    let pad = Pad::new(info(40), device).with_kind("freequency.sampler");
    song.apply(Command::AddPad(track, song.new_pad_id(), Box::new(pad)))
        .unwrap();
    song.apply(Command::SetZone(device, Some(Box::new(zone(1_000)))))
        .unwrap();
    let pad = Pad::new(info(41), song.new_device_id()).with_kind("freequency.sampler");
    let next = pad.instrument().0;
    let edits = vec![
        vec![
            Command::AddPad(track, song.new_pad_id(), Box::new(pad)),
            Command::SetZone(next, Some(Box::new(zone(1_000)))),
        ],
        vec![Command::SetZone(device, None)],
    ];
    (song, edits)
}

/// `version-12` was written by the last version of the app in which notes could not move by
/// themselves, at 3a9be81. It crashed after some edits.
#[test]
fn a_project_from_before_notes_could_move_still_opens() {
    let (_folder, path) = old_project(
        [12, 13],
        [
            include_str!("version-12/Song.freeq/project.json"),
            include_str!("version-12/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_12();
    opens_with(&path, song, edits.into_iter().flatten());
}

/// What `version-13` holds: its song, and the edits that were not saved. Each inner list was
/// written at once.
fn song_from_version_13() -> (Song, Vec<Vec<Command>>) {
    let (mut song, edits) = song_from_version_11();
    for edit in edits.into_iter().flatten() {
        song.apply(edit).unwrap();
    }
    let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
    let moving = song.new_note_id();
    let slide = NoteMoves::default()
        .with(NoteMoveKind::Pitch, vec![(0, 0), (STEP, 200)])
        .with(NoteMoveKind::Loudness, vec![(5, -40)]);
    let add = Command::AddMovingNote(clip, moving, note(91, 7), Box::new(slide));
    song.apply(add).unwrap();
    let wobble = vec![(0, 10), (50, -10)];
    let edits = vec![
        vec![
            Command::SetNoteMoves(moving, NoteMoveKind::Brightness, wobble),
            Command::AddNote(clip, song.new_note_id(), note(92, 3)),
        ],
        vec![Command::SetNoteMoves(
            moving,
            NoteMoveKind::Loudness,
            vec![],
        )],
    ];
    (song, edits)
}

/// `version-13` was written by the last version of the app in which every clip was heard as it
/// was played. It crashed after some edits.
#[test]
fn a_project_from_before_timing_still_opens() {
    let (_folder, path) = old_project(
        [13, 14],
        [
            include_str!("version-13/Song.freeq/project.json"),
            include_str!("version-13/Song.freeq/journal.log"),
        ],
    );

    let (song, edits) = song_from_version_13();
    opens_with(&path, song, edits.into_iter().flatten());
}

#[test]
fn a_new_instrument_comes_back_from_the_journal() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let mut project = Project::open(&path).unwrap().project.unwrap();
    let mut expected = song();
    let track = expected.tracks().next().unwrap().0;
    let mut sound = Sound::default();
    sound.set_preset(Some(PresetId(3)));
    sound.set_control(ControlId(1), Some(0.5)).unwrap();
    let instrument = Instrument {
        kind: "freequency.drum-kit".into(),
        sound,
        zone: Some(Zone::whole(common::sound("f2bef514389110bb.wav", 1_000))),
        recorded: None,
    };
    let edit = Command::SetInstrument(track, expected.new_device_id(), Box::new(instrument));
    expected.apply(edit.clone()).unwrap();
    project.record(&[edit]).unwrap();
    drop(project);

    let journal = path.join("journal.log");
    let whole = fs::read_to_string(&journal).unwrap();
    assert!(whole.contains(r#"{"instrument":{"track":0,"#), "{whole}");
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.as_ref(), Some(&expected));
    drop(opened);

    // The version before had every line but this one, so its journals still open.
    let older = whole.replacen(r#"{"journal":20,"#, r#"{"journal":10,"#, 1);
    assert_ne!(older, whole);
    fs::write(&journal, older).unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.unsaved.as_ref(), Some(&expected));
    drop(opened);

    // A line that was still being written is dropped.
    let first = whole.find('\n').unwrap() + 1;
    for cut in first..whole.len() {
        fs::write(&journal, &whole[..cut]).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.unsaved, None, "cut at {cut}");
        assert_eq!(opened.song, song(), "cut at {cut}");
    }
}

#[test]
fn a_journal_made_to_be_slow_still_opens_soon() {
    let folder = Folder::new();
    let path = saved(&folder, &song());
    let journal = path.join("journal.log");
    let mut project = Project::open(&path).unwrap().project.unwrap();
    project.record(&action().0).unwrap();
    drop(project);
    let text = fs::read_to_string(&journal).unwrap();
    let (_, fingerprint) = text.split_once("\"follows\":\"").unwrap();
    let start = |edits: &str| {
        let follows = &fingerprint[..16];
        format!("{{\"again\":{{\"follows\":\"{follows}\",\"edits\":[{edits}]}}}}\n")
    };
    let good = start("{\"tempo\":133.0}");
    // Each of these is made and then undone, because its last edit is refused.
    let bad = start("{\"tempo\":144.0},{\"remove\":99999}");
    let tempo = |bad_lines: usize| {
        fs::write(&journal, format!("{text}{good}{}", bad.repeat(bad_lines))).unwrap();
        Project::open(&path).unwrap().unsaved.unwrap().tempo()
    };
    // Real damage spoils a few, so those before them still count.
    assert_eq!(tempo(20), Tempo::new(133.0).unwrap());
    // Nobody waits for thousands. What was recorded before them is still there.
    assert_eq!(tempo(5_000), Tempo::new(150.0).unwrap());
}
