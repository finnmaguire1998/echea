//! Locks are saved with the song.

mod common;

use common::{Folder, create, open_text, text_of};
use fq_model::{Clip, ClipId, ClipTimes, Command, Song};

fn locked_song() -> Song {
    let mut song = Song::default();
    let (track, _) = song.tracks().next().unwrap();
    let clip = song.new_clip_id();
    let times = ClipTimes::new(fq_time::bar_start(4), fq_time::bar_start(1));
    let add = Command::AddClip(track, clip, Box::new(Clip::new(times)));
    song.apply(add).unwrap();
    song.apply(Command::LockClip(clip, true)).unwrap();
    song.apply(Command::LockTrack(track, true)).unwrap();
    song
}

#[test]
fn locks_are_saved_and_read_back() {
    let song = locked_song();
    let opened = open_text(&text_of(&song)).unwrap();
    assert_eq!(opened.problems, Vec::<String>::new());
    assert_eq!(opened.song, song);
}

#[test]
fn an_older_version_is_told_that_something_is_left_out() {
    // Older versions open a version 18 file, and say so if this list is not empty.
    let text = text_of(&locked_song());
    assert!(text.contains("\"version\": 18"), "{text}");
    assert!(text.contains("\"scenes\": [\n    \"locks\"\n  ]"), "{text}");
    assert!(text_of(&Song::default()).contains("\"scenes\": []"));
}

#[test]
fn a_song_without_locks_says_nothing_of_them() {
    let mut song = locked_song();
    let (track, _) = song.tracks().next().unwrap();
    song.apply(Command::LockTrack(track, false)).unwrap();
    song.apply(Command::LockClip(ClipId::new(1), false))
        .unwrap();
    assert!(!text_of(&song).contains("\"locked\": true"));
}

#[test]
fn locks_come_back_from_the_journal() {
    let folder = Folder::new();
    let mut song = locked_song();
    let (track, _) = song.tracks().next().unwrap();
    let mut project = create(&folder.join("Song.echea"), &song).unwrap();
    let edits = [
        Command::LockTrack(track, false),
        Command::LockClip(ClipId::new(1), false),
        Command::LockClip(ClipId::new(0), true),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = fq_format::Project::open(&folder.join("Song.echea")).unwrap();
    assert_eq!(opened.problems, [""; 0]);
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.unsaved, Some(song));
}
