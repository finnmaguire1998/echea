//! Duplicating a track.

use fq_devices::drum_kit;
use fq_format::Project;
use fq_model::{Command, ControlId, Song, Track, TrackId};

use super::{
    drum_tests::render,
    file_tests::{Folder, create},
    tests::Test,
};
use crate::{actions::ActionId, track_list::Choice};

const DUPLICATE: ActionId = ActionId::Track(Choice::Duplicate);

fn run(t: &mut Test, action: ActionId) {
    t.studio.run(action, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

fn names(song: &Song) -> Vec<String> {
    let tracks = song.tracks().map(|(_, track)| track.info().name.clone());
    tracks.collect()
}

/// The song with only the track at this place.
fn alone(song: &Song, place: usize) -> Song {
    let mut song = song.clone();
    let ids: Vec<TrackId> = song.tracks().map(|(id, _)| id).collect();
    for (at, id) in ids.into_iter().enumerate() {
        if at != place {
            song.apply(Command::RemoveTrack(id)).unwrap();
        }
    }
    song
}

fn track(song: &Song, place: usize) -> &Track {
    song.tracks().nth(place).unwrap().1
}

#[test]
fn the_copy_goes_below_is_chosen_and_takes_one_step() {
    let mut t = Test::new();
    t.click(60, 0);
    run(&mut t, ActionId::MuteTrack);
    let before = t.studio.song().clone();
    run(&mut t, DUPLICATE);
    let song = t.studio.song();
    assert_eq!(names(song), ["Track 1", "Track 2"]);
    assert_eq!(t.studio.chosen_place(), 1);
    assert!(track(song, 1).info().muted);
    assert_eq!(track(song, 1).clips().count(), 1);
    run(&mut t, ActionId::Undo);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_number_at_the_end_of_the_name_counts_up() {
    let mut t = Test::new();
    let (id, first) = t.studio.song().tracks().next().unwrap();
    let mut info = first.info().clone();
    info.name = "Bass".into();
    t.studio.apply(Command::ChangeTrack(id, info));
    run(&mut t, DUPLICATE);
    run(&mut t, DUPLICATE);
    assert_eq!(names(t.studio.song()), ["Bass", "Bass 2", "Bass 3"]);
}

#[test]
fn the_copy_sounds_the_same_and_changes_on_its_own() {
    for kit in [false, true] {
        let mut t = Test::new();
        if kit {
            run(&mut t, ActionId::AddTrack(drum_kit::ID));
            t.click(36, 0);
            t.click(38, 4);
        } else {
            t.click(60, 0);
            t.click(64, 4);
            run(&mut t, ActionId::AddEffect(fq_devices::echo::ID));
        }
        let place = t.studio.chosen_place();
        run(&mut t, DUPLICATE);
        let song = t.studio.song().clone();
        let original = render(&alone(&song, place), 100_000).0;
        assert!(original.iter().any(|sample| *sample != 0.0));
        assert_eq!(original, render(&alone(&song, place + 1), 100_000).0);
        // A note added to the copy is not added to the original.
        t.click(if kit { 36 } else { 67 }, 8);
        let now = t.studio.song();
        let notes = |song: &Song, place| {
            track(song, place)
                .clips()
                .flat_map(|(_, c)| c.notes())
                .count()
        };
        assert_eq!(notes(now, place), notes(&song, place));
        assert_eq!(notes(now, place + 1), notes(&song, place) + 1);
    }
}

#[test]
fn a_dial_turned_on_the_copy_leaves_the_original() {
    let mut t = Test::new();
    run(&mut t, DUPLICATE);
    let device = |song: &Song, place| track(song, place).instrument().0;
    let song = t.studio.song().clone();
    let (first, second) = (device(&song, 0), device(&song, 1));
    assert_ne!(first, second);
    let cutoff = ControlId(fq_devices::controls::CUTOFF.0);
    t.studio
        .apply(Command::SetControl(second, cutoff, Some(800.0)));
    assert_eq!(t.studio.song().sound(first), song.sound(first));
    assert_ne!(t.studio.song().sound(second), song.sound(second));
}

#[test]
fn solo_is_not_copied() {
    let mut t = Test::new();
    run(&mut t, ActionId::Solo);
    let original = t.studio.solo.clone();
    assert_eq!(original.len(), 1);
    run(&mut t, DUPLICATE);
    assert_eq!(t.studio.solo, original);
}

#[test]
fn saving_and_opening_again_keeps_both() {
    let mut t = Test::new();
    run(&mut t, ActionId::AddTrack(drum_kit::ID));
    t.click(36, 0);
    run(&mut t, DUPLICATE);
    let song = t.studio.song().clone();
    let folder = Folder::new();
    let path = folder.join("Song");
    drop(create(&path, &song).unwrap());
    let opened = Project::open(&path).unwrap();
    assert!(opened.problems.is_empty(), "{:?}", opened.problems);
    assert_eq!(opened.song, song);
}

#[test]
fn it_is_in_the_tracks_menu_and_faint_when_the_song_is_full() {
    let mut t = Test::new();
    let [_, _, _, menu, _] = t.row(0);
    t.click_on(menu);
    t.key(fq_ui::tree::Key::Home);
    t.key(fq_ui::tree::Key::Down);
    t.key(fq_ui::tree::Key::Enter);
    assert_eq!(t.studio.song().tracks().count(), 2);
    for _ in 2..Song::MOST_TRACKS {
        run(&mut t, DUPLICATE);
    }
    assert_eq!(t.studio.song().tracks().count(), Song::MOST_TRACKS);
    assert_eq!(
        t.studio.refusal(DUPLICATE),
        Some("A song can have 64 tracks.")
    );
}
