//! Lines that move controls, in files and journals.

mod common;

use std::{fs, ops::Range};

use common::{Folder, Random, create, new_track, open_text, text_of};
use fq_format::Project;
use fq_model::{
    Command, ControlId, History, Pad, PadInfo, Song, Track,
    automation::{Owner, PAN, Point, Target, VOLUME},
};

const ALL: Range<i64> = 0..Song::LONGEST + 1;
const CUTOFF: ControlId = ControlId(30);

/// A song whose volume, pan and filter move, and a pad that does.
fn song() -> Song {
    let mut song = Song::default();
    let (track, synth) = song
        .tracks()
        .map(|(id, track)| (id, track.instrument().0))
        .next()
        .unwrap();
    let rack = new_track(&song).with_kind(Track::RACK);
    let rack_id = song.new_track_id();
    song.apply(Command::AddTrack(rack_id, 1, Box::new(rack)))
        .unwrap();
    let info = PadInfo {
        note: 36,
        name: "Kick".into(),
        color: 0,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: Default::default(),
    };
    let pad = song.new_pad_id();
    let new = Pad::new(info, song.new_device_id());
    song.apply(Command::AddPad(rack_id, pad, Box::new(new)))
        .unwrap();
    let owner = Owner::Track(track);
    for (target, points) in [
        (
            Target::new(owner, VOLUME),
            vec![Point::new(0, -60.0), Point::new(645_120, 0.0).held()],
        ),
        (Target::new(owner, PAN), vec![Point::new(20_160, -0.25)]),
        (
            Target::device(synth, CUTOFF),
            vec![Point::new(0, 200.0).bent(0.5), Point::new(80_640, 8_000.5)],
        ),
        (
            Target::new(Owner::Pad(pad), VOLUME),
            vec![Point::new(7, -6.0)],
        ),
    ] {
        song.apply(Command::SetPoints(target, ALL, points)).unwrap();
    }
    song
}

fn opened(text: &str) -> (Song, Vec<String>) {
    let opened = open_text(text).unwrap();
    (opened.song, opened.problems)
}

fn lines(song: &Song) -> Vec<(Target, Vec<Point>)> {
    let lines = song.all_lines();
    lines
        .map(|(target, line)| (target, line.points().to_vec()))
        .collect()
}

#[test]
fn lines_come_back_exactly_and_the_file_can_be_read() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    create(&path, &song()).unwrap().close().unwrap();
    let opened = Project::open(&path).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.song, song());
    let text = fs::read_to_string(path.join("project.json")).unwrap();
    for expected in [
        r#"      "automation": [
        [1, 0, -60.0, 0.0, false],
        [1, 645120, 0.0, 0.0, true],
        [2, 20160, -0.25, 0.0, false]
      ],
      "instrument": {"#,
        r#"        "automation": [
          [30, 0, 200.0, 0.5, false],
          [30, 80640, 8000.5, 0.0, false]
        ],
        "controls": {},"#,
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn edits_to_lines_survive_a_crash() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song()).unwrap();
    let mut history = History::new(song());
    let targets: Vec<_> = lines(&song())
        .into_iter()
        .map(|(target, _)| target)
        .collect();
    for (tick, target) in (100..).zip(targets) {
        let points = vec![Point::new(tick, 0.5).bent(-0.25).held()];
        let set = Command::SetPoints(target, 50..tick + 1, points);
        history.apply(set).unwrap();
        history.end_step();
    }
    history.undo();
    project.record(&history.take_changes()).unwrap();
    // The app stops here without saving.
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(
        &opened.unsaved.expect("edits were recovered"),
        history.song()
    );
}

#[test]
fn damage_to_a_line_loses_only_that_point() {
    let text = text_of(&song());
    let whole = lines(&song());
    for (old, new, place, name) in [
        ("[1, 645120, 0.0,", "[1, 645120, 9.0,", 0, "“Track 1”"),
        ("[1, 645120, 0.0,", "[1, 0, 0.0,", 0, "“Track 1”"),
        ("[1, 645120, 0.0,", "[1, \"x\", 0.0,", 0, "“Track 1”"),
        ("[30, 80640,", "[30, -5,", 2, "automation"),
        (
            "80640, 8000.5, 0.0,",
            "80640, 8000.5, 2.0,",
            2,
            "automation",
        ),
    ] {
        assert!(text.contains(old), "{old}");
        let (song, problems) = opened(&text.replacen(old, new, 1));
        let mut expected = whole.clone();
        expected[place].1.truncate(1);
        assert_eq!(lines(&song), expected, "{new}");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(name), "{problems:?}");
    }
    // The whole list.
    let (song, problems) =
        opened(&text.replacen("\"automation\": [", "\"automation\": 5, \"x\": [", 1));
    assert_eq!(lines(&song), whole[2..]);
    assert_eq!(problems.len(), 1, "{problems:?}");
}

#[test]
fn a_file_cut_short_keeps_the_lines_before_that() {
    let text = text_of(&song());
    let end = text.find("\"effects\"").unwrap();
    let (song, problems) = opened(&text[..end]);
    assert_eq!(lines(&song), lines(&self::song())[..3]);
    assert!(!problems.is_empty());
}

#[test]
fn a_file_with_too_many_points_keeps_everything_else() {
    let many: Vec<_> = (0..=Song::MOST_POINTS)
        .map(|tick| format!("[30, {tick}, 1.0, 0.0, false]"))
        .collect();
    let text = text_of(&song());
    let text = text.replacen(
        "[30, 0, 200.0, 0.5, false],",
        &format!("{},", many.join(",")),
        1,
    );
    let text = text.replacen(
        "[30, 80640, 8000.5, 0.0, false]",
        "[31, 0, 1.0, 0.0, false]",
        1,
    );
    let (song, problems) = opened(&text);
    assert_eq!(song.tracks().count(), 2);
    assert_eq!(lines(&song), lines(&self::song())[3..]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("too much"), "{problems:?}");
}

#[test]
fn a_song_from_before_automation_has_none_and_opens_without_a_word() {
    let text = text_of(&Song::default());
    assert!(!text.contains("automation"));
    let older = text.replacen("\"version\": 21", "\"version\": 20", 1);
    let (song, problems) = opened(&older);
    assert_eq!(song, Song::default());
    assert_eq!(problems, [""; 0]);
}

#[test]
fn random_songs_have_lines() {
    let mut random = Random(0x0BAD_5EED);
    let lines: usize = (0..60).map(|_| random.song().all_lines().count()).sum();
    assert!(lines > 20, "{lines}");
}
