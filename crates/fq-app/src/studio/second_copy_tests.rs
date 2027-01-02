//! The second copy of each song, as a person meets it.

use std::{fs, path::Path, time::Duration};

use fq_format::{Project, second_copy::original_of};

use super::{file_tests::Folder, tests::Test, *};
use crate::actions::ActionId;

const TITLE: &str = "Keep a second copy of every song";

impl Test {
    /// Waits for the copies, and takes in what there is to say.
    fn copies(&mut self) {
        self.studio.files.second.settle(Duration::from_secs(20));
        self.studio.update();
    }

    fn look_for_the_disk(&mut self) {
        self.studio.files.second.look();
        self.copies();
    }

    fn choose_copy_folder(&mut self, folder: &Path) {
        self.studio.run(ActionId::SecondCopy, false, &mut self.text);
        self.press(TITLE, "Choose a folder…");
        assert_eq!(self.studio.next_request(), Some(Request::ChooseCopyFolder));
        self.reply(Reply::Path(Some(folder.to_owned())));
    }

    fn save_first(&mut self, place: &Path) {
        self.command('s', false);
        assert!(matches!(
            self.studio.next_request(),
            Some(Request::ChoosePlace { .. })
        ));
        self.reply(Reply::Path(Some(place.to_owned())));
    }

    fn save_again(&mut self, tempo: u32) {
        let tempo = fq_time::Tempo::new(f64::from(tempo)).unwrap();
        self.studio.apply(Command::SetTempo(tempo));
        self.studio.record();
        self.command('s', false);
        self.copies();
    }
}

fn tempo_of(song: &Path) -> f64 {
    Project::read_saved(song).unwrap().song.tempo().bpm()
}

#[test]
fn each_save_after_choosing_a_folder_makes_a_copy() {
    let folder = Folder::new();
    let backup = folder.join("Backup");
    fs::create_dir(&backup).unwrap();
    let mut t = folder.start();
    t.choose_copy_folder(&backup);
    t.save_first(&folder.join("Tune.echea"));
    t.copies();
    t.nothing_asked();
    let copy = backup.join("Tune.echea");
    assert_eq!(original_of(&copy), Some(folder.join("Tune.echea")));
    t.save_again(97);
    assert_eq!(tempo_of(&copy), 97.0);
}

#[test]
fn a_disk_that_is_away_is_said_once_and_catches_up() {
    let folder = Folder::new();
    let backup = folder.join("Backup");
    fs::create_dir(&backup).unwrap();
    let mut t = folder.start();
    t.choose_copy_folder(&backup);
    fs::remove_dir(&backup).unwrap();
    t.save_first(&folder.join("Tune.echea"));
    t.copies();
    t.nothing_asked();
    assert_eq!(
        t.studio.status(),
        "Saved. The second copy will follow when “Backup” is back."
    );
    assert!(!backup.exists());
    t.send(Event::KeyDown {
        key: Key::Escape,
        modifiers: Default::default(),
        repeat: false,
    });
    t.save_again(97);
    assert_ne!(
        t.studio.status(),
        "Saved. The second copy will follow when “Backup” is back."
    );
    // Also after the app has been closed and opened again.
    drop(t);
    let mut t = folder.launch();
    fs::create_dir(&backup).unwrap();
    t.look_for_the_disk();
    assert_eq!(tempo_of(&backup.join("Tune.echea")), 97.0);
}

#[test]
fn a_copy_that_fails_says_why_and_leaves_the_song() {
    let folder = Folder::new();
    let backup = folder.join("Backup");
    fs::create_dir(&backup).unwrap();
    let mut t = folder.start();
    t.choose_copy_folder(&backup);
    t.save_first(&folder.join("Tune.echea"));
    t.copies();
    // Something where the song file of the copy goes.
    let song = backup.join("Tune.echea/project.json");
    fs::remove_file(&song).unwrap();
    fs::create_dir(&song).unwrap();
    t.save_again(97);
    t.press("The second copy of “Tune” could not be made", "OK");
    assert_eq!(tempo_of(&folder.join("Tune.echea")), 97.0);
}

#[test]
fn off_stops_the_copies() {
    let folder = Folder::new();
    let backup = folder.join("Backup");
    fs::create_dir(&backup).unwrap();
    let mut t = folder.start();
    t.choose_copy_folder(&backup);
    t.studio.run(ActionId::SecondCopy, false, &mut t.text);
    let detail = t.press(TITLE, "Off");
    assert!(detail.contains(&backup.display().to_string()), "{detail}");
    t.save_first(&folder.join("Tune.echea"));
    t.copies();
    assert!(!backup.join("Tune.echea").exists());
}

#[test]
fn a_copy_opens_says_where_the_first_is_and_is_never_saved_into() {
    let folder = Folder::new();
    let backup = folder.join("Backup");
    fs::create_dir(&backup).unwrap();
    let mut t = folder.start();
    t.choose_copy_folder(&backup);
    t.save_first(&folder.join("Tune.echea"));
    t.copies();
    t.save_again(97);
    let copy = backup.join("Tune.echea");

    // Saving the song into its own copy is refused.
    t.command('s', true);
    t.studio.next_request();
    t.reply(Reply::Path(Some(copy.clone())));
    t.press("Choose another place", "OK");

    t.command('o', false);
    assert_eq!(t.studio.next_request(), Some(Request::ChooseProject));
    t.reply(Reply::Path(Some(copy.clone())));
    let detail = t.press("This is a second copy", "OK");
    let first = folder.join("Tune.echea").display().to_string();
    assert!(detail.contains(&first), "{detail}");
    assert_eq!(t.studio.title().0, "Tune");
    assert_eq!(t.studio.song().tempo().bpm(), 97.0);
    // Saving it asks where.
    t.command('s', false);
    assert!(matches!(
        t.studio.next_request(),
        Some(Request::ChoosePlace { .. })
    ));
    assert!(!copy.join("journal.log").exists());
}

#[test]
fn a_song_opened_from_its_copy_keeps_its_name_after_a_crash() {
    let folder = Folder::new();
    let backup = folder.join("Backup");
    fs::create_dir(&backup).unwrap();
    let mut t = folder.start();
    t.choose_copy_folder(&backup);
    t.save_first(&folder.join("Tune.echea"));
    t.copies();
    t.command('o', false);
    assert_eq!(t.studio.next_request(), Some(Request::ChooseProject));
    t.reply(Reply::Path(Some(backup.join("Tune.echea"))));
    t.press("This is a second copy", "OK");
    let tempo = fq_time::Tempo::new(97.0).unwrap();
    t.studio.apply(Command::SetTempo(tempo));
    t.studio.record();
    folder.crash(t);
    let mut t = folder.launch();
    t.press("Restore your unsaved song?", "Restore");
    assert_eq!(t.studio.title().0, "Tune");
}

#[test]
fn the_folder_cannot_be_inside_a_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_first(&folder.join("Tune.echea"));
    t.choose_copy_folder(&folder.join("Tune.echea"));
    t.press("Choose another folder", "OK");
    assert_eq!(t.studio.files.second.folder(), None);
}
