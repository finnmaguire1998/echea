//! The effects on the whole song: choosing Main in the Mixer, and its cards on the Sound tab.

use fq_devices::{echo, reverb};
use fq_model::{Chain, Command, Effect, Song};
use fq_ui::tree::Key;

use super::ActionId;
use super::tests::Test;

impl Test {
    /// The Mixer open, in a window large enough to see all of it.
    fn with_main_in_view() -> Self {
        let mut t = Self::new();
        t.size = super::Size::new(1280.0, 800.0);
        t.show_mixer();
        t
    }

    fn press_main(&mut self) {
        let name = self.studio.mixer.main().name;
        self.click_on(name);
    }

    fn main_kinds(&self) -> Vec<&str> {
        let effects = self.studio.song().main_effects();
        effects.map(|(_, effect)| effect.kind()).collect()
    }

    fn add_to_chosen_row(&mut self, kind: &'static str) {
        self.studio
            .run(ActionId::AddEffect(kind), false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn track_kinds(&self) -> usize {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        track.unwrap().effects().count()
    }
}

#[test]
fn pressing_main_shows_its_effects_and_add_puts_them_there() {
    let mut t = Test::with_main_in_view();
    t.press_main();
    assert!(t.studio.sound_panel.shows_main());
    t.add_to_chosen_row(echo::ID);
    t.add_to_chosen_row(reverb::ID);
    assert_eq!(t.main_kinds(), [echo::ID, reverb::ID]);
    assert_eq!(t.track_kinds(), 0);
    // Their cards are the ones that show.
    assert_eq!(t.studio.effect_ids().len(), 2);
    assert!(t.undo());
    assert_eq!(t.main_kinds(), [echo::ID]);
    assert!(t.redo());
    assert_eq!(t.main_kinds(), [echo::ID, reverb::ID]);
}

#[test]
fn its_own_add_menu_adds_to_main_by_mouse_and_by_keyboard() {
    let mut t = Test::with_main_in_view();
    t.press_main();
    let add = t.studio.sound_panel.add_main_button();
    t.click_on(add);
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    // The first item.
    let point = [popup.x + 20.0, popup.y + 17.0];
    t.drag(point, point);
    assert_eq!(t.main_kinds().len(), 1);
    t.studio.layout(t.size, &mut t.text);
    let add = t.studio.sound_panel.add_main_button();
    t.focus(add);
    t.key(Key::Enter);
    t.key(Key::Home);
    t.key(Key::Enter);
    assert_eq!(t.main_kinds().len(), 2);
    assert_eq!(t.track_kinds(), 0);
}

#[test]
fn main_takes_eight_effects_and_no_more() {
    let mut t = Test::with_main_in_view();
    t.press_main();
    (0..10).for_each(|_| t.add_to_chosen_row(fq_devices::utility::ID));
    assert_eq!(t.main_kinds().len(), 8);
    assert_eq!(t.track_kinds(), 0);
}

#[test]
fn a_track_takes_the_sound_tab_back() {
    let mut t = Test::with_main_in_view();
    t.press_main();
    t.add_to_chosen_row(echo::ID);
    // The chosen track again, which was chosen all along.
    t.studio.choose_place(0, &mut t.text);
    assert!(!t.studio.sound_panel.shows_main());
    assert!(t.studio.effect_ids().is_empty());
    t.add_to_chosen_row(reverb::ID);
    assert_eq!((t.main_kinds(), t.track_kinds()), (vec![echo::ID], 1));
}

#[test]
fn showing_the_instrument_leaves_main() {
    let mut t = Test::with_main_in_view();
    t.press_main();
    t.studio.run(ActionId::ShowInstrument, false, &mut t.text);
    assert!(!t.studio.sound_panel.shows_main());
}

#[test]
fn before_turns_all_of_them_off_and_on_again() {
    let mut t = Test::with_main_in_view();
    t.press_main();
    t.add_to_chosen_row(echo::ID);
    // Back from the Sound tab, which Main opened.
    t.show_mixer();
    let compare = t.studio.mixer.main().compare;
    t.click_on(compare);
    assert!(!t.studio.song().main_effects_on());
    t.click_on(compare);
    assert!(t.studio.song().main_effects_on());
    assert!(t.undo());
    assert!(!t.studio.song().main_effects_on());
    // It stays on show while the song has them.
    assert_eq!(t.main_kinds(), [echo::ID]);
}

#[test]
fn there_is_nothing_to_compare_without_effects() {
    let mut t = Test::with_main_in_view();
    let compare = t.studio.mixer.main().compare;
    t.click_on(compare);
    assert!(t.studio.song().main_effects_on());
    assert!(!t.studio.history.can_undo());
}

#[test]
fn a_copied_effect_can_be_pasted_on_main() {
    let mut t = Test::with_main_in_view();
    t.studio.choose_place(0, &mut t.text);
    t.add_to_chosen_row(echo::ID);
    let all = ActionId::Effect(crate::effect_row::Choice::CopyAll);
    t.studio.run(all, false, &mut t.text);
    t.press_main();
    t.studio.run(ActionId::PasteEffect, false, &mut t.text);
    assert_eq!((t.main_kinds(), t.track_kinds()), (vec![echo::ID], 1));
}

#[test]
fn the_keyboard_reaches_main_and_before() {
    let mut t = Test::with_main_in_view();
    let main = t.studio.mixer.main();
    t.focus(main.name);
    t.key(Key::Enter);
    assert!(t.studio.sound_panel.shows_main());
    t.add_to_chosen_row(echo::ID);
    t.show_mixer();
    t.focus(main.compare);
    t.key(Key::Enter);
    assert!(!t.studio.song().main_effects_on());
}

#[test]
fn nothing_of_main_is_cut_off_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize((640.0, 420.0));
    t.show_mixer();
    let main = t.studio.mixer.main();
    for id in [main.name, main.compare] {
        t.reach(id);
        assert!(t.is_visible(id));
        let rect = t.studio.tree.rect(id);
        assert!(rect.x >= 0.0 && rect.x + rect.w <= 640.0, "{rect:?}");
        assert!(rect.y >= 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
    }
    t.press_main();
    for _ in 0..Song::MOST_ECHOES_AND_REVERBS.min(3) {
        let id = t.studio.song().new_device_id();
        let place = t.studio.song().main_effects().count();
        let effect = Box::new(Effect::new(echo::ID));
        t.studio
            .apply(Command::AddEffect(Chain::Main, id, place, effect));
    }
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let menu = t.studio.tree.rect(t.studio.sound_panel.menu(0));
    let title = t.studio.tree.rect(t.studio.sound_panel.name(Some(0)));
    assert!(
        title.x >= 0.0 && menu.x + menu.w <= 640.0,
        "{title:?} {menu:?}"
    );
}
