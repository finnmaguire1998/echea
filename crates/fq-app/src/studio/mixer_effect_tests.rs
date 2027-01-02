//! Uses the lists of effects in the Mixer as a person would.

use fq_model::{Chain, Effect, TrackId};
use fq_ui::{menu::MenuButton, tree::Modifiers};

use super::{tests::Test, *};
use crate::{
    mixer_effects::{FxIds, Name},
    windows::Place,
};

const COMMAND: Modifiers = Modifiers {
    command: true,
    word: false,
    shift: false,
    control: false,
};
const TALL: (f32, f32) = (1280.0, 800.0);
const LOW: (f32, f32) = crate::SMALLEST_WINDOW;

impl Test {
    /// Three tracks called A, B and C, with B chosen, and a tall Mixer open.
    fn fx_mixing() -> Self {
        let mut t = Self::with_three();
        t.resize(TALL);
        t.show_mixer();
        t
    }

    fn fx(&self, place: usize) -> FxIds {
        self.studio.mixer.strip(place).effects
    }

    fn track_id(&self, place: usize) -> TrackId {
        self.studio.song().tracks().nth(place).unwrap().0
    }

    /// Gives a track these effects without touching what is chosen.
    fn fx_give(&mut self, place: usize, kinds: &[&str]) {
        for kind in kinds {
            let track = self.track_id(place);
            let there = self.studio.song().track(track).unwrap().effects().count();
            let id = self.studio.song().new_device_id();
            let effect = Box::new(Effect::new(*kind));
            let add = Command::AddEffect(Chain::Track(track), id, there, effect);
            assert!(self.studio.change_sound(vec![add]));
        }
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// The kind of each effect of a track, with "off" after those that are off.
    fn row_of(&self, place: usize) -> Vec<String> {
        let track = self.studio.song().track(self.track_id(place)).unwrap();
        let effects = track.effects().map(|(_, effect)| {
            let kind = effect.kind().rsplit('.').next().unwrap().to_owned();
            if effect.is_on() { kind } else { kind + " off" }
        });
        effects.collect()
    }

    fn line_text(&self, place: usize, line: usize) -> String {
        let name = self.studio.tree.get::<Name>(self.fx(place).names[line]);
        name.unwrap().text().to_owned()
    }

    fn label_of(&self, id: WidgetId) -> String {
        let menu = self.studio.tree.get::<MenuButton>(id).unwrap();
        menu.shown()[0].to_owned()
    }

    /// Opens a menu with the keyboard and chooses the item with these words.
    fn fx_pick(&mut self, menu: WidgetId, words: &str) {
        let items = self.studio.tree.get::<MenuButton>(menu).unwrap().items();
        let item = items.iter().position(|item| item.label() == words);
        let item = item.unwrap_or_else(|| panic!("no {words:?} in {items:?}"));
        self.focus_by_key(menu);
        self.key(Key::Enter);
        self.key(Key::Home);
        for _ in 0..item {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
    }

    fn fx_key(&mut self, key: Key, modifiers: Modifiers) {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }

    /// Drags the name on this line of a strip to a point, and lets go.
    fn drag_name(&mut self, place: usize, line: usize, to: [f32; 2]) {
        let from = self.middle(self.fx(place).names[line]);
        self.down(from);
        self.send(Event::PointerMove { point: to });
        self.send(Event::PointerUp { point: to });
    }
}

fn tone() -> &'static str {
    fq_devices::tone::ID
}
fn echo() -> &'static str {
    fq_devices::echo::ID
}
fn utility() -> &'static str {
    fq_devices::utility::ID
}

#[test]
fn a_strip_names_its_effects_in_order_above_the_pan() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo(), tone(), echo()]);
    assert_eq!(
        [0, 1, 2].map(|line| t.line_text(0, line)),
        ["Echo", "Tone", "Echo 2"]
    );
    let pan = t.studio.mixer.strip(0).pan;
    for line in 0..3 {
        let [dot, name] = [t.fx(0).dots[line], t.fx(0).names[line]];
        assert!(t.is_visible(dot) && t.is_visible(name));
        assert!(t.studio.tree.rect(name).y < t.studio.tree.rect(pan).y);
    }
    assert!(!t.is_visible(t.fx(0).names[3]));
    assert!(!t.is_visible(t.fx(0).more));
    assert!(t.is_visible(t.fx(0).add));
    assert!(t.is_visible(t.fx(1).add), "a track without effects");
    assert!(!t.is_visible(t.fx(0).fold));
}

#[test]
fn more_than_four_effects_are_behind_a_menu() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo(), tone(), utility(), echo(), tone(), echo()]);
    let more = t.fx(0).more;
    assert!(t.is_visible(more));
    assert_eq!(t.label_of(more), "+2 more");
    t.fx_pick(more, "Echo 3");
    t.choose_context("Turn off");
    assert_eq!(t.row_of(0)[5], "echo off");
    assert_eq!(t.chosen_track(), 1, "and the Mixer stays");
    t.fx_pick(t.fx(0).more, "Tone 2");
    t.choose_context("Open");
    assert_eq!(t.chosen_track(), 0);
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
}

#[test]
fn the_dot_turns_an_effect_off_and_on_as_one_step_each() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo(), tone()]);
    t.click_on(t.fx(0).dots[1]);
    assert_eq!(t.row_of(0), ["echo", "tone off"]);
    assert_eq!(t.chosen_track(), 1, "no other track is chosen");
    t.click_on(t.fx(0).dots[1]);
    assert_eq!(t.row_of(0), ["echo", "tone"]);
    t.undo();
    assert_eq!(t.row_of(0), ["echo", "tone off"]);
}

#[test]
fn a_press_on_a_name_opens_its_card_on_the_sound_tab() {
    let mut t = Test::fx_mixing();
    t.fx_give(2, &[echo(), tone()]);
    t.click_on(t.fx(2).names[1]);
    assert_eq!(t.chosen_track(), 2);
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
    assert_eq!(t.studio.chosen_effect(), Some(1));
}

#[test]
fn a_name_dragged_up_changes_the_order_as_the_sound_tab_would() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo(), tone(), utility()]);
    let top = t.middle(t.fx(0).names[0]);
    t.drag_name(0, 2, top);
    assert_eq!(t.row_of(0), ["utility", "echo", "tone"]);
    t.undo();
    assert_eq!(t.row_of(0), ["echo", "tone", "utility"]);
}

#[test]
fn a_name_dragged_to_another_strip_moves_and_with_option_is_copied() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo(), tone()]);
    let other = t.middle(t.studio.mixer.strip(2).fader);
    let from = t.middle(t.fx(0).names[0]);
    t.down(from);
    t.send(Event::PointerMove { point: other });
    assert_eq!(t.studio.mixer_label(), Some("Move Echo to C"));
    t.send(Event::ModifiersChanged(Modifiers {
        word: true,
        ..Modifiers::default()
    }));
    assert_eq!(t.studio.mixer_label(), Some("Copy Echo to C"));
    t.send(Event::ModifiersChanged(Modifiers::default()));
    t.send(Event::PointerUp { point: other });
    assert_eq!(t.studio.mixer_label(), None);
    assert_eq!(
        (t.row_of(0), t.row_of(2)),
        (vec!["tone".into()], vec!["echo".into()])
    );
    t.undo();
    assert_eq!(t.row_of(0), ["echo", "tone"]);
    assert!(t.row_of(2).is_empty());

    t.down(from);
    t.send(Event::ModifiersChanged(Modifiers {
        word: true,
        ..Modifiers::default()
    }));
    t.send(Event::PointerMove { point: other });
    t.send(Event::PointerUp { point: other });
    assert_eq!(t.row_of(0), ["echo", "tone"]);
    assert_eq!(t.row_of(2), ["echo"]);
}

#[test]
fn a_drag_let_go_outside_the_strips_changes_nothing() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo(), tone()]);
    t.drag_name(0, 0, [2.0, 2.0]);
    assert_eq!(t.row_of(0), ["echo", "tone"]);
}

#[test]
fn a_full_track_takes_no_more_and_says_why() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo()]);
    t.fx_give(2, &[tone(); 8]);
    let full = t.middle(t.studio.mixer.strip(2).fader);
    let from = t.middle(t.fx(0).names[0]);
    t.down(from);
    t.send(Event::PointerMove { point: full });
    assert_eq!(t.studio.mixer_label(), Some(crate::effect_row::FULL));
    t.send(Event::PointerUp { point: full });
    assert_eq!(t.row_of(0), ["echo"]);
    assert_eq!(t.row_of(2).len(), 8);
    t.fx_pick(t.fx(2).add, "Echo");
    assert_eq!(t.row_of(2).len(), 8);
    assert_eq!(t.status(), crate::effect_row::FULL);
}

#[test]
fn plus_adds_an_effect_to_that_track() {
    let mut t = Test::fx_mixing();
    t.fx_pick(t.fx(0).add, "Echo");
    t.fx_pick(t.fx(0).add, "Tone");
    assert_eq!(t.row_of(0), ["echo", "tone"]);
    assert_eq!(t.chosen_track(), 1);
    t.undo();
    assert_eq!(t.row_of(0), ["echo"]);
}

#[test]
fn keys_open_switch_and_move_an_effect() {
    let mut t = Test::fx_mixing();
    t.fx_give(1, &[echo(), tone()]);
    t.focus_by_key(t.studio.mixer.name(1));
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.fx(1).dots[0]));
    t.key(Key::Enter);
    assert_eq!(t.row_of(1), ["echo off", "tone"]);
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.fx(1).names[0]));
    t.fx_key(Key::Down, COMMAND);
    assert_eq!(t.row_of(1), ["tone", "echo off"]);
    assert_eq!(t.focused(), Some(t.fx(1).names[1]), "the keys follow it");
    t.fx_key(Key::Right, COMMAND);
    assert_eq!(t.row_of(1), ["tone"]);
    assert_eq!(t.row_of(2), ["echo off"]);
    assert_eq!(t.focused(), Some(t.fx(2).names[0]));
    t.fx_key(
        Key::Left,
        Modifiers {
            word: true,
            ..COMMAND
        },
    );
    assert_eq!(t.row_of(1), ["tone", "echo off"]);
    assert_eq!(t.row_of(2), ["echo off"]);
    t.key(Key::Enter);
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
}

#[test]
fn a_low_window_folds_the_list_and_takes_no_height_from_the_volumes() {
    let mut t = Test::with_three();
    t.resize(LOW);
    t.show_mixer();
    let strip = t.studio.mixer.strip(0);
    let main = t.studio.mixer.main();
    // What they were before the strips had effects.
    let before = t.studio.tree.rect(t.studio.mixer.area()).h - 74.0 - 36.0;
    for id in [strip.fader, strip.meter, main.fader, main.meter] {
        assert_eq!(t.studio.tree.rect(id).h, before);
    }
    assert_eq!(
        t.studio.tree.rect(strip.fader).y,
        t.studio.tree.rect(main.fader).y
    );
    assert_eq!(t.label_of(t.fx(0).fold), "+ Effect");
    t.fx_give(0, &[echo(), tone(), utility()]);
    let fold = t.fx(0).fold;
    assert_eq!(t.label_of(fold), "3 effects");
    assert!(t.is_visible(fold));
    assert!(!t.is_visible(t.fx(0).names[0]) && !t.is_visible(t.fx(0).add));
    t.fx_pick(fold, "Tone");
    t.choose_context("Turn off");
    assert_eq!(t.row_of(0), ["echo", "tone off", "utility"]);
    t.fx_pick(t.fx(0).fold, "Add Echo");
    assert_eq!(t.row_of(0).len(), 4);
    t.fx_pick(t.fx(0).fold, "Echo 2");
    t.choose_context("Open");
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
}

#[test]
fn the_list_works_in_the_mixers_own_window() {
    let mut t = Test::with_three();
    t.resize(TALL);
    t.studio.toggle_window(Place::Mixer, &mut t.text);
    let (w, h) = Place::Mixer.first_size();
    t.studio.set_window_size(Place::Mixer, Size::new(w, h));
    t.studio.set_front(Place::Mixer, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.fx_give(0, &[echo(), tone()]);
    assert!(t.is_visible(t.fx(0).dots[0]), "it has room for the lines");
    t.click_on(t.fx(0).dots[0]);
    assert_eq!(t.row_of(0), ["echo off", "tone"]);
}

#[test]
fn the_effect_on_notes_stays_first_and_only_goes_to_a_synth() {
    let mut t = Test::fx_mixing();
    let arpeggiator = crate::effect_row::ON_NOTES.1;
    t.fx_give(0, &[arpeggiator, echo()]);
    let top = t.middle(t.fx(0).names[0]);
    t.drag_name(0, 1, top);
    assert_eq!(t.row_of(0), ["arpeggiator", "echo"]);
    let below = t.middle(t.fx(0).names[1]);
    t.drag_name(0, 0, below);
    assert_eq!(t.row_of(0), ["arpeggiator", "echo"]);
    t.fx_give(2, &[arpeggiator]);
    let other = t.middle(t.studio.mixer.strip(2).fader);
    let from = t.middle(t.fx(0).names[0]);
    t.down(from);
    t.send(Event::PointerMove { point: other });
    let refused = crate::studio::effects::HAS_NOTES;
    assert_eq!(t.studio.mixer_label(), Some(refused));
    t.send(Event::PointerUp { point: other });
    assert_eq!(t.row_of(0), ["arpeggiator", "echo"]);
}

/// Run with `cargo test --release -p fq-app -- --ignored --nocapture time_of_the_mixer`.
#[test]
#[ignore = "it measures time"]
fn time_of_the_mixer_with_16_strips() {
    let mut t = Test::new();
    while t.studio.song().tracks().count() < fq_model::Song::MOST_TRACKS {
        t.studio.run(
            ActionId::AddTrack(fq_model::Track::SYNTH),
            false,
            &mut t.text,
        );
    }
    let ids: Vec<_> = t.studio.song().tracks().map(|(id, _)| id).collect();
    for id in ids {
        for place in 0..8 {
            let new = t.studio.song().new_device_id();
            let effect = Box::new(Effect::new(fq_devices::utility::ID));
            let add = Command::AddEffect(Chain::Track(id), new, place, effect);
            assert!(t.studio.change_sound(vec![add]));
        }
    }
    // Wide enough for every strip to be in sight.
    for size in [(1600.0, 900.0), (640.0, 420.0)] {
        t.resize(size);
        if !t.studio.shows_mixer_panel() {
            t.show_mixer();
        }
        let mut scene = fq_gfx::Scene::default();
        let mut times: Vec<_> = (0..1000)
            .map(|_| {
                let start = std::time::Instant::now();
                t.studio.refresh();
                t.studio.layout(t.size, &mut t.text);
                scene.clear();
                t.studio.paint(&mut scene);
                start.elapsed()
            })
            .collect();
        times.sort();
        let (median, slowest) = (times[500], times[990]);
        println!("{size:?}: median {median:?}, slowest 1% {slowest:?}");
    }
}

#[test]
fn another_effect_under_the_same_id_shows_its_own_name() {
    // Ids start again in each song, so another song can hold this.
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo()]);
    assert_eq!(t.line_text(0, 0), "Echo");
    let track = t.track_id(0);
    let id = t
        .studio
        .song()
        .track(track)
        .unwrap()
        .effects()
        .next()
        .unwrap()
        .0;
    let other = Box::new(Effect::new(utility()));
    assert!(t.studio.change_sound(vec![
        Command::RemoveEffect(id),
        Command::AddEffect(Chain::Track(track), id, 0, other),
    ]));
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.line_text(0, 0), "Utility");
}

#[test]
fn the_whole_label_of_a_drag_can_be_read() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo()]);
    let other = t.middle(t.studio.mixer.strip(1).fader);
    let from = t.middle(t.fx(0).names[0]);
    t.down(from);
    t.send(Event::PointerMove { point: other });
    let label = t
        .studio
        .mixer_label()
        .expect("a drag says where")
        .to_owned();
    let words = t
        .text
        .layout(&label, fq_ui::look::STRONG_TEXT, None)
        .width();
    let area = t.studio.mixer_label_area().unwrap();
    assert!(area.w >= words, "{label}: {} for {words}", area.w);
    assert!(area.x >= 0.0 && area.x + area.w <= t.size.w);
}

#[test]
fn keys_stay_near_an_effect_that_moves_past_the_fourth_line() {
    let mut t = Test::fx_mixing();
    t.fx_give(1, &[tone(), echo(), utility(), tone(), echo()]);
    let ids = t.fx(1);
    t.focus_by_key(ids.names[3]);
    t.fx_key(Key::Down, COMMAND);
    let row = t.row_of(1);
    assert_eq!(row, ["tone", "echo", "utility", "echo", "tone"]);
    assert_eq!(t.focused(), Some(ids.more));
}

#[test]
fn a_press_on_a_name_brings_the_sounds_own_window_forward() {
    let mut t = Test::fx_mixing();
    t.fx_give(0, &[echo()]);
    t.studio.toggle_window(Place::Sound, &mut t.text);
    t.studio.take_to_front();
    t.studio.show_panel(MIXER, false);
    t.studio.layout(t.size, &mut t.text);
    t.click_on(t.fx(0).names[0]);
    assert_eq!(t.studio.take_to_front(), Some(Place::Sound));
}

/// Every effect in a strip of a low window, moved from the menus.
fn low_mixing() -> Test {
    let mut t = Test::fx_mixing();
    t.resize((640.0, 420.0));
    t.fx_give(0, &[echo(), tone(), utility(), echo(), tone()]);
    t.fx_give(2, &[tone(); 8]);
    assert!(t.is_visible(t.fx(0).fold));
    t
}

#[test]
fn an_effect_of_the_folded_line_moves_up_and_down_as_one_step_each() {
    let mut t = low_mixing();
    t.fx_pick(t.fx(0).fold, "Utility");
    t.choose_context("Move up");
    assert_eq!(t.row_of(0), ["echo", "utility", "tone", "echo", "tone"]);
    assert_eq!(t.focused(), Some(t.fx(0).fold), "the keys stay with it");
    t.fx_pick(t.fx(0).fold, "Utility");
    t.choose_context("Move down");
    assert_eq!(t.row_of(0), ["echo", "tone", "utility", "echo", "tone"]);
    t.undo();
    assert_eq!(t.row_of(0), ["echo", "utility", "tone", "echo", "tone"]);
    t.undo();
    assert_eq!(t.row_of(0), ["echo", "tone", "utility", "echo", "tone"]);
}

#[test]
fn the_ends_of_a_row_cannot_be_passed() {
    let mut t = low_mixing();
    t.fx_pick(t.fx(0).fold, "Echo");
    let off = |t: &mut Test, name: &str| {
        let items = t.context();
        items
            .iter()
            .any(|item| item.label() == name && item.is_disabled())
    };
    assert!(off(&mut t, "Move up"));
    assert!(!off(&mut t, "Move down"));
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(t.fx(0).fold));
}

#[test]
fn an_effect_moves_or_copies_to_a_track_that_can_take_it() {
    let mut t = low_mixing();
    t.fx_pick(t.fx(0).fold, "Tone");
    t.choose_context("Move to\u{2026}");
    let tracks: Vec<_> = t
        .context()
        .iter()
        .map(|item| item.label().to_owned())
        .collect();
    assert_eq!(tracks, ["B"], "C is full");
    t.choose_context("B");
    assert_eq!(t.row_of(0), ["echo", "utility", "echo", "tone"]);
    assert_eq!(t.row_of(1), ["tone"]);
    t.undo();
    assert_eq!(t.row_of(0), ["echo", "tone", "utility", "echo", "tone"]);
    assert!(t.row_of(1).is_empty());

    t.fx_pick(t.fx(0).fold, "Utility");
    t.choose_context("Copy to\u{2026}");
    t.choose_context("B");
    assert_eq!(t.row_of(0).len(), 5);
    assert_eq!(t.row_of(1), ["utility"]);
}
