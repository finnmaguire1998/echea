//! Starts new songs from one's own starting song, with real folders.

use std::fs;

use fq_time::Tempo;

use super::{
    drop_tests::{kick, write},
    file_tests::Folder,
    tests::Test,
    *,
};

/// The folder that the starting song is kept in.
const KEPT: &str = "Data/Starting song.echea";

impl Test {
    fn start_act(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Chooses New, and does not save what is there.
    fn new_without_saving(&mut self) {
        self.start_act(ActionId::New);
        if !self.title().1 {
            self.press("save the changes", "Don’t Save");
        }
    }

    fn lists(&mut self, action: ActionId) -> bool {
        self.studio.entries().iter().any(|e| e.action == action)
    }
}

#[test]
fn a_new_song_is_a_copy_of_the_starting_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.studio.apply(Command::SetTempo(Tempo::new(93.0).unwrap()));
    let kept = t.studio.song().clone();
    assert!(!t.lists(ActionId::StartBlank));
    t.start_act(ActionId::UseAsStart);
    assert_eq!(t.status(), "New songs will start from this one.");
    assert!(t.lists(ActionId::StartBlank));

    t.new_without_saving();
    assert_eq!(*t.studio.song(), kept);
    assert_eq!(t.title(), ("Untitled".into(), true));

    // Editing and saving the new song changes nothing in the starting song.
    t.click(62, 8);
    t.save_as(folder.join("Tune.echea"));
    t.new_without_saving();
    assert_eq!(*t.studio.song(), kept);
    // Nothing is lost by leaving an untouched one.
    t.start_act(ActionId::New);
    t.nothing_asked();
}

#[test]
fn new_songs_do_not_take_the_details_of_the_starting_one() {
    let folder = Folder::new();
    let mut t = folder.start();
    let details = fq_model::Details {
        title: "Tune".into(),
        artist: "Me".into(),
        ..Default::default()
    };
    t.studio
        .apply(Command::SetDetails(Box::new(details.clone())));
    t.start_act(ActionId::UseAsStart);
    assert_eq!(*t.studio.song().details(), details);
    t.new_without_saving();
    assert_eq!(*t.studio.song().details(), fq_model::Details::default());
}

#[test]
fn the_starting_song_is_still_used_after_the_app_is_closed() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    let kept = t.studio.song().clone();
    t.save_as(folder.join("From.echea"));
    t.start_act(ActionId::UseAsStart);
    t.studio.close(&mut t.text);
    drop(t);
    // Deleting the song that it was made from changes nothing.
    fs::remove_dir_all(folder.join("From.echea")).unwrap();
    fs::write(folder.join("Data/last-song.txt"), "").unwrap();
    let mut t = folder.launch();
    t.start_act(ActionId::New);
    assert_eq!(*t.studio.song(), kept);
}

#[test]
fn an_edit_to_a_new_song_is_restored_after_a_crash() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.start_act(ActionId::UseAsStart);
    t.new_without_saving();
    t.click(62, 8);
    let edited = t.studio.song().clone();
    folder.crash(t);
    let mut t = folder.launch();
    t.press("Restore your unsaved song", "Restore");
    assert_eq!(*t.studio.song(), edited);
}

#[test]
fn the_sounds_of_the_starting_song_are_copied() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick 04.wav"), &kick());
    t.drop_files(&[file]);
    t.wait_for_sounds();
    let kept = t.studio.song().clone();
    t.save_as(folder.join("From.echea"));
    t.start_act(ActionId::UseAsStart);
    t.new_without_saving();
    t.start_act(ActionId::New);
    fs::remove_dir_all(folder.join("From.echea")).unwrap();
    t.start_act(ActionId::New);
    t.wait_for_sounds();
    assert_eq!(*t.studio.song(), kept);
    let media = t.studio.files.media().unwrap();
    let sound = kept.sound_files().next().unwrap();
    assert!(media.read(&sound.file).is_ok());
    // Saving the new song takes the sound with it.
    t.save_as(folder.join("Next.echea"));
    let saved = folder.join("Next.echea/media").join(&sound.file);
    assert!(saved.is_file());
}

#[test]
fn choosing_another_starting_song_replaces_the_first() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.start_act(ActionId::UseAsStart);
    t.click(62, 8);
    let second = t.studio.song().clone();
    t.start_act(ActionId::UseAsStart);
    t.new_without_saving();
    assert_eq!(*t.studio.song(), second);
}

#[test]
fn new_songs_can_start_blank_again() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.start_act(ActionId::UseAsStart);
    t.start_act(ActionId::StartBlank);
    assert_eq!(t.status(), "New songs will start blank.");
    assert!(!t.lists(ActionId::StartBlank));
    t.new_without_saving();
    assert_eq!(*t.studio.song(), Song::default());
    assert!(!folder.join(KEPT).exists());
}

#[test]
fn a_damaged_starting_song_gives_the_empty_song_and_says_so() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.start_act(ActionId::UseAsStart);
    fs::write(folder.join(KEPT).join("project.json"), "{ not a song").unwrap();
    t.new_without_saving();
    assert_eq!(*t.studio.song(), Song::default());
    t.press("starting song could not be used", "OK");
    t.nothing_asked();
    // It can still be given up.
    assert!(t.lists(ActionId::StartBlank));
}

#[test]
fn the_song_menu_has_the_actions_and_fits_the_smallest_window() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.start_act(ActionId::UseAsStart);
    t.resize(crate::SMALLEST_WINDOW);
    t.click_on(t.studio.ids.song_menu);
    let (_, menu) = t.studio.tree.popup().unwrap();
    let (_, height) = crate::SMALLEST_WINDOW;
    assert!(menu.y + menu.h <= height, "{menu:?}");
    // Every row shows, without scrolling.
    let rows = 10.0 * 26.0;
    assert!(menu.h >= rows, "{menu:?}");
}
