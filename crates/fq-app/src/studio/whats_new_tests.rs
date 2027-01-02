//! What's new: when the card comes, how it goes, and what its buttons do.

use std::fs;

use fq_platform::menu::Item;
use fq_ui::tree::Modifiers;

use super::{
    action_tests::SMALLEST,
    file_tests::{Folder, create},
    tests::Test,
    *,
};
use crate::whats_new::{EVERY_CHANGE, NEWS};

/// The version that the words are for.
fn next() -> String {
    format!("{}.0", NEWS.version)
}

impl Folder {
    /// The folder of someone who has used an older version, which kept no version.
    fn used_before(&self) {
        let _ = fs::create_dir(self.join("Data"));
        fs::write(self.join("Data/last-song.txt"), "").unwrap();
    }

    /// Starts the app as `main` does, as the version that the words are for.
    fn open_new_version(&self) -> Test {
        let mut t = self.launch();
        t.open_version(&next());
        t
    }

    fn remembered(&self) -> Option<String> {
        fs::read_to_string(self.join("Data/version.txt")).ok()
    }
}

impl Test {
    fn open_version(&mut self, version: &str) {
        self.studio.open_version(version);
        self.studio.layout(self.size, &mut self.text);
    }

    fn has_card(&mut self) -> bool {
        self.studio.layout(self.size, &mut self.text);
        let shown = self.is_visible(self.studio.news.card.close);
        assert_eq!(self.studio.shell().is_news_open(), shown);
        shown
    }

    fn press_in_card(&mut self, id: WidgetId) {
        self.click_on(id);
    }

    fn line_button(&self, line: usize) -> WidgetId {
        self.studio.news.card.lines[line].button
    }
}

fn updated() -> (Folder, Test) {
    let folder = Folder::new();
    folder.used_before();
    let t = folder.open_new_version();
    (folder, t)
}

#[test]
fn a_new_version_shows_the_card_once() {
    let (folder, mut t) = updated();
    assert!(t.has_card());
    assert_eq!(folder.remembered().as_deref(), Some(NEWS.version));
    let heading = t.studio.news.card.heading_text(&t.studio.tree);
    assert_eq!(heading, format!("New in {}", NEWS.version));
    assert!(
        !t.is_visible(t.studio.news.card.all),
        "the link is for Help"
    );
    t.quit();
    drop(t);
    let mut t = folder.open_new_version();
    assert!(!t.has_card());
}

#[test]
fn an_older_remembered_version_counts_as_new_and_skipped_ones_say_only_the_newest() {
    let folder = Folder::new();
    folder.used_before();
    fs::write(folder.join("Data/version.txt"), "0.0").unwrap();
    let mut t = folder.open_new_version();
    assert!(t.has_card());
    for (line, entry) in NEWS.lines.iter().enumerate() {
        assert_eq!(
            t.studio.news.card.line_text(&t.studio.tree, line),
            entry.words
        );
    }
}

#[test]
fn a_release_that_only_fixes_faults_says_nothing_again() {
    let folder = Folder::new();
    folder.used_before();
    fs::write(folder.join("Data/version.txt"), NEWS.version).unwrap();
    let mut t = folder.launch();
    t.open_version(&format!("{}.4", NEWS.version));
    assert!(!t.has_card());
}

#[test]
fn going_back_to_an_older_version_forgets_nothing() {
    let folder = Folder::new();
    folder.used_before();
    fs::write(folder.join("Data/version.txt"), "9.9").unwrap();
    let mut t = folder.open_new_version();
    assert!(!t.has_card());
    assert_eq!(folder.remembered().as_deref(), Some("9.9"));
}

#[test]
fn the_very_first_time_has_the_loop_and_no_card() {
    let folder = Folder::new();
    let mut t = folder.open_new_version();
    assert!(!t.has_card());
    assert_eq!(folder.remembered().as_deref(), Some(NEWS.version));
    t.quit();
    drop(t);
    assert!(!folder.open_new_version().has_card());
}

#[test]
fn the_first_version_has_nothing_to_say() {
    let folder = Folder::new();
    folder.used_before();
    let mut t = folder.launch();
    t.open_version("0.1.0");
    assert!(!t.has_card());
    assert_eq!(folder.remembered().as_deref(), Some("0.1"));
    assert!(!t.is_offered());
}

#[test]
fn a_damaged_file_brings_no_card() {
    for (name, text) in [("version.txt", "soon"), ("settings.json", "{")] {
        let folder = Folder::new();
        folder.used_before();
        fs::write(folder.join("Data").join(name), text).unwrap();
        let mut t = folder.open_new_version();
        assert!(!t.has_card(), "{name}");
    }
}

#[test]
fn nothing_is_kept_or_shown_unless_the_app_says_which_version_it_is() {
    // As in the smoke test.
    let folder = Folder::new();
    folder.used_before();
    let mut t = folder.launch();
    assert!(!t.has_card());
    assert_eq!(folder.remembered(), None);
}

#[test]
fn a_question_comes_first() {
    let folder = Folder::new();
    folder.used_before();
    let mut t = folder.launch();
    t.click(60, 4);
    folder.crash(t);
    let mut t = folder.open_new_version();
    assert!(!t.has_card(), "the question is not covered");
    assert_eq!(folder.remembered(), None, "it has not been seen yet");
    t.press("Restore", "Restore");
    assert!(t.has_card());
    assert_eq!(folder.remembered().as_deref(), Some(NEWS.version));
}

#[test]
fn the_cross_puts_it_away() {
    let (_folder, mut t) = updated();
    t.press_in_card(t.studio.news.card.close);
    assert!(!t.has_card());
    t.nothing_asked();
}

#[test]
fn starting_to_work_puts_it_away() {
    // A click on a note, a key, and a choice from the menu bar.
    let ways: [fn(&mut Test); 3] = [
        |t| t.click(60, 4),
        |t| t.key(Key::Space),
        |t| {
            t.choose_menu(ActionId::Theme(Theme::Black));
        },
    ];
    for way in ways {
        let (_folder, mut t) = updated();
        assert!(t.has_card());
        way(&mut t);
        assert!(!t.has_card());
    }
}

#[test]
fn what_starts_the_work_still_happens() {
    let (_folder, mut t) = updated();
    t.key(Key::Space);
    assert!(t.studio.is_playing(), "Space still plays");
    let (_folder, mut t) = updated();
    let notes = t.notes().len();
    t.click(60, 4);
    assert_eq!(t.notes().len(), notes + 1);
}

#[test]
fn only_looking_leaves_it() {
    let (_folder, mut t) = updated();
    t.move_to([400.0, 300.0]);
    t.send(Event::ModifiersChanged(Modifiers {
        command: true,
        ..Modifiers::default()
    }));
    t.key(Key::Tab);
    // A press on the card itself, beside its words.
    let card = t.studio.tree.rect(t.studio.news.card.id);
    let point = [card.x + 2.0, card.y + card.h - 2.0];
    t.down(point);
    t.send(Event::PointerUp { point });
    assert!(t.has_card());
}

#[test]
fn a_lines_button_puts_it_away_and_shows_the_thing() {
    for (line, entry) in NEWS.lines.iter().enumerate() {
        let (_folder, mut t) = updated();
        // From another tab, so that arriving at the right one shows.
        let other = match entry.shows {
            ActionId::ShowMixer => ActionId::ShowSound,
            _ => ActionId::ShowMixer,
        };
        t.studio.run(other, false, &mut t.text);
        t.press_in_card(t.line_button(line));
        assert!(!t.has_card(), "{line}");
        let tab = match entry.shows {
            ActionId::ShowNotes => NOTES,
            ActionId::ShowSound => SOUND,
            ActionId::ShowMixer => MIXER,
            other => panic!("say how to see that {other:?} happened"),
        };
        assert_eq!(t.studio.shell().shown_panel(), tab, "{line}");
    }
}

#[test]
fn the_keys_reach_its_buttons() {
    let (_folder, mut t) = updated();
    t.focus_by_key(t.line_button(0));
    t.key(Key::Enter);
    assert!(!t.has_card());
    let (_folder, mut t) = updated();
    t.focus_by_key(t.studio.news.card.close);
    t.key(Key::Space);
    assert!(!t.has_card());
    assert!(!t.studio.is_playing());
    let (_folder, mut t) = updated();
    t.focus_by_key(t.line_button(0));
    t.key(Key::Escape);
    assert!(!t.has_card());
}

#[test]
fn tab_gets_to_it_from_the_notes() {
    let (_folder, mut t) = updated();
    for _ in 0..40 {
        t.key(Key::Tab);
        if t.focused() == Some(t.line_button(0)) {
            return;
        }
    }
    panic!("Tab did not reach the card");
}

impl Test {
    /// Whether the Help menu and Find anything have "What's new".
    fn is_offered(&mut self) -> bool {
        let menus = self.studio.menus(false);
        let mut items = menus.iter().flat_map(|menu| &menu.items);
        let in_menu =
            items.any(|item| matches!(item, Item::Choice { name, .. } if name == "What's new"));
        let mut entries = self.studio.entries().into_iter();
        let listed = entries.any(|entry| entry.action == ActionId::WhatsNew);
        assert_eq!(in_menu, listed);
        in_menu
    }
}

#[test]
fn help_brings_it_back_with_the_whole_list() {
    let (_folder, mut t) = updated();
    assert!(t.is_offered());
    t.press_in_card(t.studio.news.card.close);
    assert!(t.choose_menu(ActionId::WhatsNew));
    assert!(t.has_card());
    assert!(t.is_visible(t.studio.news.card.all));
    assert_eq!(t.studio.take_link(), None, "nothing opens by itself");
    t.press_in_card(t.studio.news.card.all);
    assert_eq!(t.studio.take_link(), Some(EVERY_CHANGE));
    assert_eq!(t.studio.take_link(), None);
}

#[test]
fn find_anything_brings_it_back_and_gives_it_the_keys() {
    let folder = Folder::new();
    let mut t = folder.open_new_version();
    assert!(t.choose_in_box(ActionId::WhatsNew), "even the first time");
    assert!(t.has_card());
    assert_eq!(t.focused(), Some(t.line_button(0)));
    t.key(Key::Enter);
    assert!(!t.has_card());
}

#[test]
fn it_fits_the_smallest_window() {
    let (_folder, mut t) = updated();
    t.choose_menu(ActionId::WhatsNew);
    for size in [SMALLEST, (1280.0, 800.0)] {
        t.resize(size);
        assert!(t.has_card());
        let card = t.studio.tree.rect(t.studio.news.card.id);
        assert!(card.x >= 0.0 && card.y >= 0.0, "{card:?}");
        assert!(
            card.x + card.w <= size.0 && card.y + card.h <= size.1,
            "{card:?}"
        );
        for id in t.studio.tree.children(t.studio.news.card.id).to_vec() {
            let inner = t.studio.tree.rect(id);
            assert!(t.is_visible(id) || t.is_words(id), "{inner:?}");
            assert!(inner.x >= card.x && inner.x + inner.w <= card.x + card.w);
            assert!(inner.y >= card.y && inner.y + inner.h <= card.y + card.h);
        }
        assert!(t.studio.news.card.words_fit(&t.studio.tree, &mut t.text));
    }
}

impl Test {
    /// Words do not take the pointer.
    fn is_words(&self, id: WidgetId) -> bool {
        self.studio.news.card.is_words(id)
    }
}

#[test]
fn the_song_is_not_touched() {
    let folder = Folder::new();
    let _ = fs::create_dir(folder.join("Data"));
    create(&folder.join("Tune.echea"), &Song::default()).unwrap();
    let tune = folder.join("Tune.echea");
    fs::write(folder.join("Data/last-song.txt"), tune.to_str().unwrap()).unwrap();
    let mut t = folder.open_new_version();
    assert!(t.has_card());
    assert_eq!(t.title(), ("Tune".into(), true));
    t.press_in_card(t.studio.news.card.close);
    assert_eq!(t.title(), ("Tune".into(), true));
    assert!(!t.undo());
}

#[test]
fn dropping_a_file_is_starting_to_work() {
    let (_folder, mut t) = updated();
    assert!(t.has_card());
    t.studio.drop_files(vec!["Not there.wav".into()], None);
    assert!(!t.has_card());
}
