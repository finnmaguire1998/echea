//! What an effect listens to, in a project folder.

mod common;

use common::{Folder, create, open_text, text_of};
use fq_format::Project;
use fq_model::{Chain, Command, DeviceId, Effect, Song, Track, TrackId};

/// A song whose second track has a compressor.
fn song() -> (Song, TrackId, TrackId, DeviceId) {
    let mut song = Song::default();
    let kick = song.tracks().next().unwrap().0;
    let bass = song.new_track_id();
    let track = Track::new(song.new_track_info(), song.new_device_id());
    song.apply(Command::AddTrack(bass, 1, Box::new(track)))
        .unwrap();
    let compressor = song.new_device_id();
    let effect = Box::new(Effect::new("freequency.compressor"));
    song.apply(Command::AddEffect(
        Chain::Track(bass),
        compressor,
        0,
        effect,
    ))
    .unwrap();
    (song, kick, bass, compressor)
}

#[test]
fn a_link_comes_back_from_the_file_and_the_journal() {
    let (mut song, kick, _, compressor) = song();
    assert!(!text_of(&song).contains("listens"));
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &song).unwrap();
    let before = song.clone();
    let edits = [Command::SetListens(compressor, Some(Chain::Track(kick)))];
    song.apply(edits[0].clone()).unwrap();
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    assert_eq!(
        (&opened.song, &opened.unsaved),
        (&before, &Some(song.clone()))
    );

    let text = text_of(&song);
    assert!(text.contains("\"listens\": {"), "{text}");
    let opened = open_text(&text).unwrap();
    assert_eq!((opened.song, opened.problems.len()), (song, 0));
}

#[test]
fn a_link_to_a_deleted_track_is_kept_so_that_undo_restores_it() {
    let (mut song, kick, _, compressor) = song();
    song.apply(Command::SetListens(compressor, Some(Chain::Track(kick))))
        .unwrap();
    song.apply(Command::RemoveTrack(kick)).unwrap();
    let opened = open_text(&text_of(&song)).unwrap();
    assert_eq!(opened.song, song);
    assert!(opened.song.links().is_empty());
    assert_ne!(opened.song.new_track_id(), kick);
}

#[test]
fn a_damaged_link_is_left_out_with_a_message() {
    let (mut song, kick, _, compressor) = song();
    let before = song.clone();
    song.apply(Command::SetListens(compressor, Some(Chain::Track(kick))))
        .unwrap();
    let text = text_of(&song);
    let damaged = text.replacen("\"track\": 0", "\"track\": -1", 1);
    assert_ne!(text, damaged);
    let opened = open_text(&damaged).unwrap();
    assert_eq!((opened.song, opened.problems.len()), (before, 1));
    assert!(opened.problems[0].contains("what it listens to"));
}
