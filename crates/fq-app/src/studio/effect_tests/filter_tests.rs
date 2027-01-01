//! Shapes the Filter effect in its one large picture.

use fq_devices::filter;
use fq_gfx::{Primitive, Rect, Scene};
use fq_ui::graph::Graph;

use super::*;
use crate::{effect_row::Choice, filter_panel::Parts};

/// The place of "Filter" in "+ Effect".
const FILTER: usize = 1;

fn with_filter(size: (f32, f32), by: By) -> Test {
    let mut t = Test::with_effects(0);
    t.resize(size);
    let [add, _] = t.studio.sound_panel.add();
    t.pick(add, FILTER, by);
    t.studio.history.end_step();
    t
}

const LARGE: (f32, f32) = (1280.0, 800.0);

impl Test {
    fn parts(&self) -> Parts {
        self.studio.sound_panel.filter(0).expect("it is a filter")
    }

    fn set_filter(&mut self, id: fq_engine::device::ParameterId, value: f32) {
        let device = self.effects()[0].0;
        let set = Command::SetControl(device, ControlId(id.0), Some(value));
        self.studio.apply(set);
        self.studio.layout(self.size, &mut self.text);
    }

    fn stored(&self, id: fq_engine::device::ParameterId) -> Option<f32> {
        self.effects()[0].1.sound().control(ControlId(id.0))
    }

    fn says(&self, pointed: Option<usize>) -> [String; 2] {
        let parts = self.parts();
        let pointed = pointed.map(|place| parts.types[place]);
        let sentence = self
            .studio
            .tree
            .get::<crate::filter_panel::Sentence>(parts.sentence);
        sentence.expect("this widget is the sentence").says(pointed)
    }

    fn point_place(&self) -> [f32; 2] {
        let picture = self.parts().picture;
        let graph = self.studio.tree.get::<Graph>(picture).unwrap();
        graph.on_screen(self.studio.tree.rect(picture), graph.points()[0].at)
    }
}

#[test]
fn the_filter_says_what_it_does() {
    let mut t = with_filter(LARGE, Mouse);
    let cases = [
        (20.0, "20 Hz"),
        (999.0, "999 Hz"),
        // As the dial writes them.
        (1_000.0, "1.0 kHz"),
        (20_000.0, "20.0 kHz"),
    ];
    let types = [
        ("Cut highs", "Removes above"),
        ("Cut lows", "Removes below"),
        ("Keep middle", "Keeps around"),
    ];
    for (hertz, written) in cases {
        t.set_filter(filter::CUTOFF, hertz);
        let cutoff = t.parts().dials[0];
        assert_eq!(t.value_of(cutoff), hertz);
        for (chosen, (name, says)) in types.into_iter().enumerate() {
            t.set_filter(filter::TYPE, chosen as f32);
            let expected = [name.to_owned(), format!("{says} {written}")];
            assert_eq!(t.says(None), expected);
            // Pointing at another icon says what it would do.
            for (other, (name, says)) in types.into_iter().enumerate() {
                let expected = [name.to_owned(), format!("{says} {written}")];
                assert_eq!(t.says(Some(other)), expected);
            }
        }
    }
}

/// The words that the sentence draws.
fn sentence_widths(t: &Test) -> Vec<f32> {
    let area = t.studio.tree.rect(t.parts().sentence);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let words = scene.items().filter_map(|(item, _)| match item {
        Primitive::Text { layout, origin, .. } => {
            let place = Rect::new(origin[0] + 1.0, origin[1] + 1.0, 0.1, 0.1);
            (!place.intersect(area).is_empty()).then_some(layout.width())
        }
        _ => None,
    });
    words.collect()
}

#[test]
fn pointing_at_an_icon_changes_the_sentence_until_the_pointer_leaves() {
    let mut t = with_filter(LARGE, Mouse);
    let before = (t.studio.song().clone(), sentence_widths(&t));
    let lows = t.middle(t.parts().types[1]);
    t.send(Event::PointerMove { point: lows });
    assert_ne!(sentence_widths(&t), before.1);
    t.send(Event::PointerMove { point: [1.0, 1.0] });
    assert_eq!(sentence_widths(&t), before.1);
    assert_eq!(*t.studio.song(), before.0, "nothing was chosen");
}

#[test]
fn each_type_is_chosen_by_its_icon() {
    for by in BOTH {
        let mut t = with_filter(LARGE, by);
        for place in [1, 2, 0] {
            let before = t.studio.song().clone();
            t.studio.history.end_step();
            t.press_it(t.parts().types[place], by);
            let stored = (place > 0).then_some(place as f32);
            assert_eq!(t.stored(filter::TYPE), stored, "{by:?}");
            let after = t.studio.song().clone();
            assert!(t.undo());
            assert_eq!(*t.studio.song(), before, "one step");
            assert!(t.redo());
            assert_eq!(*t.studio.song(), after);
        }
    }
}

#[test]
fn the_picture_is_dragged_from_anywhere_and_put_back_by_a_double_click() {
    let mut t = with_filter(LARGE, Mouse);
    let area = t.studio.tree.rect(t.parts().picture);
    let from = [area.x + 10.0, area.y + area.h - 10.0];
    let at = t.point_place();
    let before = t.studio.song().clone();
    // A press that does not move changes nothing.
    t.drag(from, from);
    assert_eq!(*t.studio.song(), before);
    t.drag(from, [from[0] + 40.0, from[1] - 20.0]);
    let now = t.point_place();
    assert!((now[0] - at[0] - 40.0).abs() < 1.0, "{at:?} to {now:?}");
    assert!((now[1] - at[1] + 20.0).abs() < 1.0, "{at:?} to {now:?}");
    let after = t.studio.song().clone();
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before, "one step");
    assert!(t.redo());
    assert_eq!(*t.studio.song(), after);
    t.studio.history.end_step();
    t.send(Event::PointerDown {
        point: from,
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    t.send(Event::PointerUp { point: from });
    assert_eq!(t.stored(filter::CUTOFF), None);
    assert_eq!(t.stored(filter::RESONANCE), None);
}

#[test]
fn the_keyboard_reaches_the_point_and_steps_it_as_its_dials_do() {
    let mut t = with_filter(LARGE, Keyboard);
    let parts = t.parts();
    t.focus(parts.keys[0]);
    for (key, dial) in [(Key::Right, parts.dials[0]), (Key::Up, parts.dials[1])] {
        let before = t.studio.song().clone();
        let value = t.value_of(dial);
        t.key(key);
        let by_point = t.value_of(dial);
        assert!(by_point > value);
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before);
        t.focus(dial);
        t.key(Key::Up);
        assert_eq!(t.value_of(dial), by_point, "one step of the dial");
        assert!(t.undo());
        t.focus(parts.keys[0]);
    }
    // A held key is one step, and changes only one control.
    let before = t.studio.song().clone();
    for repeat in [false, true, true] {
        t.send(Event::KeyDown {
            key: Key::Left,
            modifiers: Modifiers::default(),
            repeat,
        });
    }
    assert_eq!(t.stored(filter::RESONANCE), None);
    assert!(t.stored(filter::CUTOFF).is_some());
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_menu_has_the_settings_and_puts_everything_back() {
    let presets = effect_presets(filter::ID);
    let put_back = presets.len();
    for by in BOTH {
        let mut t = with_filter(LARGE, by);
        let [_, _, menu] = t.slot(0);
        let ticks = |t: &Test| {
            let items = t.studio.tree.get::<MenuButton>(menu).unwrap().items();
            let ticked = |i: usize| items[i] == items[i].clone().ticked(true);
            (0..put_back).filter(|i| ticked(*i)).collect::<Vec<_>>()
        };
        let names = t.studio.tree.get::<MenuButton>(menu).unwrap().items();
        assert_eq!(names.len(), put_back + 1 + Choice::ALL.len());
        assert_eq!(ticks(&t), [0]);
        for (place, preset) in presets.iter().enumerate().skip(1) {
            let before = t.studio.song().clone();
            t.studio.history.end_step();
            t.pick(menu, place, by);
            assert_eq!(ticks(&t), [place], "{}", preset.name);
            for (id, value) in preset.values {
                assert_eq!(t.stored(*id), Some(*value), "{}", preset.name);
            }
            assert!(t.undo());
            assert_eq!(*t.studio.song(), before, "{}", preset.name);
            assert!(t.redo());
        }
        t.studio.history.end_step();
        t.set_filter(filter::RESONANCE, 9.0);
        t.studio.history.end_step();
        let before = t.studio.song().clone();
        t.pick(menu, put_back, by);
        for id in [filter::TYPE, filter::CUTOFF, filter::RESONANCE] {
            assert_eq!(t.stored(id), None);
        }
        assert_eq!(ticks(&t), [0]);
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before, "one step");
        // The rest of the menu still works. The mouse's aim does not count separators.
        t.studio.history.end_step();
        t.pick(menu, put_back + 1, Keyboard);
        assert!(!t.effects()[0].1.is_on());
    }
}

#[test]
fn the_filter_card_shows_all_of_itself() {
    for size in [crate::SMALLEST_WINDOW, LARGE, (1280.0, 1000.0)] {
        let mut t = with_filter(size, Mouse);
        let parts = t.parts();
        let card = t.studio.sound_panel.cards()[1];
        t.reach(parts.dials[1]);
        t.reach(card);
        let whole = t.studio.tree.rect(card);
        let low = whole.w > 400.0;
        assert_eq!(whole.w, if low { 600.0 } else { 340.0 }, "{size:?}");
        assert_eq!(low, size == crate::SMALLEST_WINDOW, "{size:?}");
        let mut ids = vec![parts.sentence, parts.picture];
        ids.extend(parts.types);
        ids.extend(parts.dials);
        ids.extend(t.slot(0));
        for (i, id) in ids.iter().enumerate() {
            assert!(t.is_visible(*id), "{size:?}");
            let area = t.studio.tree.rect(*id);
            assert!(area.y >= whole.y && area.y + area.h <= whole.y + whole.h);
            assert!(area.x >= whole.x && area.x + area.w <= whole.x + whole.w);
            for other in &ids[..i] {
                let both = area.intersect(t.studio.tree.rect(*other));
                assert!(both.w <= 0.01 || both.h <= 0.01, "{size:?}: they overlap");
            }
        }
        for place in 0..effect_presets(filter::ID).len() {
            t.set_filter(filter::TYPE, (place % 3) as f32);
            t.set_filter(filter::CUTOFF, 19_990.0);
            t.words_fit(parts.sentence);
        }
        if low {
            assert_eq!(t.studio.tree.rect(parts.picture).w, 250.0);
        }
    }
}

#[test]
fn tab_reaches_every_point_of_every_picture() {
    let others = OTHERS.map(|(item, _, _, kind)| (item, kind));
    for (item, kind) in [(ECHO, echo::ID)].into_iter().chain(others) {
        let mut t = Test::with_effects(0);
        t.resize((1280.0, 800.0));
        let [add, _] = t.studio.sound_panel.add();
        t.pick(add, item, Mouse);
        let pictures = t.studio.sound_panel.point_keys(0);
        for (graph, keys) in pictures {
            let points = t.studio.tree.get::<Graph>(graph).unwrap().points().len();
            for key in keys.into_iter().take(points) {
                t.focus(key);
                let before = t.studio.song().clone();
                t.studio.history.end_step();
                t.key(Key::Up);
                if *t.studio.song() == before {
                    t.key(Key::Down);
                }
                assert_ne!(*t.studio.song(), before, "{kind}");
                assert!(t.undo());
                assert_eq!(*t.studio.song(), before, "{kind}");
            }
        }
    }
}

#[test]
fn space_plays_after_a_setting_is_chosen_with_the_mouse() {
    let mut t = with_filter(LARGE, Mouse);
    let [_, _, menu] = t.slot(0);
    t.pick(menu, 2, Mouse);
    t.key(Key::Space);
    assert!(t.studio.is_playing());
}

#[test]
fn the_point_looks_held_only_when_it_is() {
    let mut t = with_filter(LARGE, Mouse);
    let [x, y] = t.point_place();
    let width = |t: &Test| {
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        let found = scene.items().find_map(|(item, _)| match item {
            Primitive::Quad { rect, .. }
                if (rect.x + rect.w / 2.0 - x).abs() < 0.5
                    && (rect.y + rect.h / 2.0 - y).abs() < 0.5 =>
            {
                Some(rect.w)
            }
            _ => None,
        });
        found.expect("the point shows")
    };
    // The card was just added with the mouse, and may have the keyboard without a ring.
    assert_eq!(width(&t), 12.0);
    t.send(Event::PointerMove { point: [x, y] });
    assert_eq!(width(&t), 15.0);
}
