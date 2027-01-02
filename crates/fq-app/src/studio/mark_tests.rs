//! Stars, coloured lists and tags, put on sounds and files from their menus.

use fq_ui::{menu::MenuButton, tree::Key};

use super::{browser_tests::Sounds, tests::Test, *};
use crate::instruments::INSTRUMENTS_TAB;

impl Test {
    /// The names of the sounds that the list has now.
    fn sound_names(&self) -> Vec<&'static str> {
        let shown = self.studio.instruments.shown(&self.studio.tree);
        shown.iter().map(|item| item.name).collect()
    }

    /// Right-clicks the row of this sound and chooses this item.
    fn sound_menu(&mut self, sound: &str, item: &str) {
        let point = self.studio.instruments.point(&self.studio.tree, sound, 0);
        self.secondary(point);
        self.pick_menu(item);
    }

    fn pick_menu(&mut self, item: &str) {
        let (owner, popup) = self.studio.tree.popup().expect("a menu is open");
        let menu = self.studio.tree.get::<MenuButton>(owner).expect("a menu");
        let place = menu.items().iter().position(|other| other.label() == item);
        let place = place.unwrap_or_else(|| panic!("no {item} in {:?}", menu.items()));
        // Down from nowhere is the first item that can be chosen.
        let can = menu.items()[..place]
            .iter()
            .filter(|item| !item.is_disabled());
        let downs = can.count() + 1;
        let _ = popup;
        for _ in 0..downs {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }

    fn type_and_return(&mut self, typed: &str) {
        self.command('a', false);
        self.send(Event::Text(typed.into()));
        self.key(Key::Enter);
    }

    fn search(&mut self, typed: &str) {
        self.command('f', false);
        self.send(Event::Text(typed.into()));
    }
}

#[test]
fn a_star_and_a_list_are_found_by_searching_and_are_there_next_time() {
    let folder = super::file_tests::Folder::new();
    let mut t = folder.start();
    t.resize(super::browser_tests::WIDE);
    let name = t.sound_names()[0];
    t.sound_menu(name, "Star");
    t.sound_menu(name, "Blue list");
    t.search("starred blue list");
    assert_eq!(t.sound_names(), [name]);

    drop(t);
    let mut again = folder.start();
    again.resize(super::browser_tests::WIDE);
    again.search("starred");
    assert_eq!(again.sound_names(), [name]);
}

#[test]
fn tags_are_typed_kept_and_exported_as_text() {
    let mut t = Test::wide();
    t.click_tab(INSTRUMENTS_TAB);
    let name = t.sound_names()[0];
    t.sound_menu(name, "Tags…");
    t.type_and_return("dusty, late night");
    t.search("late night");
    assert_eq!(t.sound_names(), [name]);

    t.key(Key::Escape);
    t.sound_menu(name, "Export favourites and tags…");
    let folder = super::file_tests::Folder::new();
    let place = folder.join("mine.txt");
    t.choose_place(Some(place.clone()));
    let written = std::fs::read_to_string(place).unwrap();
    assert!(written.contains("dusty, late night"), "{written}");
    assert!(written.contains(name), "{written}");
}

#[test]
fn escape_in_the_field_for_tags_changes_nothing() {
    let mut t = Test::wide();
    t.click_tab(INSTRUMENTS_TAB);
    let name = t.sound_names()[0];
    t.sound_menu(name, "Tags…");
    t.command('a', false);
    t.send(Event::Text("zzqx".into()));
    t.key(Key::Escape);
    t.search("zzqx");
    assert!(t.sound_names().is_empty());
}

#[test]
fn a_file_takes_a_star_too_and_is_found_by_it() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let kicks = t.place("Kicks");
    t.click_row(kicks);
    t.wait_for_files();
    let place = t.place("Kick 2.wav");
    let point = t.file_row_point(place, false);
    t.secondary(point);
    t.pick_menu("Star");
    t.search("starred");
    t.wait_for_files();
    assert_eq!(t.rows(), ["Kick 2.wav in Samples / Kicks"]);
}

#[test]
fn the_menus_the_buttons_and_the_field_fit_in_the_narrowest_panel() {
    let size = (crate::instruments::LEAST_WINDOW, crate::SMALLEST_WINDOW.1);
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.resize(size);
    let narrow = crate::instruments::LEAST_WIDTH;
    t.studio.shell().set_instruments_width(narrow);
    t.studio.layout(t.size, &mut t.text);
    t.search("kick");
    t.wait_for_files();
    let inside = |rect: fq_gfx::Rect, what: &str| {
        assert!(rect.w > 0.0 && rect.x >= 0.0, "{what}: {rect:?}");
        assert!(rect.x + rect.w <= size.0, "{what}: {rect:?}");
        assert!(
            rect.y >= 0.0 && rect.y + rect.h <= size.1,
            "{what}: {rect:?}"
        );
    };
    for button in t.studio.instruments.trail() {
        let rect = t.studio.tree.rect(button);
        inside(rect, "back and forward");
        // Beside the button that puts the panel away, and clear of it.
        let close = t.studio.tree.rect(t.studio.instruments.close());
        assert!(rect.x + rect.w <= close.x, "{rect:?} {close:?}");
    }
    let place = t.place("Kick 2.wav");
    let point = t.file_row_point(place, false);
    t.secondary(point);
    inside(t.studio.tree.popup().expect("a menu").1, "a file's menu");
    t.pick_menu("Tags…");
    let field = t.studio.instruments.tags_field();
    inside(t.studio.tree.rect(field), "the field for tags");
    t.key(Key::Escape);
    t.click_tab(INSTRUMENTS_TAB);
    let name = t.sound_names()[0];
    let point = t.studio.instruments.point(&t.studio.tree, name, 0);
    t.secondary(point);
    inside(t.studio.tree.popup().expect("a menu").1, "a sound's menu");
}
