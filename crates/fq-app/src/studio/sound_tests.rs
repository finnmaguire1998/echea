//! Chooses and shapes the sound as a person would.

use fq_devices::presets::PRESETS;
use fq_engine::device::ParameterKind;
use fq_model::{ControlId, PresetId, Sound};
use fq_ui::{dial::Dial, tree::Modifiers};

use super::{tests::Test, *};

const SOUND: usize = 1;
const BRIGHTNESS: ControlId = ControlId(fq_devices::controls::BRIGHTNESS.0);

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

    /// Every control's widget, and whether it is a dial.
    pub fn controls(&self) -> Vec<(WidgetId, bool)> {
        let controls = self.studio.sound_panel.controls();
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
    t.click_on(t.studio.sound_panel.more());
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
    let dial = t.dial(BRIGHTNESS);
    let [x, y] = t.center(dial);
    t.down([x, y]);
    for up in [10.0, 40.0, 20.0] {
        t.send(Event::PointerMove { point: [x, y - up] });
        assert!(t.sound().control(BRIGHTNESS).is_some());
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
fn simple_and_all_controls_change_only_what_shows() {
    for by_mouse in [true, false] {
        let mut t = Test::with_sound_tab((1280.0, 800.0));
        let start = t.studio.song().clone();
        let row = &t.studio.sound_panel;
        let [simple, all] = [false, true].map(|more| row.view(more));
        let (hidden, _) = t.controls()[6];
        assert!(!t.is_visible(hidden));
        // Only the one that would change something shows.
        for (id, other, shows) in [(all, simple, true), (simple, all, false)] {
            t.press_tool(id, by_mouse);
            assert_eq!(t.is_visible(hidden), shows);
            t.reach(other);
            assert!(t.is_visible(other));
            assert!(t.focused().is_some(), "the keyboard goes somewhere");
        }
        assert_eq!(*t.studio.song(), start);
        assert!(!t.undo());
        // An effect has a card of its own, so they stay.
        t.studio.run(
            ActionId::AddEffect(fq_devices::echo::ID),
            false,
            &mut t.text,
        );
        t.studio.layout(t.size, &mut t.text);
        assert!(t.is_visible(all));
    }
}

#[test]
fn space_plays_after_a_click_on_a_button_in_the_row() {
    let mut t = Test::with_sound_tab((1280.0, 800.0));
    t.turn(t.dial(BRIGHTNESS), 20.0);
    let row = &t.studio.sound_panel;
    let [before, after] = row.steps();
    let ids = [
        row.put_back(),
        before,
        after,
        row.view(true),
        row.view(false),
    ];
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
    t.click_on(t.studio.sound_panel.more());
    let value = |t: &Test, control: ControlId| t.sound().control(control);
    let dial = t.dial(BRIGHTNESS);
    let [x, y] = t.center(dial);
    let up = [x, y - 20.0];

    t.down([x, y]);
    t.send(Event::PointerMove { point: up });
    assert!(value(&t, BRIGHTNESS).is_some());
    assert!(!t.hears_a_note(), "it is being turned");
    t.send(Event::PointerUp { point: up });
    assert!(!t.hears_a_note(), "it was turned");

    t.send(Event::PointerDown {
        point: [x, y],
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    t.send(Event::PointerUp { point: [x, y] });
    assert_eq!(value(&t, BRIGHTNESS), None);
    assert!(!t.hears_a_note(), "it went back to its default");

    t.down([x, y]);
    t.send(Event::PointerMove { point: up });
    t.send(Event::PointerCancel);
    t.send(Event::PointerUp { point: up });
    assert!(!t.hears_a_note(), "the drag was given up");

    for key in [Key::Up, Key::PageDown] {
        let before = value(&t, BRIGHTNESS);
        t.key(key);
        assert_ne!(value(&t, BRIGHTNESS), before);
        assert!(!t.hears_a_note(), "{key:?}");
    }

    let wave = ControlId(fq_devices::controls::WAVE_1.0);
    t.choose(t.dial(wave), 1);
    assert_eq!(value(&t, wave), Some(1.0));
    assert!(!t.hears_a_note(), "a wave was chosen");

    let one_note = ControlId(fq_devices::controls::ONE_NOTE.0);
    let before = value(&t, one_note);
    t.choose(t.dial(one_note), 0);
    if value(&t, one_note) == before {
        t.choose(t.dial(one_note), 1);
    }
    assert_ne!(value(&t, one_note), before);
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
        t.turn(t.dial(BRIGHTNESS), up);
        assert_eq!(t.sound().control(BRIGHTNESS).is_some(), up != 0.0);
        t.device.record(4_800)
    };
    let unchanged = heard(0.0);
    assert!(heard(0.0) == unchanged, "two runs should sound the same");
    assert!(heard(-60.0) != unchanged);
}

#[test]
fn what_fits_can_be_reached_without_scrolling() {
    for (size, more) in [(crate::SMALLEST_WINDOW, false), ((1280.0, 800.0), true)] {
        let mut t = Test::with_sound_tab(size);
        if more {
            t.click_on(t.studio.sound_panel.more());
        }
        let panel = t.studio.tree.rect(t.studio.ids.sound.id);
        let controls = t.controls();
        let count = if more { controls.len() } else { 6 };
        for (id, _) in &controls[..count] {
            // Every control shows at once from top to bottom, but not from side to side.
            if more {
                t.reach(*id);
            }
            let rect = t.studio.tree.rect(*id);
            let inside = rect.intersect(panel);
            assert!((inside.w - rect.w).abs() < 0.01, "at {size:?}");
            assert_eq!(inside.h, rect.h, "at {size:?}");
            let center = t.center(*id);
            assert_eq!(t.studio.tree.hit_test(center), Some(*id), "at {size:?}");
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
    t.click_on(t.studio.sound_panel.more());
    t.studio.layout(t.size, &mut t.text);
    let dial = t.dial(BRIGHTNESS);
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
    t.turn(t.dial(BRIGHTNESS), 30.0);
    let sound = t.sound().clone();
    let dial = t.center(t.dial(BRIGHTNESS));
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
    let dial = t.dial(BRIGHTNESS);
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

    let dial = t.center(t.dial(BRIGHTNESS));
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
