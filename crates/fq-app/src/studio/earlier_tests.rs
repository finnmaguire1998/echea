//! Opens earlier saves of a song as a person would, with real folders.

use std::fs;

use fq_format::Project;
use fq_ui::tree::Key;

use super::{file_tests::Folder, tests::Test, *};

/// The place of "Earlier saves" in the song's menu.
const EARLIER: usize = 3;

impl Test {
    /// What the song's menu says about earlier saves.
    fn earlier_item(&mut self) -> MenuItem {
        self.studio.layout(self.size, &mut self.text);
        self.studio.song_menu().menu.items()[EARLIER].clone()
    }

    /// The rows of the box, if it is the list of earlier saves.
    fn listed_saves(&mut self) -> Vec<String> {
        assert!(self.studio.shell().is_finder_open());
        let rows = self.studio.finder().rows();
        rows.iter().map(|row| row.name.clone()).collect()
    }

    /// Opens the list from the menu and chooses the save at this place, newest first.
    fn choose_earlier(&mut self, place: usize) {
        self.choose_song(EARLIER);
        for _ in 0..place {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }
}

/// A song that was saved with one note, then two, then three.
fn saved_thrice(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    for (pitch, step) in [(64, 8), (67, 12)] {
        t.click(pitch, step);
        t.command('s', false);
        t.nothing_asked();
    }
    t
}

#[test]
fn a_song_that_was_never_saved_says_why_there_are_none() {
    let folder = Folder::new();
    let mut t = folder.start();
    assert!(t.earlier_item().is_disabled());
    assert_eq!(
        t.studio.refusal(ActionId::EarlierSaves),
        Some("Save the song first.")
    );
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    assert!(t.earlier_item().is_disabled());
    assert_eq!(
        t.studio.refusal(ActionId::EarlierSaves),
        Some("There are no earlier saves yet.")
    );
    t.click(62, 4);
    t.command('s', false);
    assert!(!t.earlier_item().is_disabled());
    assert_eq!(t.studio.refusal(ActionId::EarlierSaves), None);
}

#[test]
fn the_box_lists_the_saves_and_opens_one_as_an_unsaved_song() {
    let folder = Folder::new();
    let mut t = saved_thrice(&folder);
    let three = t.notes();
    let file = fs::read(folder.join("Tune.echea/project.json")).unwrap();
    t.choose_song(EARLIER);
    let dates: Vec<_> = fq_format::versions(&folder.join("Tune.echea"))
        .into_iter()
        .map(|version| fq_platform::date::text(version.saved()))
        .collect();
    assert_eq!(t.listed_saves(), dates);
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_finder_open());
    assert_eq!(t.notes(), three);

    // The oldest has one note.
    t.choose_earlier(1);
    t.nothing_asked();
    assert!(!t.studio.shell().is_finder_open());
    assert_eq!(t.notes().len(), 1);
    assert_eq!(t.title(), ("Untitled".into(), false));
    assert!(!t.undo(), "opening is not an edit");
    assert_eq!(
        fs::read(folder.join("Tune.echea/project.json")).unwrap(),
        file
    );
    assert_eq!(
        folder.last_song(),
        folder.join("Tune.echea").to_str().unwrap()
    );

    // Saving it under the old name takes its place, and what was there is kept.
    t.save_as(folder.join("Tune.echea"));
    let saves = fq_format::versions(&folder.join("Tune.echea"));
    assert_eq!(saves.len(), 3);
    let newest = Project::open_version(&folder.join("Tune.echea"), saves[0]).unwrap();
    assert_eq!(newest.song.notes().count(), 3);
    assert_eq!(t.title(), ("Tune".into(), true));
}

#[test]
fn going_back_keeps_the_present_song_among_the_saves() {
    let folder = Folder::new();
    let mut t = saved_thrice(&folder);
    t.click(71, 16);
    t.choose_earlier(1);
    // Nothing is lost, so nothing is asked.
    t.nothing_asked();
    assert_eq!(t.notes().len(), 1);
    assert!(!folder.join("Tune.echea/journal.log").exists());
    // The song with four notes is now the newest of the earlier saves.
    t.choose_earlier(0);
    t.nothing_asked();
    assert_eq!(t.notes().len(), 4);
}

#[test]
fn the_oldest_save_opens_although_keeping_the_present_song_pushes_it_out() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    // Ten copies, which is all that are kept.
    for step in 1..=10 {
        t.click(62 + step, 2 * step as i64 + 4);
        t.command('s', false);
    }
    t.click(80, 30);
    t.choose_earlier(9);
    t.nothing_asked();
    assert_eq!(t.notes().len(), 1);
}

#[test]
fn an_earlier_save_of_a_damaged_song_can_be_opened() {
    let folder = Folder::new();
    let mut t = saved_thrice(&folder);
    t.quit();
    drop(t);
    let file = folder.join("Tune.echea/project.json");
    let text = fs::read_to_string(&file).unwrap();
    let damaged = text.replacen("\"tempo\": 120.0", "\"tempo\": 0.0", 1);
    assert_ne!(damaged, text);
    fs::write(&file, &damaged).unwrap();

    let mut t = folder.launch();
    t.press("Some of this project could not be used", "OK");
    assert_eq!(t.title().0, "Untitled");
    assert!(!t.earlier_item().is_disabled());
    t.choose_earlier(0);
    // It is still not saved anywhere, and asks before it goes.
    t.press("Do you want to save", "Don’t Save");
    assert_eq!(t.notes().len(), 2);
    // The damaged original is never replaced, but can still be browsed.
    assert!(!t.earlier_item().is_disabled());
    t.command('s', true);
    t.choose_place(Some(folder.join("Tune.echea")));
    t.press("Choose another name", "OK");
    assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
}

#[test]
fn a_copy_that_cannot_be_kept_is_said() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    fs::write(folder.join("Tune.echea/versions"), "in the way").unwrap();
    t.click(62, 8);
    t.command('s', false);
    t.nothing_asked();
    assert_eq!(t.title(), ("Tune".into(), true));
    assert_eq!(
        t.studio.files.message(),
        Some("Saved, but the earlier save of this song could not be kept.")
    );
}

#[test]
fn find_has_it_too() {
    let folder = Folder::new();
    let mut t = saved_thrice(&folder);
    t.command('k', false);
    t.send(Event::Text("earlier".into()));
    t.key(Key::Enter);
    assert_eq!(t.listed_saves().len(), 2);
    // Typing narrows the list.
    t.send(Event::Text("nothing like this".into()));
    assert_eq!(t.listed_saves(), [""; 0]);
    t.key(Key::Enter);
    assert!(t.studio.shell().is_finder_open());
    t.command('k', false);
    assert!(!t.studio.shell().is_finder_open());
}

#[test]
fn a_restored_earlier_save_still_knows_where_it_came_from() {
    let folder = Folder::new();
    let mut t = saved_thrice(&folder);
    t.choose_earlier(1);
    folder.crash(t);

    let mut t = folder.launch();
    t.press("Restore your unsaved song?", "Restore");
    assert_eq!(t.notes().len(), 1);
    assert!(!t.earlier_item().is_disabled());
    // Saved under a new name, it is a song of its own.
    t.save_as(folder.join("Other.echea"));
    t.quit();
    drop(t);
    let identity = |name: &str| Project::open(&folder.join(name)).unwrap().identity;
    let (old, new) = (identity("Tune.echea"), identity("Other.echea"));
    assert_eq!(new.made_from, Some(old.id));
}
