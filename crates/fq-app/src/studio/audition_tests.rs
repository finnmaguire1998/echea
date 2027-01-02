//! Trying presets and effects where they sit: what is highlighted in a list is heard,
//! Escape puts the song back and Return keeps it as one step.

use fq_devices::{echo, filter, reverb};
use fq_model::Track;
use fq_ui::{menu::MenuButton, tree::Key};

use super::{tests::Test, *};
use crate::{
    effect_row::{Choice, Request},
    pads::Choice::Swap,
};

impl Test {
    fn open_menu(&mut self, id: WidgetId) {
        self.click_on(id);
        let menu = self.studio.tree.get::<MenuButton>(id);
        assert!(menu.is_some_and(MenuButton::is_open), "the list is open");
    }

    fn press_down(&mut self, times: usize) {
        for _ in 0..times {
            self.key(Key::Down);
        }
    }

    fn with_echo() -> Self {
        let mut t = Self::wide();
        t.studio
            .run(ActionId::AddEffect(echo::ID), false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t
    }

    fn first_effect_kind(&self) -> String {
        let track: &Track = self.current();
        let effect = track.effects().next().expect("an effect");
        effect.1.kind().to_owned()
    }

    fn pad_info(&self, note: u8) -> (fq_model::PadId, fq_model::PadInfo) {
        let pads = self.current().pads();
        let mut found = pads.filter(|(_, pad)| pad.info().note == note);
        let (id, pad) = found.next().expect("a pad");
        (id, pad.info().clone())
    }

    fn preset_list(&self) -> WidgetId {
        self.studio.sound_panel.presets()
    }
}

#[test]
fn highlighted_presets_are_heard_and_escape_leaves_the_song_as_it_was() {
    let mut t = Test::wide();
    t.show_sound_tab();
    let before = t.studio.song().clone();
    let list = t.preset_list();
    t.open_menu(list);
    t.press_down(10);
    assert_ne!(*t.studio.song(), before, "the highlighted one is on");
    t.key(Key::Escape);
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo(), "nothing to undo");
}

#[test]
fn keeping_a_preset_after_trying_ten_is_one_step() {
    let mut t = Test::wide();
    t.show_sound_tab();
    let before = t.studio.song().clone();
    let list = t.preset_list();
    t.open_menu(list);
    t.press_down(10);
    t.key(Key::Enter);
    let kept = t.studio.song().clone();
    assert_ne!(kept, before);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo(), "one step in all");
}

#[test]
fn a_click_outside_the_list_puts_the_song_back() {
    let mut t = Test::wide();
    t.show_sound_tab();
    let before = t.studio.song().clone();
    let list = t.preset_list();
    t.open_menu(list);
    t.press_down(3);
    t.drag([5.0, 5.0], [5.0, 5.0]);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn ready_made_settings_of_an_effect_are_tried_the_same_way() {
    let mut t = Test::with_echo();
    t.show_sound_tab();
    let before = t.studio.song().clone();
    let menu = t.studio.sound_panel.settings(0);
    t.open_menu(menu);
    t.press_down(2);
    assert_ne!(*t.studio.song(), before);
    t.key(Key::Escape);
    assert_eq!(*t.studio.song(), before);
    t.open_menu(menu);
    t.press_down(2);
    t.key(Key::Enter);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn an_effect_is_swapped_where_it_sits() {
    let mut t = Test::with_echo();
    t.studio
        .run(ActionId::AddEffect(filter::ID), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.show_sound_tab();
    let before = t.studio.song().clone();
    // Open the picker, try the others, and give up.
    let open = |t: &mut Test| {
        t.studio
            .change_effects(Request::Do(0, Choice::Swap), None, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t.studio.focus_context(&mut t.text);
        t.studio.layout(t.size, &mut t.text);
    };
    open(&mut t);
    let picker = t.studio.ids.picker;
    assert!(
        t.studio
            .tree
            .get::<MenuButton>(picker)
            .is_some_and(MenuButton::is_open)
    );
    // Down from Echo.
    t.press_down(1);
    assert_ne!(t.first_effect_kind(), echo::ID);
    assert_eq!(t.current().effects().count(), 2, "swapped, not added");
    t.key(Key::Escape);
    assert_eq!(*t.studio.song(), before);
    // Again, and keep one.
    open(&mut t);
    t.press_down(4);
    t.key(Key::Enter);
    assert_eq!(t.first_effect_kind(), reverb::ID);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn an_exact_value_typed_into_a_dial_is_one_step() {
    let mut t = Test::wide();
    t.show_sound_tab();
    let controls: Vec<_> = t
        .studio
        .sound_panel
        .controls()
        .map(|(id, parameter)| (id, parameter.name.to_string()))
        .collect();
    let (cutoff, _) = controls
        .iter()
        .find(|(_, name)| name == "Cutoff")
        .expect("the synth has a cutoff")
        .clone();
    let before = t.studio.song().clone();
    t.reach(cutoff);
    let rect = t.studio.tree.rect(cutoff);
    let value = [rect.x + rect.w / 2.0, rect.y + rect.h - 4.0];
    t.drag(value, value);
    assert!(t.studio.tree.takes_text(), "ready to type");
    t.send(Event::Text("2k".into()));
    t.key(Key::Enter);
    let typed = t.studio.song().clone();
    assert_ne!(typed, before);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo(), "one step");
}

#[test]
fn the_sound_of_a_pad_is_swapped_where_it_sits_and_keeps_its_effects() {
    let mut t = super::pad_tests::rack();
    let snare = 38;
    let before = t.studio.song().clone();
    let (_, info) = t.pad_info(snare);
    let tracks = before.tracks().count();

    t.pad_menu(snare, Swap);
    t.press_down(2);
    assert_ne!(*t.studio.song(), before, "the highlighted one is on");
    t.key(Key::Escape);
    assert_eq!(*t.studio.song(), before);
    assert!(t.undo());
    let left = t.studio.song().tracks().count();
    assert_eq!(left, tracks - 1, "the try left no step of its own");
    t.studio.run(ActionId::Redo, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(*t.studio.song(), before);

    t.pad_menu(snare, Swap);
    t.press_down(2);
    t.key(Key::Enter);
    let (_, new) = t.pad_info(snare);
    assert_ne!(new.name, info.name);
    assert_eq!(new.volume_db, info.volume_db);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_arpeggiator_cannot_be_swapped_away_however_it_is_asked() {
    let mut t = Test::wide();
    let add = ActionId::AddEffect(fq_devices::arpeggiator::ID);
    t.studio.run(add, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let effects = |t: &Test| {
        let kinds = t.current().effects().map(|(_, e)| e.kind().to_owned());
        kinds.collect::<Vec<_>>()
    };
    let before = effects(&t);
    for by_find in [false, true] {
        if by_find {
            let swap = ActionId::Effect(Choice::Swap);
            t.studio.run(swap, false, &mut t.text);
        } else {
            t.studio.open_swap(0);
        }
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        assert!(t.studio.tree.popup().is_none());
        t.press_down(1);
        t.key(Key::Enter);
        assert_eq!(effects(&t), before);
    }
}

#[test]
fn a_pad_s_sound_can_be_swapped_without_the_mouse() {
    let mut t = super::pad_tests::rack();
    t.tap_pad(38);
    let (_, info) = t.pad_info(38);
    let swap = ActionId::Pad(crate::pads::Choice::Swap);
    t.studio.run(swap, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.press_down(2);
    t.key(Key::Enter);
    assert_ne!(t.pad_info(38).1.name, info.name);
}

#[test]
fn the_lists_of_sounds_to_swap_to_fit_in_the_smallest_window() {
    let mut t = super::pad_tests::rack();
    t.resize(crate::SMALLEST_WINDOW);
    t.show_sound_tab();
    t.pad_menu(38, Swap);
    let (_, popup) = t.studio.tree.popup().expect("the list is open");
    let (wide, high) = crate::SMALLEST_WINDOW;
    assert!(popup.x >= 0.0 && popup.x + popup.w <= wide, "{popup:?}");
    assert!(popup.y >= 0.0 && popup.y + popup.h <= high, "{popup:?}");
}
