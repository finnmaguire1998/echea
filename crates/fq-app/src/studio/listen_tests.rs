//! The Listen menu by the main volume: other ways to hear the song, Dim and the solo that
//! turns the others down. None of it is part of the song or of an export.

use std::fs;

use fq_engine::listen::Listening;
use fq_ui::menu::MenuButton;
use fq_ui::tree::Key;

use super::ActionId;
use super::file_tests::Folder;
use super::tests::Test;
use crate::mixer::{DIM_ITEM, SOLO_ITEM};

/// How many items the menu has.
const ITEMS: usize = SOLO_ITEM + 1;

impl Test {
    /// Chooses an item of the Listen menu with the pointer.
    fn listen_to(&mut self, item: usize) {
        let menu = self.studio.mixer.main().listen;
        self.click_on(menu);
        let (_, popup) = self.studio.tree.popup().expect("the menu is open");
        let items = self.studio.tree.get::<MenuButton>(menu).unwrap().items();
        let lines = items[..=item].iter().filter(|item| item.has_line_above());
        let lines = 9.0 * lines.count() as f32;
        let point = [
            popup.x + 20.0,
            popup.y + 4.0 + lines + 26.0 * (item as f32 + 0.5),
        ];
        self.drag(point, point);
    }

    fn face(&self) -> &str {
        let menu = self.studio.mixer.main().listen;
        let menu = self.studio.tree.get::<MenuButton>(menu).unwrap();
        menu.face().unwrap_or("Listen")
    }

    /// The highest level of a moment of the song, as the speakers get it.
    fn loudest(&mut self) -> f32 {
        // A change of how it is heard takes a moment, which is not what is measured here.
        self.device.record(4_800);
        self.studio.update();
        self.key(Key::Space);
        let (left, _) = self.device.record(24_000);
        self.studio.update();
        self.key(Key::Space);
        self.device.record(48_000);
        self.studio.update();
        left.iter().fold(0.0, |most, sample| most.max(sample.abs()))
    }
}

/// The Mixer open, with a note to hear.
fn with_a_note() -> Test {
    let mut t = Test::new();
    t.click(60, 0);
    // The click lets the note be heard, which has to end before anything is measured.
    t.device.record(96_000);
    t.studio.update();
    t.size = super::Size::new(1280.0, 800.0);
    t.show_mixer();
    t
}

#[test]
fn the_app_opens_listening_as_usual() {
    let t = with_a_note();
    assert_eq!(t.studio.hearing, Default::default());
    assert_eq!(t.face(), "Listen");
}

#[test]
fn a_choice_shows_on_the_button_and_below_the_window_and_is_heard() {
    let mut t = with_a_note();
    let usual = t.loudest();
    assert!(usual > 0.01, "{usual}");
    for (item, face) in [
        (1, "Phone"),
        (2, "Laptop"),
        (3, "Speaker"),
        (4, "Mono"),
        (5, "Quiet"),
    ] {
        t.listen_to(item);
        assert_eq!(t.face(), face);
        assert_eq!(t.studio.hearing.listening, Listening::ALL[item]);
        assert!(
            t.status().contains("Exports are not changed"),
            "{}",
            t.status()
        );
    }
    assert!(t.loudest() < usual * 0.2);
    t.listen_to(0);
    assert_eq!(t.face(), "Listen");
    assert!(!t.status().contains("Exports are not changed"));
    assert_eq!(t.loudest(), usual);
    // None of it is a change to the song.
    t.undo();
    assert!(t.studio.song().notes().next().is_none());
}

#[test]
fn dim_turns_everything_down_and_goes_with_any_choice() {
    let mut t = with_a_note();
    let usual = t.loudest();
    t.listen_to(DIM_ITEM);
    assert_eq!(t.face(), "Dim");
    let dimmed = t.loudest();
    assert!(
        (dimmed - usual * 0.1).abs() < usual * 0.01,
        "{dimmed} {usual}"
    );
    t.listen_to(4);
    assert_eq!(t.face(), "Mono, dim");
    t.listen_to(DIM_ITEM);
    assert_eq!(t.face(), "Mono");
}

#[test]
fn a_solo_can_turn_the_other_tracks_down() {
    let mut t = with_a_note();
    let usual = t.loudest();
    // A second track, with no notes, is the only one soloed.
    t.studio.run(
        ActionId::AddTrack(fq_model::Track::SYNTH),
        false,
        &mut t.text,
    );
    t.studio.run(ActionId::Solo, false, &mut t.text);
    assert_eq!(t.loudest(), 0.0);
    t.show_mixer();
    t.listen_to(SOLO_ITEM);
    assert!(t.status().contains("turned down") || t.status().starts_with("Only"));
    let turned_down = t.loudest();
    assert!(
        turned_down > 0.0 && turned_down < usual * 0.2,
        "{turned_down}"
    );
}

#[test]
fn the_keyboard_and_the_finder_choose_too() {
    let mut t = with_a_note();
    let menu = t.studio.mixer.main().listen;
    t.focus(menu);
    t.key(Key::Enter);
    t.key(Key::Home);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(t.studio.hearing.listening, Listening::Phone);
    for item in 0..ITEMS {
        let item = u8::try_from(item).unwrap();
        let entries = t.studio.entries();
        assert!(entries.iter().any(|e| e.action == ActionId::Listen(item)));
    }
    t.studio.run(ActionId::Listen(4), false, &mut t.text);
    assert_eq!(t.studio.hearing.listening, Listening::Mono);
    t.studio
        .run(ActionId::Listen(SOLO_ITEM as u8), false, &mut t.text);
    assert!(t.studio.hearing.solo_quiet);
}

#[test]
fn an_export_is_the_same_whatever_is_listened_to() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    let exported = |t: &mut Test, name: &str| {
        t.export_either_way();
        t.export_to(folder.join(name));
        t.finish();
        fs::read(folder.join(name)).unwrap()
    };
    let usual = exported(&mut t, "Usual.wav");
    // A solo on a second, empty track, so that the other solo has a track to turn down.
    // None of the solo is part of an export.
    t.studio.run(
        ActionId::AddTrack(fq_model::Track::SYNTH),
        false,
        &mut t.text,
    );
    let usual_of_two = exported(&mut t, "Two.wav");
    assert!(usual_of_two == usual);
    t.studio.run(ActionId::Solo, false, &mut t.text);
    for item in 1..ITEMS {
        t.studio
            .run(ActionId::Listen(item as u8), false, &mut t.text);
        assert!(exported(&mut t, &format!("{item}.wav")) == usual, "{item}");
        t.studio.run(ActionId::Listen(0), false, &mut t.text);
    }
}

#[test]
fn the_menu_fits_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    t.show_mixer();
    let menu = t.studio.mixer.main().listen;
    t.reach(menu);
    assert!(t.is_visible(menu));
    let rect = t.studio.tree.rect(menu);
    assert!(rect.x >= 0.0 && rect.x + rect.w <= 640.0, "{rect:?}");
    assert!(rect.y >= 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
}
