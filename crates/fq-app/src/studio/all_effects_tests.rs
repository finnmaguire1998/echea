//! Uses the list of every effect as a person would.

use std::time::{Duration, Instant};

use fq_devices::{arpeggiator, echo, reverb};
use fq_model::{Chain, Command, DeviceId, Effect};
use fq_ui::tree::Modifiers;

use super::{tests::Test, *};
use crate::effects_list::{DOT_WIDTH, EffectsList, Row, rows};

/// A press on the dot of a row, on its name, and on the empty part after it.
const DOT: f32 = DOT_WIDTH / 2.0;
const NAME: f32 = DOT_WIDTH + 8.0;
const EMPTY: f32 = 400.0;

impl Test {
    fn add_effect(&mut self, place: usize, kind: &str) -> DeviceId {
        let track = self.ids()[place];
        let id = self.studio.song().new_device_id();
        let effect = Box::new(Effect::new(kind));
        let add = Command::AddEffect(Chain::Track(track), id, usize::MAX, effect);
        self.studio.one_step(vec![add]);
        id
    }

    fn list(&self) -> &EffectsList {
        let id = self.studio.mixer.page().list;
        self.studio.tree.get::<EffectsList>(id).unwrap()
    }

    fn open_effects(&mut self) {
        self.show_mixer();
        self.click_on(self.studio.mixer.all_effects());
    }

    fn in_list(&self, effect: DeviceId, x: f32) -> [f32; 2] {
        let area = self.studio.tree.rect(self.studio.mixer.page().list);
        let [x, y] = self.list().point_of(effect, x).unwrap();
        [area.x + x, area.y + y]
    }

    fn press_row(&mut self, effect: DeviceId, x: f32, modifiers: Modifiers) {
        let point = self.in_list(effect, x);
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers,
        });
        self.send(Event::PointerUp { point });
    }

    fn is_on(&self, effect: DeviceId) -> bool {
        self.studio.history.song().effect(effect).unwrap().is_on()
    }

    fn effect_ids_of(&self, place: usize) -> Vec<DeviceId> {
        let (_, track) = self.studio.history.song().tracks().nth(place).unwrap();
        track.effects().map(|(id, _)| id).collect()
    }

    /// Each row as words, with headings in capitals.
    fn on_list(&self) -> Vec<String> {
        words(self.list().rows())
    }
}

fn words(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|row| match row {
            Row::Heading(text) => text.to_uppercase(),
            Row::Effect(entry) => entry.name.clone(),
        })
        .collect()
}

/// Three tracks, with an echo and a reverb on A, and an echo on C.
fn with_effects() -> (Test, [DeviceId; 3]) {
    let mut t = Test::with_three();
    let ids = [
        t.add_effect(0, echo::ID),
        t.add_effect(0, reverb::ID),
        t.add_effect(2, echo::ID),
    ];
    t.open_effects();
    (t, ids)
}

#[test]
fn it_lists_every_track_and_its_effects_in_order() {
    let (t, _) = with_effects();
    assert_eq!(t.on_list(), ["A", "Echo", "Reverb", "B", "C", "Echo"]);
}

#[test]
fn group_by_kind_puts_each_kind_together_with_its_number() {
    let (mut t, _) = with_effects();
    t.click_on(t.studio.mixer.page().by_kind);
    let listed = ["ECHO (2)", "Echo", "Echo", "REVERB (1)", "Reverb"];
    assert_eq!(t.on_list(), listed);
}

#[test]
fn typing_in_the_box_lists_only_what_has_those_letters() {
    let (mut t, _) = with_effects();
    t.click_on(t.studio.mixer.page().search);
    t.type_text("reverb");
    assert_eq!(t.on_list(), ["A", "Reverb"]);
}

#[test]
fn letters_of_a_track_or_a_setting_find_it_too() {
    let (mut t, [echo, ..]) = with_effects();
    t.studio.change_info(2, |info| info.name = "Zither".into());
    let song = t.studio.history.song();
    assert_eq!(words(&rows(song, "zith", false)), ["ZITHER", "Echo"]);
    let preset = &fq_devices::effect_presets::effect_presets(echo::ID)[1];
    t.studio.one_step(vec![Command::SetPreset(
        echo,
        Some(fq_model::PresetId(preset.id.0)),
    )]);
    let song = t.studio.history.song();
    let found = words(&rows(song, preset.name, false));
    assert_eq!(found, ["A", "Echo"]);
}

#[test]
fn a_click_on_the_dot_switches_an_effect_as_its_card_does() {
    let (mut t, [echo, ..]) = with_effects();
    t.press_row(echo, DOT, Modifiers::default());
    assert!(!t.is_on(echo));
    t.undo();
    assert!(t.is_on(echo), "one step");
}

#[test]
fn a_click_on_the_name_opens_the_sound_tab_at_its_card() {
    let (mut t, [_, _, other]) = with_effects();
    t.press_row(other, NAME, Modifiers::default());
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
    assert_eq!(t.chosen_track(), 2);
    assert_eq!(t.studio.sound_panel.chosen(), Some(other));
}

#[test]
fn dragging_an_effect_moves_it_on_the_same_track_only() {
    let (mut t, [echo, reverb, other]) = with_effects();
    let from = t.in_list(reverb, EMPTY);
    t.drag(from, t.in_list(echo, EMPTY));
    assert_eq!(t.effect_ids_of(0), [reverb, echo]);
    let from = t.in_list(reverb, EMPTY);
    t.drag(from, t.in_list(other, EMPTY));
    assert_eq!(t.effect_ids_of(0), [reverb, echo]);
    assert_eq!(t.effect_ids_of(2), [other]);
}

#[test]
fn several_can_be_chosen_and_deleted_in_one_step() {
    let (mut t, [echo, reverb, other]) = with_effects();
    t.press_row(echo, EMPTY, Modifiers::default());
    let command = Modifiers {
        command: true,
        ..Modifiers::default()
    };
    t.press_row(other, EMPTY, command);
    t.key(Key::Delete);
    assert_eq!(t.effect_ids_of(0), [reverb]);
    assert_eq!(t.effect_ids_of(2), [] as [DeviceId; 0]);
    t.undo();
    assert_eq!(t.effect_ids_of(0), [echo, reverb]);
    assert_eq!(t.effect_ids_of(2), [other]);
    assert_eq!(t.on_list(), ["A", "Echo", "Reverb", "B", "C", "Echo"]);
}

#[test]
fn the_keyboard_chooses_switches_moves_and_goes_back() {
    let (mut t, [echo, reverb, _]) = with_effects();
    t.press_row(echo, EMPTY, Modifiers::default());
    t.key(Key::Down);
    t.key(Key::Space);
    assert!(!t.is_on(reverb));
    t.send(Event::KeyDown {
        key: Key::Up,
        modifiers: Modifiers {
            word: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!(t.effect_ids_of(0), [reverb, echo]);
    t.key(Key::Escape);
    assert!(!t.studio.mixer.shows_effects());
}

#[test]
fn an_effect_that_is_not_known_is_not_available_and_can_be_removed() {
    let mut t = Test::with_three();
    let id = t.add_effect(0, "freequency.from_later");
    t.open_effects();
    assert_eq!(t.on_list(), ["A", "Not available", "B", "C"]);
    t.press_row(id, EMPTY, Modifiers::default());
    t.key(Key::Delete);
    assert_eq!(t.effect_ids_of(0), [] as [DeviceId; 0]);
}

#[test]
fn find_opens_it() {
    let mut t = Test::with_three();
    t.studio.run(ActionId::AllEffects, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.mixer.shows_effects());
    assert!(t.is_visible(t.studio.mixer.page().list));
}

/// Sixteen tracks with eight effects on each.
fn large() -> Test {
    let mut t = Test::new();
    for _ in 1..Song::MOST_TRACKS {
        t.add_track();
    }
    let kinds = [echo::ID, fq_devices::filter::ID, fq_devices::tone::ID];
    for place in 0..Song::MOST_TRACKS {
        for effect in 0..Track::MOST_EFFECTS {
            t.add_effect(place, kinds[effect % kinds.len()]);
        }
    }
    t.open_effects();
    t
}

#[test]
fn it_keeps_its_place_when_the_song_changes() {
    let mut t = large();
    let list = t.studio.mixer.page().list;
    let point = t.middle(list);
    t.send(Event::Scroll {
        point,
        delta: [0.0, 500.0],
    });
    let before = t.list().scroll();
    assert!(before > 0.0);
    let last = t.effect_ids_of(15)[7];
    t.studio.one_step(vec![Command::SwitchEffect(last, false)]);
    assert_eq!(t.list().scroll(), before);
    // What is added above does not move what is seen.
    t.add_effect(0, reverb::ID);
    assert_eq!(t.list().scroll(), before);
    let first = t.effect_ids_of(0)[0];
    t.studio.one_step(vec![Command::RemoveEffect(first)]);
    assert_eq!(t.list().scroll(), before - 28.0);
}

#[test]
fn the_page_fits_in_the_smallest_window() {
    let (mut t, _) = with_effects();
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    let page = t.studio.mixer.page();
    let [a, b] = t.studio.mixer.clears();
    for id in [a, b, page.all, page.search, page.by_kind, page.list] {
        let rect = t.studio.tree.rect(id);
        assert!(rect.x >= 0.0 && rect.x + rect.w <= 640.0, "{rect:?}");
        assert!(rect.y >= 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
        assert!(rect.w > 60.0 && rect.h >= 24.0, "{rect:?}");
    }
}

/// Not a pass limit of its own: it prints how long the work of a frame takes.
#[test]
#[ignore = "a measurement, run with --release --ignored --nocapture"]
fn time_to_scroll_a_large_song() {
    let mut t = large();
    let point = t.middle(t.studio.mixer.page().list);
    let mut times = Vec::new();
    let mut scene = fq_gfx::Scene::default();
    for frame in 0..600 {
        let by = if frame / 150 % 2 == 0 { 24.0 } else { -24.0 };
        let start = Instant::now();
        t.send(Event::Scroll {
            point,
            delta: [0.0, by],
        });
        scene.clear();
        t.studio.paint(&mut scene);
        times.push(start.elapsed());
    }
    times.sort();
    let at = |part: usize| times[(times.len() - 1) * part / 100];
    println!(
        "median {:?}, 99th {:?}, worst {:?}",
        at(50),
        at(99),
        at(100)
    );
    assert!(at(50) < Duration::from_millis(16));
}

#[test]
fn the_effects_of_a_pad_are_listed_opened_moved_and_removed() {
    let mut t = Test::new();
    t.add_with(1);
    let track = t.studio.tracks.chosen;
    let song = t.studio.history.song();
    let (pad, _) = song.track(track).unwrap().pads().next().unwrap();
    let name = t.studio.song().pad(pad).unwrap().info().name.clone();
    let add = |t: &mut Test, kind: &str| {
        let id = t.studio.song().new_device_id();
        let effect = Box::new(Effect::new(kind));
        let add = Command::AddEffect(Chain::Pad(pad), id, usize::MAX, effect);
        t.studio.one_step(vec![add]);
        id
    };
    let first = add(&mut t, echo::ID);
    let second = add(&mut t, reverb::ID);
    t.open_effects();
    let listed = t.on_list();
    assert_eq!(&listed[listed.len() - 2..], ["Echo", "Reverb"]);
    let heading = listed[listed.len() - 3].clone();
    assert!(heading.contains(&name.to_uppercase()), "{heading}");

    let of_pad = |t: &Test| {
        let pad = t.studio.history.song().pad(pad).unwrap();
        pad.effects().map(|(id, _)| id).collect::<Vec<_>>()
    };
    let from = t.in_list(first, EMPTY);
    let to = t.in_list(second, EMPTY);
    t.drag(from, to);
    assert_eq!(of_pad(&t), [second, first], "dragged down");
    t.press_row(first, EMPTY, Modifiers::default());
    t.key(Key::Delete);
    assert_eq!(of_pad(&t), [second]);
    t.press_row(second, NAME, Modifiers::default());
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
    assert_eq!(t.studio.sound_panel.pad(), Some(pad));
    assert_eq!(t.studio.sound_panel.chosen(), Some(second));
}

#[test]
fn an_effect_that_plays_but_is_not_offered_keeps_its_name() {
    let mut t = Test::with_three();
    t.add_effect(0, fq_devices::compressor::ID);
    t.add_effect(0, fq_devices::equaliser::ID);
    let song = t.studio.history.song();
    let listed = words(&rows(song, "", false));
    assert_eq!(listed, ["A", "Compressor", "Equaliser", "B", "C"]);
    let by_kind = words(&rows(song, "", true));
    let expected = ["COMPRESSOR (1)", "Compressor", "EQUALISER (1)", "Equaliser"];
    assert_eq!(by_kind, expected);
}

#[test]
fn the_arpeggiator_stays_first_as_its_card_does() {
    let mut t = Test::with_three();
    let arp = t.add_effect(0, arpeggiator::ID);
    let echo = t.add_effect(0, echo::ID);
    t.open_effects();
    assert_eq!(&t.on_list()[..3], ["A", "Arpeggiator", "Echo"]);

    t.drag(t.in_list(echo, NAME), t.in_list(arp, EMPTY));
    assert_eq!(t.effect_ids_of(0), [arp, echo], "nothing goes before it");
    t.drag(t.in_list(arp, NAME), t.in_list(echo, EMPTY));
    assert_eq!(t.effect_ids_of(0), [arp, echo], "and it is not moved");

    // A filtered list need not show it for the keys to respect it.
    t.click_on(t.studio.mixer.page().search);
    t.type_text("echo");
    t.press_row(echo, EMPTY, Modifiers::default());
    let modifiers = Modifiers {
        word: true,
        ..Modifiers::default()
    };
    t.send(Event::KeyDown {
        key: Key::Up,
        modifiers,
        repeat: false,
    });
    assert_eq!(t.effect_ids_of(0), [arp, echo]);
}
