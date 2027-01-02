//! Clips with takes, in the rest of the app.

use std::fs;

use fq_model::{Heard, SoundClip, SoundFile, SoundTimes, Take, TakeId, TakeInfo, Takes, Track};

use super::{
    file_tests::{Folder, create},
    tests::Test,
    *,
};
use crate::loader::Trouble;

const RATE: u32 = 48_000;

/// A tone of two seconds, for each number another one.
fn sound(number: usize) -> Vec<u8> {
    let angle = |i: usize| i as f32 * (number + 1) as f32 / 100.0;
    let samples: Vec<_> = (0..2 * RATE as usize)
        .map(|i| angle(i).sin() / 2.0)
        .collect();
    let mut file = Vec::new();
    fq_format::wav::write_stereo(&mut file, RATE, &samples, &samples).unwrap();
    file
}

/// A song whose second track has one clip with two takes, of which the first is heard.
/// Returns its folder, and the files of both.
fn saved(folder: &Folder) -> (PathBuf, [String; 2]) {
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    let files = [0, 1].map(|n| other.media().add(&sound(n), "wav").unwrap());
    let take = |n: usize| Take {
        sound: SoundFile {
            file: files[n].clone(),
            name: format!("Take {n}"),
            sample_rate: RATE,
            frames: 2 * u64::from(RATE),
        },
        at: 0,
        from: 0,
        length: 2 * u64::from(RATE),
        captured: None,
        info: TakeInfo::default(),
    };
    let takes = Takes::new(RATE, TakeId::new(0), take(0)).with_saved(TakeId::new(1), take(1));
    let times = SoundTimes::whole(0, &take(0).sound);
    let clip = SoundClip::with_takes(takes, times).unwrap();
    let mut song = Song::default();
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(Track::SOUND)
        .with_sound_clip(song.new_clip_id(), clip);
    let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
    song.apply(add).unwrap();
    let place = folder.join("Takes.echea");
    let project = create(&place, &song).unwrap();
    for n in 0..2 {
        project.media().add(&sound(n), "wav").unwrap();
    }
    project.close().unwrap();
    other.close().unwrap();
    (place, files)
}

fn open(folder: &Folder, project: PathBuf) -> Test {
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    t
}

/// The latest clip of the second track.
fn latest(t: &Test) -> (ClipId, SoundClip) {
    let (_, track) = t.studio.song().tracks().nth(1).unwrap();
    let (id, clip) = track.sound_clips().last().unwrap();
    (id, clip.clone())
}

#[test]
fn a_clip_plays_the_take_that_is_chosen() {
    let folder = Folder::new();
    let (project, _) = saved(&folder);
    let mut t = open(&folder, project);
    for n in [0, 1, 0] {
        let (id, _) = latest(&t);
        t.studio
            .apply(Command::Hear(id, Heard::Take(TakeId::new(n))));
        t.studio.refresh();
        t.do_it(ActionId::Play);
        let (left, _) = t.device.record(10_000);
        t.do_it(ActionId::Play);
        let expected = fq_media::read(&sound(n as usize)).unwrap();
        assert!(left[1_000..] == expected.left[1_000..10_000], "take {n}");
    }
}

#[test]
fn a_copied_clip_brings_all_of_its_takes_into_another_song() {
    let folder = Folder::new();
    let (project, files) = saved(&folder);
    let mut t = open(&folder, project);
    t.studio.tracks.clip = Some(latest(&t).0);
    t.do_it(ActionId::Note(NoteAction::Copy));
    let mut next = Song::default();
    let track = Track::new(next.new_track_info(), next.new_device_id()).with_kind(Track::SOUND);
    let add = Command::AddTrack(next.new_track_id(), 1, Box::new(track));
    next.apply(add).unwrap();
    let place = folder.join("Next.echea");
    create(&place, &next).unwrap().close().unwrap();
    let before = latest(&t).1;
    t.open(place.clone());
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    t.do_it(ActionId::Note(NoteAction::Paste));
    t.wait_for_sounds();
    assert_eq!(latest(&t).1.takes, before.takes);
    for file in &files {
        assert_eq!(t.studio.loader.trouble(file), None);
        assert!(place.join("media").join(file).exists());
    }
}

#[test]
fn another_file_takes_the_place_of_a_missing_one_in_its_take_only() {
    let folder = Folder::new();
    let (project, files) = saved(&folder);
    fs::remove_file(project.join("media").join(&files[0])).unwrap();
    let mut t = open(&folder, project);
    assert_eq!(t.studio.loader.trouble(&files[0]), Some(Trouble::Missing));
    let other = folder.join("Found.wav");
    fs::write(&other, sound(5)).unwrap();
    t.studio.tracks.clip = Some(latest(&t).0);
    t.find_the_file(other);
    let (_, clip) = latest(&t);
    let now: Vec<_> = clip.files().map(|sound| &sound.file).collect();
    assert_eq!(now.len(), 2);
    assert!(*now[0] != files[0] && *now[1] == files[1], "{now:?}");
}
