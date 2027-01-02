//! Tuning the song from the key's menu.

use fq_ui::tree::Key;

use crate::actions::{ActionId, KeyChoice};

use super::tests::Test;

fn wide() -> Test {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t
}

fn open(t: &mut Test) {
    let action = ActionId::Key(KeyChoice::Tuning);
    t.studio.run(action, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn typing_a_frequency_tunes_the_song_as_one_step() {
    let mut t = wide();
    open(&mut t);
    t.type_text("442");
    t.key(Key::Enter);
    assert_eq!(t.studio.song().tuning(), 442.0);
    assert!(t.undo());
    assert_eq!(t.studio.song().tuning(), 440.0);
}

#[test]
fn escape_changes_nothing_and_nonsense_says_what_to_type() {
    let mut t = wide();
    open(&mut t);
    t.type_text("442");
    t.key(Key::Escape);
    assert_eq!(t.studio.song().tuning(), 440.0);
    open(&mut t);
    t.type_text("1000");
    t.key(Key::Enter);
    assert_eq!(t.studio.song().tuning(), 440.0);
    let said = t.studio.note_message.clone().unwrap_or_default();
    assert!(said.starts_with("Type A from 415 to 466 Hz"), "{said}");
}

#[test]
fn the_field_fits_the_smallest_window() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    open(&mut t);
    let field = t.studio.tree.rect(t.studio.ids.tuning_field);
    assert!(field.w >= 60.0, "{field:?}");
    assert!(field.x >= 0.0 && field.x + field.w <= 640.0, "{field:?}");
    for other in [
        t.studio.ids.tempo,
        t.studio.ids.click,
        t.studio.ids.click_menu,
    ] {
        let other = t.studio.tree.rect(other);
        let apart = other.x + other.w <= field.x || field.x + field.w <= other.x;
        assert!(apart || other.w == 0.0, "{field:?} {other:?}");
    }
    t.type_text("-20c");
    t.key(Key::Enter);
    assert!(t.studio.song().tuning() < 440.0);
}

#[test]
fn the_menu_of_the_key_shows_the_tuning_and_opens_the_field_by_keyboard() {
    let mut t = wide();
    t.click_on(t.studio.ids.key);
    t.key(Key::End);
    t.key(Key::Enter);
    t.type_text("432");
    t.key(Key::Enter);
    assert_eq!(t.studio.song().tuning(), 432.0);
}
