//! Send feedback, from the menu to the email app.

use fq_ui::tree::{Key, Modifiers};

use super::{action_tests::SMALLEST, tests::Test, *};
use crate::feedback::{self, FeedbackBox, Kind, MAILBOX, Part};
use fq_platform::menu::Item;

impl Test {
    fn open_feedback(&mut self) {
        self.studio.has_address = true;
        assert!(self.choose_menu(ActionId::SendFeedback));
        assert!(self.has_feedback());
    }

    fn has_feedback(&mut self) -> bool {
        let open = self.studio.shell().is_feedback_open();
        assert_eq!(self.is_visible(self.studio.ids.feedback), open);
        assert_eq!(self.focused() == Some(self.studio.ids.feedback), open);
        open
    }

    fn feedback(&self) -> &FeedbackBox {
        self.studio.tree.get(self.studio.ids.feedback).unwrap()
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.send(Event::Text(c.to_string()));
        }
    }

    /// Clicks the middle of a part of the box.
    fn click_in_box(&mut self, part: Part) {
        let area = self.feedback().area(part);
        let point = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        self.send(Event::PointerUp { point });
    }
}

#[test]
fn the_help_menu_and_find_anything_open_the_box() {
    let mut t = Test::new();
    t.open_feedback();
    t.key(Key::Escape);
    assert!(!t.has_feedback());
    t.show_box();
    t.write("send feedback");
    t.key(Key::Enter);
    assert!(t.has_feedback());
}

#[test]
fn an_empty_message_cannot_be_sent() {
    let mut t = Test::new();
    t.open_feedback();
    t.write("  ");
    t.click_in_box(Part::Open);
    t.click_in_box(Part::Copy);
    assert_eq!(t.studio.take_mail(), None);
    assert!(t.feedback().status().is_empty());
    t.write("It stops.");
    t.click_in_box(Part::Open);
    let address = t.studio.take_mail().expect("an email to open");
    assert!(address.starts_with(&format!("mailto:{MAILBOX}?subject=Echea%3A%20Something")));
    assert_eq!(t.studio.take_mail(), None);
}

#[test]
fn the_box_says_what_happened_to_the_email() {
    let mut t = Test::new();
    t.open_feedback();
    t.write("Hi");
    t.click_in_box(Part::Open);
    t.studio.mail_opened(true);
    assert_eq!(
        t.feedback().status(),
        "Press Send in your email app to finish."
    );
    t.studio.mail_opened(false);
    assert_eq!(
        t.feedback().status(),
        format!("No email app opened. Copy the message and send it to {MAILBOX}.")
    );
}

#[test]
fn copying_takes_the_address_subject_and_what_the_preview_shows() {
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.open_feedback();
    t.click_in_box(Part::Kind(1));
    t.click_in_box(Part::Message);
    t.write("More drums");
    let preview = t.feedback().preview().to_owned();
    let about = concat!(
        "More drums\n\nEchea ",
        env!("CARGO_PKG_VERSION"),
        " (commit "
    );
    assert!(preview.starts_with(about));
    t.click_in_box(Part::Copy);
    let copied = t.studio.clipboard.read().unwrap().unwrap();
    assert_eq!(copied, feedback::copied(Kind::Idea, &preview));
    t.click_in_box(Part::Open);
    let sent = t.studio.take_mail().unwrap();
    assert_eq!(sent, feedback::mailto(Kind::Idea, &preview));
}

#[test]
fn the_draft_comes_back() {
    let mut t = Test::new();
    t.open_feedback();
    t.click_in_box(Part::Kind(2));
    t.click_in_box(Part::Message);
    t.write("Why?");
    t.click_in_box(Part::Cancel);
    assert!(!t.has_feedback());
    t.open_feedback();
    assert!(t.feedback().preview().starts_with("Why?\n\n"));
    assert_eq!(t.feedback().kind(), Kind::Question);
}

#[test]
fn typing_plays_no_notes_and_runs_no_shortcuts() {
    // With the keys showing, letters play unless something takes them.
    let mut t = Test::with_keys();
    let song = t.studio.history.song().clone();
    t.open_feedback();
    for letter in ['a', 's', 'd'] {
        t.play(letter);
        assert!(t.held().is_empty(), "no note is held");
        t.lift(letter);
    }
    assert!(t.feedback().preview().starts_with("asd\n\n"));
    for letter in ['s', 'n', 'o', 'e', 'k', 'r', 'l'] {
        t.shortcut(letter);
    }
    t.key(Key::Space);
    t.key(Key::Up);
    assert!(t.has_feedback());
    assert!(!t.studio.shell().is_finder_open());
    assert!(!t.studio.is_playing());
    assert_eq!(t.studio.history.song(), &song);
    assert_eq!(t.studio.next_request(), None);
    assert!(!t.can(ActionId::New), "the menus wait");
}

#[test]
fn tab_stays_in_the_box_and_enter_presses_what_it_is_on() {
    let mut t = Test::new();
    t.open_feedback();
    t.write("Hi");
    for _ in 0..20 {
        t.key(Key::Tab);
        assert!(t.has_feedback());
    }
    let mut t = Test::new();
    t.open_feedback();
    t.write("Hi");
    // The message, the preview, the notice and then the first button.
    for _ in 0..3 {
        t.key(Key::Tab);
    }
    t.key(Key::Enter);
    assert!(t.studio.take_mail().is_some());
}

#[test]
fn the_privacy_notice_shows_in_the_same_box() {
    let mut t = Test::new();
    t.open_feedback();
    t.click_in_box(Part::Privacy);
    assert!(t.feedback().shows_notice());
    t.click_in_box(Part::Privacy);
    assert!(!t.feedback().shows_notice());
    assert!(t.has_feedback());
}

#[test]
fn everything_fits_the_smallest_window() {
    let mut t = Test::new();
    t.size = Size::new(SMALLEST.0, SMALLEST.1);
    t.studio.layout(t.size, &mut t.text);
    t.open_feedback();
    t.write("Hi");
    let parts = [
        Part::Kind(0),
        Part::Message,
        Part::Preview,
        Part::Privacy,
        Part::Open,
        Part::Copy,
        Part::Cancel,
    ];
    let areas = parts.map(|part| t.feedback().area(part));
    for (i, a) in areas.iter().enumerate() {
        assert!(
            a.y >= 0.0 && a.y + a.h <= SMALLEST.1,
            "{:?} {a:?}",
            parts[i]
        );
        assert!(
            a.x >= 0.0 && a.x + a.w <= SMALLEST.0,
            "{:?} {a:?}",
            parts[i]
        );
        assert!(a.h >= 20.0, "{:?} {a:?}", parts[i]);
    }
}

#[test]
fn the_edit_menu_works_in_the_message() {
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.studio.clipboard.write("Pasted").unwrap();
    t.open_feedback();
    assert!(t.can(ActionId::Undo));
    assert!(!t.can(ActionId::New));
    assert!(!t.can(ActionId::SendFeedback));
    t.choose_menu(ActionId::Note(NoteAction::Paste));
    assert!(t.feedback().preview().starts_with("Pasted\n\n"));
    t.choose_menu(ActionId::Undo);
    assert!(t.feedback().preview().starts_with("\n\n"));
    t.choose_menu(ActionId::Redo);
    t.choose_menu(ActionId::Note(NoteAction::ChooseAll));
    t.choose_menu(ActionId::Note(NoteAction::Cut));
    assert_eq!(
        t.studio.clipboard.read().unwrap().as_deref(),
        Some("Pasted")
    );
    assert!(t.feedback().preview().starts_with("\n\n"));
}

#[test]
fn the_preview_never_stays_scrolled_past_its_end() {
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.studio.clipboard.write(&"line\n".repeat(60)).unwrap();
    t.open_feedback();
    t.shortcut('v');
    let area = t.feedback().area(Part::Preview);
    t.send(Event::Scroll {
        point: [area.x + 10.0, area.y + 10.0],
        delta: [0.0, 10_000.0],
    });
    assert!(t.feedback().scrolled() > 0.0);
    t.shortcut('a');
    t.key(Key::Backspace);
    assert_eq!(t.feedback().scrolled(), 0.0);
}

#[test]
fn a_click_on_a_button_leaves_the_keyboard_in_the_message() {
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.open_feedback();
    t.write("One");
    t.click_in_box(Part::Kind(1));
    t.write(" two");
    t.click_in_box(Part::Copy);
    t.write(" three");
    assert!(t.feedback().preview().starts_with("One two three\n"));
}

#[test]
fn a_long_message_is_counted() {
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.studio.clipboard.write(&"a".repeat(1799)).unwrap();
    t.open_feedback();
    t.shortcut('v');
    assert_eq!(t.feedback().count(), "");
    t.write("a");
    assert_eq!(t.feedback().count(), "1,800 / 2,000");
}

#[test]
fn nothing_offers_feedback_until_there_is_an_address() {
    let mut t = Test::new();
    // The address in the code is still a made-up one.
    assert!(MAILBOX.ends_with("@example.com"));
    let item = |t: &mut Test| {
        let menus = t.studio.menus(false);
        let mut items = menus.iter().flat_map(|menu| &menu.items);
        items.any(|item| matches!(item, Item::Choice { name, .. } if name == "Send feedback…"))
    };
    let listed = |t: &mut Test| {
        let mut entries = t.studio.entries().into_iter();
        entries.any(|entry| entry.action == ActionId::SendFeedback)
    };
    assert!(!item(&mut t) && !listed(&mut t));
    t.studio.run(ActionId::SendFeedback, false, &mut t.text);
    assert!(!t.has_feedback());

    t.studio.has_address = true;
    assert!(item(&mut t) && listed(&mut t));
}
