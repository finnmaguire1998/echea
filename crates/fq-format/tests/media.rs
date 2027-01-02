//! The sound files in a project folder.

mod common;

use std::{fs, path::Path, process::Command as Process, thread, time::Instant};

use common::{Folder, contents, create, create_from, first_synth, set_sound, song_with_sound};
use fq_format::{OpenError, Project};
use fq_model::{Command, Song};

fn sounds_in(project: &Path) -> Vec<String> {
    let Ok(files) = fs::read_dir(project.join("media")) else {
        return Vec::new();
    };
    let mut names: Vec<_> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn save_as_takes_the_sounds_along() {
    let folder = Folder::new();
    let project = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let file = project.media().add(b"a sound", "wav").unwrap();
    assert_eq!(project.media().add(b"a sound", "wav").unwrap(), file);
    let unused = project.media().add(b"another", "wav").unwrap();
    let song = song_with_sound(&file);

    let path = folder.join("Two.echea");
    let copy = create_from(&path, &song, Some(&project)).unwrap();
    assert_eq!(copy.media().read(&file).unwrap(), b"a sound");
    assert!(!copy.media().has(&unused));
    assert!(project.media().has(&unused), "undo may need it");
    drop(copy);
    let opened = Project::open(&path).unwrap();
    assert_eq!((opened.song, opened.problems.len()), (song, 0));
    assert_eq!(opened.media.read(&file).unwrap(), b"a sound");
}

#[test]
fn a_sound_is_named_after_what_is_in_it() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let project = create(&path, &Song::default()).unwrap();
    assert!(!path.join("media").exists(), "most songs need none");
    let media = project.media();
    assert_eq!(media.add(b"foobar", "wav").unwrap(), "85944171f73967e8.wav");
    assert_eq!(media.add(b"foobar", "WAV").unwrap(), "85944171f73967e8.wav");
    assert_eq!(media.add(b"", "aiff").unwrap(), "cbf29ce484222325.aiff");
    for bad in ["", ".wav", "toolong", "w/v", "../x", "é"] {
        assert!(media.add(b"foobar", bad).is_err(), "{bad}");
    }
    for bad in ["", "../project.json", "project.json", "85944171f73967e8"] {
        assert!(media.read(bad).is_err() && !media.has(bad), "{bad}");
    }
    let names = ["85944171f73967e8.wav", "cbf29ce484222325.aiff"];
    assert_eq!(sounds_in(&path), names);
}

#[test]
fn several_threads_can_add_the_same_sound() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let project = create(&path, &Song::default()).unwrap();
    let sound = vec![7; 300_000];
    thread::scope(|scope| {
        for _ in 0..8 {
            let media = project.media();
            scope.spawn(|| {
                let media = media;
                let file = media.add(&sound, "wav").unwrap();
                assert!(media.read(&file).unwrap() == sound);
            });
        }
    });
    assert_eq!(sounds_in(&path).len(), 1);
}

/// A project whose song uses a sound, and the sound's name.
fn with_sound(path: &Path) -> (Project, Song, String) {
    let mut project = create(path, &Song::default()).unwrap();
    let file = project.media().add(b"a sound", "wav").unwrap();
    let song = song_with_sound(&file);
    project.save(&song).unwrap();
    (project, song, file)
}

#[cfg(unix)]
#[test]
fn a_song_keeps_its_sounds_if_its_folder_goes_while_it_is_open() {
    for (deleted, reopened) in [(false, false), (true, false), (false, true), (true, true)] {
        let folder = Folder::new();
        let path = folder.join("One.echea");
        let (mut project, song, file) = with_sound(&path);
        if reopened {
            drop(project);
            project = Project::open(&path).unwrap().project.unwrap();
        }
        // An edit that is not saved yet uses another.
        let other = project.media().add(b"another", "wav").unwrap();
        let mut edited = song.clone();
        edited.apply(set_sound(&other)).unwrap();
        project.record(&[set_sound(&other)]).unwrap();
        project.follow_sounds(&edited).unwrap();
        // No edit uses this one yet when the folder goes.
        let late = project.media().add(b"late", "wav").unwrap();
        if deleted {
            fs::remove_dir_all(&path).unwrap();
        } else {
            fs::rename(&path, folder.join("Moved.echea")).unwrap();
        }
        assert!(!project.is_in_place());

        // The new one can be in the very same place, and it starts without the edits.
        for name in ["One.echea", "Two.echea"] {
            let mut copy = create(&folder.join(name), &Song::default()).unwrap();
            copy.take_sounds(&edited, &project.media()).unwrap();
            assert_eq!(copy.media().read(&other).unwrap(), b"another");
            assert!(!copy.media().has(&file));
        }
        let mut copy = create(&folder.join("Late.echea"), &Song::default()).unwrap();
        copy.take_sounds(&song_with_sound(&late), &project.media())
            .unwrap();
        assert_eq!(copy.media().read(&late).unwrap(), b"late");
        let place = folder.join("Three.echea");
        let copy = create_from(&place, &edited, Some(&project)).unwrap();
        assert_eq!(copy.media().read(&other).unwrap(), b"another");
    }
}

#[test]
fn undo_after_save_as_gets_an_earlier_sound_back() {
    let folder = Folder::new();
    let one = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let kick = one.media().add(b"kick", "wav").unwrap();
    let snare = one.media().add(b"snare", "wav").unwrap();
    let empty = Song::default();
    let two = create_from(&folder.join("Two.echea"), &empty, Some(&one)).unwrap();
    drop(one);
    // It remembers more than one step.
    let snare_song = song_with_sound(&snare);
    let mut three = create_from(&folder.join("Three.echea"), &snare_song, Some(&two)).unwrap();
    drop(two);
    assert!(three.media().has(&snare) && !three.media().has(&kick));
    three.follow_sounds(&song_with_sound(&kick)).unwrap();
    assert_eq!(three.media().read(&kick).unwrap(), b"kick");
}

/// A Mac lets an app open only 256 files.
#[cfg(target_os = "linux")]
#[test]
fn only_the_sounds_that_the_song_uses_stay_open() {
    let folder = Folder::new();
    let open = || {
        let files = fs::read_dir("/proc/self/fd").unwrap().flatten();
        let paths = files.filter_map(|file| fs::read_link(file.path()).ok());
        let ours = paths.filter(|path| path.starts_with(folder.join("")));
        ours.filter(|path| path.extension().is_some_and(|e| e == "wav"))
            .count()
    };
    let mut project = create(&folder.join("0.echea"), &Song::default()).unwrap();
    for number in 1..20_u8 {
        let file = project.media().add(&[number], "wav").unwrap();
        let song = song_with_sound(&file);
        project.follow_sounds(&song).unwrap();
        assert_eq!(open(), 1);
        let next = folder.join(&format!("{number}.echea"));
        project = create_from(&next, &song, Some(&project)).unwrap();
        assert_eq!(open(), 1);
    }
}

#[test]
fn a_missing_or_changed_sound_is_explained_and_does_not_stop_save_as() {
    for changed in [false, true] {
        let folder = Folder::new();
        let path = folder.join("One.echea");
        let (project, mut song, lost) = with_sound(&path);
        drop(project);
        let place = path.join("media").join(&lost);
        if changed {
            fs::write(&place, b"a s0und").unwrap();
        } else {
            fs::remove_file(&place).unwrap();
        }
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.song, song, "the song still knows what it needs");
        let project = opened.project.unwrap();
        let error = project.media().read(&lost).unwrap_err().to_string();
        assert_eq!(error.contains("damaged"), changed, "{error}");

        // The others are copied.
        let good = project.media().add(b"good", "wav").unwrap();
        let track = common::new_track(&song);
        let zone = fq_model::Zone::whole(common::sound(&good, 500));
        let track = Box::new(track.with_zone(Some(zone)));
        song.apply(Command::AddTrack(song.new_track_id(), 1, track))
            .unwrap();
        let two = folder.join("Two.echea");
        let copy = create_from(&two, &song, Some(&project)).unwrap();
        assert_eq!(sounds_in(&two), [good]);
        // Adding the sound again repairs it.
        assert_eq!(copy.media().add(b"a sound", "wav").unwrap(), lost);
        assert_eq!(project.media().add(b"a sound", "wav").unwrap(), lost);
        assert_eq!(project.media().read(&lost).unwrap(), b"a sound");
    }
}

#[test]
fn saving_over_a_project_replaces_its_damaged_sounds() {
    let folder = Folder::new();
    let (project, song, file) = with_sound(&folder.join("One.echea"));
    let path = folder.join("Two.echea");
    drop(with_sound(&path));
    fs::write(path.join("media").join(&file), "damaged").unwrap();
    let copy = create_from(&path, &song, Some(&project)).unwrap();
    assert_eq!(copy.media().read(&file).unwrap(), b"a sound");
}

#[cfg(unix)]
#[test]
fn links_and_pipes_are_never_read_or_written_through() {
    use std::os::unix::fs::symlink;
    let folder = Folder::new();
    // The right contents, in someone else's folder.
    let outside = folder.join("outside");
    fs::create_dir(&outside).unwrap();
    let path = folder.join("One.echea");
    let (project, song, file) = with_sound(&path);
    drop(project);
    let media = path.join("media");
    fs::rename(media.join(&file), outside.join(&file)).unwrap();
    let before = contents(&outside);
    let two = folder.join("Two.echea");
    let check = |what: &str| {
        let project = Project::open(&path).unwrap().project.unwrap();
        let error = project.media().read(&file).unwrap_err();
        assert!(error.to_string().contains("not an ordinary"), "{error}");
        assert!(!project.media().has(&file), "{what}");
        let copy = create_from(&two, &song, Some(&project)).unwrap();
        assert!(!copy.media().has(&file), "{what}");
        project
    };

    symlink(outside.join(&file), media.join(&file)).unwrap();
    let project = check("a link");
    // A new file takes the place of the link.
    project.media().add(b"a sound", "wav").unwrap();
    assert!(project.media().has(&file));
    drop(project);

    fs::remove_file(media.join(&file)).unwrap();
    let pipe = Process::new("mkfifo").arg(media.join(&file)).status();
    assert!(pipe.unwrap().success());
    drop(check("a pipe"));

    fs::remove_dir_all(&media).unwrap();
    symlink(&outside, &media).unwrap();
    let project = check("a link to a folder");
    let error = project.media().add(b"new", "wav").unwrap_err();
    assert!(error.to_string().contains("not an ordinary"), "{error}");
    drop(project);

    // Nor does Save As write through a link that is there already.
    fs::remove_file(&media).unwrap();
    drop(with_sound(&path));
    let project = Project::open(&path).unwrap().project.unwrap();
    symlink(&outside, two.join("media")).unwrap();
    fs::remove_file(outside.join(&file)).unwrap();
    let error = create_from(&two, &song, Some(&project)).unwrap_err();
    assert!(error.to_string().contains("not an ordinary"), "{error}");
    assert_eq!(contents(&outside), []);
    assert_eq!(before.len(), 1);
}

const FULL: &str = "FQ_FULL_DISK_TEST_PATH";

/// Two sounds, of which only the first fits on the disk below.
fn small_and_large(project: &Project) -> (String, String) {
    let small = project.media().add(b"small", "wav").unwrap();
    // The copies are made in order of their names.
    (0_u8..)
        .map(|number| {
            let large = project.media().add(&vec![number; 1 << 20], "wav");
            (small.clone(), large.unwrap())
        })
        .find(|(small, large)| small < large)
        .unwrap()
}

/// Not a test of its own. The next one runs it where no file can be larger than about 200 KB.
/// To this process, that looks like a disk that is full halfway through the second copy.
#[test]
fn save_on_a_full_disk() {
    let Some(path) = std::env::var_os(FULL) else {
        return;
    };
    let path = Path::new(&path);
    let opened = Project::open(&path.join("One.echea")).unwrap();
    let mut project = opened.project.unwrap();
    for there in [false, true] {
        let place = path.join("Two.echea");
        if there {
            // Something else is there, which must stay as it is.
            let _ = fs::remove_dir_all(&place);
            drop(with_sound(&place));
        }
        let before = there.then(|| fs::read(place.join("project.json")).unwrap());
        let sounds = sounds_in(&place);
        let result = create_from(&place, &opened.song, Some(&project));
        assert!(matches!(result, Err(OpenError::Io(_))), "{result:?}");
        assert_eq!(fs::read(place.join("project.json")).ok(), before);
        assert_eq!(sounds_in(&place), sounds, "it takes no room afterwards");
    }
    let sounds = sounds_in(&path.join("One.echea"));
    project.media().add(&vec![255; 1 << 20], "wav").unwrap_err();
    assert_eq!(sounds_in(&path.join("One.echea")), sounds);
    // The open song is as it was.
    let edit = [Command::SetZone(first_synth(), None)];
    project.record(&edit).unwrap();
    for sound in opened.song.sound_files() {
        project.media().read(&sound.file).unwrap();
    }
    // Nor does Save, when it cannot put a deleted sound back.
    let one = path.join("One.echea");
    let files = || ["project.json", "journal.log"].map(|file| fs::read(one.join(file)).unwrap());
    let large = opened.song.sound_files().map(|sound| &sound.file).max();
    fs::remove_file(one.join("media").join(large.unwrap())).unwrap();
    let (before, sounds) = (files(), sounds_in(&one));
    project.save(&opened.song).unwrap_err();
    assert_eq!(files(), before);
    assert_eq!(sounds_in(&one), sounds, "it takes no room afterwards");
    project.media().read(large.unwrap()).unwrap();
    eprintln!("everything was checked");
}

#[cfg(unix)]
#[test]
fn a_full_disk_stops_save_as_and_changes_nothing() {
    let folder = Folder::new();
    let path = folder.join("One.echea");
    let mut project = create(&path, &Song::default()).unwrap();
    let (small, large) = small_and_large(&project);
    let mut song = song_with_sound(&large);
    let zone = fq_model::Zone::whole(common::sound(&small, 500));
    let track = Box::new(common::new_track(&song).with_zone(Some(zone)));
    song.apply(Command::AddTrack(song.new_track_id(), 1, track))
        .unwrap();
    project.save(&song).unwrap();
    drop(project);
    // Without the trap, the system would end the process instead of refusing to write.
    let script = "trap '' XFSZ; ulimit -f 200; exec \"$0\" save_on_a_full_disk --exact --nocapture";
    let output = Process::new("sh")
        .args(["-c", script])
        .arg(std::env::current_exe().unwrap())
        .env(FULL, folder.join(""))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}");
    assert!(said.contains("everything was checked"), "{said}");
}

/// Run this with `--release --ignored --nocapture`. The files go into the folder for temporary
/// files, so set `TMPDIR` to measure another disk.
#[test]
#[ignore = "a measurement, which needs 1 GB of room"]
fn time_save_as_with_500_mb_of_sounds() {
    let folder = Folder::new();
    let project = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let mut random = common::Random(0x9E37_79B9_7F4A_7C15);
    let mut song = Song::default();
    for _ in 0..10 {
        let sound: Vec<u8> = (0..50_000_000 / 8)
            .flat_map(|_| random.below(u64::MAX).to_le_bytes())
            .collect();
        let file = project.media().add(&sound, "wav").unwrap();
        let zone = fq_model::Zone::whole(common::sound(&file, 4_000_000));
        let track = Box::new(common::new_track(&song).with_zone(Some(zone)));
        song.apply(Command::AddTrack(song.new_track_id(), 1, track))
            .unwrap();
    }
    for round in 0..5 {
        let place = folder.join(&format!("Copy {round}.echea"));
        let started = Instant::now();
        let copy = create_from(&place, &song, Some(&project)).unwrap();
        println!("Save As with 500 MB of sounds: {:?}", started.elapsed());
        drop(copy);
        fs::remove_dir_all(&place).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn a_sound_that_was_deleted_is_written_again() {
    let folder = Folder::new();
    let path = folder.join("One.echea");
    let (project, _, file) = with_sound(&path);
    // The project still has it open, but the next one would not find it.
    fs::remove_file(path.join("media").join(&file)).unwrap();
    assert_eq!(project.media().read(&file).unwrap(), b"a sound");
    assert_eq!(project.media().add(b"a sound", "wav").unwrap(), file);
    assert_eq!(sounds_in(&path), [file]);
}

#[cfg(unix)]
#[test]
fn an_earlier_folder_that_cannot_be_read_never_stops_a_save() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let one = folder.join("One.echea");
    let (project, song, _) = with_sound(&one);
    let empty = Song::default();
    let mut copy = create_from(&folder.join("Two.echea"), &empty, Some(&project)).unwrap();
    drop(project);
    let allow = |mode| fs::set_permissions(&one, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    // An administrator can read it all the same.
    let result = copy.follow_sounds(&song);
    allow(0o755);
    result.unwrap();
    copy.save(&song).unwrap();
}

/// A sound that is lost must not stop Save As, but one that could still be read another time must.
#[cfg(unix)]
#[test]
fn save_as_fails_if_a_sound_is_there_but_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let one = folder.join("One.echea");
    let (project, song, file) = with_sound(&one);
    let empty = Song::default();
    let copy = create_from(&folder.join("Two.echea"), &empty, Some(&project)).unwrap();
    drop(project);
    let allow = |mode| fs::set_permissions(&one, fs::Permissions::from_mode(mode)).unwrap();
    allow(0o000);
    // An administrator can read it all the same.
    let can_read = fs::read_dir(&one).is_ok();
    let three = folder.join("Three.echea");
    let result = create_from(&three, &song, Some(&copy));
    allow(0o755);
    assert_eq!(result.is_ok(), can_read, "{result:?}");
    if !can_read {
        assert!(Project::open(&three).is_err(), "nothing was saved");
        let saved = create_from(&three, &song, Some(&copy)).unwrap();
        assert_eq!(saved.media().read(&file).unwrap(), b"a sound");
    }
}

#[cfg(unix)]
#[test]
fn saving_puts_back_a_sound_that_was_deleted() {
    for all in [false, true] {
        let folder = Folder::new();
        let path = folder.join("One.echea");
        let (mut project, song, file) = with_sound(&path);
        project.follow_sounds(&song).unwrap();
        let media = path.join("media");
        if all {
            fs::remove_dir_all(&media).unwrap();
        } else {
            fs::remove_file(media.join(&file)).unwrap();
        }
        project.save(&song).unwrap();
        assert_eq!(sounds_in(&path), std::slice::from_ref(&file));
        // It can go again.
        fs::remove_file(media.join(&file)).unwrap();
        project.save(&song).unwrap();
        drop(project);
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.media.read(&file).unwrap(), b"a sound");
    }
}

#[cfg(unix)]
#[test]
fn saving_writes_no_sound_that_is_still_there() {
    use std::os::unix::fs::MetadataExt;
    let folder = Folder::new();
    let path = folder.join("One.echea");
    let (mut project, song, file) = with_sound(&path);
    let place = path.join("media").join(&file);
    for contents in [b"a sound", b"a s0und"] {
        // Changed, but still there.
        fs::write(&place, contents).unwrap();
        let before = fs::metadata(&place).unwrap().ino();
        project.save(&song).unwrap();
        assert_eq!(fs::metadata(&place).unwrap().ino(), before);
        assert_eq!(fs::read(&place).unwrap(), contents);
    }
}

#[test]
fn saving_goes_on_if_there_is_no_whole_copy_of_a_deleted_sound() {
    for never_open in [false, true] {
        let folder = Folder::new();
        let path = folder.join("One.echea");
        let (mut project, song, file) = with_sound(&path);
        let place = path.join("media").join(&file);
        if never_open {
            drop(project);
            fs::remove_file(&place).unwrap();
            project = Project::open(&path).unwrap().project.unwrap();
        } else {
            // It is damaged before it goes, so the open file is damaged too.
            fs::write(&place, b"a s0und").unwrap();
            fs::remove_file(&place).unwrap();
        }
        project.save(&song).unwrap();
        assert_eq!(sounds_in(&path), [] as [&str; 0]);
    }
}

#[cfg(unix)]
#[test]
fn saving_never_puts_a_sound_back_through_a_link() {
    use std::os::unix::fs::symlink;
    let folder = Folder::new();
    let outside = folder.join("outside");
    fs::create_dir(&outside).unwrap();
    let path = folder.join("One.echea");
    let (mut project, song, file) = with_sound(&path);
    let media = path.join("media");

    // A link to nothing, in place of the sound.
    fs::remove_file(media.join(&file)).unwrap();
    symlink(outside.join(&file), media.join(&file)).unwrap();
    project.save(&song).unwrap();
    assert!(
        fs::symlink_metadata(media.join(&file))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(contents(&outside), []);

    // A link to a folder without the sound, in place of `media/`.
    fs::remove_dir_all(&media).unwrap();
    symlink(&outside, &media).unwrap();
    project.save(&song).unwrap();
    assert!(fs::symlink_metadata(&media).unwrap().is_symlink());
    assert_eq!(contents(&outside), []);
}

#[test]
fn taking_sounds_from_another_project_keeps_the_earlier_folders() {
    let folder = Folder::new();
    let one = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let kick = one.media().add(b"kick", "wav").unwrap();
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    let snare = other.media().add(b"snare", "wav").unwrap();
    let mut two = create_from(&folder.join("Two.echea"), &Song::default(), Some(&one)).unwrap();
    drop(one);
    two.take_sounds(&song_with_sound(&snare), &other.media())
        .unwrap();
    // Undo can still bring back the one from before the Save As.
    two.follow_sounds(&song_with_sound(&kick)).unwrap();
    assert_eq!(two.media().read(&kick).unwrap(), b"kick");
}
