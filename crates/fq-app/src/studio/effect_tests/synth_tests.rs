//! Uses the core card and the panels of the synth as a person would.

use fq_devices::{
    controls::{CUTOFF, SHAPE_AMOUNT, SPREAD, SWEEP_WAVE, WAVE_1, WAVE_2_ON, WOBBLE},
    presets::PRESETS,
};
use fq_model::PadId;
use fq_ui::graph::Graph;

use super::{Mouse, *};
use crate::{pictures::Picture, synth_panels::Panel};

/// The place of each panel in "+ Add panel", and of an effect.
const FIRST_PANEL: usize = 1;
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
        let map = t.studio.sound_panel.map();
        // The two waves, the four panels and the echo.
        let names = t.studio.tree.children(map)[..7].to_vec();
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
