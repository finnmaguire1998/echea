//! Chooses and shapes the sound as a person would.

use fq_devices::presets::PRESETS;
use fq_engine::device::ParameterKind;
use fq_model::{ControlId, PresetId, Sound};
use fq_ui::{dial::Dial, slider::Slider, tree::Modifiers};

use fq_ui::tree::Motion;

use super::{tests::Test, *};

const SOUND: usize = 1;
const SOFTNESS: ControlId = ControlId(fq_devices::controls::SOFTNESS.0);

impl Test {
    /// A window of this size that shows the Sound tab.
    fn with_sound_tab((w, h): (f32, f32)) -> Self {
        let mut t = Self::new();
        t.size = Size::new(w, h);
        t.show_sound_tab();
        t
    }

    pub fn show_sound_tab(&mut self) {
        self.studio.show_panel(SOUND, true);
        self.studio.layout(self.size, &mut self.text);
        let panel = self.studio.sound_panel.panel();
        if self.studio.sound_panel.controls().next().is_some() {
            assert_eq!(self.studio.tree.focused(), Some(panel.focus));
        }
    }

    /// The widget of every control that has been on the screen, and whether it is a dial.
    pub fn controls(&self) -> Vec<(WidgetId, bool)> {
        let controls = self.studio.sound_panel.controls();
        let controls = controls.filter(|(id, _)| self.studio.tree.rect(*id).w > 0.0);
        let is_number = |kind: &ParameterKind| matches!(kind, ParameterKind::Number { .. });
        controls.map(|(id, p)| (id, is_number(&p.kind))).collect()
    }

    pub fn dial(&self, control: ControlId) -> WidgetId {
        let mut controls = self.studio.sound_panel.controls();
        controls.find(|(_, p)| p.id.0 == control.0).unwrap().0
    }

    fn center(&self, id: WidgetId) -> [f32; 2] {
        let rect = self.studio.tree.rect(id);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    /// Drags a dial this far up.
    pub fn turn(&mut self, id: WidgetId, up: f32) {
        self.reach(id);
        let [x, y] = self.center(id);
        self.drag([x, y], [x, y - up]);
    }

    /// Chooses an item of a list with the mouse and the keyboard.
    fn choose(&mut self, id: WidgetId, item: usize) {
        self.click_on(id);
        self.key(Key::Home);
        (0..item).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    pub fn choose_preset(&mut self, place: usize) {
        let panel = &self.studio.sound_panel;
        let (list, item) = (panel.presets(), panel.item(place));
        self.choose(list, item);
    }

    pub fn sound(&self) -> &Sound {
        let track = self.studio.song().tracks().next().unwrap().1;
        track.instrument().1
    }

    /// Whether a note is heard. Then waits for silence.
    pub(super) fn hears_a_note(&mut self) -> bool {
        let heard = self.listen(4_800) > 0.01;
        for _ in 0..100 {
            if self.listen(4_800) == 0.0 {
                return heard;
            }
        }
        panic!("the note never ends");
    }
}

#[test]
fn the_whole_sound_can_change_while_the_melody_plays() {
    let mut t = Test::with_sound_tab((1280.0, 800.0));
    t.studio.show_panel(NOTES, true);
    t.studio.layout(t.size, &mut t.text);
    t.click(60, 0);
    t.show_sound_tab();
    let start = t.studio.song().clone();
    t.click_on(t.studio.ids.play);
    let mut steps = 0;
    let mut check = |t: &mut Test, before: Song, what: &str| {
        assert_ne!(*t.studio.song(), before, "{what} changed nothing");
        t.listen(256);
        t.studio.update();
        assert!(t.studio.is_playing());
        steps += 1;
    };
    for (id, is_dial) in t.controls() {
        let before = t.studio.song().clone();
        if is_dial {
            t.turn(id, 30.0);
            if t.studio.tree.get::<Slider>(id).is_some() {
                // It goes sideways.
                let [x, y] = t.center(id);
                t.drag([x, y], [x + 20.0, y]);
            }
            if *t.studio.song() == before {
                // It was at its highest.
                t.turn(id, -30.0);
            }
        } else {
            t.choose(id, 0);
            if *t.studio.song() == before {
                t.choose(id, 1);
            }
        }
        check(&mut t, before, "a control");
    }
    for place in (0..PRESETS.len()).rev() {
        let before = t.studio.song().clone();
        t.choose_preset(place);
        check(&mut t, before, PRESETS[place].name);
        assert_eq!(t.sound().controls().count(), PRESETS[place].values.len());
    }
    for left in (0..steps).rev() {
        assert!(t.undo());
        assert_eq!(*t.studio.song() == start, left == 0, "{left} are left");
    }
    assert!(t.studio.is_playing());
    assert_eq!(t.device_starts(), 1);
}

#[test]
fn undo_and_redo_are_heard_while_the_song_plays() {
    let heard_after = |change: fn(&mut Test)| {
        let mut t = Test::with_sound_tab((1280.0, 800.0));
        t.studio.show_panel(NOTES, true);
        t.studio.layout(t.size, &mut t.text);
        t.click(60, 0);
        t.show_sound_tab();
        t.click_on(t.studio.ids.play);
        change(&mut t);
        t.device.record(24_000)
    };
    let before = heard_after(|_| ());
    let after = heard_after(|t| t.choose_preset(1));
    assert!(before != after);
    let undone = heard_after(|t| {
        t.choose_preset(1);
        assert!(t.undo());
    });
    assert!(undone == before);
    let redone = heard_after(|t| {
        t.choose_preset(1);
        assert!(t.undo() && t.redo());
    });
    assert!(redone == after);
}

#[test]
fn turning_a_dial_away_and_back_leaves_nothing_to_undo() {
    let mut t = Test::with_sound_tab((1000.0, 700.0));
    let dial = t.dial(SOFTNESS);
    let [x, y] = t.center(dial);
    t.down([x, y]);
    for up in [10.0, 40.0, 20.0] {
        t.send(Event::PointerMove { point: [x, y - up] });
        assert!(t.sound().control(SOFTNESS).is_some());
    }
    t.send(Event::PointerMove { point: [x, y] });
    t.send(Event::PointerUp { point: [x, y] });
    // The first preset is what a new song has.
    t.choose_preset(0);
    assert_eq!(*t.studio.song(), Song::default());
    assert!(!t.studio.history.undo());
    assert!(t.studio.title().1, "it is still saved");

    // A whole drag is one step, and the dial follows undo.
    t.down([x, y]);
    for up in 1..50 {
        let point = [x, y - up as f32];
        t.send(Event::PointerMove { point });
    }
    t.send(Event::PointerUp { point: [x, y] });
    let value = |t: &Test| t.studio.tree.get::<Dial>(dial).unwrap().value();
    let first = value(&t);
    assert!(first > 0.0);
    assert!(!t.studio.title().1);
    t.turn(dial, 20.0);
    assert!(value(&t) > first);
    t.undo();
    assert_eq!(value(&t), first);
    t.undo();
    assert_eq!(value(&t), 0.0);
    assert_eq!(*t.studio.song(), Song::default());
}

#[test]
fn a_new_preset_is_heard_once() {
    let mut t = Test::with_sound_tab((1000.0, 700.0));
    t.choose_preset(1);
    assert_eq!(t.sound().preset(), Some(PresetId(PRESETS[1].id.0)));
    assert!(t.hears_a_note());
    t.choose_preset(1);
    assert!(!t.hears_a_note(), "nothing changed");
    // The song has no notes, so only a preview could be heard.
    t.studio.toggle_playing();
    t.choose_preset(2);
    assert_eq!(t.sound().preset(), Some(PresetId(PRESETS[2].id.0)));
    assert!(t.studio.is_playing());
    assert!(!t.hears_a_note(), "the song is playing");
}

impl Test {
    /// Presses something as a person would, with the mouse or the keyboard.
    fn press_tool(&mut self, id: WidgetId, by_mouse: bool) {
        self.reach(id);
        assert!(self.is_visible(id), "it does not show");
        if by_mouse {
            self.click_on(id);
        } else {
            self.focus(id);
            self.key(Key::Enter);
        }
    }

    /// Where the sound is in the list.
    fn listed(&self) -> usize {
        let list = self.studio.sound_panel.presets();
        let list = self.studio.tree.get::<MenuButton>(list).unwrap();
        list.chosen().unwrap()
    }
}

#[test]
fn each_step_to_another_sound_is_heard_and_is_one_undo_step() {
    for by_mouse in [true, false] {
        let mut t = Test::with_sound_tab((1000.0, 700.0));
        let (start, first) = (t.studio.song().clone(), t.listed());
        let [before, after] = t.studio.sound_panel.steps();
        for (id, expected) in [(after, first + 1), (after, first + 2), (before, first + 1)] {
            t.press_tool(id, by_mouse);
            assert_eq!(t.listed(), expected, "{by_mouse}");
            assert!(t.hears_a_note());
        }
        for expected in [first + 2, first + 1, first] {
            assert!(t.undo());
            assert_eq!(t.listed(), expected);
        }
        assert_eq!(*t.studio.song(), start);
        assert!(!t.undo());
    }
}

#[test]
fn the_steps_go_around_the_list() {
    let mut t = Test::with_sound_tab((1000.0, 700.0));
    let [before, after] = t.studio.sound_panel.steps();
    let last = PRESETS.len() - 1;
    while t.listed() > 0 {
        t.click_on(before);
    }
    t.click_on(before);
    assert_eq!(t.listed(), last);
    t.click_on(after);
    assert_eq!(t.listed(), 0);
}

#[test]
fn put_back_is_one_undo_step() {
    for by_mouse in [true, false] {
        let mut t = Test::with_sound_tab((1000.0, 700.0));
        t.choose_preset(3);
        let start = t.studio.song().clone();
        let put_back = t.studio.sound_panel.put_back();
        assert!(!t.is_visible(put_back));
        let dials: Vec<_> = t.controls()[..3].iter().map(|(id, _)| *id).collect();
        for dial in dials {
            t.turn(dial, 20.0);
        }
        let changed = t.studio.song().clone();
        t.press_tool(put_back, by_mouse);
        assert_eq!(*t.studio.song(), start);
        assert!(!t.is_visible(put_back));
        assert!(t.focused().is_some(), "the keyboard goes somewhere");
        assert!(t.undo());
        assert_eq!(*t.studio.song(), changed);
        assert!(t.is_visible(put_back));
        assert!(t.redo());
        assert_eq!(*t.studio.song(), start);
    }
}

#[test]
fn space_plays_after_a_click_on_a_button_in_the_row() {
    let mut t = Test::with_sound_tab((1280.0, 800.0));
    t.turn(t.dial(SOFTNESS), 20.0);
    let row = &t.studio.sound_panel;
    let [before, after] = row.steps();
    let ids = [row.put_back(), before, after];
    let mut playing = false;
    for id in ids {
        t.click_on(id);
        let song = t.studio.song().clone();
        t.key(Key::Space);
        playing = !playing;
        assert_eq!(t.studio.is_playing(), playing);
        assert_eq!(*t.studio.song(), song);
    }
}

#[test]
fn turning_a_control_makes_no_sound() {
    let mut t = Test::with_sound_tab((1280.0, 800.0));
    let value = |t: &Test, control: ControlId| t.sound().control(control);
    let dial = t.dial(SOFTNESS);
    let [x, y] = t.center(dial);
    let up = [x, y - 20.0];

    t.down([x, y]);
    t.send(Event::PointerMove { point: up });
    assert!(value(&t, SOFTNESS).is_some());
    assert!(!t.hears_a_note(), "it is being turned");
    t.send(Event::PointerUp { point: up });
    assert!(!t.hears_a_note(), "it was turned");

    t.send(Event::PointerDown {
        point: [x, y],
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    t.send(Event::PointerUp { point: [x, y] });
    assert_eq!(value(&t, SOFTNESS), None);
    assert!(!t.hears_a_note(), "it went back to its default");

    t.down([x, y]);
    t.send(Event::PointerMove { point: up });
    t.send(Event::PointerCancel);
    t.send(Event::PointerUp { point: up });
    assert!(!t.hears_a_note(), "the drag was given up");

    for key in [Key::Up, Key::PageDown] {
        let before = value(&t, SOFTNESS);
        t.key(key);
        assert_ne!(value(&t, SOFTNESS), before);
        assert!(!t.hears_a_note(), "{key:?}");
    }

    let wave = ControlId(fq_devices::controls::WAVE_1.0);
    let triangle = t.studio.sound_panel.synth().core.waves[0].types[1];
    t.click_on(triangle);
    assert_eq!(value(&t, wave), Some(1.0));
    assert!(!t.hears_a_note(), "a wave was chosen");

    let one_note = ControlId(fq_devices::controls::ONE_NOTE.0);
    let slide = crate::synth_panels::Panel::Slide;
    t.studio.run(ActionId::AddPanel(slide), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(value(&t, one_note), Some(1.0));
    assert!(!t.hears_a_note(), "a panel was added");
    let switch = t.studio.sound_panel.synth().panel(slide).switch;
    t.reach(switch);
    t.click_on(switch);
    assert_eq!(value(&t, one_note), None);
    assert!(!t.hears_a_note(), "a switch was changed");
}

#[test]
fn turning_a_dial_changes_a_held_note() {
    let heard = |up: f32| {
        let mut t = Test::with_keys();
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        t.play('a');
        assert!(t.listen(4_800) > 0.01, "the note is held");
        t.turn(t.dial(SOFTNESS), up);
        assert_eq!(t.sound().control(SOFTNESS).is_some(), up != 0.0);
        t.device.record(4_800)
    };
    let unchanged = heard(0.0);
    assert!(heard(0.0) == unchanged, "two runs should sound the same");
    assert!(heard(60.0) != unchanged);
}

#[test]
fn what_fits_can_be_reached_without_scrolling() {
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        let mut t = Test::with_sound_tab(size);
        t.close_instruments();
        t.studio.layout(t.size, &mut t.text);
        let panel = t.studio.tree.rect(t.studio.ids.sound.id);
        let synth = t.studio.sound_panel.synth();
        let core = &synth.core;
        let waves = &core.waves[..2];
        let mut ids: Vec<_> = waves.iter().flat_map(|wave| wave.dials).collect();
        ids.extend(core.dials);
        ids.extend(&core.pressure[1..]);
        ids.extend(core.waves[1].switch);
        if size == crate::SMALLEST_WINDOW {
            ids.extend(waves.iter().map(|wave| wave.list));
            ids.extend(t.studio.sound_panel.add_wave());
        } else {
            // The filter fits beside it.
            ids.extend(waves.iter().flat_map(|wave| wave.types.clone()));
            ids.extend(&synth.pages[0].dials);
            ids.push(t.studio.sound_panel.add_panel()[0]);
        }
        for id in ids {
            let rect = t.studio.tree.rect(id);
            assert_eq!(rect.intersect(panel), rect, "at {size:?}");
            let center = t.center(id);
            assert_eq!(t.studio.tree.hit_test(center), Some(id), "at {size:?}");
        }
    }
}

/// The song shows one note, which the drags below could change.
fn with_a_note(size: (f32, f32)) -> Test {
    let mut t = Test::new();
    t.size = Size::new(size.0, size.1);
    t.studio.layout(t.size, &mut t.text);
    t.click(60, 4);
    t
}

fn show_notes_tab(t: &mut Test) {
    t.studio.show_panel(NOTES, true);
    t.studio.layout(t.size, &mut t.text);
}

#[test]
fn turning_a_dial_leaves_the_notes_and_the_scrolling_alone() {
    let mut t = with_a_note((640.0, 420.0));
    let cell = t.cell(60, 4);
    let notes = t.notes();
    t.show_sound_tab();
    t.studio.layout(t.size, &mut t.text);
    let dial = t.dial(SOFTNESS);
    let place = t.studio.tree.rect(dial);
    let [x, y] = t.center(dial);
    let start = t.sound().clone();
    t.down([x, y]);
    // Over the song, the panel and where the grid was, scrolling on the way.
    for point in [[x, y - 20.0], [320.0, 60.0], [cell.x + 5.0, cell.y + 5.0]] {
        t.send(Event::PointerMove { point });
        let before = t.sound().clone();
        for delta in [[0.0, 60.0], [60.0, 0.0]] {
            t.send(Event::Scroll { point, delta });
        }
        let amount = [2.0, 2.0];
        t.send(Event::Zoom { point, amount });
        assert_eq!(*t.sound(), before);
        assert_eq!(t.studio.tree.rect(dial), place, "the panel scrolled");
    }
    t.send(Event::PointerMove {
        point: [x, y - 20.0],
    });
    t.send(Event::PointerUp {
        point: [x, y - 20.0],
    });
    assert_ne!(*t.sound(), start);
    assert_eq!(t.notes(), notes);
    show_notes_tab(&mut t);
    assert_eq!(t.cell(60, 4), cell, "the notes scrolled");

    // The panel scrolls again once the dial is let go.
    t.show_sound_tab();
    let delta = [0.0, 60.0];
    t.send(Event::Scroll {
        point: [x, y],
        delta,
    });
    t.studio.layout(t.size, &mut t.text);
    assert_ne!(t.studio.tree.rect(dial), place);
    // One step for the dial, and one for the note.
    assert!(t.undo());
    assert_eq!((t.sound(), t.notes()), (&start, notes));
    assert!(t.undo());
    assert!(t.notes().is_empty());
}

#[test]
fn dragging_a_note_leaves_the_sound_alone() {
    let mut t = with_a_note((1280.0, 800.0));
    t.show_sound_tab();
    t.turn(t.dial(SOFTNESS), 30.0);
    let sound = t.sound().clone();
    let dial = t.center(t.dial(SOFTNESS));
    show_notes_tab(&mut t);
    let (from, to) = (t.point(60, 4, 0.5), t.point(62, 8, 0.5));
    t.down(from);
    // Over where the dial was.
    t.send(Event::PointerMove { point: dial });
    let delta = [0.0, 40.0];
    t.send(Event::Scroll { point: dial, delta });
    t.send(Event::Scroll {
        point: dial,
        delta: [0.0, -40.0],
    });
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.notes(), [(62, 8, 1)]);
    assert_eq!(*t.sound(), sound);
    assert!(t.undo());
    assert_eq!(t.notes(), [(60, 4, 1)]);
    assert_eq!(*t.sound(), sound);
}

#[test]
fn escape_only_stops_the_drag_of_a_note() {
    let mut t = with_a_note((1280.0, 800.0));
    t.show_sound_tab();
    t.studio.set_expanded(true);
    t.studio.layout(t.size, &mut t.text);
    let notes = t.notes();
    let dial = t.dial(SOFTNESS);
    let [x, y] = t.center(dial);
    let start = t.sound().clone();
    t.down([x, y]);
    let point = [x, y - 20.0];
    t.send(Event::PointerMove { point });
    let turned = t.sound().clone();
    assert_ne!(turned, start);
    // A dial has no use for Escape, and the panel stays as it is during a drag.
    t.key(Key::Escape);
    assert_eq!(*t.sound(), turned);
    assert!(t.studio.shell().is_expanded());
    let point = [x, y - 40.0];
    t.send(Event::PointerMove { point });
    assert_ne!(*t.sound(), turned, "the drag goes on");
    t.send(Event::PointerUp { point });
    let turned = t.sound().clone();

    show_notes_tab(&mut t);
    let (from, to) = (t.point(60, 4, 0.5), t.point(62, 8, 0.5));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.key(Key::Escape);
    t.send(Event::PointerUp { point: to });
    assert!(t.studio.shell().is_expanded(), "escape did one thing");
    assert_eq!((t.sound(), t.notes()), (&turned, notes.clone()));

    // With nothing held, it shrinks the panel, also from a dial.
    t.show_sound_tab();
    t.turn(dial, 5.0);
    assert_eq!(t.studio.tree.focused(), Some(dial));
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_expanded());
    assert_eq!(t.notes(), notes);
}

#[test]
fn changing_tab_ends_a_drag() {
    let mut t = with_a_note((1280.0, 800.0));
    let notes = t.notes();
    let start = t.sound().clone();
    let (from, to) = (t.point(60, 4, 0.5), t.point(62, 8, 0.5));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.show_sound_tab();
    t.send(Event::PointerMove { point: from });
    t.send(Event::PointerUp { point: from });
    assert_eq!((t.sound(), t.notes()), (&start, notes.clone()));

    let dial = t.center(t.dial(SOFTNESS));
    t.down(dial);
    let point = [dial[0], dial[1] - 20.0];
    t.send(Event::PointerMove { point });
    let turned = t.sound().clone();
    assert_ne!(turned, start);
    show_notes_tab(&mut t);
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    assert_eq!((t.sound(), t.notes()), (&turned, notes));
}

#[test]
fn the_click_button_turns_the_metronome_on_and_off() {
    let mut t = Test::new();
    let click = t.studio.ids.click;
    t.key(Key::Space);
    assert_eq!(t.listen(48_000), 0.0, "it starts off");
    t.click_on(click);
    assert_eq!(t.device_starts(), 1);
    assert!(t.listen(48_000) > 0.2);
    // Space still stops and plays, as after a click on Record.
    t.key(Key::Space);
    assert!(!t.studio.is_playing() && t.studio.sound.has_metronome());
    t.listen(4_800);
    assert_eq!(t.listen(48_000), 0.0, "it is silent while nothing plays");
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.focus(click);
    t.key(Key::Enter);
    t.listen(4_800);
    assert_eq!(t.listen(48_000), 0.0);
    t.key(Key::Enter);
    assert!(t.listen(48_000) > 0.2);
}

#[test]
fn the_metronome_is_no_part_of_the_song() {
    let mut t = Test::new();
    let before = t.studio.song().clone();
    t.click_on(t.studio.ids.click);
    assert!(t.studio.sound.has_metronome());
    assert!(*t.studio.song() == before);
    assert_eq!(t.studio.title(), ("Untitled".into(), true));
    assert!(!t.undo(), "there is nothing to undo");
    assert!(t.studio.sound.has_metronome());
}

/// The hand of every dial that has one of these controls, after a frame at this time.
fn hands(t: &mut Test, now: std::time::Instant) -> Vec<f32> {
    t.studio.set_time(now);
    t.studio.layout(t.size, &mut t.text);
    t.studio.paint(&mut Scene::default());
    let dials = t.controls().into_iter();
    // A dial that is out of sight keeps what it drew last.
    let dials = dials
        .filter(|(id, _)| t.is_visible(*id))
        .collect::<Vec<_>>();
    let dials = dials.into_iter();
    let hands = dials.filter_map(|(id, _)| Some(t.studio.tree.get::<Dial>(id)?.hand()));
    hands.collect()
}

/// The sound tab where things may move, drawn once at a time from which to count.
fn moving_dials() -> (Test, std::time::Instant, Vec<f32>) {
    let mut t = Test::with_sound_tab((1280.0, 800.0));
    let start = std::time::Instant::now();
    t.studio.set_motion(Motion::Full);
    let before = hands(&mut t, start);
    (t, start, before)
}

const AFTER_TRAVEL: std::time::Duration = std::time::Duration::from_millis(250);

#[test]
fn dials_travel_to_another_sound_and_to_put_back() {
    let (mut t, start, before) = moving_dials();
    t.choose_preset(3);
    assert_eq!(
        hands(&mut t, start),
        before,
        "they set out from where they were"
    );
    let after = hands(&mut t, start + AFTER_TRAVEL);
    assert_ne!(after, before);
    t.undo();
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL), after);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 2), before);
}

#[test]
fn a_turned_dial_and_another_track_are_there_at_once() {
    let (mut t, start, before) = moving_dials();
    t.turn(t.dial(SOFTNESS), 20.0);
    let turned = hands(&mut t, start);
    assert_ne!(turned, before);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL), turned);
    t.choose_preset(20);
    hands(&mut t, start + AFTER_TRAVEL * 2);
    let other = hands(&mut t, start + AFTER_TRAVEL * 3);
    t.add_track();
    let new = hands(&mut t, start + AFTER_TRAVEL * 3);
    assert_ne!(new, other);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 4), new);
}

#[test]
fn put_back_turns_even_one_dial_bit_by_bit() {
    let (mut t, start, _) = moving_dials();
    t.turn(t.dial(SOFTNESS), 20.0);
    let turned = hands(&mut t, start);
    let put_back = t.studio.sound_panel.put_back();
    t.press_tool(put_back, true);
    assert_eq!(hands(&mut t, start), turned);
    assert_ne!(hands(&mut t, start + AFTER_TRAVEL), turned);
}

#[test]
fn undo_and_redo_of_put_back_turn_even_one_dial_bit_by_bit() {
    let (mut t, start, _) = moving_dials();
    // Two turns, so that undoing one of them is not the same change as Put back.
    t.turn(t.dial(SOFTNESS), 20.0);
    t.turn(t.dial(SOFTNESS), 20.0);
    let turned = hands(&mut t, start);
    let put_back = t.studio.sound_panel.put_back();
    t.press_tool(put_back, true);
    hands(&mut t, start);
    let usual = hands(&mut t, start + AFTER_TRAVEL);
    t.undo();
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL), usual);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 2), turned);
    t.studio.run(ActionId::Redo, false, &mut t.text);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 2), turned);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 3), usual);
    // Undoing what was turned by hand is still there at once.
    t.undo();
    hands(&mut t, start + AFTER_TRAVEL * 3);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 4), turned);
    t.undo();
    let there = hands(&mut t, start + AFTER_TRAVEL * 4);
    assert_ne!(there, turned);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 5), there);
}

#[test]
fn reduced_motion_turns_no_dial_bit_by_bit() {
    let (mut t, start, before) = moving_dials();
    t.studio.set_motion(Motion::FadesOnly);
    t.choose_preset(3);
    let there = hands(&mut t, start);
    assert_ne!(there, before);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL), there);
}

#[test]
fn redo_turns_the_dials_again() {
    let (mut t, start, before) = moving_dials();
    t.choose_preset(3);
    hands(&mut t, start);
    let after = hands(&mut t, start + AFTER_TRAVEL);
    t.undo();
    hands(&mut t, start + AFTER_TRAVEL);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 2), before);
    t.studio.run(ActionId::Redo, false, &mut t.text);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 2), before);
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL * 3), after);
}

#[test]
fn opening_a_copy_of_the_song_turns_no_dial_bit_by_bit() {
    let (mut t, start, before) = moving_dials();
    let copy = t.studio.song().clone();
    t.choose_preset(3);
    hands(&mut t, start);
    hands(&mut t, start + AFTER_TRAVEL);
    assert!(t.studio.replace_song(Some(copy), &mut t.text));
    assert_eq!(hands(&mut t, start + AFTER_TRAVEL), before);
}

#[test]
fn a_wave_that_changes_shape_bends_for_longer_than_a_dial_turns() {
    let (mut t, start, _) = moving_dials();
    let frame = |t: &mut Test, after: u64| {
        t.studio
            .set_time(start + std::time::Duration::from_millis(after));
        t.studio.layout(t.size, &mut t.text);
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        format!("{scene:?}")
    };
    let wave = t.studio.sound_panel.synth().core.waves[0].list;
    t.choose(wave, 3);
    frame(&mut t, 0);
    let late = frame(&mut t, 260);
    let there = frame(&mut t, 300);
    assert_ne!(late, there, "it is still bending after 250 ms");
    assert_eq!(frame(&mut t, 400), there);
}
