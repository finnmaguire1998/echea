//! Opening a recent song as a person would, with real folders.

use std::{fs, path::PathBuf};

use fq_platform::menu::{Item, Menu};

use super::{file_tests::Folder, tests::Test, *};
use crate::menu_bar::choices;

const CLEAR: ActionId = ActionId::ClearRecent;

impl Test {
    /// The File menu's "Open Recent": whether it can be opened, and what is in it.
    fn open_recent_menu(&mut self) -> (bool, Vec<String>) {
        let menus = self.studio.menus(false);
        let file = menus.iter().find(|menu| menu.title == "File");
        let Menu { items, .. } = file.expect("a File menu");
        let found = items.iter().find_map(|item| match item {
            Item::Submenu {
                name,
                enabled,
                items,
            } if name == "Open Recent" => Some((*enabled, items)),
            _ => None,
        });
        let (enabled, items) = found.expect("Open Recent");
        let names = items.iter().map(|item| match item {
            Item::Choice { name, .. } => name.clone(),
            _ => "-".into(),
        });
        (enabled, names.collect())
    }

    /// The names of the recent songs that the menu lists.
    fn recent_names(&mut self) -> Vec<String> {
        let (_, mut names) = self.open_recent_menu();
        names.truncate(names.len().saturating_sub(2));
        names
    }

    /// Chooses the song at this place of Open Recent, or clears the list.
    fn choose_recent(&mut self, action: ActionId) {
        let id = choices().position(|other| other == action).unwrap();
        self.studio.choose_from_menu(id, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    fn save_new(&mut self, path: PathBuf) {
        self.command('n', false);
        self.click(60, 0);
        self.save_as(path);
    }

    /// The names of what Find lists for this.
    fn find_names(&mut self, typed: &str) -> Vec<String> {
        self.command('k', false);
        self.type_text(typed);
        let rows = self.studio.finding.rows.clone();
        let names = rows.into_iter().map(|action| self.studio.name_of(action));
        let names = names.collect();
        self.command('k', false);
        names
    }
}

const FIRST: ActionId = ActionId::OpenRecent(0);
const SECOND: ActionId = ActionId::OpenRecent(1);

#[test]
fn with_no_songs_yet_open_recent_is_faint() {
    let folder = Folder::new();
    let mut t = folder.start();
    assert!(!t.open_recent_menu().0);
    assert!(!t.find_names("open").iter().any(|name| name == "Open Beat"));
}

#[test]
fn it_lists_the_last_ten_songs_newest_first_and_keeps_them() {
    let folder = Folder::new();
    let mut t = folder.start();
    for n in 0..12 {
        t.save_new(folder.join(&format!("Song {n}.echea")));
    }
    let expected: Vec<_> = (2..12).rev().map(|n| format!("Song {n}")).collect();
    assert_eq!(t.recent_names(), expected);
    let (enabled, items) = t.open_recent_menu();
    assert!(enabled);
    assert_eq!(items[10..], ["-", "Clear this list"]);
    // Opening one moves it to the top, and it is there once.
    t.open(folder.join("Song 5.echea"));
    t.nothing_asked();
    assert_eq!(t.recent_names()[..2], ["Song 5", "Song 11"]);
    assert_eq!(t.recent_names().len(), 10);
    t.quit();
    drop(t);
    let mut t = folder.launch();
    assert_eq!(t.recent_names()[..2], ["Song 5", "Song 11"]);
}

#[test]
fn choosing_one_opens_it_after_the_usual_question() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("One.echea"));
    t.save_new(folder.join("Two.echea"));
    t.choose_recent(SECOND);
    t.nothing_asked();
    assert_eq!(t.title(), ("One".into(), true));
    assert_eq!(t.recent_names(), ["One", "Two"]);

    t.click(64, 4);
    t.choose_recent(SECOND);
    t.press("save the changes", "Cancel");
    t.nothing_asked();
    assert_eq!(t.title(), ("One".into(), false));
    t.choose_recent(SECOND);
    t.press("save the changes", "Save");
    t.nothing_asked();
    assert_eq!(t.title(), ("Two".into(), true));
    t.choose_recent(SECOND);
    assert_eq!(t.notes().len(), 2, "the change was saved");
}

#[test]
fn choosing_the_open_song_says_so() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("One.echea"));
    t.click(64, 4);
    t.choose_recent(FIRST);
    t.press("already open", "OK");
    t.nothing_asked();
    assert_eq!(t.title(), ("One".into(), false));
}

#[test]
fn save_as_puts_the_new_name_on_top_and_keeps_the_old_one() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("Old.echea"));
    t.save_as(folder.join("New.echea"));
    assert_eq!(t.recent_names(), ["New", "Old"]);
}

#[test]
fn a_deleted_song_is_named_and_leaves_the_list() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("Gone.echea"));
    t.save_new(folder.join("Here.echea"));
    t.click(64, 4);
    fs::remove_dir_all(folder.join("Gone.echea")).unwrap();
    t.choose_recent(SECOND);
    // There is no point in asking about saving first.
    t.press("“Gone” could not be opened", "OK");
    t.nothing_asked();
    assert_eq!(t.recent_names(), ["Here"]);
    assert_eq!(t.title(), ("Here".into(), false));
}

#[test]
fn a_song_deleted_during_the_question_is_named_too() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("Gone.echea"));
    t.save_new(folder.join("Here.echea"));
    t.click(64, 4);
    t.choose_recent(SECOND);
    fs::remove_dir_all(folder.join("Gone.echea")).unwrap();
    t.press("save the changes", "Don’t Save");
    t.press("“Gone” could not be opened", "OK");
    assert_eq!(t.recent_names(), ["Here"]);
    assert_eq!(t.title(), ("Here".into(), false));
}

#[test]
fn a_song_on_a_disk_that_is_not_connected_stays_in_the_list() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.quit();
    drop(t);
    let away = "/Volumes/Echea test disk that is not there/Songs/Away.echea";
    fs::write(folder.join("Data/recent-songs.txt"), format!("{away}\n")).unwrap();
    let mut t = folder.start();
    t.choose_recent(FIRST);
    let detail = t.press("“Away” could not be opened", "OK");
    assert!(detail.contains("is not connected"), "{detail}");
    assert!(detail.contains(away), "{detail}");
    t.nothing_asked();
    assert_eq!(t.recent_names(), ["Away"]);
}

#[test]
fn a_song_that_cannot_be_opened_stays_in_the_list() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("Damaged.echea"));
    t.save_new(folder.join("Busy.echea"));
    // Another window has it.
    let mut other = folder.launch();
    assert_eq!(other.recent_names(), ["Busy", "Damaged"]);
    other.choose_recent(FIRST);
    other.press("could not be opened", "OK");
    other.nothing_asked();
    assert_eq!(other.recent_names(), ["Busy", "Damaged"]);

    fs::remove_dir_all(folder.join("Damaged.echea")).unwrap();
    fs::create_dir(folder.join("Damaged.echea")).unwrap();
    t.choose_recent(SECOND);
    t.press("could not be opened", "OK");
    t.nothing_asked();
    assert_eq!(t.recent_names(), ["Busy", "Damaged"]);
}

#[test]
fn clearing_the_list_touches_no_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("One.echea"));
    t.choose_recent(CLEAR);
    t.nothing_asked();
    assert_eq!(
        t.open_recent_menu(),
        (false, vec!["-".into(), "Clear this list".into()])
    );
    assert_eq!(t.title(), ("One".into(), true));
    assert!(folder.join("One.echea").is_dir());
    assert_eq!(
        fs::read_to_string(folder.join("Data/recent-songs.txt")).unwrap(),
        ""
    );
}

#[test]
fn find_opens_a_song_by_part_of_its_name() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_new(folder.join("Zebra tune.echea"));
    t.save_new(folder.join("Beat.echea"));
    assert_eq!(t.find_names("zebra"), ["Open Zebra tune"]);
    t.command('k', false);
    t.type_text("open zebra");
    t.key(Key::Enter);
    t.nothing_asked();
    assert_eq!(t.title(), ("Zebra tune".into(), true));
}

#[test]
fn the_menu_and_find_do_not_look_at_the_songs() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.quit();
    drop(t);
    // Nothing is there. Anything that looked would find that out, and could drop them.
    let list = "/nowhere/Lost.echea\n/Volumes/No such disk/Away.echea\n";
    fs::write(folder.join("Data/recent-songs.txt"), list).unwrap();
    let mut t = folder.start();
    assert_eq!(t.recent_names(), ["Lost", "Away"]);
    assert_eq!(t.find_names("lost"), ["Open Lost"]);
    assert_eq!(t.find_names("away"), ["Open Away"]);
    t.nothing_asked();
    let kept = fs::read_to_string(folder.join("Data/recent-songs.txt")).unwrap();
    assert_eq!(kept, list);
}

#[test]
fn another_windows_songs_show_when_this_one_comes_to_the_front() {
    let folder = Folder::new();
    let mut t = folder.start();
    let mut other = folder.launch();
    other.save_new(folder.join("Theirs.echea"));
    assert!(t.recent_names().is_empty());
    t.studio.set_window_active(true);
    assert_eq!(t.recent_names(), ["Theirs"]);
}
