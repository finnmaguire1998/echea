//! Adds an arpeggiator to a synth, changes it and takes it away, as a person would.

use fq_devices::arpeggiator;

use super::{Mouse, *};
use crate::{effect_row::ON_NOTES, route_map::RouteMap};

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
            let expected = [
                "Order",
                "Speed",
                "Range",
                "Note length",
                "Keep going",
                "Start at step",
                "Each note plays",
                "Fade",
            ];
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
    let first = ["Hear the change", "Duplicate", "Move earlier", "Move later"];
    assert_eq!(faint(&t, 0), first);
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

#[test]
fn a_letter_with_shift_joins_the_arpeggio_that_keeps_going() {
    // "Pitch from keys" with no note chosen changes nothing, so it must not be in the way.
    for pitching in [false, true] {
        shift_joins(pitching);
    }
}

fn shift_joins(pitching: bool) {
    let mut t = Test::with_effects(0);
    t.studio
        .run(ActionId::AddEffect(ON_NOTES.1), false, &mut t.text);
    let keep = ControlId(arpeggiator::KEEP_GOING.0);
    let id = t.effects()[0].0;
    t.studio.apply(Command::SetControl(id, keep, Some(1.0)));
    t.command_shift_k();
    if pitching {
        let action = ActionId::Note(crate::piano_roll::NoteAction::PitchFromKeys);
        t.studio.run(action, false, &mut t.text);
        assert!(t.studio.roll().takes_pitches() && !t.studio.roll().has_chosen());
    }
    // One after another, each joining what goes on.
    t.tap('a');
    t.studio.set_shift(true);
    t.tap('d');
    t.tap('a');
    // Only the E is left, and taking it away too stops the arpeggio.
    assert!(t.listen(24_000) > 0.01);
    t.tap('d');
    t.wait(48_000);
    assert_eq!(t.listen(4_800), 0.0);
}

#[test]
fn a_note_held_in_the_view_starts_no_arpeggio_that_goes_on() {
    let mut t = Test::new();
    t.studio
        .run(ActionId::AddEffect(ON_NOTES.1), false, &mut t.text);
    let keep = ControlId(arpeggiator::KEEP_GOING.0);
    let id = t.effects()[0].0;
    t.studio.apply(Command::SetControl(id, keep, Some(1.0)));
    t.click(60, 0);
    t.wait(48_000);
    assert_eq!(t.listen(4_800), 0.0, "adding a note leaves nothing playing");
    let cell = t.cell(60, 0);
    let point = [cell.x + cell.w / 2.0, cell.y + cell.h / 2.0];
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    assert!(t.listen(24_000) > 0.01, "it is heard while it is held");
    t.send(Event::PointerUp { point });
    t.wait(48_000);
    assert_eq!(t.listen(4_800), 0.0);
}
