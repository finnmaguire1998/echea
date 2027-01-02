//! Hearing one track alone, and clearing every solo or mute.

use fq_ui::tree::Modifiers;

use super::{tests::Test, *};

const OPTION: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: true,
    control: false,
};

impl Test {
    fn option_click(&mut self, id: WidgetId) {
        self.reach(id);
        let point = self.middle(id);
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: OPTION,
        });
        self.send(Event::PointerUp { point });
    }

    fn soloing() -> Self {
        let mut t = Self::with_three();
        t.show_mixer();
        t
    }

    fn solo_places(&self) -> Vec<usize> {
        let ids = self.ids();
        let soloed = ids.iter().enumerate();
        soloed
            .filter(|(_, id)| self.studio.solo.contains(id))
            .map(|(place, _)| place)
            .collect()
    }

    fn muted(&self) -> Vec<bool> {
        self.infos().iter().map(|info| info.muted).collect()
    }

    fn solo_button(&self, place: usize) -> WidgetId {
        self.studio.mixer.strip(place).solo
    }

    fn mute_of(&self, place: usize) -> WidgetId {
        self.studio.mixer.strip(place).mute
    }

    /// Whether the buttons that clear can be pressed, in the Mixer and above the tracks.
    fn lit(&self) -> [bool; 4] {
        let [a, b] = self.studio.mixer.lit();
        let [c, d] = self.studio.tracks.list.lit();
        [a, b, c, d]
    }
}

#[test]
fn option_click_hears_one_track_alone_and_again_brings_back_what_was_on() {
    let mut t = Test::soloing();
    t.click_on(t.solo_button(0));
    t.click_on(t.solo_button(1));
    t.option_click(t.solo_button(2));
    assert_eq!(t.solo_places(), [2]);
    t.option_click(t.solo_button(2));
    assert_eq!(t.solo_places(), [0, 1]);
}

#[test]
fn another_solo_or_mute_forgets_what_was_on() {
    let mut t = Test::soloing();
    t.click_on(t.solo_button(0));
    t.option_click(t.solo_button(2));
    t.click_on(t.mute_of(1));
    t.option_click(t.solo_button(2));
    assert_eq!(t.solo_places(), [2], "the first track is not brought back");
}

#[test]
fn option_click_mute_mutes_every_other_track_and_again_puts_them_back() {
    let mut t = Test::soloing();
    t.click_on(t.mute_of(0));
    t.option_click(t.mute_of(1));
    assert_eq!(t.muted(), [true, false, true]);
    t.option_click(t.mute_of(1));
    assert_eq!(t.muted(), [true, false, false]);
}

#[test]
fn option_click_mute_in_the_list_of_tracks_does_the_same() {
    let mut t = Test::with_three();
    let [_, mute, ..] = t.studio.tracks.list.controls(1);
    t.option_click(mute);
    assert_eq!(t.muted(), [true, false, true]);
}

#[test]
fn the_clear_buttons_light_up_and_clear_everything() {
    let mut t = Test::soloing();
    assert_eq!(t.lit(), [false; 4]);
    t.click_on(t.solo_button(0));
    assert_eq!(t.lit(), [true, false, true, false]);
    t.click_on(t.mute_of(1));
    t.click_on(t.mute_of(2));
    assert_eq!(t.lit(), [true; 4]);
    let [clear_solo, clear_mutes] = t.studio.mixer.clears();
    let place = t.studio.tree.rect(clear_solo);
    t.click_on(clear_solo);
    assert_eq!(t.solo_places(), [0_usize; 0]);
    assert_eq!(t.studio.tree.rect(clear_solo), place, "nothing moves");
    t.click_on(clear_mutes);
    assert_eq!(t.muted(), [false; 3]);
    assert_eq!(t.lit(), [false; 4]);
    t.undo();
    assert_eq!(t.muted(), [false, true, true], "in one step");
}

#[test]
fn the_buttons_above_the_tracks_clear_too() {
    let mut t = Test::with_three();
    let [_, mute, ..] = t.studio.tracks.list.controls(1);
    t.click_on(mute);
    let [_, clear_mutes] = t.studio.tracks.list.clears();
    t.click_on(clear_mutes);
    assert_eq!(t.muted(), [false; 3]);
}

#[test]
fn solo_is_not_an_edit() {
    let mut t = Test::soloing();
    let steps = t.studio.history.can_undo();
    t.option_click(t.solo_button(1));
    assert_eq!(t.studio.history.can_undo(), steps);
    let [clear_solo, _] = t.studio.mixer.clears();
    t.click_on(clear_solo);
    assert_eq!(t.studio.history.can_undo(), steps);
}

#[test]
fn both_clears_are_in_find() {
    let mut t = Test::soloing();
    t.click_on(t.solo_button(0));
    t.click_on(t.mute_of(1));
    assert_eq!(t.studio.name_of(ActionId::ClearSolo), "Clear every solo");
    assert_eq!(t.studio.name_of(ActionId::ClearMutes), "Clear every mute");
    t.studio.run(ActionId::ClearSolo, false, &mut t.text);
    t.studio.run(ActionId::ClearMutes, false, &mut t.text);
    assert_eq!(t.solo_places(), [0_usize; 0]);
    assert_eq!(t.muted(), [false; 3]);
    assert!(t.studio.refusal(ActionId::ClearSolo).is_some());
    assert!(t.studio.refusal(ActionId::ClearMutes).is_some());
}

#[test]
fn the_buttons_fit_in_the_smallest_window() {
    let mut t = Test::soloing();
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    let window = Rect::new(0.0, 0.0, 640.0, 420.0);
    let [a, b] = t.studio.mixer.clears();
    for id in [a, b, t.studio.mixer.all_effects()] {
        let rect = t.studio.tree.rect(id);
        assert!(window.contains([rect.x, rect.y]), "{rect:?}");
        assert!(
            window.contains([rect.x + rect.w, rect.y + rect.h]),
            "{rect:?}"
        );
    }
}
