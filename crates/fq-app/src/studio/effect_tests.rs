//! Adds and shapes effects as a person would.

use fq_devices::{echo, effect_presets::effect_presets, equaliser, filter, reverb, utility};
use fq_gfx::{Color, Primitive, Scene};
use fq_model::{Chain, ControlId, DeviceId, Effect, Pad, PadInfo, Song, Track};
use fq_ui::{dial::Dial, tree::Key, tree::Motion};

mod copy_tests;

use super::{context_tests::names, file_tests::Folder, tests::Test, *};
use crate::{
    actions::ActionId,
    effect_row::{self, EFFECTS},
    filter_panel::TypeButton,
    level::Level,
};

impl Test {
    /// The effects on the chosen track.
    fn effects(&self) -> Vec<(DeviceId, Effect)> {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        let effects = track.unwrap().effects();
        effects.map(|(id, effect)| (id, effect.clone())).collect()
    }
}

/// An echo that is easy to hear, on the first track of a new song.
fn with_an_echo(mut t: Test) -> Test {
    let song = t.studio.song();
    let (track, id) = (t.studio.tracks.chosen, song.new_device_id());
    let echo = Box::new(Effect::new(echo::ID));
    t.studio
        .apply(Command::AddEffect(Chain::Track(track), id, 0, echo));
    let amount = ControlId(echo::AMOUNT.0);
    t.studio.apply(Command::SetControl(id, amount, Some(80.0)));
    t
}

#[test]
fn another_song_has_none_of_the_old_echoes() {
    for held in [false, true] {
        let folder = Folder::new();
        let mut t = with_an_echo(folder.start());
        // Two songs with the same track and the same echo.
        t.save_as(folder.join("One.echea"));
        t.save_as(folder.join("Two.echea"));
        t.command_shift_k();
        t.play('a');
        t.wait(4_800);
        if !held {
            t.lift('a');
            t.wait(4_800);
        }
        t.open(folder.join("One.echea"));
        assert_eq!((t.title().0.as_str(), t.effects().len()), ("One", 1));
        assert!(t.held().is_empty());
        // The old track fades, once the engine has heard of the new song.
        t.wait(9_600);
        assert_eq!(t.listen(96_000), 0.0, "held: {held}");
        if held {
            t.lift('a');
        }
        // The new one plays, and has an echo of its own.
        t.play('a');
        assert!(t.listen(4_800) > 0.01);
        t.lift('a');
        t.wait(4_800);
        assert!(t.listen(48_000) > 0.0);
        assert_eq!(t.device_starts(), 1);
    }
}

#[test]
fn undo_keeps_the_echoes_that_are_ringing() {
    let mut t = with_an_echo(Test::new());
    t.command_shift_k();
    t.play('a');
    t.wait(4_800);
    t.lift('a');
    t.wait(9_600);
    let id = t.effects()[0].0;
    let repeats = ControlId(echo::REPEATS.0);
    t.studio.history.end_step();
    t.studio.apply(Command::SetControl(id, repeats, Some(70.0)));
    assert!(t.undo());
    t.wait(9_600);
    assert!(t.listen(48_000) > 0.001);
}

/// How to press things.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    Mouse,
    Keyboard,
}
use By::{Keyboard, Mouse};

const BOTH: [By; 2] = [Mouse, Keyboard];
const SWITCH: usize = 0;
const HEAR_CHANGE: usize = 1;
const DUPLICATE: usize = 2;
const EARLIER: usize = 5;
const LATER: usize = 6;
const REMOVE: usize = 7;

impl Test {
    fn with_effects(count: usize) -> Self {
        let mut t = Self::new();
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        (0..count).for_each(|_| t.add_echo(Mouse));
        t
    }

    fn press_it(&mut self, id: WidgetId, by: By) {
        self.reach(id);
        assert!(self.is_visible(id), "it does not show");
        match by {
            Mouse => self.click_on(id),
            Keyboard => {
                self.focus(id);
                self.key(Key::Enter);
            }
        }
    }

    /// Where an item of an open menu is.
    fn item_at(&self, menu: WidgetId, popup: Rect, item: usize) -> [f32; 2] {
        let items = self.studio.tree.get::<MenuButton>(menu).unwrap().items();
        let lines = items[..=item].iter().filter(|item| item.has_line_above());
        let lines = 9.0 * lines.count() as f32;
        [
            popup.x + 20.0,
            popup.y + 4.0 + lines + 26.0 * (item as f32 + 0.5),
        ]
    }

    /// Chooses an item of a menu.
    fn pick(&mut self, menu: WidgetId, item: usize, by: By) {
        // A filter's types are icons side by side.
        if self.studio.tree.get::<MenuButton>(menu).is_none() {
            let icon = self.studio.tree.children(menu)[item];
            self.press_it(icon, by);
            return;
        }
        self.press_it(menu, by);
        let (_, popup) = self.studio.tree.popup().expect("the menu is open");
        match by {
            Mouse => {
                let mut point = self.item_at(menu, popup, item);
                // A long menu scrolls in a small window.
                let below = point[1] + 17.0 - (popup.y + popup.h);
                if below > 0.0 {
                    let delta = [0.0, below];
                    let over = [point[0], popup.y + popup.h / 2.0];
                    self.send(Event::Scroll { point: over, delta });
                    point[1] -= below;
                }
                self.drag(point, point);
            }
            Keyboard => {
                // The arrows pass over whatever is faint, so go there and look.
                let items = self.studio.tree.get::<MenuButton>(menu).unwrap().items();
                let faint = items[..item].iter().filter(|item| {
                    let plain = (*item).clone().disabled();
                    **item == plain
                });
                let downs = item - faint.count();
                self.key(Key::Home);
                (0..downs).for_each(|_| self.key(Key::Down));
                self.key(Key::Enter);
            }
        }
    }

    fn add_echo(&mut self, by: By) {
        self.add_kind(echo::ID, by);
    }

    /// Adds an effect with the button of the track.
    fn add_kind(&mut self, kind: &str, by: By) {
        let (mut add, item) = self.studio.sound_panel.adds(kind);
        let panel = self.studio.tree.rect(self.studio.ids.sound.id);
        if self.studio.sound_panel.is_synth() && panel.h < crate::route_map::LEAST_ROOM {
            // A low panel has no map, which the other button is on.
            add = self.studio.sound_panel.add_panel()[1];
        }
        self.pick(add, item, by);
    }

    fn slot(&self, place: usize) -> [WidgetId; 3] {
        self.studio.sound_panel.slot(place).unwrap()
    }

    fn do_to(&mut self, place: usize, choice: usize, by: By) {
        let [_, _, menu] = self.slot(place);
        self.pick(menu, choice, by);
        // The cards may have scrolled, which the next frame shows.
        self.studio.layout(self.size, &mut self.text);
    }

    /// Where the effect is whose controls show. `None` is the instrument.
    fn shown_place(&self) -> Option<usize> {
        let id = self.studio.sound_panel.chosen()?;
        self.effects().iter().position(|(other, _)| *other == id)
    }

    fn ids_in_row(&self) -> Vec<DeviceId> {
        self.effects().iter().map(|(id, _)| *id).collect()
    }

    /// Checks that the row on the screen is the one in the song.
    fn check_row(&mut self) {
        let row = &self.studio.sound_panel;
        let effects = self.effects();
        for place in 0..Track::MOST_EFFECTS {
            let is_there = place < effects.len();
            assert_eq!(row.slot(place).is_some(), is_there, "{place}");
            if is_there {
                let (name, on) = row.shown_name(&self.studio.tree, Some(place));
                let expected = match place {
                    0 => "Echo".into(),
                    _ => format!("Echo {}", place + 1),
                };
                assert_eq!((name, on), (expected, effects[place].1.is_on()));
            }
        }
        let add = row.add_panel()[0];
        self.reach(add);
        assert!(self.is_visible(add));
        // The controls are those of the chosen device, with its values.
        let place = self.shown_place();
        let count = self.studio.sound_panel.controls().count();
        assert_eq!(count == 11, place.is_some());
        if let Some(place) = place {
            let controls = self.studio.sound_panel.controls();
            let controls: Vec<_> = controls.map(|(id, p)| (id, p.clone())).collect();
            for (id, parameter) in controls {
                self.reach(id);
                assert!(self.is_visible(id));
                let value = effects[place].1.sound().control(ControlId(parameter.id.0));
                let value = value.unwrap_or(parameter.default_value());
                assert_eq!(self.value_of(id), value, "{}", parameter.name);
            }
        }
    }

    /// What a control shows.
    /// Checks that a widget has words, and that all of them show.
    fn words_fit(&self, id: WidgetId) {
        let rect = self.studio.tree.rect(id);
        let mut scene = Scene::default();
        self.studio.paint(&mut scene);
        let mut count = 0;
        for (item, clip) in scene.items() {
            let fq_gfx::Primitive::Text { layout, origin, .. } = item else {
                continue;
            };
            let [x, y] = *origin;
            let middle = [x + layout.width() / 2.0, y + layout.height() / 2.0];
            if fq_gfx::Rect::new(middle[0], middle[1], 0.1, 0.1)
                .intersect(rect)
                .is_empty()
            {
                continue;
            }
            count += 1;
            let room = rect.intersect(clip);
            let ends = [x, x + layout.width()];
            assert!(
                ends[0] >= room.x && ends[1] <= room.x + room.w,
                "{ends:?} in {room:?}"
            );
        }
        assert!(count > 0, "nothing is written in {rect:?}");
    }

    fn value_of(&self, id: WidgetId) -> f32 {
        match self.studio.tree.get::<Dial>(id) {
            Some(dial) => dial.value() as f32,
            None => match self.studio.tree.get::<MenuButton>(id) {
                Some(list) => list.chosen().unwrap() as f32,
                None => {
                    let mut icons = self.studio.tree.children(id).iter();
                    let chosen = |icon: &WidgetId| {
                        let button = self.studio.tree.get::<TypeButton>(*icon);
                        button.expect("this widget is a type").is_chosen()
                    };
                    icons.position(chosen).expect("one type is chosen") as f32
                }
            },
        }
    }
}

#[test]
fn every_change_to_the_row_is_one_step() {
    for by in BOTH {
        let mut t = Test::with_effects(0);
        t.check_row();
        assert_eq!(t.shown_place(), None, "the instrument is chosen at first");
        type Change = fn(&mut Test, By);
        let changes: [(Change, Option<usize>, &str); 9] = [
            (|t, by| t.add_echo(by), Some(0), "the first"),
            (|t, by| t.add_echo(by), Some(1), "the second"),
            (|t, by| t.add_echo(by), Some(2), "the third"),
            (|t, by| t.press_it(t.slot(1)[1], by), Some(2), "a switch"),
            (|t, by| t.do_to(2, SWITCH, by), Some(2), "turn off"),
            (|t, by| t.do_to(2, SWITCH, by), Some(2), "turn on"),
            (|t, by| t.do_to(2, EARLIER, by), Some(1), "move earlier"),
            (|t, by| t.do_to(0, LATER, by), Some(0), "move later"),
            (|t, by| t.do_to(1, REMOVE, by), Some(0), "remove"),
        ];
        let mut songs = vec![t.studio.song().clone()];
        for (change, shown, what) in changes {
            let before = t.studio.song().clone();
            change(&mut t, by);
            assert_ne!(*t.studio.song(), before, "{what} did nothing, {by:?}");
            assert_eq!(t.shown_place(), shown, "{what}, {by:?}");
            t.check_row();
            songs.push(t.studio.song().clone());
        }
        let last = songs.len() - 1;
        for song in songs[..last].iter().rev() {
            assert!(t.undo());
            assert!(t.studio.song() == song);
            t.check_row();
        }
        assert!(!t.undo());
        for song in &songs[1..] {
            assert!(t.redo());
            assert!(t.studio.song() == song);
            t.check_row();
        }
        assert!(!t.redo());
    }
}

#[test]
fn the_menu_of_an_effect_says_what_it_does() {
    let mut t = Test::with_effects(1);
    t.resize((1280.0, 800.0));
    let [_, _, menu] = t.slot(0);
    t.move_to(t.middle(menu));
    t.rest();
    assert_eq!(
        t.help().as_deref(),
        Some("Turn on or off, duplicate, copy, move or remove")
    );
}

#[test]
fn a_click_on_a_name_shows_its_controls() {
    for by in BOTH {
        let mut t = Test::with_effects(2);
        let row = [None, Some(0), Some(1)];
        for place in row.into_iter().chain(row.into_iter().rev()) {
            let before = t.studio.song().clone();
            t.press_it(t.studio.sound_panel.name(place), by);
            assert_eq!(t.shown_place(), place, "{by:?}");
            assert_eq!(*t.studio.song(), before);
            t.check_row();
        }
        // Two for the echoes.
        assert!(t.undo() && t.undo() && !t.undo());
    }
}

#[test]
fn removing_chooses_the_device_before() {
    for by in BOTH {
        let mut t = Test::with_effects(3);
        let ids = t.ids_in_row();
        t.do_to(1, REMOVE, by);
        assert_eq!(
            (t.ids_in_row(), t.shown_place()),
            (vec![ids[0], ids[2]], Some(0))
        );
        t.do_to(0, REMOVE, by);
        assert_eq!((t.ids_in_row(), t.shown_place()), (vec![ids[2]], None));
        // It comes back, and the instrument is still there to be chosen.
        assert!(t.undo());
        assert_eq!((t.ids_in_row().len(), t.shown_place()), (2, None));
    }
}

#[test]
fn undo_and_redo_keep_the_chosen_effect_if_they_can() {
    let mut t = Test::with_effects(2);
    let ids = t.ids_in_row();
    t.do_to(1, EARLIER, Mouse);
    assert_eq!(t.studio.sound_panel.chosen(), Some(ids[1]));
    assert!(t.undo());
    assert_eq!(
        (t.shown_place(), t.studio.sound_panel.chosen()),
        (Some(1), Some(ids[1]))
    );
    assert!(t.undo());
    assert_eq!(t.shown_place(), None, "it is gone");
    assert!(t.redo());
    assert_eq!(t.shown_place(), None);
    t.check_row();
}

#[test]
fn another_track_or_song_shows_its_own_row() {
    let mut t = Test::with_effects(2);
    t.add_track();
    t.show_sound_tab();
    assert_eq!((t.effects().len(), t.shown_place()), (0, None));
    t.check_row();
    t.add_echo(Mouse);
    let [first, second] = [0, 1].map(|place| t.studio.track_at(place).unwrap());
    for (place, count) in [(0, 2), (1, 1), (0, 2)] {
        t.studio.choose_place(place, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
        assert_eq!((t.effects().len(), t.shown_place()), (count, None));
        t.check_row();
        t.press_it(t.slot(0)[0], Mouse);
        assert_eq!(t.shown_place(), Some(0));
    }
    let count = |t: &Test, id| t.studio.song().track(id).unwrap().effects().count();
    assert_eq!((count(&t, first), count(&t, second)), (2, 1));
    // Another song can have an effect with the same number.
    let song = t.studio.song().clone();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!((t.effects().len(), t.shown_place()), (2, None));
    t.check_row();
}

#[test]
fn there_is_no_room_for_a_ninth_effect() {
    for by in BOTH {
        let mut t = Test::with_effects(0);
        for count in 1..=8 {
            t.add_echo(by);
            assert_eq!(t.effects().len(), count);
            t.check_row();
        }
        let before = t.studio.song().clone();
        // The synth's own panels can still be added, but no effect.
        t.add_echo(Mouse);
        assert_eq!(*t.studio.song(), before);
        t.key(Key::Escape);
        assert!(t.studio.tree.popup().is_none());
        t.studio
            .run(ActionId::AddEffect(echo::ID), false, &mut t.text);
        assert_eq!(*t.studio.song(), before);
        // The ends of the row cannot go further.
        for (place, choice) in [(0, EARLIER), (7, LATER)] {
            let [_, _, menu] = t.slot(place);
            let items = t.studio.tree.get::<MenuButton>(menu).unwrap().items();
            assert_eq!(items[choice], items[choice].clone().disabled());
            assert_ne!(items[REMOVE], items[REMOVE].clone().disabled());
        }
        t.do_to(7, REMOVE, by);
        t.add_echo(by);
        assert_eq!(t.effects().len(), 8);
    }
}

#[test]
fn an_unknown_effect_is_kept_and_explained() {
    let mut t = Test::with_effects(1);
    let song = t.studio.song();
    let (track, id) = (t.studio.tracks.chosen, song.new_device_id());
    let effect = Box::new(Effect::new("somebody.reverb"));
    t.studio
        .apply(Command::AddEffect(Chain::Track(track), id, 0, effect));
    t.studio.layout(t.size, &mut t.text);
    let name = t.slot(0)[0];
    for by in BOTH {
        t.press_it(name, by);
        let row = &t.studio.sound_panel;
        let shown = row.shown_name(&t.studio.tree, Some(0));
        assert_eq!(shown, ("Unknown effect".into(), true));
        assert_eq!(row.shown_name(&t.studio.tree, Some(1)).0, "Echo");
        assert_eq!(
            (t.shown_place(), t.studio.sound_panel.controls().count()),
            (Some(0), 0)
        );
        // It can still be switched, moved and removed.
        for choice in [SWITCH, LATER, REMOVE] {
            let before = t.studio.song().clone();
            t.do_to(0, choice, by);
            assert_ne!(*t.studio.song(), before);
            assert!(t.undo());
            assert_eq!(*t.studio.song(), before);
        }
    }
}

#[test]
fn the_keyboard_follows_what_it_did() {
    let mut t = Test::with_effects(3);
    let menu = |t: &Test, place: usize| Some(t.slot(place)[2]);
    t.do_to(2, EARLIER, Keyboard);
    assert_eq!(t.focused(), menu(&t, 1));
    t.do_to(1, LATER, Keyboard);
    assert_eq!(t.focused(), menu(&t, 2));
    t.do_to(2, SWITCH, Keyboard);
    assert_eq!(t.focused(), menu(&t, 2));
    t.press_it(t.slot(1)[1], Keyboard);
    assert_eq!(t.focused(), Some(t.slot(1)[1]));
    t.do_to(1, REMOVE, Keyboard);
    assert_eq!(t.focused(), Some(t.slot(0)[0]));
    t.do_to(0, REMOVE, Keyboard);
    assert_eq!(t.focused(), Some(t.studio.sound_panel.name(None)));
    while t.effects().len() < 8 {
        t.add_echo(Keyboard);
        assert_eq!(t.focused(), Some(t.studio.sound_panel.add_panel()[0]));
    }
}

#[test]
fn space_plays_after_a_click_in_the_row_or_a_list() {
    let mut t = Test::with_effects(2);
    let mut playing = false;
    let mut check = |t: &mut Test, what: &str| {
        let before = t.studio.song().clone();
        t.key(Key::Space);
        playing = !playing;
        assert_eq!(t.studio.is_playing(), playing, "after {what}");
        assert!(t.studio.tree.popup().is_none(), "after {what}");
        assert_eq!(*t.studio.song(), before, "after {what}");
    };
    check(&mut t, "adding");
    let [name, switch, _] = t.slot(0);
    t.click_on(name);
    check(&mut t, "a name");
    t.click_on(switch);
    check(&mut t, "a switch");
    t.do_to(0, LATER, Mouse);
    check(&mut t, "moving");
    for control in [echo::TIME, echo::SIDE_TO_SIDE] {
        let list = t.dial(ControlId(control.0));
        t.pick(list, 0, Mouse);
        check(&mut t, "a list");
    }
    t.turn(t.dial(ControlId(echo::TONE.0)), 10.0);
    check(&mut t, "a dial");
    t.do_to(0, REMOVE, Mouse);
    check(&mut t, "removing");
    t.click_on(t.studio.sound_panel.name(None));
    check(&mut t, "the instrument");
}

#[test]
fn each_control_changes_the_chosen_echo() {
    for by in BOTH {
        let mut t = Test::with_effects(2);
        let echo = fq_devices::create(echo::ID).unwrap().descriptor();
        for place in [0, 1] {
            t.press_it(t.slot(place)[0], by);
            let controls: Vec<_> = t.studio.sound_panel.controls().collect();
            let ids: Vec<_> = controls.iter().map(|(_, p)| p.id).collect();
            let expected: Vec<_> = echo.parameters.iter().map(|p| p.id).collect();
            assert_eq!(ids, expected);
            for (widget, is_dial) in t.controls() {
                let before = t.effects();
                let steps = t.studio.song().clone();
                match (is_dial, by) {
                    (true, Mouse) => t.turn(widget, 30.0),
                    (true, Keyboard) => {
                        t.focus(widget);
                        t.key(Key::Up);
                    }
                    (false, _) => {
                        let other = if t.value_of(widget) == 1.0 { 0 } else { 1 };
                        t.pick(widget, other, by);
                    }
                }
                let after = t.effects();
                assert_ne!(after[place], before[place]);
                assert_eq!(after[1 - place], before[1 - place], "the other echo");
                t.check_row();
                // The whole turn is one step.
                assert!(t.undo());
                assert_eq!(*t.studio.song(), steps);
                assert!(t.redo());
                assert_eq!(t.effects(), after);
            }
        }
    }
}

/// Turning a control makes no sound of its own. On a track of drums, its number must not be
/// taken for that of a drum either.
#[test]
fn nothing_in_the_row_plays_a_note() {
    for drums in [false, true] {
        let mut t = Test::with_effects(0);
        if drums {
            t.add_kit();
            t.show_sound_tab();
        }
        t.command_shift_k();
        // The device is open, so anything would be heard.
        let check = |t: &mut Test, what: &str| {
            assert!(t.studio.sound.is_open());
            t.studio.update();
            assert_eq!(t.listen(9_600), 0.0, "{what}, drums: {drums}");
        };
        t.add_echo(Mouse);
        check(&mut t, "adding");
        for (widget, is_dial) in t.controls() {
            let before = t.effects();
            if is_dial {
                t.turn(widget, 30.0);
            } else {
                t.pick(widget, 1, Mouse);
            }
            assert_ne!(t.effects(), before);
            check(&mut t, "a control");
        }
        for choice in [SWITCH, SWITCH, REMOVE] {
            t.do_to(0, choice, Mouse);
            check(&mut t, "the menu");
        }
    }
}

#[test]
fn everything_can_change_while_it_plays() {
    let mut t = Test::new();
    t.size = Size::new(1280.0, 800.0);
    t.studio.layout(t.size, &mut t.text);
    t.click(60, 0);
    t.show_sound_tab();
    let start = t.studio.song().clone();
    t.click_on(t.studio.ids.play);
    let mut steps = 0;
    let mut check = |t: &mut Test, before: Song| {
        assert_ne!(*t.studio.song(), before);
        assert!(t.listen(1_024) < 1.0);
        t.studio.update();
        assert!(t.studio.is_playing());
        steps += 1;
    };
    for _ in 0..3 {
        let before = t.studio.song().clone();
        t.add_echo(Mouse);
        check(&mut t, before);
        for (widget, is_dial) in t.controls() {
            let before = t.studio.song().clone();
            if is_dial {
                t.turn(widget, 30.0);
            } else {
                t.pick(widget, 1, Mouse);
            }
            check(&mut t, before);
        }
    }
    for (place, choice) in [
        (0, LATER),
        (2, EARLIER),
        (1, SWITCH),
        (1, SWITCH),
        (0, REMOVE),
    ] {
        let before = t.studio.song().clone();
        t.do_to(place, choice, Mouse);
        check(&mut t, before);
    }
    assert!(t.listen(96_000) > 0.01);
    for left in (0..steps).rev() {
        assert!(t.undo());
        t.listen(1_024);
        t.studio.update();
        assert!(t.studio.is_playing());
        assert_eq!(*t.studio.song() == start, left == 0, "{left} are left");
    }
    assert_eq!(t.device_starts(), 1);
}

/// Hears the first or second track alone, and says how loud it is once its note has ended.
#[test]
fn an_echo_is_heard_on_its_own_track_only() {
    for with_echo in [0, 1] {
        for played in [0, 1] {
            let mut t = Test::with_effects(0);
            t.add_track();
            t.studio.choose_place(with_echo, &mut t.text);
            t.show_sound_tab();
            t.add_echo(Mouse);
            t.studio.choose_place(played, &mut t.text);
            t.studio.layout(t.size, &mut t.text);
            t.command_shift_k();
            t.play('a');
            t.wait(4_800);
            t.lift('a');
            t.wait(14_400);
            let after = t.listen(48_000);
            assert_eq!(after > 0.001, with_echo == played, "{after}");
        }
    }
}

#[test]
fn an_echo_is_the_same_after_saving_quitting_and_opening() {
    let folder = Folder::new();
    let place = folder.join("Tune.echea");
    let render = |song: &Song| {
        let sound = crate::sound::instrument;
        fq_compiler::render_offline(
            song,
            &fq_compiler::Sounds::default(),
            0,
            sound,
            48_000,
            256,
            96_000,
        )
        .unwrap()
    };
    let mut t = folder.start();
    t.click(60, 0);
    let plain = render(t.studio.song());
    t.show_sound_tab();
    t.add_echo(Mouse);
    let hold = ControlId(echo::HOLD.0);
    for (widget, is_dial) in t.controls() {
        if is_dial {
            t.turn(widget, 30.0);
        } else if widget != t.dial(hold) {
            t.pick(widget, 1, Mouse);
        }
    }
    // One that holds from the start has nothing to play, so only the one that is off does.
    t.add_echo(Mouse);
    t.pick(t.dial(hold), 1, Mouse);
    t.do_to(1, SWITCH, Mouse);
    let (song, sound) = (t.studio.song().clone(), render(t.studio.song()));
    assert!(sound != plain);
    t.save_as(place.clone());
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.open(place);
    assert!(*t.studio.song() == song);
    assert!(render(t.studio.song()) == sound);
}

/// A menu also works by holding the button, moving to an item and letting go.
#[test]
fn everything_still_works_after_adding_in_one_press() {
    for leaves in [false, true] {
        let mut t = Test::with_effects(0);
        // As when another app comes to the front and goes again.
        let leave = |t: &mut Test| {
            if leaves {
                t.studio.set_window_active(false);
                t.send(Event::PointerCancel);
                t.studio.set_window_active(true);
            }
        };
        for count in 1..=3 {
            let (add, item) = t.studio.sound_panel.adds(echo::ID);
            t.reach(add);
            if leaves {
                // The button comes up in the other app, or after coming back.
                let point = t.middle(add);
                t.down(point);
                leave(&mut t);
                t.send(Event::PointerUp { point });
                assert!(t.studio.tree.popup().is_none() && !t.studio.tree.is_dragging());
            }
            t.down(t.middle(add));
            let (_, popup) = t.studio.tree.popup().expect("the menu is open");
            let point = t.item_at(add, popup, item);
            t.send(Event::PointerMove { point });
            t.send(Event::PointerUp { point });
            leave(&mut t);
            assert_eq!(t.effects().len(), count);
            assert!(t.studio.tree.popup().is_none() && !t.studio.tree.is_dragging());
        }
        t.click_on(t.studio.ids.play);
        leave(&mut t);
        assert!(t.studio.is_playing());
        t.click_on(t.slot(1)[1]);
        leave(&mut t);
        assert!(!t.effects()[1].1.is_on());
        t.do_to(2, EARLIER, Mouse);
        t.turn(t.dial(ControlId(echo::AMOUNT.0)), 20.0);
        assert!(t.studio.is_playing());
        t.check_row();
    }
}

/// The place in "Add effect", what to type to find it, and the name and type of each effect
/// after the echo.
const OTHERS: [(usize, &[&str], &str, &str); 13] = [
    (
        1,
        &["Add a filter", "cutoff", "low pass", "sweep"],
        "Track filter",
        "freequency.filter",
    ),
    (
        2,
        &["Add a utility effect", "gain", "stereo", "mono"],
        "Utility",
        "freequency.utility",
    ),
    (
        3,
        &["Add a tone effect", "treble", "mids", "rumble"],
        "Tone",
        "freequency.tone",
    ),
    (
        4,
        // Not "room": a sound, Smoky Room, has it in its name and comes first.
        &["Add a reverb", "space", "ambience"],
        "Reverb",
        "freequency.reverb",
    ),
    (
        5,
        &["Add a crush effect", "bitcrusher", "lo-fi", "grit"],
        "Crush",
        "freequency.crush",
    ),
    (
        6,
        &["Add a drive effect", "distortion", "saturation", "fuzz"],
        "Drive",
        "freequency.drive",
    ),
    (
        7,
        &["Add a compressor", "squash", "punch", "glue", "dynamics"],
        "Compressor",
        "freequency.compressor",
    ),
    (
        8,
        &["Add a limiter", "maximise", "ceiling", "master"],
        "Limiter",
        "freequency.limiter",
    ),
    (
        9,
        &["Add an equaliser", "equaliser", "harsh", "bell", "notch"],
        "Equaliser",
        "freequency.equaliser",
    ),
    (
        10,
        &["Add Soften S", "de-esser", "deesser", "sibilance"],
        "Soften S",
        "freequency.soften_s",
    ),
    (
        11,
        &["Add a cloud", "granular", "grains"],
        "Cloud",
        "freequency.cloud",
    ),
    (12, &["Add a halo", "shimmer"], "Halo", "freequency.halo"),
    (
        13,
        &["Add a smear", "diffusion", "blur"],
        "Smear",
        "freequency.smear",
    ),
];

#[test]
fn other_effects_are_added_from_the_row_and_from_find() {
    for (item, words, name, kind) in OTHERS {
        for by in BOTH {
            let mut t = Test::with_effects(1);
            for (count, expected) in [(2, name.to_string()), (3, format!("{name} 2"))] {
                let before = t.studio.song().clone();
                t.add_kind(EFFECTS[item].1, by);
                assert_eq!(
                    (t.effects().len(), t.shown_place()),
                    (count, Some(count - 1))
                );
                assert_eq!(t.effects()[count - 1].1.kind(), kind);
                let row = &t.studio.sound_panel;
                let shown = row.shown_name(&t.studio.tree, Some(count - 1));
                assert_eq!(shown, (expected, true));
                assert!(t.undo());
                assert_eq!(*t.studio.song(), before);
                assert!(t.redo());
            }
        }
        for words in words {
            let mut t = Test::with_effects(0);
            t.shortcut('k');
            t.type_text(words);
            t.key(Key::Enter);
            let kinds: Vec<_> = t
                .effects()
                .iter()
                .map(|(_, e)| e.kind().to_owned())
                .collect();
            assert_eq!(kinds, [kind], "{words}");
        }
    }
}

#[test]
fn each_control_of_the_other_effects_works() {
    for (item, _, _, kind) in OTHERS {
        // Its dials are about one point at a time. See `equaliser_tests`.
        if kind == equaliser::ID {
            continue;
        }
        for by in BOTH {
            let mut t = Test::with_effects(0);
            t.add_kind(EFFECTS[item].1, by);
            let device = fq_devices::create(kind).unwrap().descriptor();
            let shown: Vec<_> = t.studio.sound_panel.controls().map(|(_, p)| p.id).collect();
            // What lets people hear only a part is a button, which songs never store.
            let listen = match kind {
                fq_devices::compressor::ID => Some(fq_devices::compressor::LISTEN),
                fq_devices::soften_s::ID => Some(fq_devices::soften_s::HEAR_WHAT_GOES),
                _ => None,
            };
            let parameters = device.parameters.iter().map(|p| p.id);
            let expected: Vec<_> = parameters.filter(|id| Some(*id) != listen).collect();
            assert_eq!(shown, expected);
            for (widget, is_dial) in t.controls() {
                let (before, value) = (t.studio.song().clone(), t.value_of(widget));
                // One that starts at its end can only go back.
                let id = t
                    .studio
                    .sound_panel
                    .controls()
                    .find(|(id, _)| *id == widget);
                let highest = id.unwrap().1.limit(f32::MAX);
                let is_full = highest == Some(value);
                match (is_dial, by) {
                    (true, Mouse) => t.turn(widget, if is_full { -30.0 } else { 30.0 }),
                    (true, Keyboard) => {
                        t.focus(widget);
                        t.key(if is_full { Key::Down } else { Key::Up });
                    }
                    (false, _) => t.pick(widget, usize::from(!is_full), by),
                }
                assert_ne!(t.value_of(widget), value);
                let after = t.studio.song().clone();
                assert_ne!(after, before);
                // The whole turn is one step.
                assert!(t.undo());
                assert_eq!((t.studio.song(), t.value_of(widget)), (&before, value));
                assert!(t.redo());
                assert_eq!(*t.studio.song(), after);
            }
        }
    }
}

#[test]
fn the_other_effects_are_the_same_after_saving_quitting_and_opening() {
    let folder = Folder::new();
    let render = |song: &Song| {
        let sound = crate::sound::instrument;
        fq_compiler::render_offline(
            song,
            &fq_compiler::Sounds::default(),
            0,
            sound,
            48_000,
            256,
            48_000,
        )
        .unwrap()
    };
    for (item, _, name, _) in OTHERS {
        let place = folder.join(&format!("{name}.echea"));
        let mut t = folder.start();
        t.resize((1280.0, 800.0));
        t.studio.run(ActionId::New, false, &mut t.text);
        t.click(60, 0);
        let plain = render(t.studio.song());
        t.show_sound_tab();
        t.add_kind(EFFECTS[item].1, Mouse);
        for (widget, is_dial) in t.controls() {
            if is_dial {
                t.turn(widget, 30.0);
            } else {
                t.pick(widget, 1, Mouse);
            }
        }
        let (song, sound) = (t.studio.song().clone(), render(t.studio.song()));
        assert!(sound != plain, "{name} is not heard");
        t.save_as(place.clone());
        t.quit();
        drop(t);
        let mut t = folder.start();
        t.open(place);
        assert!(*t.studio.song() == song);
        assert!(render(t.studio.song()) == sound);
    }
}

#[test]
fn no_words_of_the_other_effects_are_cut_in_the_smallest_window() {
    for (item, _, name, _) in OTHERS {
        let mut t = Test::with_effects(0);
        for _ in 0..2 {
            t.add_kind(EFFECTS[item].1, Mouse);
        }
        t.resize(crate::SMALLEST_WINDOW);
        let slot = t.slot(1)[0];
        let row = &t.studio.sound_panel;
        assert_eq!(
            row.shown_name(&t.studio.tree, Some(1)).0,
            format!("{name} 2")
        );
        t.reach(slot);
        t.words_fit(slot);
        // Every choice of a list, and a dial from end to end.
        for (widget, is_dial) in t.controls() {
            if is_dial {
                for up in [-5_000.0, 60.0, 5_000.0] {
                    t.turn(widget, up);
                    t.words_fit(widget);
                }
            } else {
                let list = t.studio.tree.get::<MenuButton>(widget);
                let count = list.map_or_else(
                    || t.studio.tree.children(widget).len(),
                    |list| list.items().len(),
                );
                for choice in 0..count {
                    // The whole of a wide card, which otherwise moves to where its keyboard
                    // starts as the press lands.
                    t.reach(slot);
                    t.pick(widget, choice, Mouse);
                    if t.studio.tree.get::<MenuButton>(widget).is_some() {
                        t.words_fit(widget);
                    }
                }
            }
        }
    }
}

#[test]
fn every_control_of_the_fullest_cards_works_in_the_smallest_window() {
    let kinds = [echo::ID, fq_devices::reverb::ID, fq_devices::drive::ID];
    for (kind, by) in kinds.into_iter().flat_map(|kind| BOTH.map(|by| (kind, by))) {
        let mut t = Test::with_effects(0);
        t.add_kind(kind, Mouse);
        t.resize(crate::SMALLEST_WINDOW);
        for (widget, is_dial) in t.controls() {
            let before = t.effects();
            t.reach(widget);
            assert!(t.is_visible(widget));
            // Some start at an end, and come back to it.
            let mut changes = 0;
            match (is_dial, by) {
                (true, Mouse) => {
                    for up in [-5_000.0, 60.0, 5_000.0] {
                        t.turn(widget, up);
                        t.words_fit(widget);
                        changes += usize::from(t.effects() != before);
                    }
                }
                (true, Keyboard) => {
                    t.focus(widget);
                    for key in [Key::Up, Key::Down, Key::Down] {
                        t.key(key);
                        t.words_fit(widget);
                        changes += usize::from(t.effects() != before);
                    }
                }
                (false, _) => {
                    let list = t.studio.tree.get::<MenuButton>(widget).unwrap();
                    for choice in 0..list.items().len() {
                        t.pick(widget, choice, by);
                        assert_eq!(t.value_of(widget), choice as f32);
                        t.words_fit(widget);
                        changes += usize::from(t.effects() != before);
                    }
                }
            }
            assert!(changes > 0);
        }
    }
}

#[test]
fn each_effects_card_fits_in_the_smallest_window() {
    for (name, kind) in EFFECTS {
        let mut t = Test::with_effects(0);
        t.resize((640.0, 420.0));
        t.studio.run(ActionId::AddEffect(kind), false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        let menu = t.studio.tree.rect(t.studio.sound_panel.menu(0));
        let title = t.studio.tree.rect(t.studio.sound_panel.name(Some(0)));
        assert!(
            title.x >= 0.0 && menu.x + menu.w <= 640.0,
            "{name}: {title:?} {menu:?}"
        );
        let controls = t.studio.sound_panel.controls();
        let controls: Vec<_> = controls.map(|(id, p)| (id, p.name.clone())).collect();
        for (id, control) in controls {
            // The filter shows its types as icons.
            let is_type = kind == fq_devices::filter::ID && control == "Type";
            assert!(is_type || t.is_visible(id), "{name}: {control}");
        }
    }
}

#[test]
fn a_ready_made_setting_sets_the_dials_in_one_step() {
    for (item, kind) in EFFECTS.into_iter().map(|e| e.1).enumerate() {
        // These have their settings in the menu. See `filter_tests` and `equaliser_tests`.
        if [filter::ID, equaliser::ID].contains(&kind) {
            continue;
        }
        let presets = effect_presets(kind);
        for by in BOTH {
            let mut t = Test::with_effects(0);
            t.add_kind(EFFECTS[item].1, by);
            let list = t.studio.sound_panel.settings(0);
            assert_eq!(t.value_of(list), 0.0, "{kind}");
            for (place, preset) in presets.iter().enumerate().skip(1) {
                let before = t.studio.song().clone();
                t.studio.history.end_step();
                t.pick(list, place, by);
                assert_eq!(t.value_of(list), place as f32);
                let sound = t.effects()[0].1.sound().clone();
                let controls = t.studio.sound_panel.controls();
                let controls: Vec<_> = controls.map(|(id, p)| (id, p.clone())).collect();
                for (widget, parameter) in controls {
                    let mut values = preset.values.iter();
                    let listed = values.find(|(id, _)| *id == parameter.id);
                    let stored = sound.control(ControlId(parameter.id.0));
                    assert_eq!(stored, listed.map(|(_, value)| *value), "{}", preset.name);
                    let expected = listed.map_or(parameter.default_value(), |(_, value)| *value);
                    let shown = t.value_of(widget);
                    assert!((shown - expected).abs() < 0.01, "{}: {shown}", preset.name);
                }
                let after = t.studio.song().clone();
                assert!(t.undo());
                assert_eq!(*t.studio.song(), before, "{kind}: {}", preset.name);
                assert!(t.redo());
                assert_eq!(*t.studio.song(), after);
            }
        }
    }
}

#[test]
fn a_dial_keeps_the_settings_name_and_goes_back_to_its_value() {
    let mut t = Test::with_effects(1);
    let list = t.studio.sound_panel.settings(0);
    t.pick(list, 1, Mouse);
    let repeats = t
        .studio
        .sound_panel
        .controls()
        .find(|c| c.1.id == echo::REPEATS);
    let repeats = repeats.unwrap().0;
    let of_setting = t.value_of(repeats);
    t.studio.history.end_step();
    t.turn(repeats, 40.0);
    assert_ne!(t.value_of(repeats), of_setting);
    assert_eq!(t.value_of(list), 1.0);
    // The same name again puts its values back.
    t.studio.history.end_step();
    t.pick(list, 1, Mouse);
    assert_eq!(t.value_of(repeats), of_setting);
}

#[test]
fn a_setting_is_the_same_after_saving_quitting_and_opening() {
    let folder = Folder::new();
    let place = folder.join("Setting.echea");
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.studio.run(ActionId::New, false, &mut t.text);
    t.show_sound_tab();
    t.add_echo(Mouse);
    let list = t.studio.sound_panel.settings(0);
    t.pick(list, 3, Mouse);
    let song = t.studio.song().clone();
    t.save_as(place.clone());
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.open(place);
    assert!(*t.studio.song() == song);
    let list = t.studio.sound_panel.settings(0);
    assert_eq!(t.value_of(list), 3.0);
}

#[test]
fn every_settings_name_fits_in_the_smallest_window() {
    for (item, (name, kind)) in EFFECTS.into_iter().enumerate() {
        // These have their settings in the menu. See `filter_tests` and `equaliser_tests`.
        if [filter::ID, equaliser::ID].contains(&kind) {
            continue;
        }
        let mut t = Test::with_effects(0);
        t.add_kind(EFFECTS[item].1, Mouse);
        t.resize(crate::SMALLEST_WINDOW);
        let list = t.studio.sound_panel.settings(0);
        for place in 0..effect_presets(kind).len() {
            t.pick(list, place, Keyboard);
            t.reach(list);
            assert!(t.is_visible(list), "{name}");
            t.words_fit(list);
            let title = t.slot(0)[0];
            t.reach(title);
            t.words_fit(title);
        }
    }
}

impl Test {
    /// What a meter shows, after the studio has followed the sound.
    fn level(&mut self, place: Option<usize>) -> ([f32; 2], bool) {
        let meter = self.studio.sound_panel.meter(place);
        self.studio.tree.get::<Level>(meter).unwrap().shown()
    }
}

#[test]
fn the_meters_show_the_sound_after_each_device() {
    let mut t = Test::with_effects(1);
    t.command_shift_k();
    t.play('a');
    t.wait(9_600);
    for place in [None, Some(0)] {
        let ([left, right], marked) = t.level(place);
        assert!(left > 0.01 && right > 0.01, "{place:?}: {left} {right}");
        assert!(!marked);
    }
    assert_eq!(t.studio.wake(), Wake::NextFrame);
    // Once it is quiet, the bars come to rest, and no more frames are asked for.
    t.lift('a');
    t.wait(480_000);
    for _ in 0..150 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        t.studio.update();
    }
    assert!(!t.studio.sound_panel.levels_move(&t.studio.tree));
    assert_ne!(t.studio.wake(), Wake::NextFrame);
    t.play('a');
    t.wait(9_600);
    // Another tab measures nothing, and nothing moves.
    t.studio.run(ActionId::ShowNotes, false, &mut t.text);
    t.wait(9_600);
    assert_eq!(t.level(None).0, [0.0; 2]);
    assert!(!t.studio.sound_panel.levels_move(&t.studio.tree));
}

#[test]
fn a_meter_that_reached_full_level_is_cleared_by_mouse_or_keyboard() {
    for by in BOTH {
        let mut t = Test::with_effects(0);
        t.add_kind(utility::ID, Mouse);
        let id = t.effects()[0].0;
        let level = ControlId(fq_devices::utility::LEVEL.0);
        t.studio.apply(Command::SetControl(id, level, Some(24.0)));
        t.command_shift_k();
        t.play('a');
        t.wait(9_600);
        t.lift('a');
        t.wait(96_000);
        assert!(!t.level(None).1, "the instrument is not too loud");
        assert!(t.level(Some(0)).1);
        t.studio.layout(t.size, &mut t.text);
        let meter = t.studio.sound_panel.meter(Some(0));
        t.press_it(meter, by);
        assert!(!t.level(Some(0)).1);
    }
}

#[test]
fn every_meter_shows_in_the_smallest_window() {
    for (item, (name, _)) in EFFECTS.into_iter().enumerate() {
        let mut t = Test::with_effects(0);
        t.add_kind(EFFECTS[item].1, Mouse);
        t.resize(crate::SMALLEST_WINDOW);
        for place in [None, Some(0)] {
            let meter = t.studio.sound_panel.meter(place);
            t.reach(meter);
            let rect = t.studio.tree.rect(meter);
            assert!(rect.h >= 56.0, "{name}: {rect:?}");
            assert!(t.is_visible(meter), "{name}: {rect:?}");
        }
    }
}

/// Two echoes and a filter, with the sound tab open.
fn three_effects() -> Test {
    let mut t = Test::with_effects(2);
    t.add_kind(filter::ID, Mouse);
    t
}

/// A point of the top line of the card at this place.
fn on_card(t: &mut Test, place: usize) -> [f32; 2] {
    let [_, name, _] = t.slot(place);
    t.reach(name);
    t.middle(name)
}

#[test]
fn duplicating_puts_a_copy_after_the_effect_and_shows_it_as_one_step() {
    for by in BOTH {
        let mut t = three_effects();
        let first = t.effects()[0].0;
        let amount = ControlId(echo::AMOUNT.0);
        t.studio
            .apply(Command::SetControl(first, amount, Some(71.0)));
        t.studio.apply(Command::SwitchEffect(first, false));
        t.studio.history.end_step();
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        let before = t.studio.song().clone();
        let old = t.effects();
        t.do_to(0, DUPLICATE, by);
        let now = t.effects();
        assert_eq!(now.len(), 4, "{by:?}");
        assert_eq!([&now[0], &now[2], &now[3]], [&old[0], &old[1], &old[2]]);
        assert_eq!(now[1].1, old[0].1, "the same settings, and off");
        assert!(old.iter().all(|(id, _)| *id != now[1].0));
        assert_eq!(t.shown_place(), Some(1), "it shows the copy");
        // Changing one leaves the other as it was.
        t.studio.history.end_step();
        t.studio
            .apply(Command::SetControl(now[1].0, amount, Some(12.0)));
        assert_eq!(t.effects()[0], old[0]);
        t.studio.history.end_step();
        t.studio
            .apply(Command::SetControl(first, amount, Some(33.0)));
        assert_eq!(t.effects()[1].1.sound().control(amount), Some(12.0));
        assert!(t.undo());
        assert!(t.undo());
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before, "one step");
    }
}

#[test]
fn saving_and_opening_keeps_an_effect_and_its_copy() {
    let folder = Folder::new();
    let mut t = with_an_echo(folder.start());
    t.size = Size::new(1280.0, 800.0);
    t.show_sound_tab();
    t.do_to(0, DUPLICATE, Mouse);
    let song = t.studio.song().clone();
    t.save_as(folder.join("Two.echea"));
    t.open(folder.join("Two.echea"));
    assert_eq!(*t.studio.song(), song);
    assert_eq!(t.effects().len(), 2);
    assert_eq!(t.effects()[0].1, t.effects()[1].1);
}

#[test]
fn a_full_track_cannot_duplicate() {
    let mut t = Test::with_effects(Track::MOST_EFFECTS - 1);
    t.do_to(0, DUPLICATE, Mouse);
    assert_eq!(t.effects().len(), Track::MOST_EFFECTS);
    let [_, _, menu] = t.slot(0);
    let items = t.studio.tree.get::<MenuButton>(menu).unwrap().items();
    assert!(items[DUPLICATE].is_disabled());
    let action = ActionId::Effect(crate::effect_row::Choice::Duplicate);
    assert_eq!(t.studio.refusal(action), Some(crate::effect_row::FULL));
}

#[test]
fn find_has_duplicate_effect() {
    let mut t = Test::with_effects(1);
    let action = ActionId::Effect(crate::effect_row::Choice::Duplicate);
    assert_eq!(t.studio.name_of(action), "Duplicate effect");
    t.studio.run(action, false, &mut t.text);
    assert_eq!(t.effects().len(), 2);
    assert_eq!(t.shown_place(), Some(1));
}

#[test]
fn the_menu_of_an_effects_card() {
    let mut t = three_effects();
    let before = t.studio.song().clone();
    for (place, faint_earlier, faint_later) in
        [(0, true, false), (1, false, false), (2, false, true)]
    {
        let point = on_card(&mut t, place);
        t.secondary(point);
        let faint = |name: &str, faint| match faint {
            true => format!("({name})"),
            false => name.to_owned(),
        };
        assert_eq!(
            names(&t),
            [
                "Turn off".to_owned(),
                "Hear the change".to_owned(),
                "Duplicate".to_owned(),
                "-".to_owned(),
                "Copy".to_owned(),
                "Copy all effects".to_owned(),
                "(Paste effect)".to_owned(),
                "-".to_owned(),
                faint("Move earlier", faint_earlier),
                faint("Move later", faint_later),
                "-".to_owned(),
                "Remove".to_owned(),
            ]
        );
        t.key(Key::Escape);
        assert!(t.context().is_empty());
    }
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.shown_place(), Some(2), "nothing was chosen");
}

#[test]
fn the_items_of_an_effects_menu_do_what_its_own_menu_does() {
    let items = [
        ("Turn off", SWITCH),
        ("Duplicate", DUPLICATE),
        ("Move earlier", EARLIER),
        ("Move later", LATER),
        ("Remove", REMOVE),
    ];
    for (name, item) in items {
        let mut menu = three_effects();
        let before = menu.studio.song().clone();
        let point = on_card(&mut menu, 1);
        menu.secondary(point);
        assert_eq!(*menu.studio.song(), before, "opening changes nothing");
        menu.choose_context(name);
        let mut plain = three_effects();
        plain.do_to(1, item, Mouse);
        assert_eq!(menu.studio.song(), plain.studio.song(), "{name}");
        assert_eq!(menu.shown_place(), plain.shown_place(), "{name}");
        assert!(menu.undo());
        assert_eq!(*menu.studio.song(), before, "{name}: one step");
    }
}

#[test]
fn an_effect_that_is_off_can_be_turned_on_from_its_menu() {
    let mut t = Test::with_effects(1);
    t.do_to(0, SWITCH, Mouse);
    let point = on_card(&mut t, 0);
    t.secondary(point);
    t.choose_context("Turn on");
    assert!(t.effects()[0].1.is_on());
}

#[test]
fn a_right_click_on_a_dial_opens_the_cards_menu() {
    let mut t = Test::with_effects(1);
    let dial = t.studio.sound_panel.controls().next().unwrap().0;
    t.reach(dial);
    let before = t.studio.song().clone();
    let point = t.middle(dial);
    t.secondary(point);
    assert_eq!(names(&t)[0], "Turn off");
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_instruments_card_has_no_menu() {
    let mut t = Test::with_effects(1);
    let name = t.studio.sound_panel.name(None);
    t.reach(name);
    let point = t.middle(name);
    t.secondary(point);
    assert!(t.context().is_empty());
}

mod arpeggiator_tests;
mod change_tests;
mod equaliser_tests;
mod filter_tests;
mod synth_tests;

#[test]
fn a_full_song_takes_no_more_echoes_or_reverbs() {
    let mut t = Test::new();
    let chosen = t.studio.tracks.chosen;
    // A drum rack whose pads hold all but one of them.
    let song = t.studio.song();
    let (rack, device) = (song.new_track_id(), song.new_device_id());
    let track = Track::new(song.new_track_info(), device).with_kind(Track::RACK);
    t.studio.apply(Command::AddTrack(rack, 1, Box::new(track)));
    for i in 0..Song::MOST_ECHOES_AND_REVERBS - 1 {
        let song = t.studio.song();
        if i % Track::MOST_EFFECTS == 0 {
            let info = PadInfo {
                note: (i / Track::MOST_EFFECTS) as u8,
                name: "Pad".into(),
                color: 1,
                volume_db: 0.0,
                pan: 0.0,
                muted: false,
                cut_by: Default::default(),
            };
            let (pad, device) = (song.new_pad_id(), song.new_device_id());
            let new = Box::new(Pad::new(info, device));
            t.studio.apply(Command::AddPad(rack, pad, new));
        }
        let song = t.studio.song();
        let pads = song.track(rack).unwrap().pads();
        let pad = pads.last().unwrap().0;
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(echo::ID));
        t.studio
            .apply(Command::AddEffect(Chain::Pad(pad), id, 0, effect));
    }
    assert_eq!(t.studio.tracks.chosen, chosen);
    let add = ActionId::AddEffect(reverb::ID);
    assert_eq!(t.studio.refusal(add), None);
    t.studio.run(add, false, &mut t.text);
    assert_eq!(t.studio.song().echoes_and_reverbs(), 128);
    assert_eq!(t.effects().len(), 1);

    // Neither another nor a copy, but any other effect.
    let full = Some(effect_row::SONG_FULL);
    assert_eq!(t.studio.refusal(add), full);
    assert_eq!(t.studio.refusal(ActionId::AddEffect(echo::ID)), full);
    let duplicate = ActionId::Effect(effect_row::Choice::Duplicate);
    assert_eq!(t.studio.refusal(duplicate), full);
    t.studio.run(add, false, &mut t.text);
    t.studio.run(duplicate, false, &mut t.text);
    assert_eq!(t.effects().len(), 1);
    assert_eq!(t.studio.refusal(ActionId::AddEffect(filter::ID)), None);
}

/// The cards of a row of three echoes, drawn where things may move.
fn moving_cards() -> (Test, std::time::Instant) {
    let mut t = Test::with_effects(3);
    let start = std::time::Instant::now();
    t.studio.set_motion(Motion::Full);
    draw_in(&mut t, start);
    (t, start)
}

#[test]
fn cards_slide_into_the_place_of_a_removed_one() {
    let (mut t, start) = moving_cards();
    let second_card = t.studio.tree.rect(t.studio.sound_panel.card(1)).x;
    let first = t.ids_in_row()[0];
    t.studio.apply(Command::RemoveEffect(first));
    draw_in(&mut t, start);
    // The echo that was second is now first, and still drawn where it was.
    let left = t.studio.sound_panel.card(0);
    let [x, y] = t.studio.tree.drawn_offset(left);
    assert_eq!((t.studio.tree.rect(left).x + x, y), (second_card, 0.0));
    draw_in(&mut t, start + std::time::Duration::from_millis(220));
    assert_eq!(t.studio.tree.drawn_offset(left), [0.0, 0.0]);
}

#[test]
fn an_added_card_fades_in_and_a_moved_one_slides() {
    let (mut t, start) = moving_cards();
    let [first, second, _] = t.ids_in_row()[..] else {
        panic!("three echoes");
    };
    t.studio.apply(Command::MoveEffect(first, 1));
    draw_in(&mut t, start);
    let moved = t.studio.sound_panel.card(1);
    assert!(t.studio.tree.drawn_offset(moved)[0] < 0.0);
    draw_in(&mut t, start + std::time::Duration::from_millis(220));
    let drawn = |t: &Test, place| {
        let card = t.studio.sound_panel.card(place);
        t.studio.tree.rect(card).x + t.studio.tree.drawn_offset(card)[0]
    };
    let before: Vec<_> = (0..3).map(|place| drawn(&t, place)).collect();
    let (track, id) = (t.studio.tracks.chosen, t.studio.song().new_device_id());
    let echo = Box::new(Effect::new(echo::ID));
    t.studio
        .apply(Command::AddEffect(Chain::Track(track), id, 0, echo));
    draw_in(&mut t, start + std::time::Duration::from_millis(220));
    assert_ne!(second, id);
    let new = t.studio.sound_panel.card(0);
    assert_eq!(t.studio.tree.drawn_opacity(new), 0.0);
    // Each of the others sets out from where it was on the screen.
    let after: Vec<_> = (1..4).map(|place| drawn(&t, place)).collect();
    assert_eq!(after, before);
}

#[test]
fn resizing_the_window_slides_no_cards() {
    let (mut t, start) = moving_cards();
    for height in [512.0, 420.0, 800.0] {
        t.size = Size::new(1280.0, height);
        draw_in(&mut t, start);
        for place in 0..3 {
            let card = t.studio.sound_panel.card(place);
            assert_eq!(t.studio.tree.drawn_offset(card), [0.0; 2], "{height}");
            assert_eq!(t.studio.tree.drawn_opacity(card), 1.0, "{height}");
        }
    }
}

#[test]
fn choosing_another_track_slides_no_cards() {
    let (mut t, start) = moving_cards();
    t.add_track();
    draw_in(&mut t, start);
    t.click_on(t.row(0)[0]);
    draw_in(&mut t, start);
    let card = t.studio.sound_panel.card(0);
    assert_eq!(t.studio.tree.drawn_offset(card), [0.0, 0.0]);
}

/// Draws a frame at this time in this test's window.
fn draw_in(t: &mut Test, now: std::time::Instant) {
    t.studio.set_time(now);
    t.studio.layout(t.size, &mut t.text);
    t.studio.paint(&mut Scene::default());
}

#[test]
fn an_effects_dials_travel_when_several_change_at_once() {
    let (mut t, start) = moving_cards();
    let effect = t.studio.sound_panel.chosen().expect("an echo is chosen");
    let hands = |t: &mut Test, after: u64| {
        draw_in(t, start + std::time::Duration::from_millis(after));
        let dials = t.controls().into_iter();
        let dials = dials
            .filter(|(id, _)| t.is_visible(*id))
            .collect::<Vec<_>>();
        let dials = dials.into_iter();
        let hands = dials.filter_map(|(id, _)| Some(t.studio.tree.get::<Dial>(id)?.hand()));
        hands.collect::<Vec<_>>()
    };
    let before = hands(&mut t, 0);
    for (control, value) in [(echo::REPEATS, 80.0), (echo::AMOUNT, 90.0)] {
        let control = ControlId(control.0);
        // Both at once, so that the card is shown them together.
        let command = Command::SetControl(effect, control, Some(value));
        t.studio.history.apply(command).expect("it fits");
    }
    t.studio.show_song();
    assert_eq!(hands(&mut t, 0), before);
    assert_ne!(hands(&mut t, 250), before);
}

#[test]
fn the_outline_of_add_effect_goes_with_its_button() {
    let (mut t, start) = moving_cards();
    // In a low window the button follows the last card.
    t.size = Size::new(1280.0, 512.0);
    draw_in(&mut t, start);
    let [_, add] = t.studio.sound_panel.add_panel();
    let outline = |t: &mut Test| {
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        let center = t.studio.tree.rect(add).x + t.studio.tree.drawn_offset(add)[0];
        let center = center + t.studio.tree.rect(add).w / 2.0;
        scene.items().find_map(|(item, _)| match item {
            Primitive::Quad {
                rect, fill, border, ..
            } if *fill == Color::TRANSPARENT
                && *border == 1.0
                && rect.x < center
                && center < rect.x + rect.w
                && rect.h > 100.0 =>
            {
                Some(rect.x - t.studio.tree.rect(add).x - t.studio.tree.drawn_offset(add)[0])
            }
            _ => None,
        })
    };
    let at_rest = outline(&mut t).expect("it has an outline");
    let first = t.ids_in_row()[0];
    t.studio.apply(Command::RemoveEffect(first));
    draw_in(&mut t, start);
    assert!(t.studio.tree.drawn_offset(add)[0] > 0.0);
    assert_eq!(outline(&mut t), Some(at_rest));
}

#[test]
fn a_panel_of_the_synth_makes_room_when_added_removed_and_brought_back() {
    let (mut t, start) = moving_cards();
    let slide = crate::synth_panels::Panel::Slide;
    let echo = t.studio.sound_panel.card(0);
    let settled = |t: &mut Test, n: u32| {
        draw_in(t, start + std::time::Duration::from_millis(220) * n);
    };
    let moves = |t: &Test| t.studio.tree.drawn_offset(echo)[0] != 0.0;
    t.studio.run(ActionId::AddPanel(slide), false, &mut t.text);
    settled(&mut t, 0);
    let panel = t.studio.sound_panel.synth().panel(slide).card;
    assert_eq!(t.studio.tree.drawn_opacity(panel), 0.0);
    assert!(moves(&t), "the echo makes room");
    settled(&mut t, 1);
    assert!(!moves(&t));
    t.undo();
    settled(&mut t, 1);
    assert!(moves(&t), "the echo closes the gap");
    settled(&mut t, 2);
    t.studio.run(ActionId::Redo, false, &mut t.text);
    settled(&mut t, 2);
    assert_eq!(t.studio.tree.drawn_opacity(panel), 0.0);
    assert!(moves(&t));
}
