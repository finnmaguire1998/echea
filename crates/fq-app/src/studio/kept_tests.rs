//! Keeping a search, and using the row that it becomes.

use std::fs;

use fq_ui::tree::{Key, Modifiers};

use super::{browser_tests::Sounds, file_tests::Folder, tests::Test, *};
use crate::{
    instruments::{FILES_TAB, INSTRUMENTS_TAB},
    kept_list::{KeptList, Part},
};

const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};

impl Test {
    pub(super) fn look_for(&mut self, words: &str) {
        let field = self.studio.instruments.field();
        self.click_on(field);
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut *self.studio.clipboard,
        };
        let instruments = &mut self.studio.instruments;
        instruments.clear_search(&mut self.studio.tree, &mut services);
        self.send(Event::Text(words.into()));
    }

    fn offers_keep(&self) -> bool {
        self.studio.instruments.offers_keep(&self.studio.tree)
    }

    fn keep_words(&mut self) {
        assert!(self.offers_keep(), "there is nothing to keep");
        self.click_on(self.studio.instruments.keep_button());
    }

    /// Each row's name.
    fn kept(&self) -> Vec<String> {
        let list = self
            .studio
            .tree
            .get::<KeptList>(self.studio.instruments.kept_list());
        let searches = list.unwrap().searches().iter();
        searches.map(|kept| kept.name.clone()).collect()
    }

    fn kept_point(&mut self, place: usize, part: Part) -> [f32; 2] {
        let id = self.studio.instruments.kept_list();
        self.reach(id);
        let area = self.studio.tree.rect(id);
        let [x, y] = KeptList::point_of(place, part, area.w);
        [area.x + x, area.y + y]
    }

    fn open_kept(&mut self, place: usize) {
        let point = self.kept_point(place, Part::Name);
        self.click_point(point);
    }

    fn choose_for_kept(&mut self, place: usize, name: &str) {
        let point = self.kept_point(place, Part::More);
        self.click_point(point);
        self.choose_kept_item(name);
    }

    fn choose_kept_item(&mut self, name: &str) {
        let menu = self.studio.instruments.kept_menu();
        let menu = self.studio.tree.get::<MenuButton>(menu).unwrap();
        assert!(menu.is_open(), "the menu is closed");
        let usable = menu.items().iter().filter(|item| !item.is_disabled());
        let index = usable.clone().position(|item| item.label() == name);
        let index = index.unwrap_or_else(|| panic!("{name} cannot be chosen"));
        self.key(Key::Home);
        (0..index).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    fn box_words(&self) -> String {
        self.studio.instruments.typed(&self.studio.tree)
    }

    fn tab(&self) -> usize {
        self.studio.instruments.tab(&self.studio.tree)
    }

    fn shift_enter(&mut self) {
        self.send(Event::KeyDown {
            key: Key::Enter,
            modifiers: SHIFT,
            repeat: false,
        });
    }

    fn listed_sounds(&self) -> Vec<&str> {
        let shown = self.studio.instruments.shown(&self.studio.tree);
        shown.iter().map(|item| item.name).collect()
    }
}

#[test]
fn keep_this_search_shows_while_there_are_words_and_makes_a_row_named_after_them() {
    let mut t = Test::wide();
    assert!(!t.offers_keep());
    t.look_for("dark pad");
    assert!(t.offers_keep());
    t.keep_words();
    assert_eq!(t.kept(), ["dark pad"]);
    assert!(!t.offers_keep(), "it is kept already");
    t.look_for("dark");
    assert!(t.offers_keep());
    t.look_for("   ");
    assert!(!t.offers_keep());
}

#[test]
fn a_row_shows_what_matches_now_on_its_own_tab() {
    let mut t = Test::wide();
    t.look_for("dark pad");
    let found = t.listed_sounds().len();
    assert!(found > 0);
    t.keep_words();
    t.look_for("kick");
    t.click_tab(FILES_TAB);
    t.open_kept(0);
    assert_eq!(
        (t.tab(), t.box_words().as_str()),
        (INSTRUMENTS_TAB, "dark pad")
    );
    assert_eq!(t.listed_sounds().len(), found);
}

#[test]
fn a_row_of_the_files_shows_files_added_since() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.look_for("kick");
    t.wait_for_files();
    t.keep_words();
    let before = t.rows().len();
    fs::copy(
        sounds.path("Samples/Kicks/Kick 2.wav"),
        sounds.path("Samples/Kicks/Kick 30.wav"),
    )
    .unwrap();
    t.look_for("");
    t.studio.look_again_for_test(sounds.path("Samples"));
    t.wait_for_files();
    t.click_tab(INSTRUMENTS_TAB);
    t.open_kept(0);
    t.wait_for_files();
    assert_eq!(t.tab(), FILES_TAB);
    assert_eq!(t.rows().len(), before + 1, "{:?}", t.rows());
}

#[test]
fn changing_the_words_leaves_the_kept_search_as_it_was() {
    let mut t = Test::wide();
    t.look_for("pad");
    t.keep_words();
    t.open_kept(0);
    t.look_for("bass");
    assert_eq!(t.kept(), ["pad"]);
    t.open_kept(0);
    assert_eq!(t.box_words(), "pad");
}

#[test]
fn rows_are_renamed_moved_and_removed_from_their_menu() {
    let mut t = Test::wide();
    for words in ["pad", "bass", "bell"] {
        t.look_for(words);
        t.keep_words();
    }
    assert_eq!(t.kept(), ["pad", "bass", "bell"]);
    t.choose_for_kept(2, "Move up");
    assert_eq!(t.kept(), ["pad", "bell", "bass"]);
    t.choose_for_kept(0, "Move down");
    assert_eq!(t.kept(), ["bell", "pad", "bass"]);
    let sounds = crate::instruments::items(&[]).len();
    t.choose_for_kept(1, "Remove");
    assert_eq!(t.kept(), ["bell", "bass"]);
    assert_eq!(crate::instruments::items(&[]).len(), sounds);
    t.choose_for_kept(0, "Rename");
    t.send(Event::Text("Chimes".into()));
    t.key(Key::Enter);
    assert_eq!(t.kept(), ["Chimes", "bass"]);
    t.open_kept(0);
    assert_eq!(t.box_words(), "bell", "the words are as they were");
}

#[test]
fn escape_gives_up_a_new_name_and_a_click_elsewhere_keeps_it() {
    let mut t = Test::wide();
    t.look_for("pad");
    t.keep_words();
    t.choose_for_kept(0, "Rename");
    t.send(Event::Text("Soft".into()));
    t.key(Key::Escape);
    assert_eq!(t.kept(), ["pad"]);
    t.choose_for_kept(0, "Rename");
    t.send(Event::Text("Soft".into()));
    t.click_on(t.studio.instruments.field());
    assert_eq!(t.kept(), ["Soft"]);
    t.choose_for_kept(0, "Rename");
    t.send(Event::Text("   ".into()));
    t.key(Key::Enter);
    assert_eq!(t.kept(), ["Soft"], "an empty name changes nothing");
}

#[test]
fn everything_works_by_keyboard() {
    let mut t = Test::wide();
    for words in ["pad", "bass"] {
        t.look_for(words);
        // Tab goes from the box to the button, and then to the rows.
        t.key(Key::Tab);
        t.key(Key::Enter);
    }
    assert_eq!(t.kept(), ["pad", "bass"]);
    // The keyboard is on the new row.
    t.key(Key::Up);
    t.key(Key::Enter);
    assert_eq!(t.box_words(), "pad");
    t.shift_enter();
    t.choose_kept_item("Move down");
    assert_eq!(t.kept(), ["bass", "pad"]);
    // The keyboard follows the row.
    t.shift_enter();
    t.choose_kept_item("Rename");
    t.send(Event::Text("Soft".into()));
    t.key(Key::Enter);
    assert_eq!(t.kept(), ["bass", "Soft"]);
    t.shift_enter();
    t.choose_kept_item("Remove");
    assert_eq!(t.kept(), ["bass"]);
}

#[test]
fn kept_searches_are_still_there_after_closing_the_app() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.look_for("dark pad");
    t.keep_words();
    drop(t);
    let mut t = folder.launch();
    t.resize((1280.0, 800.0));
    assert_eq!(t.kept(), ["dark pad"]);
}

#[test]
fn a_damaged_list_is_ignored_and_the_app_starts_as_usual() {
    let folder = Folder::new();
    drop(folder.start());
    fs::write(folder.join("Data/searches.txt"), b"\xFF\0nonsense").unwrap();
    let mut t = folder.launch();
    t.resize((1280.0, 800.0));
    assert!(t.kept().is_empty());
    assert!(!t.listed_sounds().is_empty());
}

#[test]
fn many_rows_scroll_and_leave_room_for_the_list_in_a_low_window() {
    let mut t = Test::wide();
    t.resize((960.0, 420.0));
    for number in 0..20 {
        t.look_for(&format!("pad{number}"));
        t.keep_words();
    }
    t.look_for("pad");
    let area = t.studio.tree.rect(t.studio.instruments.sounds_scroll());
    assert!(area.h >= 3.0 * crate::instruments::ROW, "{area:?}");
    assert!(area.y + area.h <= 420.0, "{area:?}");
}
