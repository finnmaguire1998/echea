//! Recordings in progress, and what a crash leaves of them.

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
};

use common::{Folder, create, new_sound_track};
use fq_format::{
    Project, RecordingInfo, SavedRecording,
    recording_file::{RecordingFile, read},
};
use fq_model::{Command, Gap, PlayedPass, Song, TrackId};

const RATE: u32 = 8_000;

fn song() -> (Song, TrackId) {
    let mut song = Song::default();
    let track = song.new_track_id();
    let add = Command::AddTrack(track, 1, Box::new(new_sound_track(&song)));
    song.apply(add).unwrap();
    (song, track)
}

fn info(track: TrackId) -> RecordingInfo {
    RecordingInfo {
        track,
        name: "Voice 1".into(),
        free: 77,
    }
}

fn sound(frames: usize) -> Vec<f32> {
    let angle = |i: usize| i as f32 * i as f32 / 1e6;
    (0..frames).map(|i| angle(i).sin() / 2.0).collect()
}

fn pass(from: u64, to: u64, tick: i64) -> PlayedPass {
    PlayedPass {
        shown: from..to,
        tick: Some(tick),
        skipped: 3,
        captured: from as i64 - 50,
        correction: 50,
    }
}

/// A file with this sound. Dropping it is like a crash.
fn write(path: &Path, samples: &[f32]) -> RecordingFile {
    let mut file = RecordingFile::create(path, RATE, 1).unwrap();
    file.append(samples).unwrap();
    file
}

fn inside(folder: &Path) -> Vec<String> {
    let Ok(all) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let names = all.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

fn open(path: &PathBuf) -> (Project, Song) {
    let opened = Project::open(path).unwrap();
    let song = opened.unsaved.unwrap_or(opened.song);
    (opened.project.unwrap(), song)
}

#[test]
fn a_recording_ends_up_in_the_song_and_nowhere_else() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (mut song, track) = song();
    let mut project = create(&path, &song).unwrap();
    let mut log = project.start_recording(&info(track)).unwrap();
    assert_eq!(inside(&path.join("recordings")), ["1.log"]);
    let samples = sound(20_000);
    write(log.path(), &samples).finish().unwrap();
    log.pass(0, &pass(100, 20_000, 0), true).unwrap();
    let recording = SavedRecording {
        path: log.path().to_owned(),
        name: "Voice 1".into(),
        sample_rate: RATE,
        channels: 1,
        frames: 20_000,
        passes: vec![pass(100, 20_000, 0)],
        gaps: Vec::new(),
        too_loud: vec![5],
    };
    let performance = project.keep_recording(&recording).unwrap();
    let edits = song.record(track, &performance, 77).unwrap();
    for edit in &edits {
        song.apply(edit.clone()).unwrap();
    }
    project.follow_sounds(&song).unwrap();
    project.record(&edits).unwrap();
    project.forget_recording(log.path()).unwrap();
    assert_eq!(inside(&path.join("recordings")), Vec::<String>::new());
    let file = song.timeline_files().next().unwrap().file.clone();
    assert_eq!(inside(&path.join("media")), [file.clone()]);
    let kept = read(&path.join("media").join(&file), 0..u64::MAX).unwrap();
    assert!(kept.iter().zip(&samples).all(|(a, b)| (a - b).abs() < 1e-6));
    drop((project, log));
    let (project, opened) = open(&path);
    assert_eq!(opened, song);
    assert!(project.unfinished_recordings(&song).is_empty());
}

#[test]
fn a_crash_while_recording_loses_nothing_that_reached_the_disk() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (song, track) = song();
    let mut project = create(&path, &song).unwrap();
    let mut log = project.start_recording(&info(track)).unwrap();
    let mut file = write(log.path(), &sound(10_000));
    file.save_length().unwrap();
    log.pass(0, &pass(1_000, 1_000, 0), false).unwrap();
    log.pass(0, &pass(1_000, 5_000, 0), true).unwrap();
    log.pass(1, &pass(5_000, 5_000, 0), false).unwrap();
    // It was saved meanwhile, and that empties the journal of the song.
    project.save(&song).unwrap();
    file.append(&sound(2_000)).unwrap();
    // While it is under way, nobody takes it for lost.
    assert!(project.unfinished_recordings(&song).is_empty());
    drop((file, log, project));

    let (mut project, mut opened) = open(&path);
    let found = project.unfinished_recordings(&opened);
    let [found] = &found[..] else {
        panic!("one recording: {found:?}")
    };
    assert_eq!(found.info, Some(info(track)));
    let recording = &found.recording;
    assert_eq!((recording.frames, recording.channels), (12_000, 1));
    assert_eq!(
        recording.passes,
        [pass(1_000, 5_000, 0), pass(5_000, 12_000, 0)]
    );
    let performance = project.keep_recording(recording).unwrap();
    let edits = opened.record(track, &performance, 77).unwrap();
    for edit in edits {
        opened.apply(edit).unwrap();
    }
    let (_, clip) = opened.track(track).unwrap().sound_clips().next().unwrap();
    assert_eq!(clip.takes.as_ref().unwrap().count(), 2);
}

#[test]
fn a_crash_while_keeping_a_recording_neither_loses_nor_doubles_it() {
    for step in 0..3 {
        let folder = Folder::new();
        let path = folder.join("Song.echea");
        let (mut song, track) = song();
        let mut project = create(&path, &song).unwrap();
        let log = project.start_recording(&info(track)).unwrap();
        write(log.path(), &sound(9_000)).finish().unwrap();
        let recording = SavedRecording {
            path: log.path().to_owned(),
            name: "Voice 1".into(),
            sample_rate: RATE,
            channels: 1,
            frames: 9_000,
            passes: vec![pass(0, 9_000, 0)],
            gaps: vec![Gap {
                at: 7,
                silent: 8,
                cut: 9,
            }],
            too_loud: vec![5],
        };
        let performance = project.keep_recording(&recording).unwrap();
        let edits = song.record(track, &performance, 0).unwrap();
        for edit in &edits {
            song.apply(edit.clone()).unwrap();
        }
        if step == 1 {
            project.record(&edits).unwrap();
        }
        if step == 2 {
            project.save(&song).unwrap();
        }
        drop((project, log));
        let (mut project, opened) = open(&path);
        let found = project.unfinished_recordings(&opened);
        if step == 0 {
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].info, Some(info(track)));
            let again = project.keep_recording(&found[0].recording).unwrap();
            assert_eq!(again, performance);
        } else {
            assert!(found.is_empty(), "{step}");
            assert!(inside(&path.join("recordings")).is_empty());
        }
    }
}

#[test]
fn a_recording_whose_notes_are_lost_is_still_found() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (song, track) = song();
    let project = create(&path, &song).unwrap();
    let log = project.start_recording(&info(track)).unwrap();
    drop(write(log.path(), &sound(900)));
    let notes = log.path().with_extension("log");
    drop((log, project));
    for damage in [Some("{\"recording\": 1, \"tra"), None] {
        match damage {
            Some(text) => fs::write(&notes, text).unwrap(),
            None => fs::remove_file(&notes).unwrap(),
        }
        let (project, song) = open(&path);
        let found = project.unfinished_recordings(&song);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].info, None);
        let passes = &found[0].recording.passes;
        assert_eq!((passes.len(), &passes[0].shown), (1, &(0..900)));
        assert_eq!(passes[0].tick, None);
    }
}

#[test]
fn an_empty_recording_leaves_nothing_behind() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (song, track) = song();
    let project = create(&path, &song).unwrap();
    let first = project.start_recording(&info(track)).unwrap();
    let second = project.start_recording(&info(track)).unwrap();
    assert_ne!(first.path(), second.path());
    drop(write(second.path(), &[]));
    drop((first, second, project));
    let (project, song) = open(&path);
    assert!(project.unfinished_recordings(&song).is_empty());
    assert!(inside(&path.join("recordings")).is_empty());
}

#[test]
fn a_file_that_is_not_ours_is_left_alone() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (song, _) = song();
    create(&path, &song).unwrap().close().unwrap();
    let recordings = path.join("recordings");
    fs::create_dir(&recordings).unwrap();
    fs::write(recordings.join("5.wav"), "mine").unwrap();
    fs::write(recordings.join("letter.txt"), "mine").unwrap();
    let (project, song) = open(&path);
    assert!(project.unfinished_recordings(&song).is_empty());
    assert_eq!(inside(&recordings), ["5.wav", "letter.txt"]);
    let log = project.start_recording(&info(TrackId::new(1))).unwrap();
    assert!(log.path().ends_with("6.wav"));
    #[cfg(unix)]
    {
        drop((log, project));
        let (elsewhere, other) = (folder.join("Elsewhere"), folder.join("Other.echea"));
        fs::create_dir(&elsewhere).unwrap();
        create(&other, &song).unwrap().close().unwrap();
        std::os::unix::fs::symlink(&elsewhere, other.join("recordings")).unwrap();
        let (project, song) = open(&other);
        assert!(project.start_recording(&info(TrackId::new(1))).is_err());
        assert!(project.unfinished_recordings(&song).is_empty());
        assert!(inside(&elsewhere).is_empty());
    }
}

#[test]
fn a_long_recording_is_kept_in_files_that_a_song_can_have() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let (song, track) = song();
    let mut project = create(&path, &song).unwrap();
    let log = project.start_recording(&info(track)).unwrap();
    let most = Song::LONGEST_SOUND as usize;
    let frames = most * 2 + most / 2;
    let mut file = RecordingFile::create(log.path(), RATE, 1).unwrap();
    let piece = sound(1_000_003);
    for _ in 0..frames / piece.len() {
        file.append(&piece).unwrap();
    }
    file.append(&piece[..frames % piece.len()]).unwrap();
    file.finish().unwrap();
    let recording = SavedRecording {
        path: log.path().to_owned(),
        name: "Voice 1".into(),
        sample_rate: RATE,
        channels: 1,
        frames: frames as u64,
        passes: vec![
            pass(0, most as u64 * 3 / 4, 0),
            pass(most as u64 * 3 / 4, frames as u64, 0),
        ],
        gaps: Vec::new(),
        too_loud: Vec::new(),
    };
    let performance = project.keep_recording(&recording).unwrap();
    // First between two passes, so that one of them needs no cut.
    let most = most as u64;
    let lengths: Vec<_> = performance.files.iter().map(|file| file.frames).collect();
    assert_eq!(
        lengths,
        [most * 3 / 4, most, most * 2 + most / 2 - most * 7 / 4]
    );
    // Every sample is there, unchanged.
    let mut at = 0_usize;
    for file in &performance.files {
        let kept = path.join("media").join(&file.file);
        let bytes = fs::read(&kept).unwrap();
        assert!(file.file.starts_with(&fq_format::fingerprint(&bytes)));
        for from in [0, file.frames / 2, file.frames - 50] {
            let here = read(&kept, from..from + 50).unwrap();
            let first = (at + from as usize) % piece.len();
            let same = |(a, b): (&f32, &f32)| (a - b).abs() < 1e-6;
            let expected = piece[first..].iter().chain(&piece);
            assert!(here.iter().zip(expected).all(same));
        }
        at += file.frames as usize;
    }
    assert!(!log.path().exists());
}
