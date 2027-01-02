//! Finding out which sounds a song has with it, gathering the others, and finding lost ones.

mod common;

use std::{fs, path::Path};

use common::{Folder, create, create_from, song_with_sound};
use fq_format::{Lost, SoundState, search_for_sounds};
use fq_model::Song;

fn lost(file: &str, name: &str) -> Lost {
    Lost {
        file: file.into(),
        name: name.into(),
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_sound_is_here_missing_or_damaged() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let project = create(&path, &Song::default()).unwrap();
    let file = project.media().add(b"a sound", "wav").unwrap();
    assert_eq!(project.media().state(&file), SoundState::Here);
    assert_eq!(
        project.media().state("0000000000000000.wav"),
        SoundState::Missing
    );
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    write(&folder.join("Other.echea/media").join(&file), b"changed");
    assert_eq!(other.media().state(&file), SoundState::Damaged);
}

#[test]
fn a_sound_that_is_held_from_elsewhere_is_outside_and_can_be_collected() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let project = create(&path, &Song::default()).unwrap();
    let file = project.media().add(b"a sound", "wav").unwrap();
    fs::remove_file(path.join("media").join(&file)).unwrap();

    let media = project.media();
    assert_eq!(media.state(&file), SoundState::Outside);
    media.collect(&file).unwrap();
    assert_eq!(media.state(&file), SoundState::Here);
    assert_eq!(
        fs::read(path.join("media").join(&file)).unwrap(),
        b"a sound"
    );
    assert!(media.collect("0000000000000000.wav").is_err());
}

#[test]
fn a_whole_copy_has_every_sound() {
    let folder = Folder::new();
    let one = create(&folder.join("One.echea"), &Song::default()).unwrap();
    let file = one.media().add(b"a sound", "wav").unwrap();
    let song = song_with_sound(&file);
    let two = create_from(&folder.join("Two.echea"), &song, Some(&one)).unwrap();
    assert_eq!(two.media().state(&file), SoundState::Here);
}

#[test]
fn a_moved_and_renamed_file_is_found_by_what_is_in_it() {
    let folder = Folder::new();
    let project = create(&folder.join("Song.echea"), &Song::default()).unwrap();
    let file = project.media().add(b"a kick", "wav").unwrap();
    let elsewhere = folder.join("Samples");
    write(&elsewhere.join("Drums/Old/thing.WAV"), b"a kick");
    write(&elsewhere.join("Drums/kick.wav"), b"another kick");
    write(&elsewhere.join("renamed-ending.aif"), b"a snare");
    let snare = fq_format::fingerprint(b"a snare") + ".wav";

    let found = search_for_sounds(
        &elsewhere,
        &[lost(&file, "kick.wav"), lost(&snare, "snare.wav")],
    );
    assert_eq!(
        found.exact,
        [
            (snare, elsewhere.join("renamed-ending.aif")),
            (file, elsewhere.join("Drums/Old/thing.WAV")),
        ]
    );
    // The file with the right name but other contents is not offered once the real one is found.
    assert_eq!(found.named, []);
}

#[test]
fn a_file_with_the_name_but_other_contents_is_only_a_possible_match() {
    let folder = Folder::new();
    write(&folder.join("a/Kick.wav"), b"another kick");
    write(&folder.join("b/kick.txt"), b"not a sound");
    write(&folder.join(".hidden/kick.wav"), b"hidden");
    let wanted = "0000000000000000.wav";
    let found = search_for_sounds(&folder.join(""), &[lost(wanted, "kick.wav")]);
    assert_eq!(found.exact, []);
    assert_eq!(
        found.named,
        [(wanted.to_owned(), folder.join("a/Kick.wav"))]
    );
}

#[cfg(unix)]
#[test]
fn a_search_follows_no_link() {
    let folder = Folder::new();
    write(&folder.join("outside/kick.wav"), b"a kick");
    fs::create_dir_all(folder.join("chosen")).unwrap();
    std::os::unix::fs::symlink(folder.join("outside"), folder.join("chosen/link")).unwrap();
    let wanted = fq_format::fingerprint(b"a kick") + ".wav";
    let found = search_for_sounds(&folder.join("chosen"), &[lost(&wanted, "kick.wav")]);
    assert_eq!((found.exact, found.named), (vec![], vec![]));
}
