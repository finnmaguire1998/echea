//! Adds an arpeggiator to a synth, changes it and takes it away, as a person would.

use fq_devices::arpeggiator;
use fq_engine::device::ParameterId;

use super::{Mouse, *};
use crate::{
    effect_row::ON_NOTES,
    pattern_boxes::{Pattern, PatternBoxes},
    route_map::RouteMap,
};

const LARGE: (f32, f32) = (1_280.0, 800.0);

fn with_sound_tab(size: (f32, f32)) -> Test {
    let mut t = Test::new();
    t.resize(size);
    t.show_sound_tab();
    t
}

impl Test {
    fn kinds(&self) -> Vec<String> {
        let effects = self.effects().into_iter();
        effects.map(|(_, effect)| effect.kind().into()).collect()
    }
}

#[test]
fn it_is_added_before_the_instrument_and_everything_on_it_can_be_used() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for by in BOTH {
            let mut t = with_sound_tab(size);
            let before = t.studio.song().clone();
            t.add_kind(echo::ID, by);
            t.add_kind(ON_NOTES.1, by);
            t.studio.layout(t.size, &mut t.text);
            assert_eq!(t.kinds(), [arpeggiator::ID, echo::ID]);
            assert_eq!(t.shown_place(), Some(0));

            // Its card came into view, before that of the instrument.
            let panel = &t.studio.sound_panel;
            let rect = |id| t.studio.tree.rect(id);
            let (card, instrument) = (rect(panel.card(0)), rect(panel.cards()[0]));
            assert!(card.x + card.w < instrument.x);
            let area = rect(t.studio.ids.sound.id);
            assert!(card.x >= area.x && card.x + card.w <= area.x + area.w);

            let controls = t.studio.sound_panel.controls();
            let controls: Vec<_> = controls.map(|(id, p)| (id, p.name.to_string())).collect();
            let names: Vec<_> = controls.iter().map(|(_, name)| name.as_str()).collect();
            let expected = ["Order", "Speed", "Range", "Note length", "Keep going"];
            assert_eq!(names, expected);
            for (id, name) in controls {
                t.reach(id);
                assert!(t.is_visible(id), "{name} in {size:?}");
                if t.studio.tree.get::<MenuButton>(id).is_some() {
                    t.pick(id, 0, by);
                    t.pick(id, 1, by);
                } else {
                    t.focus(id);
                    t.key(Key::Up);
                    t.key(Key::Down);
                    t.key(Key::Down);
                }
            }
            let sound = t.effects()[0].1.sound().clone();
            let values = [1, 2, 3, 4, 5].map(|id| sound.control(ControlId(id)));
            assert_eq!(values[..2], [Some(1.0), Some(1.0)], "{size:?} {by:?}");
            assert!(values[3].is_some_and(|length| length < 60.0));

            while *t.studio.song() != before {
                t.undo();
            }
            assert!(t.effects().is_empty());
        }
    }
}

#[test]
fn a_track_has_one_and_it_stays_first() {
    let mut t = Test::with_effects(2);
    t.add_kind(ON_NOTES.1, Mouse);
    let kinds = [arpeggiator::ID, echo::ID, echo::ID];
    assert_eq!(t.kinds(), kinds);
    let before = t.studio.song().clone();

    let faint = |t: &Test, place: usize| {
        let menu = t.slot(place)[2];
        let items = t.studio.tree.get::<MenuButton>(menu).unwrap().items();
        let faint = items.iter().filter(|item| item.is_disabled());
        faint
            .map(|item| item.label().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(faint(&t, 0), ["Duplicate", "Move earlier", "Move later"]);
    assert_eq!(faint(&t, 1), ["Move earlier"]);
    assert_eq!(faint(&t, 2), ["Move later"]);

    // The list and the box that finds actions say why there cannot be another.
    let (add, item) = t.studio.sound_panel.adds(ON_NOTES.1);
    let items = t.studio.tree.get::<MenuButton>(add).unwrap().items();
    assert!(items[item].is_disabled());
    let another = ActionId::AddEffect(ON_NOTES.1);
    assert_eq!(t.studio.refusal(another), Some("It is already added."));
    use crate::effect_row::Choice::{Duplicate, Earlier, Later};
    for choice in [Duplicate, Earlier, Later] {
        assert!(t.studio.refusal(ActionId::Effect(choice)).is_some());
        t.studio.run(ActionId::Effect(choice), false, &mut t.text);
    }
    assert_eq!(*t.studio.song(), before);

    // The others change places behind it.
    let ids = t.ids_in_row();
    t.do_to(2, EARLIER, Mouse);
    assert_eq!(t.ids_in_row(), [ids[0], ids[2], ids[1]]);
    t.do_to(1, LATER, Keyboard);
    assert_eq!(t.ids_in_row(), ids);

    // Without it, the instrument is chosen.
    t.do_to(0, REMOVE, Keyboard);
    assert_eq!(t.ids_in_row(), ids[1..]);
    assert_eq!(t.shown_place(), None);
    t.undo();
    assert_eq!(t.kinds(), kinds);
}

#[test]
fn the_first_effect_after_it_gives_the_instrument_back_when_it_goes() {
    let mut t = Test::with_effects(1);
    t.add_kind(ON_NOTES.1, Mouse);
    t.do_to(1, REMOVE, Mouse);
    assert_eq!(t.kinds(), [arpeggiator::ID]);
    assert_eq!(t.shown_place(), None);
}

#[test]
fn it_is_on_the_map_before_the_waves() {
    let mut t = Test::with_effects(1);
    let map = |t: &Test| {
        let id = t.studio.sound_panel.map();
        t.studio.tree.get::<RouteMap>(id).unwrap().notes()
    };
    let name = map(&t);
    assert!(!t.is_visible(name));
    t.add_kind(ON_NOTES.1, Mouse);
    t.studio.layout(t.size, &mut t.text);
    let wave = {
        let id = t.studio.sound_panel.map();
        t.studio.tree.get::<RouteMap>(id).unwrap().shown()[0]
    };
    assert!(t.is_visible(name));
    let [name_at, wave_at] = [name, wave].map(|id| t.studio.tree.rect(id));
    assert!(name_at.x + name_at.w < wave_at.x);
    t.studio.show_device(None);
    for by in BOTH {
        t.press_it(name, by);
        assert_eq!(t.shown_place(), Some(0));
        t.press_it(wave, by);
        assert_eq!(t.shown_place(), None);
    }
}

#[test]
fn only_the_synth_is_offered_one() {
    let mut t = Test::new();
    let add = ActionId::AddEffect(ON_NOTES.1);
    assert_eq!(t.studio.refusal(add), None);
    assert_eq!(t.studio.name_of(add), "Add an arpeggiator");
    for kind in [fq_devices::sampler::ID, fq_devices::drum_kit::ID] {
        t.studio.run(ActionId::AddTrack(kind), false, &mut t.text);
        let only = Some("Only the synth can have an arpeggiator.");
        assert_eq!(t.studio.refusal(add), only);
        t.studio.run(add, false, &mut t.text);
        assert!(t.effects().is_empty());
    }
}

#[test]
fn held_keys_are_played_one_by_one_and_end_when_it_goes() {
    let mut t = Test::with_effects(0);
    t.studio
        .run(ActionId::AddEffect(ON_NOTES.1), false, &mut t.text);
    t.command_shift_k();
    t.play('a');
    t.play('d');
    assert!(t.listen(4_800) > 0.01);
    assert!(t.listen(48_000) > 0.01, "it goes on");
    t.do_to(0, REMOVE, Mouse);
    t.wait(48_000);
    assert_eq!(t.listen(4_800), 0.0, "the keys are still held");
}

const YOUR_OWN: usize = 4;

/// A synth with an arpeggiator that plays a pattern of its own.
fn with_own_pattern(size: (f32, f32), by: By) -> Test {
    let mut t = with_sound_tab(size);
    t.add_kind(ON_NOTES.1, Mouse);
    t.studio.layout(t.size, &mut t.text);
    let order = t.order_list();
    t.pick(order, YOUR_OWN, by);
    t.studio.layout(t.size, &mut t.text);
    t
}

impl Test {
    fn order_list(&self) -> WidgetId {
        let mut controls = self.studio.sound_panel.controls();
        let order = controls.find(|(_, parameter)| parameter.name == "Order");
        order.expect("the arpeggiator has an order").0
    }

    fn own_boxes(&self) -> WidgetId {
        self.studio.sound_panel.pattern_boxes().unwrap()
    }

    fn pattern(&self) -> Pattern {
        let boxes = self.studio.tree.get::<PatternBoxes>(self.own_boxes());
        boxes.unwrap().pattern()
    }

    /// The value that the song has, if it is not the usual one.
    fn own_value(&self, id: ParameterId) -> Option<f32> {
        self.effects()[0].1.sound().control(ControlId(id.0))
    }

    /// The middle of a part of the boxes, in the window.
    fn part_of(&mut self, part: &str, step: usize) -> [f32; 2] {
        let id = self.own_boxes();
        self.reach(id);
        let area = self.studio.tree.rect(id);
        let [x, y] = PatternBoxes::middle(Size::new(area.w, area.h), part, step);
        [area.x + x, area.y + y]
    }
}

#[test]
fn your_own_is_chosen_from_the_list_of_orders_and_the_pattern_is_kept() {
    for by in BOTH {
        let mut t = with_own_pattern(LARGE, by);
        let order = t.order_list();
        let chosen = |t: &Test| t.studio.tree.get::<MenuButton>(order).unwrap().chosen();
        assert_eq!(chosen(&t), Some(YOUR_OWN));
        assert_eq!(t.own_value(arpeggiator::OWN), Some(1.0));
        // An older version plays this, which is upwards.
        assert_eq!(t.own_value(arpeggiator::ORDER), None);
        let pattern = t.pattern();
        assert_eq!(pattern.length, 8);
        let notes: Vec<_> = pattern.steps[..8].iter().map(|step| step.note).collect();
        assert_eq!(notes, [1, 2, 3, 4, 5, 6, 7, 8]);
        let boxes = t.own_boxes();
        t.reach(boxes);
        assert!(t.is_visible(boxes));

        t.focus(boxes);
        t.key(Key::Down);
        t.pick(order, 1, by);
        assert_eq!(chosen(&t), Some(1));
        assert_eq!(t.own_value(arpeggiator::OWN), None);
        assert_eq!(t.own_value(arpeggiator::ORDER), Some(1.0));
        assert_eq!(t.own_value(arpeggiator::note_id(0)), Some(0.0));

        // One step back is your own pattern again.
        assert!(t.undo());
        assert_eq!(chosen(&t), Some(YOUR_OWN));
        assert_eq!(t.own_value(arpeggiator::ORDER), None);
        assert_eq!(t.pattern().steps[0].note, 0);
    }
}

#[test]
fn the_boxes_are_changed_by_the_pointer_and_each_drag_is_one_step() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        let mut t = with_own_pattern(size, Mouse);
        let before = t.studio.song().clone();
        let [x, y] = t.part_of("note", 2);
        t.down([x, y]);
        for up in [9.0, 17.0, 25.0] {
            t.send(Event::PointerMove { point: [x, y - up] });
        }
        t.send(Event::PointerUp {
            point: [x, y - 25.0],
        });
        assert_eq!(t.pattern().steps[2].note, 6, "{size:?}");
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before);

        // All the way down is a rest.
        let from = t.part_of("note", 2);
        t.drag(from, [from[0], from[1] + 100.0]);
        assert_eq!(t.pattern().steps[2].note, 0);

        let from = t.part_of("loudness", 1);
        t.drag(from, [from[0], from[1] - 100.0]);
        assert_eq!(t.pattern().steps[1].loudness, 200.0);
        t.drag(from, [from[0], from[1] + 100.0]);
        assert_eq!(t.pattern().steps[1].loudness, 10.0);

        let join = t.part_of("join", 3);
        t.drag(join, join);
        assert!(t.pattern().steps[3].joined);
        // The box that the note lasts through changes that note, not a hidden one.
        let from = t.part_of("note", 4);
        t.drag(from, [from[0], from[1] + 100.0]);
        assert_eq!(t.pattern().steps[3].note, 0);
        assert_eq!(t.pattern().steps[4].note, 5);
        t.drag(join, join);
        assert!(!t.pattern().steps[3].joined);
        assert_eq!(t.own_value(arpeggiator::join_id(3)), None);

        let end = t.part_of("length", 8);
        let two = t.part_of("length", 2);
        t.drag(end, two);
        assert_eq!(t.pattern().length, 2);
        let end = t.part_of("length", 2);
        t.drag(end, [end[0] + 2_000.0, end[1]]);
        assert_eq!(t.pattern().length, 16);

        // Each box is wide enough to hit.
        let first = t.part_of("note", 0);
        let second = t.part_of("note", 1);
        assert!(second[0] - first[0] >= 20.0 + 6.0);
    }
}

#[test]
fn the_keyboard_does_everything_in_the_boxes() {
    let mut t = with_own_pattern(crate::SMALLEST_WINDOW, Keyboard);
    let boxes = t.own_boxes();
    t.reach(boxes);
    t.focus(boxes);
    t.key(Key::Right);
    t.key(Key::Up);
    assert_eq!(t.pattern().steps[1].note, 3);
    t.key(Key::Down);
    t.key(Key::Down);
    assert_eq!(t.pattern().steps[1].note, 1);
    t.key(Key::Delete);
    assert_eq!(t.pattern().steps[1].note, 0);

    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    t.key_with(Key::Up, shift);
    t.key_with(Key::Up, shift);
    assert_eq!(t.pattern().steps[1].loudness, 120.0);
    t.key_with(Key::Down, shift);
    assert_eq!(t.pattern().steps[1].loudness, 110.0);

    t.key(Key::Enter);
    assert!(t.pattern().steps[1].joined);
    t.key(Key::Enter);
    assert!(!t.pattern().steps[1].joined);

    t.key_with(Key::Left, shift);
    assert_eq!(t.pattern().length, 7);
    (0..20).for_each(|_| t.key_with(Key::Right, shift));
    assert_eq!(t.pattern().length, 16);
    // The last box can be chosen.
    (0..20).for_each(|_| t.key(Key::Right));
    t.key(Key::Up);
    assert_eq!(t.pattern().steps[15].note, 8);
    t.key(Key::Left);
    t.key(Key::Delete);
    assert_eq!(t.pattern().steps[14].note, 0);
}
