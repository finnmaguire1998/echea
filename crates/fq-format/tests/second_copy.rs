//! A second copy of a song on another disk.

mod common;

use std::{
    cell::Cell,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use common::{Folder, create, song_with_sound};
use fq_format::{
    Project,
    second_copy::{copy_song, copy_stepping, original_of},
    versions,
};
use fq_model::{Clip, ClipTimes, Command, Note, Song};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start};

struct Place(Folder);

impl Place {
    fn new() -> Self {
        let folder = Folder::new();
        fs::create_dir_all(folder.join("Songs")).unwrap();
        fs::create_dir_all(folder.join("Backup")).unwrap();
        Self(folder)
    }

    fn song(&self, name: &str) -> PathBuf {
        self.0.join("Songs").join(name)
    }

    fn backup(&self) -> PathBuf {
        self.0.join("Backup")
    }
}

fn make(folder: &Path, song: &Song) -> Project {
    create(folder, song).unwrap()
}

fn with_tempo(tempo: u32) -> Song {
    let mut song = Song::default();
    song.apply(Command::SetTempo(Tempo::new(f64::from(tempo)).unwrap()))
        .unwrap();
    song
}

/// A song that uses a sound of this many bytes.
fn with_sound(folder: &Path, bytes: usize) -> (Project, Song) {
    let mut project = make(folder, &Song::default());
    let sound: Vec<u8> = (0..bytes).map(|place| (place % 251) as u8).collect();
    let file = project.media().add(&sound, "wav").unwrap();
    let mut song = song_with_sound(&file);
    project.follow_sounds(&song).unwrap();
    project.save(&song).unwrap();
    song.apply(Command::SetTempo(Tempo::new(100.0).unwrap()))
        .unwrap();
    (project, song)
}

fn saved(folder: &Path) -> Song {
    let opened = Project::read_saved(folder).unwrap();
    assert_eq!(opened.problems, Vec::<String>::new());
    for sound in opened.song.sound_files() {
        opened.media.read(&sound.file).unwrap();
    }
    opened.song
}

#[test]
fn a_song_is_copied_with_its_sounds_and_earlier_saves() {
    let folder = Place::new();
    let (mut project, song) = with_sound(&folder.song("Tune.echea"), 5000);
    project.save(&song).unwrap();
    let copy = copy_song(&folder.song("Tune.echea"), &folder.backup()).unwrap();
    assert_eq!(copy.folder, folder.backup().join("Tune.echea"));
    assert_eq!(saved(&copy.folder), song);
    assert_eq!(versions(&copy.folder), versions(&folder.song("Tune.echea")));
    assert_eq!(original_of(&copy.folder), Some(folder.song("Tune.echea")));
    assert_eq!(original_of(&folder.song("Tune.echea")), None);
    let left = fs::read_dir(&copy.folder).unwrap();
    assert!(left.filter_map(Result::ok).all(|file| {
        let name = file.file_name().into_string().unwrap();
        !name.ends_with(".new") && !name.ends_with(".tmp")
    }));
}

#[test]
fn a_second_copy_writes_only_what_changed() {
    let folder = Place::new();
    let (mut project, mut song) = with_sound(&folder.song("Big.echea"), 8 << 20);
    project.save(&song).unwrap();
    let first = copy_song(&folder.song("Big.echea"), &folder.backup()).unwrap();
    assert!(first.bytes > 8 << 20, "{}", first.bytes);
    let (clip_id, note_id) = (song.new_clip_id(), song.new_note_id());
    let clip = Clip::new(ClipTimes::new(bar_start(8), bar_start(2)));
    let track = song.tracks().next().unwrap().0;
    song.apply(Command::AddClip(track, clip_id, Box::new(clip)))
        .unwrap();
    let note = Note {
        pitch: 60,
        start: 0,
        length: TICKS_PER_SIXTEENTH,
        velocity: 100,
    };
    song.apply(Command::AddNote(clip_id, note_id, note))
        .unwrap();
    project.save(&song).unwrap();
    let second = copy_song(&folder.song("Big.echea"), &folder.backup()).unwrap();
    assert!(second.bytes < 1 << 20, "{}", second.bytes);
    assert_eq!(saved(&second.folder), song);
    let third = copy_song(&folder.song("Big.echea"), &folder.backup()).unwrap();
    assert_eq!(third.bytes, 0);
}

#[test]
fn stopping_after_any_step_leaves_the_last_good_copy_whole() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    let (mut project, old) = with_sound(&source, 3 << 20);
    project.save(&old).unwrap();
    copy_song(&source, &folder.backup()).unwrap();
    // A new sound and a new song.
    let file = project.media().add(b"another sound", "wav").unwrap();
    let new = song_with_sound(&file);
    project.follow_sounds(&new).unwrap();
    project.save(&new).unwrap();
    let kept = folder.0.join("Kept");
    copy_all(&folder.backup(), &kept);
    for stop_at in 0.. {
        let _ = fs::remove_dir_all(folder.backup());
        copy_all(&kept, &folder.backup());
        let steps = Cell::new(0);
        let result = copy_stepping(&source, &folder.backup(), &mut || {
            if steps.replace(steps.get() + 1) == stop_at {
                return Err(io::Error::other("the cable was pulled"));
            }
            Ok(())
        });
        let copy = saved(&folder.backup().join("Tune.echea"));
        assert!(copy == old || copy == new, "after {stop_at} steps");
        if result.is_ok() {
            assert_eq!(copy, new);
            assert!(stop_at > 3, "only {stop_at} steps");
            break;
        }
    }
}

fn copy_all(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let to = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_all(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), to).unwrap();
        }
    }
}

#[test]
fn songs_with_one_name_get_a_copy_each() {
    let folder = Place::new();
    let (one, two) = (folder.0.join("Songs/One"), folder.0.join("Songs/Two"));
    make(&one.join("Tune.echea"), &with_tempo(90));
    make(&two.join("Tune.echea"), &with_tempo(140));
    // Someone's own song in the folder, which is no copy.
    let own = folder.backup().join("Tune.echea");
    make(&own, &with_tempo(60));
    let first = copy_song(&one.join("Tune.echea"), &folder.backup()).unwrap();
    let second = copy_song(&two.join("Tune.echea"), &folder.backup()).unwrap();
    assert_eq!(first.folder, folder.backup().join("Tune 2.echea"));
    assert_eq!(second.folder, folder.backup().join("Tune 3.echea"));
    let again = copy_song(&one.join("Tune.echea"), &folder.backup()).unwrap();
    assert_eq!(again.folder, first.folder);
    assert_eq!(saved(&own).tempo().bpm(), 60.0);
    assert_eq!(saved(&first.folder).tempo().bpm(), 90.0);
    assert_eq!(saved(&second.folder).tempo().bpm(), 140.0);
}

#[test]
fn a_song_chosen_as_its_own_place_is_never_written_over() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    make(&source, &with_tempo(90));
    let copy = copy_song(&source, source.parent().unwrap()).unwrap();
    assert_eq!(copy.folder, folder.song("Tune 2.echea"));
}

#[test]
fn a_folder_that_is_not_there_is_not_made() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    make(&source, &Song::default());
    let gone = folder.0.join("Gone");
    assert!(copy_song(&source, &gone).is_err());
    assert!(!gone.exists());
}

#[test]
fn a_deleted_song_keeps_its_copy() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    make(&source, &with_tempo(90));
    let copy = copy_song(&source, &folder.backup()).unwrap();
    fs::remove_dir_all(&source).unwrap();
    assert!(copy_song(&source, &folder.backup()).is_err());
    assert_eq!(saved(&copy.folder).tempo().bpm(), 90.0);
}

#[test]
fn only_one_window_copies_a_song_at_a_time() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    make(&source, &Song::default());
    let copy = copy_song(&source, &folder.backup()).unwrap();
    let lock = File::create(copy.folder.join("second-copy.lock")).unwrap();
    lock.try_lock().unwrap();
    let error = copy_song(&source, &folder.backup()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
}

#[test]
fn a_renamed_song_keeps_its_copy_and_a_duplicate_gets_its_own() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    make(&source, &with_tempo(90));
    let first = copy_song(&source, &folder.backup()).unwrap();
    let renamed = folder.song("Better.echea");
    fs::rename(&source, &renamed).unwrap();
    let again = copy_song(&renamed, &folder.backup()).unwrap();
    assert_eq!(again.folder, first.folder);
    assert_eq!(original_of(&again.folder), Some(renamed.clone()));
    // Duplicated in the Finder, so both have one ID, and they may differ from now on.
    let duplicate = folder.song("Tune copy.echea");
    fs::create_dir(&duplicate).unwrap();
    fs::copy(renamed.join("project.json"), duplicate.join("project.json")).unwrap();
    let other = copy_song(&duplicate, &folder.backup()).unwrap();
    assert_ne!(other.folder, first.folder);
    // The disk of the first one is not plugged in, which does not mean that it was renamed.
    let away = folder.0.join("Away");
    fs::create_dir(&away).unwrap();
    let on_disk = away.join("Loop.echea");
    make(&on_disk, &with_tempo(100));
    let its_copy = copy_song(&on_disk, &folder.backup()).unwrap();
    let local = folder.song("Loop.echea");
    fs::create_dir(&local).unwrap();
    fs::copy(on_disk.join("project.json"), local.join("project.json")).unwrap();
    fs::remove_dir_all(&away).unwrap();
    let other = copy_song(&local, &folder.backup()).unwrap();
    assert_ne!(other.folder, its_copy.folder);
}

#[test]
fn an_earlier_save_that_cannot_be_read_does_not_stop_the_copy() {
    let folder = Place::new();
    let source = folder.song("Tune.echea");
    let mut project = make(&source, &with_tempo(90));
    project.save(&with_tempo(91)).unwrap();
    let version = fs::read_dir(source.join("versions")).unwrap().next();
    let file = File::options()
        .write(true)
        .open(version.unwrap().unwrap().path());
    // Far too big to be read.
    file.unwrap().set_len(20 << 20).unwrap();
    let copy = copy_song(&source, &folder.backup()).unwrap();
    assert_eq!(saved(&copy.folder).tempo().bpm(), 91.0);
}
