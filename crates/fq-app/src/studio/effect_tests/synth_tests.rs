//! Uses the core card and the panels of the synth as a person would.

use fq_devices::{
    controls,
    controls::{
        CUTOFF, FILTER_WAVES, MOVEMENT_WAVES, SHAPE_AMOUNT, SPREAD, SWEEP_WAVE, WAVE_1, WAVE_2_ON,
        WAVE_3, WOBBLE,
    },
    presets::PRESETS,
};
use fq_model::PadId;
use fq_ui::graph::Graph;

use super::{Mouse, *};
use crate::{
    effect_row::ON_NOTES,
    pictures::Picture,
    route_map::RouteMap,
    synth_panels::{self, Panel, State, Waves},
    wave_button::WaveButton,
};

/// The place of each panel in "+ Add panel", and of an effect.
const FIRST_PANEL: usize = 3;
const SWITCH: usize = 0;
const REMOVE: usize = 1;

/// The Sound tab with a ready-made sound.
fn with_sound(name: &str, size: (f32, f32)) -> Test {
    let mut t = Test::new();
    t.resize(size);
    t.show_sound_tab();
    let preset = PRESETS.iter().find(|preset| preset.name == name).unwrap();
    t.studio
        .run(ActionId::Preset(preset.id), false, &mut t.text);
    t.studio.history.end_step();
    t.studio.layout(t.size, &mut t.text);
    t
}

const LARGE: (f32, f32) = (1280.0, 800.0);

impl Test {
    fn panels(&self) -> Vec<Panel> {
        let has = |panel: &Panel| self.studio.sound_panel.has_panel(*panel);
        Panel::ALL.into_iter().filter(has).collect()
    }

    /// "+ Add panel", wherever it is now.
    fn add_button(&self) -> WidgetId {
        let panel = self.studio.tree.rect(self.studio.ids.sound.id);
        let is_low = panel.h < crate::route_map::LEAST_ROOM;
        self.studio.sound_panel.add_panel()[usize::from(is_low)]
    }

    /// What shows on the map that can be pressed, apart from "+ Add panel".
    fn names_on_the_map(&self) -> Vec<WidgetId> {
        let map = self.studio.sound_panel.map();
        self.studio.tree.get::<RouteMap>(map).unwrap().shown()
    }

    fn waves(&self) -> Waves {
        synth_panels::waves_there(self.sound())
    }

    fn states(&self) -> [State; 4] {
        [0, 1, 2, 3].map(|wave| synth_panels::wave_state(wave, self.sound()))
    }

    /// The menu of a wave that was added.
    fn wave_menu(&self, wave: usize) -> WidgetId {
        self.studio.sound_panel.synth().core.waves[wave]
            .menu
            .unwrap()
    }

    /// Does something that has to be one step, and undoes and redoes it.
    fn one_step(&mut self, act: impl FnOnce(&mut Self)) {
        let before = self.studio.song().clone();
        act(self);
        let after = self.studio.song().clone();
        assert_ne!(after, before);
        assert!(self.undo());
        assert_eq!(*self.studio.song(), before);
        assert!(self.redo());
        assert_eq!(*self.studio.song(), after);
    }
}

#[test]
fn every_panel_can_be_added_changed_turned_off_and_removed() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for by in BOTH {
            for panel in Panel::ALL {
                let mut t = with_sound("Plain waves", size);
                assert_eq!(t.panels(), []);
                let plain = t.sound().clone();
                let add = t.add_button();
                let item = FIRST_PANEL + panel as usize;
                t.one_step(|t| {
                    t.pick(add, item, by);
                    // It came into view.
                    let card = t.studio.sound_panel.synth().panel(panel).card;
                    let shown = t.studio.tree.rect(t.studio.ids.sound.id);
                    let area = t.studio.tree.rect(card);
                    let is_in = area.x >= shown.x && area.x + area.w <= shown.x + shown.w;
                    assert!(is_in, "{panel:?} {by:?} {area:?} {shown:?}");
                });
                assert_eq!(t.panels(), [panel]);
                let card = t.studio.sound_panel.synth().panel(panel);
                let (card, name, switch, menu) = (card.card, card.name, card.switch, card.menu);
                let dial = t.studio.tree.children(card).iter().copied();
                let dial = dial
                    .filter(|id| t.studio.tree.get::<Dial>(*id).is_some())
                    .find(|id| t.studio.tree.rect(*id).w > 0.0)
                    .unwrap();
                t.one_step(|t| match by {
                    Mouse => t.turn(dial, 25.0),
                    Keyboard => {
                        t.focus(dial);
                        t.key(Key::Up);
                    }
                });
                let on = |t: &Test| t.studio.tree.get::<crate::card::Name>(name).unwrap().on;
                assert!(on(&t));
                let used = t.sound().clone();
                t.one_step(|t| t.press_it(switch, by));
                assert!(!on(&t));
                assert_eq!(t.panels(), [panel], "it stays");
                t.one_step(|t| t.pick(menu, SWITCH, by));
                assert!(on(&t));
                assert_eq!(*t.sound(), used, "it kept its settings");
                t.one_step(|t| t.pick(menu, REMOVE, by));
                assert_eq!(t.panels(), []);
                assert_eq!(*t.sound(), plain);
                assert!(t.focused().is_some(), "the keyboard goes somewhere");
            }
        }
    }
}

#[test]
fn a_panel_that_is_there_cannot_be_added_again() {
    let mut t = with_sound("Clear Morning", LARGE);
    assert_eq!(t.panels(), [Panel::Filter]);
    let before = t.studio.song().clone();
    let add = t.add_button();
    let filter = FIRST_PANEL + Panel::Filter as usize;
    let items = t.studio.tree.get::<MenuButton>(add).unwrap().items();
    assert_eq!(items[filter], items[filter].clone().disabled());
    t.pick(add, filter, Mouse);
    assert_eq!(*t.studio.song(), before);
    t.key(Key::Escape);
    // From the box that finds actions, it only comes into view.
    let add = ActionId::AddPanel(Panel::Filter);
    t.studio.run(add, false, &mut t.text);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn panels_keep_their_order_and_come_before_the_effects() {
    let mut t = with_sound("Plain waves", (3_000.0, 800.0));
    t.add_echo(Mouse);
    for panel in [Panel::Slide, Panel::Filter, Panel::Spread, Panel::Movement] {
        t.studio.run(ActionId::AddPanel(panel), false, &mut t.text);
    }
    t.studio.layout(t.size, &mut t.text);
    let synth = t.studio.sound_panel.synth();
    let cards = synth.panels.iter().map(|panel| panel.card);
    let cards = cards.chain([t.slot(0)[0]]);
    let places: Vec<_> = cards.map(|id| t.studio.tree.rect(id).x).collect();
    assert!(places.is_sorted(), "{places:?}");
    // A ready-made sound brings the panels that it uses, and the effect stays.
    let plain = PRESETS.iter().find(|preset| preset.name == "Plain waves");
    let plain = ActionId::Preset(plain.unwrap().id);
    t.one_step(|t| {
        t.studio.run(plain, false, &mut t.text);
    });
    assert_eq!((t.panels(), t.effects().len()), (vec![], 1));
}

#[test]
fn a_name_on_the_map_brings_its_card_into_view() {
    for by in BOTH {
        let mut t = with_sound("Clear Morning", LARGE);
        for panel in Panel::ALL {
            t.studio.run(ActionId::AddPanel(panel), false, &mut t.text);
        }
        t.add_echo(Mouse);
        let before = t.studio.song().clone();
        // The two waves, the four panels and the echo.
        let names = t.names_on_the_map()[..7].to_vec();
        let synth = t.studio.sound_panel.synth();
        let core = synth.core.title;
        let mut cards = vec![core; 2];
        cards.extend(synth.panels.iter().map(|panel| panel.name));
        cards.push(t.slot(0)[0]);
        for place in [0, 6, 2, 5, 1, 4, 3] {
            t.press_it(names[place], by);
            t.studio.layout(t.size, &mut t.text);
            let (area, scroll) = (t.studio.tree.rect(cards[place]), t.chain_scroll());
            assert!(t.is_visible(cards[place]), "{place} {area:?} {scroll:?}");
        }
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn the_shapes_and_the_dot_change_a_wave() {
    for by in BOTH {
        let mut t = with_sound("Clear Morning", LARGE);
        let waves = t.studio.sound_panel.synth().core.waves.clone();
        let value =
            |t: &Test, id: fq_engine::device::ParameterId| t.sound().control(ControlId(id.0));
        t.one_step(|t| t.press_it(waves[0].types[0], by));
        assert_eq!(value(&t, WAVE_1), Some(0.0));
        t.one_step(|t| t.press_it(waves[1].switch.unwrap(), by));
        assert_eq!(value(&t, WAVE_2_ON), Some(0.0));
        t.one_step(|t| t.press_it(waves[1].switch.unwrap(), by));
        assert_eq!(value(&t, WAVE_2_ON), None);
    }
}

#[test]
fn space_plays_after_a_click_on_a_shape_or_the_dot() {
    let mut t = with_sound("Clear Morning", LARGE);
    let waves = t.studio.sound_panel.synth().core.waves.clone();
    for id in [waves[0].types[0], waves[1].switch.unwrap()] {
        t.press_it(id, Mouse);
        let song = t.studio.song().clone();
        t.key(Key::Space);
        assert!(t.studio.is_playing());
        assert_eq!(*t.studio.song(), song);
        t.key(Key::Space);
    }
}

#[test]
fn another_track_starts_at_its_list_of_sounds() {
    let mut t = with_sound("Clear Morning", LARGE);
    let list = t.studio.sound_panel.presets();
    t.studio
        .run(ActionId::AddPanel(Panel::Slide), false, &mut t.text);
    assert_ne!(t.studio.sound_panel.panel().focus, list);
    t.add_with(0);
    assert_eq!(t.studio.sound_panel.panel().focus, list);
}

/// A chosen rack with a synth on its only pad.
fn on_a_pad() -> (Test, PadId) {
    let mut t = with_sound("Clear Morning", (2_000.0, 800.0));
    let song = t.studio.song();
    let (rack, pad) = (song.new_track_id(), song.new_pad_id());
    let track = Track::new(song.new_track_info(), song.new_device_id()).with_kind(Track::RACK);
    t.studio.apply(Command::AddTrack(rack, 1, Box::new(track)));
    let info = PadInfo {
        note: 36,
        name: "Pad".into(),
        color: 1,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: Default::default(),
    };
    let new = Box::new(Pad::new(info, t.studio.song().new_device_id()));
    t.studio.apply(Command::AddPad(rack, pad, new));
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    (t, pad)
}

#[test]
fn a_synth_on_a_pad_has_its_own_panels() {
    let (mut t, pad) = on_a_pad();
    assert_eq!(t.studio.sound_panel.pad(), Some(pad));
    assert_eq!(t.panels(), [Panel::Filter]);
    let map = t.studio.tree.rect(t.studio.sound_panel.map());
    let board = t.studio.tree.rect(t.studio.sound_panel.board.all);
    let pads = t.studio.tree.rect(t.pad(36));
    assert!(map.w > 0.0 && map.x >= board.x + board.w && map.x >= pads.x + pads.w);
    let rack = t.studio.tracks.chosen;
    let sounds = |t: &Test| {
        let track = t.studio.song().track(rack).unwrap();
        let on_pad = track.pads().next().unwrap().1.instrument().1.clone();
        (track.instrument().1.clone(), on_pad)
    };
    let before = sounds(&t);
    let switch = t.studio.sound_panel.synth().panel(Panel::Filter).switch;
    t.one_step(|t| t.click_on(switch));
    let after = sounds(&t);
    assert_eq!(after.0, before.0, "the track's own sound is not heard");
    assert_ne!(after.1, before.1);
}

#[test]
fn a_rack_without_pads_shows_no_panel() {
    let (mut t, pad) = on_a_pad();
    t.studio.apply(Command::RemovePad(pad));
    t.studio.choose_place(0, &mut t.text);
    t.studio.refresh();
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.sound_panel.is_rack());
    assert_eq!(t.panels(), []);
}

#[test]
fn the_filters_tabs_work_with_the_mouse_and_the_keyboard() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for by in BOTH {
            let mut t = with_sound("Clear Morning", size);
            t.studio
                .run(ActionId::AddPanel(Panel::Filter), false, &mut t.text);
            t.studio.layout(t.size, &mut t.text);
            for (page, picture, control) in [
                (1, Picture::NoteFilter, SHAPE_AMOUNT),
                (2, Picture::Sweep, WOBBLE),
                (0, Picture::Kept, CUTOFF),
            ] {
                let before = t.studio.song().clone();
                let tabs = t.studio.sound_panel.synth().tabs;
                t.reach(tabs);
                match by {
                    Keyboard => t.show_filter_tab(page),
                    Mouse => {
                        let area = t.studio.tree.rect(tabs);
                        for step in 0..40 {
                            if t.studio.sound_panel.synth().page != page {
                                let x = area.x + area.w * (step as f32 + 0.5) / 40.0;
                                let point = [x, area.y + area.h / 2.0];
                                t.drag(point, point);
                            }
                        }
                    }
                }
                assert_eq!(t.studio.sound_panel.synth().page, page);
                assert_eq!(*t.studio.song(), before, "a tab is not in the song");

                let graph = t.studio.sound_panel.picture(picture);
                let types = t.studio.sound_panel.synth().pages[page].types.clone();
                let value = |t: &Test| t.sound().control(ControlId(control.0));
                if let Some(second) = types.get(1) {
                    t.one_step(|t| t.press_it(*second, by));
                }
                let was = value(&t);
                t.one_step(|t| match by {
                    Mouse => {
                        t.reach(graph);
                        let picture = t.studio.tree.get::<Graph>(graph).unwrap();
                        let point = picture.points()[0].at;
                        let [x, y] = picture.on_screen(t.studio.tree.rect(graph), point);
                        let way = if point[0] > 0.5 { -30.0 } else { 30.0 };
                        t.drag([x, y], [x + way, y + 12.0]);
                    }
                    Keyboard => {
                        let key = t.studio.sound_panel.synth().pages[page].keys[0];
                        t.focus(key);
                        t.key(if page == 0 { Key::Left } else { Key::Down });
                    }
                });
                assert_ne!(value(&t), was, "{picture:?}");
            }
            // Choosing a sweep turned it on.
            assert!(t.sound().control(ControlId(SWEEP_WAVE.0)).is_some());
        }
    }
}

#[test]
fn a_panel_stays_when_its_last_control_goes_back() {
    let mut t = with_sound("Plain waves", LARGE);
    t.studio
        .run(ActionId::AddPanel(Panel::Spread), false, &mut t.text);
    t.studio.history.end_step();
    t.studio.layout(t.size, &mut t.text);
    let dial = t.dial(ControlId(SPREAD.0));
    t.focus(dial);
    t.one_step(|t| t.key(Key::Home));
    assert_eq!(t.sound().control(ControlId(SPREAD.0)), None);
    assert_eq!(t.panels(), [Panel::Spread]);
}

/// The three buttons of a panel, for a sound with two waves.
fn wave_buttons(t: &Test, panel: Panel) -> [WidgetId; 3] {
    let synth = t.studio.sound_panel.synth();
    synth.panel(panel).waves.unwrap().two
}

#[test]
fn a_panel_can_be_for_one_wave() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for by in BOTH {
            for (panel, control) in [
                (Panel::Movement, MOVEMENT_WAVES),
                (Panel::Filter, FILTER_WAVES),
            ] {
                let mut t = with_sound("Plain waves", size);
                t.studio.run(ActionId::AddPanel(panel), false, &mut t.text);
                t.studio.history.end_step();
                t.studio.layout(t.size, &mut t.text);
                let value = |t: &Test| t.sound().control(ControlId(control.0));
                let chosen = |t: &Test| {
                    let button = |id| t.studio.tree.get::<WaveButton>(id).unwrap();
                    wave_buttons(t, panel).map(|id| button(id).chosen)
                };
                assert_eq!(chosen(&t), [true, false, false]);
                let buttons = wave_buttons(&t, panel);
                for (place, expected) in [(1, Some(1.0)), (2, Some(2.0)), (0, None)] {
                    t.one_step(|t| t.press_it(buttons[place], by));
                    assert_eq!(value(&t), expected);
                    assert_eq!(chosen(&t), [0, 1, 2].map(|i| i == place));
                }
                // Everything in the top line fits beside each other.
                let card = t.studio.sound_panel.synth().panel(panel);
                let (card, menu, name) = (card.card, card.menu, card.name);
                let line = [name].into_iter().chain(buttons).chain([menu]);
                let places: Vec<_> = line.map(|id| t.studio.tree.rect(id)).collect();
                let whole = t.studio.tree.rect(card);
                assert!(whole.w <= size.0, "{panel:?} {whole:?}");
                assert!(places[1].x >= whole.x + 40.0);
                for pair in places[1..].windows(2) {
                    assert!(pair[0].x + pair[0].w <= pair[1].x + 0.01, "{places:?}");
                }
            }
        }
    }
}

#[test]
fn the_choice_of_waves_waits_while_wave_2_is_off() {
    for by in BOTH {
        let mut t = with_sound("Clear Morning", LARGE);
        let buttons = wave_buttons(&t, Panel::Filter);
        t.press_it(buttons[2], by);
        let chosen = t.sound().clone();
        t.studio.layout(t.size, &mut t.text);
        let switch = t.studio.sound_panel.synth().core.waves[1].switch.unwrap();
        let shows = |t: &Test| buttons.map(|id| t.is_visible(id));
        assert_eq!(shows(&t), [true; 3]);
        t.press_it(switch, by);
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(shows(&t), [false; 3]);
        t.press_it(switch, by);
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(shows(&t), [true; 3]);
        assert_eq!(*t.sound(), chosen);
    }
}

#[test]
fn a_panel_for_one_wave_is_on_its_line() {
    let mut t = with_sound("Plain waves", LARGE);
    for panel in [Panel::Movement, Panel::Filter, Panel::Spread] {
        t.studio.run(ActionId::AddPanel(panel), false, &mut t.text);
    }
    t.studio.layout(t.size, &mut t.text);
    // The top and the bottom of both waves, Movement, the Filter and Spread.
    let places = |t: &Test| {
        let names = t.names_on_the_map();
        [0, 1, 2, 3, 4].map(|i| {
            let area = t.studio.tree.rect(names[i]);
            (area.y, area.y + area.h)
        })
    };
    let [first, second, movement, filter, spread] = places(&t);
    assert!(first.1 <= second.0 && movement == filter && filter == spread);
    let filter_buttons = wave_buttons(&t, Panel::Filter);
    for (button, line) in [(1, first), (2, second)] {
        t.press_it(filter_buttons[button], Mouse);
        t.studio.layout(t.size, &mut t.text);
        let [_, _, before, filter, after] = places(&t);
        assert_eq!(filter, line);
        assert_eq!(before, (first.0, second.1), "across both lines");
        assert_eq!(after, spread, "the waves have met");
    }
    let switch = t.studio.sound_panel.synth().core.waves[1].switch.unwrap();
    t.press_it(switch, Mouse);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(places(&t)[2..], [movement, filter, spread]);
}

#[test]
fn a_wave_can_be_added_changed_turned_off_and_removed() {
    for size in [crate::SMALLEST_WINDOW, LARGE, (760.0, 800.0)] {
        for by in BOTH {
            let mut t = with_sound("Plain waves", size);
            let plain = t.sound().clone();
            let add = t.studio.sound_panel.add_wave().unwrap();
            for wave in [2, 3] {
                t.one_step(|t| {
                    t.press_it(add, by);
                    t.studio.layout(t.size, &mut t.text);
                    // It came into view.
                    let [tuning, ..] = t.studio.sound_panel.synth().core.waves[wave].dials;
                    assert!(t.is_visible(tuning), "{wave} {by:?} in {size:?}");
                });
                assert_eq!(t.states()[wave], State::On);
            }
            assert_eq!(t.waves(), [true; 4]);
            let all = t.studio.song().clone();
            t.press_it(add, by);
            assert_eq!(*t.studio.song(), all, "there is no fifth");

            let wave = t.studio.sound_panel.synth().core.waves[2].clone();
            t.one_step(|t| match by {
                Mouse => t.turn(wave.dials[2], -25.0),
                Keyboard => {
                    t.focus(wave.dials[2]);
                    t.key(Key::Down);
                }
            });
            t.one_step(|t| t.pick(wave.list, 3, by));
            assert_eq!(t.sound().control(ControlId(WAVE_3.0)), Some(3.0));
            let used = t.sound().clone();
            t.one_step(|t| t.press_it(wave.switch.unwrap(), by));
            assert_eq!(t.states()[2], State::Off);
            t.one_step(|t| t.pick(t.wave_menu(2), SWITCH, by));
            assert_eq!(*t.sound(), used, "it kept its settings");

            t.one_step(|t| t.pick(t.wave_menu(2), REMOVE, by));
            assert_eq!(t.waves(), [true, true, false, true]);
            match by {
                Mouse => assert!(t.focused().is_some()),
                Keyboard => assert_eq!(t.focused(), Some(add)),
            }
            t.one_step(|t| t.pick(t.wave_menu(3), REMOVE, by));
            assert_eq!(*t.sound(), plain);
        }
    }
}

#[test]
fn a_wave_can_be_added_by_name() {
    let mut t = with_sound("Plain waves", LARGE);
    for _ in [2, 3] {
        assert_eq!(t.reason(ActionId::AddWave), None);
        t.one_step(|t| {
            t.studio.run(ActionId::AddWave, false, &mut t.text);
        });
    }
    let full = Some("A sound can have four waves.");
    assert_eq!(t.reason(ActionId::AddWave), full);
}

#[test]
fn a_panel_can_be_for_any_waves() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for by in BOTH {
            let mut t = with_sound("Clear Morning", size);
            for _ in [2, 3] {
                t.studio.run(ActionId::AddWave, false, &mut t.text);
            }
            t.studio.history.end_step();
            t.studio.layout(t.size, &mut t.text);
            let panel = t.studio.sound_panel.synth().panel(Panel::Filter);
            let buttons = panel.waves.unwrap().more;
            let value = |t: &Test| t.sound().control(ControlId(FILTER_WAVES.0));
            for (button, expected) in [
                (2, Some(2.0)),
                (4, Some(10.0)),
                (2, Some(8.0)),
                (0, None),
                (1, Some(1.0)),
            ] {
                t.one_step(|t| t.press_it(buttons[button], by));
                assert_eq!(value(&t), expected);
            }
            let before = t.studio.song().clone();
            t.press_it(buttons[1], by);
            assert_eq!(*t.studio.song(), before, "the last one stays");
            // A wave that goes takes its button along.
            t.pick(t.wave_menu(2), REMOVE, by);
            t.studio.layout(t.size, &mut t.text);
            let card = t.studio.sound_panel.synth().panel(Panel::Filter).card;
            let card = t.studio.tree.get::<crate::card::Card>(card).unwrap();
            let left = [0, 1, 2, 4].map(|place| buttons[place]);
            assert_eq!(card.header.words, left);
        }
    }
}

#[test]
fn a_number_on_the_map_brings_its_wave_into_view() {
    for by in BOTH {
        let mut t = with_sound("Clear Morning", (700.0, 800.0));
        for _ in [2, 3] {
            t.studio.run(ActionId::AddWave, false, &mut t.text);
        }
        t.studio.layout(t.size, &mut t.text);
        let before = t.studio.song().clone();
        let numbers = t.names_on_the_map()[..4].to_vec();
        for wave in [0, 3, 1, 2, 0] {
            t.press_it(numbers[wave], by);
            t.studio.layout(t.size, &mut t.text);
            let wave = t.studio.sound_panel.synth().core.waves[wave].clone();
            for id in [wave.title, wave.list, wave.dials[0], wave.dials[1]] {
                assert!(t.is_visible(id));
            }
        }
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn what_changes_the_notes_is_before_the_numbers_on_the_map() {
    for by in BOTH {
        let mut t = with_sound("Clear Morning", (700.0, 800.0));
        t.studio.run(ActionId::AddWave, false, &mut t.text);
        let arpeggiator = ActionId::AddEffect(ON_NOTES.1);
        t.studio.run(arpeggiator, false, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
        let map = t.studio.sound_panel.map();
        let name = t.studio.tree.get::<RouteMap>(map).unwrap().notes();
        let numbers = t.names_on_the_map()[..3].to_vec();
        let mut end = 0.0;
        for id in [name].into_iter().chain(numbers.clone()) {
            let area = t.studio.tree.rect(id);
            assert!(area.w > 0.0 && area.x >= end);
            end = area.x + area.w;
        }
        t.press_it(numbers[2], by);
        t.studio.layout(t.size, &mut t.text);
        let wave = t.studio.sound_panel.synth().core.waves[2].clone();
        assert!(t.is_visible(wave.title) && t.is_visible(wave.dials[1]));
        let card = t.slot(0)[0];
        assert!(!t.is_visible(card));
        t.press_it(name, by);
        t.studio.layout(t.size, &mut t.text);
        assert!(t.is_visible(card));
    }
}

#[test]
fn four_waves_fit_a_large_window_beside_the_list_of_sounds() {
    let mut t = with_sound("Clear Morning", LARGE);
    for count in [2, 3, 4] {
        let panel = t.studio.tree.rect(t.studio.ids.sound.id);
        assert!(panel.w < LARGE.0 - 200.0, "the list of sounds is open");
        let core = t.studio.sound_panel.synth().core.clone();
        let waves = core.waves[..count].iter();
        let ids = waves.flat_map(|wave| wave.dials.into_iter().chain([wave.picture]));
        for id in ids
            .chain(core.dials)
            .chain(core.pressure)
            .chain([core.picture])
        {
            let area = t.studio.tree.rect(id);
            assert!(area.w > 0.0 && area.h > 0.0);
            assert_eq!(area.intersect(panel), area, "{count} waves");
            assert!(t.is_visible(id), "{count} waves");
        }
        t.studio.run(ActionId::AddWave, false, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
    }
}

#[test]
fn a_ready_made_sound_brings_its_own_waves() {
    let mut t = with_sound("Plain waves", LARGE);
    t.studio.run(ActionId::AddWave, false, &mut t.text);
    t.studio.history.end_step();
    let clear = PRESETS.iter().find(|preset| preset.name == "Clear Morning");
    let clear = ActionId::Preset(clear.unwrap().id);
    t.one_step(|t| {
        t.studio.run(clear, false, &mut t.text);
    });
    assert_eq!(t.waves(), [true, true, false, false]);
}

#[test]
fn what_pressure_changes_is_chosen_on_each_notes_card() {
    for size in [crate::SMALLEST_WINDOW, LARGE] {
        for by in BOTH {
            let mut t = with_sound("Clear Morning", size);
            let [name, list, amount] = t.studio.sound_panel.synth().core.pressure;
            let text = t.studio.tree.get::<Label>(name).unwrap().text();
            assert_eq!(text, "Pressure changes");
            let value = |t: &Test, control: fq_engine::device::ParameterId| {
                t.sound().control(ControlId(control.0))
            };
            assert_eq!(
                value(&t, controls::PRESSURE_CHANGES),
                None,
                "it starts with Wobble"
            );
            let menu = t.studio.tree.get::<MenuButton>(list).unwrap();
            assert_eq!(menu.face_text(), "Wobble");
            for (item, choice) in ["Wobble", "Brightness", "Loudness", "Nothing"]
                .into_iter()
                .enumerate()
                .rev()
            {
                t.press_it(list, by);
                t.key(Key::Home);
                (0..item).for_each(|_| t.key(Key::Down));
                t.key(Key::Enter);
                t.studio.layout(t.size, &mut t.text);
                let menu = t.studio.tree.get::<MenuButton>(list).unwrap();
                assert_eq!(menu.face_text(), choice);
                let expected = (item > 0).then_some(item as f32);
                assert_eq!(value(&t, controls::PRESSURE_CHANGES), expected);
                // How much is faint while it does nothing.
                let accent = super::super::tests::drawn(&t, t.studio.theme().accent());
                let slider = t.studio.tree.rect(amount);
                let is_lit = accent.iter().any(|rect| rect.intersect(slider) == *rect);
                assert_eq!(is_lit, choice != "Nothing", "{choice}");
                // The longest choice fits beside everything else.
                assert!(t.is_visible(list), "{choice}");
                let core = &t.studio.sound_panel.synth().core;
                let area = t.studio.tree.rect(list);
                let card = t.studio.tree.rect(t.studio.sound_panel.cards()[0]);
                assert_eq!(area.intersect(card), area, "{choice}");
                for other in core.dials.into_iter().chain([core.picture]) {
                    let shared = area.intersect(t.studio.tree.rect(other));
                    assert!(shared.w <= 0.0 || shared.h <= 0.0, "{choice} {shared:?}");
                }
            }
            // How much, and back with a double click.
            t.reach(amount);
            assert!(t.is_visible(amount));
            let Rect { x, y, w, h } = t.studio.tree.rect(amount);
            match by {
                Mouse => t.drag([x + w / 2.0, y + h / 2.0], [x + w, y + h / 2.0]),
                Keyboard => {
                    t.focus(amount);
                    t.key(Key::End);
                }
            }
            assert_eq!(value(&t, controls::PRESSURE_AMOUNT), Some(100.0));
            let point = [x + 5.0, y + h / 2.0];
            for clicks in [1, 2] {
                t.send(Event::PointerDown {
                    point,
                    clicks,
                    modifiers: Modifiers::default(),
                });
                t.send(Event::PointerUp { point });
            }
            assert_eq!(value(&t, controls::PRESSURE_AMOUNT), None);
        }
    }
}
