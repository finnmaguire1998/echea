//! The earlier saves of a song, which are kept in `versions/`.

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use common::{Folder, Random, contents, create, create_from, song_with_sound};
use fq_format::Project;
use fq_model::{Command, Song};
use fq_time::Tempo;

/// A song that differs from the others by its tempo.
fn song(number: u32) -> Song {
    let mut song = Song::default();
    let tempo = Tempo::new(60.0 + f64::from(number)).unwrap();
    song.apply(Command::SetTempo(tempo)).unwrap();
    song
}

/// The song of each copy, newest first.
fn kept(path: &Path) -> Vec<Song> {
    fq_format::versions(path)
        .into_iter()
        .map(|version| Project::open_version(path, version).unwrap().song)
        .collect()
}

/// The names in `versions/`, in order.
fn names(path: &Path) -> Vec<String> {
    let Ok(files) = fs::read_dir(path.join("versions")) else {
        return Vec::new();
    };
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.collect();
    names.sort();
    names
}

fn new_project(folder: &Folder) -> (PathBuf, Project) {
    let path = folder.join("Song.echea");
    let project = create(&path, &song(0)).unwrap();
    (path, project)
}

#[test]
fn the_first_save_keeps_nothing() {
    let folder = Folder::new();
    let (path, _project) = new_project(&folder);
    assert_eq!(fq_format::versions(&path), []);
    assert!(!path.join("versions").exists());
}

#[test]
fn only_the_ten_newest_copies_stay() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    for number in 1..=12 {
        project.save(&song(number)).unwrap();
        assert!(!project.take_unkept());
    }
    let expected: Vec<_> = (2..=11).rev().map(song).collect();
    assert_eq!(kept(&path), expected);
    assert_eq!(names(&path).len(), 10);
}

#[test]
fn saving_with_no_change_keeps_no_copy() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    project.save(&song(1)).unwrap();
    let before = names(&path);
    project.save(&song(1)).unwrap();
    project.save(&song(1)).unwrap();
    assert_eq!(names(&path), before);
    assert_eq!(kept(&path), [song(0)]);
}

#[test]
fn a_copy_is_the_old_file_byte_for_byte_and_says_when_it_was_saved() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    let old = fs::read(path.join("project.json")).unwrap();
    let start = SystemTime::now();
    project.save(&song(1)).unwrap();
    let [version] = fq_format::versions(&path)[..] else {
        panic!("{:?}", names(&path));
    };
    let name = &names(&path)[0];
    assert!(name.starts_with("000001-") && name.ends_with(".json"));
    assert_eq!(fs::read(path.join("versions").join(name)).unwrap(), old);
    // It is when the old file was written, not when it was replaced.
    let saved = version.saved();
    assert!(saved <= start && start.duration_since(saved).unwrap() < Duration::from_secs(60));
}

#[test]
fn the_number_orders_the_copies_and_not_the_clock() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    for number in 1..=3 {
        project.save(&song(number)).unwrap();
    }
    // The clock was far ahead when the oldest was saved.
    let oldest = &names(&path)[0];
    let renamed = format!("{}-9000000000.json", &oldest[..6]);
    let versions = path.join("versions");
    fs::rename(versions.join(oldest), versions.join(renamed)).unwrap();
    assert_eq!(kept(&path), [song(2), song(1), song(0)]);
    project.save(&song(4)).unwrap();
    assert_eq!(kept(&path), [song(3), song(2), song(1), song(0)]);
}

#[test]
fn other_files_are_not_listed_or_removed() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    let versions = path.join("versions");
    fs::create_dir(&versions).unwrap();
    let others = [
        "notes.txt",
        "000001-1.json.bak",
        "1-1.json",
        "0000001-1.json",
        "000001--1.json",
        "000001-+1.json",
        "000001-01.json",
        "new.json.tmp",
    ];
    for other in others {
        fs::write(versions.join(other), "mine").unwrap();
    }
    assert_eq!(fq_format::versions(&path), []);
    for number in 1..=12 {
        project.save(&song(number)).unwrap();
    }
    for other in others.into_iter().filter(|name| *name != "new.json.tmp") {
        assert_eq!(fs::read(versions.join(other)).unwrap(), b"mine", "{other}");
    }
    assert_eq!(fq_format::versions(&path).len(), 10);
}

#[test]
fn a_save_that_stopped_at_any_step_leaves_every_copy_readable() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    project.save(&song(1)).unwrap();
    let versions = path.join("versions");
    // Stopped while writing the copy.
    fs::write(versions.join("new.json.tmp"), "half").unwrap();
    assert_eq!(kept(&path), [song(0)]);
    // Stopped after the copy was made, before the new song took its place.
    fs::write(path.join("project.json.new"), "half").unwrap();
    let old = fs::read(path.join("project.json")).unwrap();
    fs::write(versions.join("000002-5.json"), &old).unwrap();
    assert_eq!(kept(&path), [song(1), song(0)]);
    // Saving again makes no second copy of the same file.
    project.save(&song(2)).unwrap();
    assert_eq!(kept(&path), [song(1), song(0)]);
    assert_eq!(fq_format::versions(&path).len(), 2);
}

#[test]
fn opening_a_copy_changes_no_file() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    let mut random = Random(7);
    let mut songs = vec![song(0)];
    for _ in 0..5 {
        let song = random.song();
        project.save(&song).unwrap();
        songs.push(song);
    }
    let files = contents(&path.join("versions"));
    let song_file = fs::read(path.join("project.json")).unwrap();
    songs.pop();
    songs.reverse();
    let versions = fq_format::versions(&path);
    for (version, expected) in versions.into_iter().zip(songs) {
        let opened = Project::open_version(&path, version).unwrap();
        assert_eq!(opened.song, expected);
        assert_eq!(opened.problems, [""; 0]);
        assert!(opened.project.is_none() && opened.unsaved.is_none());
    }
    assert_eq!(contents(&path.join("versions")), files);
    assert_eq!(fs::read(path.join("project.json")).unwrap(), song_file);
}

#[test]
fn an_earlier_save_still_has_its_sounds_or_the_song_names_them() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut project = create(&path, &Song::default()).unwrap();
    let file = project.media().add(b"a sound", "wav").unwrap();
    let with = song_with_sound(&file);
    project.save(&with).unwrap();
    project.save(&song(1)).unwrap();
    let version = fq_format::versions(&path)[0];
    let opened = Project::open_version(&path, version).unwrap();
    assert_eq!(opened.song, with);
    assert_eq!(opened.media.read(&file).unwrap(), b"a sound");
    // It is still open, so it can be read even after the folder has gone.
    fs::remove_file(path.join("media").join(&file)).unwrap();
    assert_eq!(opened.media.read(&file).unwrap(), b"a sound");
    let opened = Project::open_version(&path, version).unwrap();
    assert_eq!(opened.song, with);
    assert!(!opened.media.has(&file));
}

#[test]
fn saving_over_another_song_keeps_it_as_an_earlier_save() {
    let folder = Folder::new();
    let (path, project) = new_project(&folder);
    project.close().unwrap();
    let new = create(&path, &song(1)).unwrap();
    assert_eq!(kept(&path), [song(0)]);
    // A new name starts with none, and the old one keeps its own.
    let other = folder.join("Other.echea");
    create_from(&other, &song(1), Some(&new)).unwrap();
    assert_eq!(fq_format::versions(&other), []);
    assert_eq!(kept(&path), [song(0)]);
}

#[test]
fn a_private_project_keeps_no_copies() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let identity = fq_format::Identity::new(SystemTime::now());
    for number in 0..3 {
        Project::create_private(&path, &song(number), &identity)
            .unwrap()
            .close()
            .unwrap();
    }
    assert!(!path.join("versions").exists());
}

#[test]
fn a_copy_that_cannot_be_kept_does_not_stop_the_save() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    // Something else has the name of the folder.
    fs::write(path.join("versions"), "in the way").unwrap();
    project.save(&song(1)).unwrap();
    assert!(project.take_unkept());
    assert!(!project.take_unkept(), "it is said once");
    drop(project);
    assert_eq!(Project::open(&path).unwrap().song, song(1));
    assert_eq!(fs::read(path.join("versions")).unwrap(), b"in the way");
}

#[cfg(unix)]
#[test]
fn a_link_is_not_followed() {
    use std::os::unix::fs::symlink;
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    let outside = folder.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("000001-1.json"), "mine").unwrap();
    symlink(&outside, path.join("versions")).unwrap();
    assert_eq!(fq_format::versions(&path), []);
    project.save(&song(1)).unwrap();
    assert!(project.take_unkept());
    assert_eq!(contents(&outside).len(), 1);

    fs::remove_file(path.join("versions")).unwrap();
    fs::create_dir(path.join("versions")).unwrap();
    let link = path.join("versions/000007-1.json");
    symlink(path.join("project.json"), &link).unwrap();
    assert_eq!(fq_format::versions(&path), []);
    project.save(&song(2)).unwrap();
    assert_eq!(kept(&path), [song(1)]);
    assert!(names(&path)[1].starts_with("000008-"), "{:?}", names(&path));
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
}

#[test]
fn a_copy_from_a_newer_version_cannot_be_opened() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    project.save(&song(1)).unwrap();
    let file = path.join("versions").join(&names(&path)[0]);
    let text = fs::read_to_string(&file).unwrap();
    let newer = text.replacen("\"version\": ", "\"version\": 9", 1);
    assert_ne!(newer, text);
    fs::write(&file, newer).unwrap();
    let [version] = fq_format::versions(&path)[..] else {
        panic!("it is still listed");
    };
    let error = Project::open_version(&path, version).unwrap_err();
    assert!(matches!(error, fq_format::OpenError::Newer), "{error}");
}

/// The name and song of each named version, newest first.
fn named(path: &Path) -> Vec<(String, Song)> {
    fq_format::named_versions(path)
        .into_iter()
        .map(|(version, name)| (name, Project::open_version(path, version).unwrap().song))
        .collect()
}

fn keep(path: &Path, number: u32, name: Option<&str>) {
    let identity = Project::read_saved(path).unwrap().identity;
    fq_format::keep_version(path, &song(number), &identity, None, name).unwrap();
}

#[test]
fn a_named_version_stays_however_often_the_song_is_saved() {
    let folder = Folder::new();
    let (path, mut project) = new_project(&folder);
    keep(&path, 1, Some("  Before the bridge "));
    keep(&path, 2, Some("Loud/quiet: a “test”"));
    for number in 3..20 {
        project.save(&song(number)).unwrap();
    }
    assert_eq!(
        named(&path),
        [
            ("Loud/quiet: a “test”".to_owned(), song(2)),
            ("Before the bridge".to_owned(), song(1)),
        ]
    );
    assert_eq!(fq_format::versions(&path).len(), 10);
}

#[test]
fn a_version_kept_without_a_name_joins_the_earlier_saves_once() {
    let folder = Folder::new();
    let (path, _project) = new_project(&folder);
    keep(&path, 7, None);
    keep(&path, 7, None);
    assert_eq!(kept(&path), [song(7)]);
    assert_eq!(named(&path), []);
    // The saved song is as it was.
    assert_eq!(Project::read_saved(&path).unwrap().song, song(0));
}

#[test]
fn a_name_must_say_something_and_fit() {
    let folder = Folder::new();
    let (path, _project) = new_project(&folder);
    let identity = fq_format::Identity::new(SystemTime::now());
    for bad in ["", "   ", "two\nlines", &"x".repeat(101)] {
        let kept = fq_format::keep_version(&path, &song(1), &identity, None, Some(bad));
        assert!(kept.is_err(), "{bad:?}");
    }
    assert_eq!(named(&path), []);
}

#[test]
fn closing_partway_leaves_the_other_versions() {
    let folder = Folder::new();
    let (path, _project) = new_project(&folder);
    keep(&path, 1, Some("Whole"));
    let named_folder = path.join("versions/named");
    // A copy in progress, a name with no song, and a song with no name.
    fs::write(named_folder.join("new.json.tmp"), "half a so").unwrap();
    fs::write(named_folder.join("000005-1.txt"), "No song").unwrap();
    fs::write(named_folder.join("000009-1.json"), "{}").unwrap();
    assert_eq!(named(&path), [("Whole".to_owned(), song(1))]);
    keep(&path, 2, Some("After"));
    assert_eq!(named(&path)[0].0, "After");
    assert_eq!(named(&path).len(), 2);
}

#[test]
fn a_version_takes_the_sounds_with_it() {
    let folder = Folder::new();
    let (path, _project) = new_project(&folder);
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    let file = other.media().add(b"a sound", "wav").unwrap();
    let identity = fq_format::Identity::new(SystemTime::now());
    let sounds = other.media();
    let song = song_with_sound(&file);
    fq_format::keep_version(&path, &song, &identity, Some(&sounds), Some("With sound")).unwrap();
    assert_eq!(fs::read(path.join("media").join(file)).unwrap(), b"a sound");
}
