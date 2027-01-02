//! Uses the cards of the Sound tab as a person would.

use fq_devices::{
    controls::{CUTOFF, FILTER_ATTACK, SWEEP_WAVE, VOLUME_ATTACK, WAVE_1, WAVE_2},
    drum_kit, echo, filter, one_drum, synth,
};
use fq_engine::device::ParameterDescriptor;
use fq_model::{ControlId, DeviceId, Track};
use fq_ui::graph::Graph;

use super::{tests::Test, *};
use crate::{
    chain::Chain,
    effect_row::{EFFECTS, ON_NOTES},
    pictures::Picture,
    synth_panels::Panel,
    track_list::INSTRUMENTS,
    usual_names::{self, also_called},
};

fn with_echoes(count: usize, size: (f32, f32)) -> Test {
    let mut t = Test::new();
    t.resize(size);
    t.show_sound_tab();
    for _ in 0..count {
        let add = ActionId::AddEffect(echo::ID);
        t.studio.run(add, false, &mut t.text);
    }
    t.studio.layout(t.size, &mut t.text);
    t
}

const LARGE: (f32, f32) = (1280.0, 800.0);

impl Test {
    fn order(&self) -> Vec<DeviceId> {
        self.studio.effect_ids()
    }

    pub fn chain_scroll(&self) -> [f32; 2] {
        self.chain().scroll()
    }

    /// The cards. The panel holds the pads of a rack, a synth's map and then these.
    fn chain(&self) -> &Chain {
        let area = self.studio.ids.sound.id;
        let chain = self.studio.tree.children(area)[2];
        self.studio.tree.get::<Chain>(chain).unwrap()
    }

    fn effect_name(&self, place: usize) -> WidgetId {
        self.studio.sound_panel.name(Some(place))
    }

    /// The line that shows where a card would go, if all of its width can be seen.
    fn drop_line(&self) -> Option<Rect> {
        let mut scene = Scene::default();
        self.studio.paint(&mut scene);
        let accent = self.studio.theme().accent();
        let mut items = scene.items();
        items.find_map(|(item, clip)| match item {
            fq_gfx::Primitive::Quad { rect, fill, .. }
                if *fill == accent && rect.w == 2.0 && rect.h > 100.0 =>
            {
                (rect.intersect(clip).w == 2.0).then_some(*rect)
            }
            _ => None,
        })
    }

    /// Lets this many frames pass while a card is held.
    fn rest_with_a_card(&mut self, frames: u64) {
        let start = Instant::now();
        for frame in 1..=frames {
            let now = start + Duration::from_millis(16 * frame);
            self.studio.sound_panel.drift(&mut self.studio.tree, now);
            self.studio.layout(self.size, &mut self.text);
        }
    }

    /// Where a point of a picture is.
    fn point_of(&self, picture: WidgetId, point: usize) -> [f32; 2] {
        let graph = self.studio.tree.get::<Graph>(picture).unwrap();
        graph.on_screen(self.studio.tree.rect(picture), graph.points()[point].at)
    }
}

#[test]
fn no_card_is_dragged_before_the_arpeggiator_and_it_stays() {
    for (from, to) in [(1, 2), (2, 1)] {
        let mut t = with_echoes(2, (3_200.0, 800.0));
        let add = ActionId::AddEffect(ON_NOTES.1);
        t.studio.run(add, false, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
        let order = t.order();
        // The place of the instrument is the first of these.
        let cards = t.studio.sound_panel.cards();
        let drag = |t: &mut Test, place: usize, x: f32| {
            let start = t.middle(t.effect_name(place));
            t.drag(start, [x, start[1]]);
            t.studio.layout(t.size, &mut t.text);
        };
        let past = if to > from { 5.0 } else { -5.0 };
        let [x, _] = t.middle(cards[to + 1]);
        drag(&mut t, from, x + past);
        assert_eq!(t.order(), [order[0], order[2], order[1]], "{from} to {to}");
        // To the far left, where the arpeggiator is.
        let [x, _] = t.middle(cards[1]);
        drag(&mut t, 2, x - 5.0);
        assert_eq!(t.order(), order);
        // The arpeggiator itself stays.
        let [x, _] = t.middle(cards[3]);
        drag(&mut t, 0, x + 5.0);
        assert_eq!(t.order(), order);
    }
}

#[test]
fn a_card_is_dragged_by_its_name() {
    for (from, to) in [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)] {
        let mut t = with_echoes(3, (2_400.0, 800.0));
        let before = t.studio.song().clone();
        let mut order = t.order();
        let cards = t.studio.sound_panel.cards();
        let start = t.middle(t.effect_name(from));
        let [x, _] = t.middle(cards[to + 1]);
        let past = if to > from { 5.0 } else { -5.0 };
        assert_eq!(t.drop_line(), None);
        t.down(start);
        let point = [x + past, start[1]];
        t.send(Event::PointerMove { point });
        assert_eq!(*t.studio.song(), before, "it waits until it is dropped");
        // The line is in the space on the far side of the card that it passed.
        let other = t.studio.tree.rect(cards[to + 1]);
        let line = t.drop_line().expect("a line shows where it goes");
        let expected = if to > from {
            other.x + other.w + 6.0
        } else {
            other.x - 6.0
        };
        assert!((line.x + line.w / 2.0 - expected).abs() < 0.01, "{line:?}");
        t.send(Event::PointerUp { point });
        let moved = order.remove(from);
        order.insert(to, moved);
        assert_eq!(t.order(), order, "{from} to {to}");
        assert_eq!(t.drop_line(), None);
        assert_eq!(t.studio.sound_panel.chosen(), Some(moved));
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before, "it is one step");
    }
}

#[test]
fn a_card_can_be_dragged_past_the_sides_of_the_window() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for to_right in [false, true] {
            let mut t = with_echoes(4, size);
            let from = if to_right { 0 } else { 3 };
            let mut order = t.order();
            let name = t.effect_name(from);
            t.reach(name);
            let start = t.middle(name);
            t.down(start);
            let x = if to_right { size.0 - 10.0 } else { 10.0 };
            let point = [x, start[1]];
            t.send(Event::PointerMove { point });
            // The pointer rests, and the cards go by.
            assert_eq!(t.studio.wake(), Wake::NextFrame);
            t.rest_with_a_card(300);
            assert_ne!(t.studio.wake(), Wake::NextFrame, "it stops at the end");
            assert!(
                t.drop_line().is_some(),
                "{size:?}, to the right: {to_right}"
            );
            t.send(Event::PointerUp { point });
            let moved = order.remove(from);
            order.insert(3 - from, moved);
            assert_eq!(t.order(), order, "{size:?}, to the right: {to_right}");
        }
    }
}

#[test]
fn the_line_comes_into_view_wherever_a_card_is_held() {
    let mut t = with_echoes(3, crate::SMALLEST_WINDOW);
    t.reach(t.effect_name(1));
    let start = t.middle(t.effect_name(1));
    t.down(start);
    let mut seen = 0;
    for x in (0..=640).step_by(20) {
        let point = [x as f32, start[1]];
        t.send(Event::PointerMove { point });
        t.rest_with_a_card(200);
        if t.chain().has_drop() {
            assert!(t.drop_line().is_some(), "at {x}");
            seen += 1;
        }
    }
    assert!(seen > 3);
    // Giving up changes nothing.
    let song = t.studio.song().clone();
    t.send(Event::PointerCancel);
    assert_eq!(*t.studio.song(), song);
    assert_eq!(t.drop_line(), None);
}

#[test]
fn a_card_that_is_let_go_where_it_was_stays() {
    let mut t = with_echoes(3, (2_400.0, 800.0));
    let song = t.studio.song().clone();
    let start = t.middle(t.effect_name(0));
    let far = [start[0] + 900.0, start[1]];
    // Back again, or given up.
    t.down(start);
    t.send(Event::PointerMove { point: far });
    t.send(Event::PointerMove { point: start });
    t.send(Event::PointerUp { point: start });
    assert_eq!(*t.studio.song(), song);
    t.down(start);
    t.send(Event::PointerMove { point: far });
    t.send(Event::PointerCancel);
    t.send(Event::PointerUp { point: far });
    assert_eq!(*t.studio.song(), song);
    // The instrument is always first.
    let name = t.middle(t.studio.sound_panel.name(None));
    t.drag(name, [name[0] + 900.0, name[1]]);
    assert_eq!(*t.studio.song(), song);
    t.down(start);
    let point = [0.0, start[1]];
    t.send(Event::PointerMove { point });
    t.send(Event::PointerUp { point });
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn the_filter_picture_is_not_drawn_while_the_sound_tab_is_hidden() {
    let mut t = Test::new();
    t.resize(LARGE);
    t.show_sound_tab();
    let add = ActionId::AddEffect(fq_devices::filter::ID);
    t.studio.run(add, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let filter = t.studio.sound_panel.picture(Picture::Kept);
    t.reach(filter);
    assert!(t.is_visible(filter));
    t.studio.show_panel(NOTES, true);
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.is_visible(filter));
}

#[test]
fn a_whole_drag_in_a_picture_is_one_step() {
    let mut t = with_echoes(1, LARGE);
    let [filter, note] =
        [Picture::Kept, Picture::Note].map(|picture| t.studio.sound_panel.picture(picture));
    for (picture, point) in [(filter, 0), (note, 0), (note, 1), (note, 2)] {
        t.reach(picture);
        let start = t.studio.song().clone();
        let [x, y] = t.point_of(picture, point);
        t.down([x, y]);
        for step in 1..20 {
            let step = step as f32;
            let point = [x - step, y + step * 2.0];
            t.send(Event::PointerMove { point });
        }
        t.send(Event::PointerUp { point: [x, y] });
        assert_ne!(*t.studio.song(), start, "point {point}");
        assert!(!t.studio.sound_panel.controls().next().is_none());
        assert!(t.undo());
        assert_eq!(*t.studio.song(), start, "point {point}");
    }
}

#[test]
fn a_picture_follows_the_dials_and_they_follow_it() {
    // Wide enough for all of the filter.
    let mut t = with_echoes(0, (1_600.0, 800.0));
    let picture = t.studio.sound_panel.picture(Picture::Kept);
    let [x, y] = t.point_of(picture, 0);
    t.drag([x, y], [x - 60.0, y - 20.0]);
    let cutoff = t.sound().control(ControlId(CUTOFF.0)).unwrap();
    assert!(cutoff < 2_500.0);
    let now = t.point_of(picture, 0);
    assert!((now[0] - x + 60.0).abs() < 1.0 && (now[1] - y + 20.0).abs() < 1.0);
    let before = t.point_of(picture, 0);
    t.turn(t.dial(ControlId(CUTOFF.0)), 30.0);
    assert!(t.point_of(picture, 0)[0] > before[0], "a brighter sound");
    // A double click puts it back.
    let point = t.point_of(picture, 0);
    for clicks in [1, 2] {
        t.send(Event::PointerDown {
            point,
            clicks,
            modifiers: fq_ui::tree::Modifiers::default(),
        });
        t.send(Event::PointerUp { point });
    }
    assert_eq!(t.sound().control(ControlId(CUTOFF.0)), None);
}

#[test]
fn a_drums_picture_changes_only_that_drum() {
    let mut t = Test::new();
    t.resize(LARGE);
    t.add_kit();
    t.show_sound_tab();
    for place in 0..6 {
        let pad = t.studio.sound_panel.pads()[place];
        t.click_on(pad);
        let before = t.studio.song().clone();
        let picture = t.studio.sound_panel.pictures()[0];
        let [x, y] = t.point_of(picture, 1);
        t.drag([x, y], [x + 25.0, y]);
        let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
        let values: Vec<_> = track.instrument().1.controls().collect();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].0, ControlId(10 * (place as u32 + 1) + 2));
        assert!(values[0].1 > 100.0);
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn cards_scroll_sideways_and_come_into_view() {
    let mut t = with_echoes(8, LARGE);
    // The last one was just added.
    let cards = t.studio.sound_panel.cards();
    let panel = t.studio.tree.rect(t.studio.ids.sound.id);
    let shows = |t: &Test, card: usize| {
        let card = t.studio.tree.rect(cards[card]);
        card.x >= panel.x && card.x + card.w <= panel.x + panel.w
    };
    assert!(shows(&t, 8) && !shows(&t, 0));
    let far = t.chain_scroll();
    assert!(far[0] > 0.0 && far[1] == 0.0);
    // Turning something elsewhere leaves it where it is.
    let first = t.studio.effect_ids()[0];
    let switch = Command::SwitchEffect(first, false);
    t.studio.apply(switch);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.chain_scroll(), far);
    // A wheel that only goes up and down still moves along.
    let point = [panel.x + 2.0, panel.y + panel.h - 2.0];
    t.send(Event::Scroll {
        point,
        delta: [0.0, -100.0],
    });
    assert_eq!(t.chain_scroll()[0], far[0] - 100.0);
    // Another track starts at its instrument.
    t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.chain_scroll(), [0.0, 0.0]);
}

#[test]
fn the_keyboard_brings_what_it_reaches_into_view() {
    let mut t = with_echoes(4, crate::SMALLEST_WINDOW);
    let panel = t.studio.tree.rect(t.studio.ids.sound.id);
    for place in [3, 0, 2] {
        let name = t.effect_name(place);
        t.focus(name);
        t.studio.layout(t.size, &mut t.text);
        let area = t.studio.tree.rect(name);
        assert!(area.x >= panel.x && area.x < panel.x + panel.w, "{place}");
    }
}

#[test]
fn a_press_on_a_pad_shows_even_if_it_is_chosen() {
    let mut t = Test::new();
    t.resize(LARGE);
    t.add_kit();
    t.show_sound_tab();
    let pad = t.studio.sound_panel.pads()[0];
    let area = t.studio.tree.rect(pad);
    let color = |t: &Test| {
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        let mut items = scene.items();
        items.find_map(|(item, _)| match item {
            fq_gfx::Primitive::Quad { rect, fill, .. } if *rect == area => Some(*fill),
            _ => None,
        })
    };
    let rest = color(&t);
    assert!(rest.is_some());
    t.down(t.middle(pad));
    assert_ne!(color(&t), rest);
}

/// A track with this instrument, with all of its controls showing.
fn with_instrument(kind: &'static str, size: (f32, f32)) -> Test {
    let mut t = Test::new();
    t.resize(size);
    if kind == fq_devices::drum_kit::ID {
        // The card of an older song's kit; a new drum track has pads.
        t.add_kit();
    } else if kind != Track::SYNTH {
        t.studio.run(ActionId::AddTrack(kind), false, &mut t.text);
    }
    if kind == Track::SYNTH {
        for panel in Panel::ALL {
            t.studio.run(ActionId::AddPanel(panel), false, &mut t.text);
        }
    }
    t.show_sound_tab();
    t
}

impl Test {
    /// The controls that are in view, a synth's in each tab and a kit's after choosing each drum in turn. Calls
    /// `check` for each with whether it is a drum's main one.
    fn for_each_control(
        &mut self,
        mut check: impl FnMut(&mut Test, WidgetId, &ParameterDescriptor, bool),
    ) {
        let panel = &self.studio.sound_panel;
        if panel.is_synth() && panel.chosen().is_none() {
            let mut seen = Vec::new();
            for page in 0..3 {
                self.show_filter_tab(page);
                let shown: Vec<_> = self.controls().into_iter().map(|(id, _)| id).collect();
                let controls = self.studio.sound_panel.controls();
                let controls = controls.filter(|(id, _)| shown.contains(id) && !seen.contains(id));
                let controls: Vec<_> = controls.map(|(id, p)| (id, p.clone())).collect();
                for (id, parameter) in &controls {
                    check(self, *id, parameter, false);
                    seen.push(*id);
                }
            }
            return;
        }
        let controls = self.studio.sound_panel.controls();
        let controls: Vec<_> = controls.map(|(id, p)| (id, p.clone())).collect();
        assert!(!controls.is_empty());
        let pads = match self.studio.sound_panel.chosen() {
            None => self.studio.sound_panel.pads().to_vec(),
            Some(_) => Vec::new(),
        };
        if pads.is_empty() {
            for (id, parameter) in &controls {
                check(self, *id, parameter, false);
            }
            return;
        }
        let mut checked = 0;
        for (drum, pad) in (1..).zip(pads) {
            self.click_on(pad);
            // A kit numbers each drum's controls from ten times its place.
            for (id, parameter) in controls.iter().filter(|(_, p)| p.id.0 / 10 == drum) {
                check(self, *id, parameter, parameter.main);
                checked += 1;
            }
        }
        assert_eq!(checked, controls.len());
    }

    /// Chooses a tab of the synth's filter with the keyboard.
    pub fn show_filter_tab(&mut self, page: usize) {
        let tabs = self.studio.sound_panel.synth().tabs;
        self.reach(tabs);
        self.focus(tabs);
        self.key(Key::Home);
        (0..page).for_each(|_| self.key(Key::Right));
        self.studio.layout(self.size, &mut self.text);
        assert_eq!(self.studio.sound_panel.synth().page, page);
    }

    /// Rests the pointer on something.
    fn rest_on(&mut self, id: WidgetId) {
        self.reach(id);
        self.leave();
        self.move_to(self.middle(id));
        self.rest();
    }
}

/// Every card that the app can show: each instrument, and each effect on a synth track.
fn every_device(size: (f32, f32)) -> Vec<Test> {
    // One at a time: `map` on the arrays would hold every app on the test's small stack at once.
    let instruments = INSTRUMENTS
        .iter()
        .map(|&(_, kind)| with_instrument(kind, size));
    let effects = EFFECTS.iter().map(|&(_, kind)| {
        let mut t = with_instrument(Track::SYNTH, size);
        t.studio.run(ActionId::AddEffect(kind), false, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
        t
    });
    instruments.chain(effects).collect()
}

#[test]
fn every_dial_and_list_says_what_it_does() {
    for mut t in every_device(LARGE) {
        t.for_each_control(|t, id, parameter, drums_level| {
            // A filter's types are icons, which say their names.
            if t.studio.tree.get::<fq_ui::dial::Dial>(id).is_none()
                && t.studio.tree.get::<fq_ui::menu::MenuButton>(id).is_none()
            {
                return;
            }
            // Its part of the card has the drum's name already.
            let name = if drums_level {
                "Level"
            } else {
                &parameter.name
            };
            let about = parameter.help.as_deref().expect("it has a sentence");
            t.rest_on(id);
            let said = t.help().expect("a box shows");
            // A few of the synth's have names of their own, as they are below a title. Some
            // controls have a usual name too, which has a test of its own.
            let others = [
                "Touch", "Amount", "Level", "Wave 1", "Wave 2", "Wave 3", "Wave 4",
            ];
            let others = others.iter().filter(|_| t.studio.sound_panel.is_synth());
            let fits = others.chain([&name]).any(|name| {
                let rest = said.strip_prefix(&format!("{name} {about}"));
                let rest =
                    rest.map(|rest| rest.strip_prefix(" Scroll to turn it.").unwrap_or(rest));
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(" Also called"))
            });
            assert!(fits, "{name}: {said}");
        });
    }
}

#[test]
fn the_box_of_a_control_stays_in_the_window() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for mut t in every_device(size) {
            let mut shown = Vec::new();
            t.for_each_control(|_, id, _, _| shown.push(id));
            let pads = t.studio.sound_panel.pads().to_vec();
            // The first and the last, which are nearest the sides. A kit's are its first
            // drum's and its last drum's.
            let ends = [
                (pads.first(), shown[0]),
                (pads.last(), shown[shown.len() - 1]),
            ];
            for (pad, id) in ends {
                if let Some(pad) = pad {
                    t.click_on(*pad);
                }
                t.rest_on(id);
                let area = t.studio.tree.help_area().expect("a box shows");
                assert!(area.x >= 0.0 && area.y >= 0.0, "{size:?} {area:?}");
                assert!(area.x + area.w <= size.0, "{size:?} {area:?}");
                assert!(area.y + area.h <= size.1, "{size:?} {area:?}");
                assert!(area.intersect(t.studio.tree.rect(id)).is_empty());
            }
        }
    }
}

impl Test {
    /// Rests on something that has a usual name, and checks what the box says and where it is.
    pub(super) fn check_usual_name(&mut self, id: WidgetId, line: &str) {
        self.rest_on(id);
        if self.help().is_none() {
            // Beside a rack's pads, the cards scroll under their own end of the panel.
            let panel = self.studio.tree.rect(self.studio.ids.sound.id);
            let point = [panel.x + panel.w - 2.0, panel.y + 2.0];
            let delta = [self.middle(id)[0] - panel.x - panel.w / 2.0, 0.0];
            self.send(Event::Scroll { point, delta });
            self.studio.layout(self.size, &mut self.text);
            self.leave();
            self.move_to(self.middle(id));
            self.rest();
        }
        let said = self.help();
        let said = said.unwrap_or_else(|| panic!("no box for {line:?} at {:?}", self.size));
        assert!(said.ends_with(line), "{said:?} {line:?}");
        let size = self.size;
        let area = self.studio.tree.help_area().expect("a box shows");
        assert!(area.x >= 0.0 && area.y >= 0.0, "{size:?} {area:?}");
        assert!(area.x + area.w <= size.w, "{size:?} {area:?}");
        assert!(area.y + area.h <= size.h, "{size:?} {area:?}");
        assert!(area.intersect(self.studio.tree.rect(id)).is_empty());
    }
}

#[test]
fn every_usual_name_shows_in_a_box_inside_the_window() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        // Each card, with the ID of the device that it is for.
        let mut cards: Vec<(&str, Test)> = vec![
            (synth::ID, with_instrument(Track::SYNTH, size)),
            (drum_kit::ID, with_instrument(drum_kit::ID, size)),
        ];
        let mut pads = Test::new();
        pads.resize(size);
        let add = ActionId::AddTrack(drum_kit::ID);
        pads.studio.run(add, false, &mut pads.text);
        pads.show_sound_tab();
        cards.push((one_drum::IDS[0].1, pads));
        for (_, kind) in EFFECTS.into_iter().chain([ON_NOTES]) {
            let mut t = with_instrument(Track::SYNTH, size);
            t.studio.run(ActionId::AddEffect(kind), false, &mut t.text);
            t.studio.layout(t.size, &mut t.text);
            cards.push((kind, t));
        }
        let mut checked = std::collections::BTreeSet::new();
        for (kind, mut t) in cards {
            // A card of an effect comes after the synth's, whose controls are in the list too.
            let is_effect = EFFECTS.iter().chain([&ON_NOTES]).any(|(_, k)| *k == kind);
            let card = is_effect.then(|| *t.studio.sound_panel.cards().last().expect("a card"));
            t.for_each_control(|t, id, parameter, _| {
                let elsewhere =
                    card.is_some_and(|card| !t.studio.tree.children(card).contains(&id));
                let Some(line) = also_called(kind, parameter.id).filter(|_| !elsewhere) else {
                    return;
                };
                // A filter's types are icons, each with a box.
                let types = if kind == filter::ID && parameter.name == "Type" {
                    t.studio.tree.children(id).to_vec()
                } else {
                    vec![id]
                };
                for id in types {
                    t.check_usual_name(id, line);
                }
                checked.insert((kind, parameter.id.0));
            });
        }
        // The picture of each wave and of what moves during a note says so too, as their
        // controls have no dials. A low card has no picture of a wave.
        let mut t = with_instrument(Track::SYNTH, size);
        for (page, picture, id) in [
            (0, Picture::Wave(0), WAVE_1),
            (0, Picture::Wave(1), WAVE_2),
            (0, Picture::Note, VOLUME_ATTACK),
            (1, Picture::NoteFilter, FILTER_ATTACK),
            (2, Picture::Sweep, SWEEP_WAVE),
        ] {
            t.show_filter_tab(page);
            let graph = t.studio.sound_panel.picture(picture);
            if size == LARGE || !matches!(picture, Picture::Wave(_)) {
                t.check_usual_name(graph, also_called(synth::ID, id).unwrap());
                checked.insert((synth::ID, id.0));
            }
        }
        // 10 of the synth, 6 of the kit, 1 of a pad, 4 of Echo, 4 of Reverb, 1 of Filter,
        // 1 of Drive, 1 of Utility, 5 of the compressor, 2 of the limiter, 2 of Cloud, 1 of Halo
        // and 2 of the arpeggiator.
        assert_eq!(checked.len(), 40, "{size:?} {checked:?}");

        let mut t = Test::new();
        t.resize(size);
        t.studio.run(ActionId::Expand, false, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
        t.studio.update();
        t.studio.layout(t.size, &mut t.text);
        // The list gives way to the buttons in a narrow window, and then has no box.
        assert_eq!(t.is_visible(t.studio.ids.lane), size == LARGE, "{size:?}");
        if size == LARGE {
            t.check_usual_name(t.studio.ids.lane, usual_names::LANE);
        }
    }
}

#[test]
fn nothing_more_is_drawn_once_a_dials_box_has_faded_in() {
    let mut t = with_instrument(Track::SYNTH, LARGE);
    let dial = t.controls()[0].0;
    t.reach(dial);
    t.studio.set_motion(Motion::Full);
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let draw = |t: &mut Test, now| {
        t.studio.set_time(now);
        t.studio.layout(t.size, &mut t.text);
        t.studio.paint(&mut Scene::default());
    };
    draw(&mut t, start);
    t.move_to(t.middle(dial));
    draw(&mut t, start);
    // Long enough for the pointer to have rested.
    t.studio.tree.update_help(at(4_000));
    draw(&mut t, at(4_000));
    assert!(t.help().is_some());
    assert_eq!(t.studio.wake_at(at(4_000)), Wake::NextFrame, "it fades in");
    draw(&mut t, at(4_500));
    assert_eq!(t.studio.wake_at(at(4_500)), Wake::Never);
}
