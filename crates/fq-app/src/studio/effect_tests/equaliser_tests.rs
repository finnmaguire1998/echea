//! Shapes a sound with the points of the Equaliser.

use std::time::{Duration, Instant};

use fq_devices::equaliser::{
    LEVEL, LISTEN, POINTS, Point, frequency, gain, on, response, shape, width,
};
use fq_engine::device::ParameterId;
use fq_gfx::{Primitive, Rect, Scene};
use fq_ui::graph::{Drawing, Graph};

use super::*;
use crate::filter_panel::{Parts, Sentence};

const LARGE: (f32, f32) = (1280.0, 800.0);
const BELL: f32 = 0.0;
const LOW_SHELF: f32 = 1.0;
const HIGH_SHELF: f32 = 2.0;
const CUT_LOWS: f32 = 3.0;
const CUT_HIGHS: f32 = 4.0;
const NOTCH: f32 = 5.0;
const NAMES: [&str; 6] = [
    "Bell",
    "Low shelf",
    "High shelf",
    "Cut lows",
    "Cut highs",
    "Notch",
];
/// Places in its menu, after its six settings.
const ADD: usize = 6;
const PUT_BACK: usize = 7;

struct With {
    t: Test,
    id: DeviceId,
}

impl With {
    fn new(size: (f32, f32)) -> Self {
        Self::in_app(Test::with_effects(0), size)
    }

    fn in_app(mut t: Test, size: (f32, f32)) -> Self {
        t.show_sound_tab();
        t.resize(size);
        // In a small window the menu has to scroll to it.
        t.add_kind(equaliser::ID, Keyboard);
        t.studio.history.end_step();
        let id = t.effects()[0].0;
        Self { t, id }
    }

    fn look(&mut self) {
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn parts(&self) -> Parts {
        self.t.studio.sound_panel.filter(0).unwrap()
    }

    fn graph(&self) -> &Graph {
        self.t.studio.tree.get(self.parts().picture).unwrap()
    }

    fn stored(&self, id: ParameterId) -> Option<f32> {
        let effect = self.t.studio.song().effect(self.id).unwrap();
        effect.sound().control(ControlId(id.0))
    }

    fn set(&mut self, values: &[(ParameterId, f32)]) {
        self.t.studio.history.end_step();
        for (id, value) in values {
            let set = Command::SetControl(self.id, ControlId(id.0), Some(*value));
            self.t.studio.apply(set);
        }
        self.t.studio.history.end_step();
        self.look();
    }

    /// A point like this, as one step.
    fn put(&mut self, place: usize, kind: f32, hertz: f32, db: f32) {
        self.set(&[
            (on(place), 1.0),
            (shape(place), kind),
            (frequency(place), hertz),
            (gain(place), db),
        ]);
    }

    /// Where this frequency and gain are on the screen.
    fn screen(&self, hertz: f32, db: f32) -> [f32; 2] {
        let at = [(hertz / 20.0).log10() / 3.0, 0.5 + db / 40.0];
        let picture = self.parts().picture;
        self.graph().on_screen(self.t.studio.tree.rect(picture), at)
    }

    fn press_at(&mut self, point: [f32; 2], clicks: u32) {
        self.t.send(Event::PointerDown {
            point,
            clicks,
            modifiers: Modifiers::default(),
        });
        self.t.send(Event::PointerUp { point });
        self.look();
    }

    fn double_click(&mut self, point: [f32; 2]) {
        self.press_at(point, 1);
        self.press_at(point, 2);
    }

    fn scroll(&mut self, point: [f32; 2], down: f32) -> bool {
        let delta = [0.0, down];
        self.t.send(Event::Scroll { point, delta });
        self.look();
        true
    }

    /// Which points are there.
    fn there(&self) -> Vec<usize> {
        let is_on = |place: &usize| self.stored(on(*place)) == Some(1.0);
        (0..POINTS).filter(is_on).collect()
    }

    fn chosen(&self) -> Option<usize> {
        self.graph().chosen()
    }

    fn says(&self, pointed: Option<usize>) -> String {
        let parts = self.parts();
        let pointed = pointed.map(|place| parts.types[place]);
        let sentence = self.t.studio.tree.get::<Sentence>(parts.sentence);
        let [name, says] = sentence.unwrap().says(pointed);
        format!("{name} {says}").trim_end().to_owned()
    }

    fn listened(&self) -> Option<f32> {
        let listen = self.t.studio.sound.listening()?;
        assert_eq!((listen.effect, listen.control.0), (self.id, LISTEN.0));
        Some(listen.value)
    }

    fn press(&mut self, id: WidgetId, by: By) {
        self.t.press_it(id, by);
        self.look();
    }

    fn is_faint(&mut self, id: WidgetId) -> bool {
        let dial = self.t.studio.tree.get_mut::<Dial>(id).unwrap();
        // Setting what it is already is no change.
        let is_faint = !dial.set_faint(true);
        dial.set_faint(is_faint);
        is_faint
    }

    /// The colour behind this.
    fn fill(&mut self, id: WidgetId) -> String {
        let area = self.t.studio.tree.rect(id);
        let mut scene = Scene::default();
        self.t.studio.paint(&mut scene);
        let fill = scene.items().find_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. } if *rect == area => Some(format!("{fill:?}")),
            _ => None,
        });
        fill.expect("it has something behind it")
    }
}

#[test]
fn a_new_one_has_no_points_and_changes_nothing() {
    let mut c = With::new(LARGE);
    assert_eq!(c.says(None), "Double-click the picture to add a point");
    assert_eq!((c.there(), c.chosen()), (vec![], None));
    let parts = c.parts();
    assert_eq!(parts.side, None, "Listen is not there");
    for dial in &parts.dials[..3] {
        assert!(c.is_faint(*dial));
    }
    assert!(!c.is_faint(parts.dials[3]));
    let Drawing::Level(line, middle) = c.graph().drawing() else {
        panic!("it is filled from the middle");
    };
    assert!(line.iter().all(|[_, y]| *y == *middle));
}

#[test]
fn what_is_faint_without_a_point_does_nothing() {
    let mut c = With::new(LARGE);
    let before = c.t.studio.song().clone();
    let parts = c.parts();
    c.t.turn(parts.dials[0], 30.0);
    let value = c.t.value_of(parts.dials[0]);
    assert!((value - 20.0).abs() < 0.01, "it goes back");
    c.press(parts.types[2], Mouse);
    assert_eq!(*c.t.studio.song(), before);
}

#[test]
fn the_sentence_says_what_a_point_does() {
    let mut c = With::new(LARGE);
    let cases = [
        (20.0, "20 Hz"),
        (999.0, "999 Hz"),
        // As the dial writes them.
        (1_000.0, "1.0 kHz"),
        (20_000.0, "20.0 kHz"),
    ];
    let words = |kind: f32, db: f32, hertz: &str| {
        let way = match db {
            _ if kind >= CUT_LOWS => "Removes",
            0.0 => return format!("{} Changes nothing yet", NAMES[kind as usize]),
            5.0 => "Turns up 5 dB",
            -5.0 => "Turns down 5 dB",
            _ => "Turns down 2.5 dB",
        };
        let place = match kind {
            BELL | NOTCH => "around",
            LOW_SHELF | CUT_LOWS => "below",
            _ => "above",
        };
        format!("{} {way} {place} {hertz}", NAMES[kind as usize])
    };
    for (hertz, written) in cases {
        for db in [5.0, -5.0, 0.0, -2.5] {
            for kind in [BELL, LOW_SHELF, HIGH_SHELF, CUT_LOWS, CUT_HIGHS, NOTCH] {
                c.put(0, kind, hertz, db);
                assert_eq!(c.says(None), words(kind, db, written));
            }
            // Pointing at another icon says what it would do.
            for other in 0..NAMES.len() {
                assert_eq!(c.says(Some(other)), words(other as f32, db, written));
            }
        }
    }
}

#[test]
fn the_line_is_what_is_heard_without_level() {
    let mut c = With::new(LARGE);
    c.put(0, CUT_LOWS, 40.0, 0.0);
    c.put(1, BELL, 300.0, -5.0);
    c.put(4, HIGH_SHELF, 9_000.0, 6.0);
    c.set(&[(width(1), 1.5), (LEVEL, 12.0)]);
    let point = |shape, hertz, gain_db, octaves| Point {
        shape,
        hertz,
        gain_db,
        octaves,
    };
    let points = [
        point(CUT_LOWS, 40.0, 0.0, 1.0),
        point(BELL, 300.0, -5.0, 1.5),
        point(HIGH_SHELF, 9_000.0, 6.0, 1.0),
    ];
    let heard = response(&points, 48_000.0);
    let Drawing::Level(line, _) = c.graph().drawing() else {
        panic!("it is filled from the middle");
    };
    for [x, y] in line {
        let db = heard(20.0 * 1_000_f32.powf(*x));
        let expected = (0.5 + db / 40.0).clamp(0.0, 1.0);
        assert!((y - expected).abs() < 0.002, "{y} and {expected} at {x}");
    }
}

#[test]
fn a_double_click_adds_a_bell_and_chooses_it() {
    let mut c = With::new(LARGE);
    let before = c.t.studio.song().clone();
    c.double_click(c.screen(300.0, -5.0));
    let near = |id, expected: f32| {
        let value: f32 = c.stored(id).unwrap();
        assert!((value - expected).abs() < 0.03 * expected.abs(), "{value}");
    };
    near(frequency(0), 300.0);
    near(gain(0), -5.0);
    assert_eq!((c.stored(shape(0)), c.stored(width(0))), (None, None));
    assert_eq!((c.there(), c.chosen()), (vec![0], Some(0)));
    assert_eq!(c.t.focused(), Some(c.parts().keys[0]));
    let parts = c.parts();
    assert!(parts.side.is_some());
    assert!(parts.dials.iter().all(|dial| !c.is_faint(*dial)));
    assert!(c.t.undo());
    assert_eq!(*c.t.studio.song(), before, "one step");
    c.look();
    assert_eq!(c.chosen(), None);
}

#[test]
fn there_is_no_ninth_point_and_a_free_number_is_used_again() {
    for by in BOTH {
        let mut c = With::new(LARGE);
        let mut songs = vec![c.t.studio.song().clone()];
        let add = |c: &mut With, count: usize| match by {
            Mouse => c.double_click(c.screen(40.0 * 2_f32.powi(count as i32), 6.0)),
            Keyboard if count == 0 => {
                let [_, _, menu] = c.t.slot(0);
                c.t.pick(menu, ADD, Keyboard);
                c.look();
            }
            Keyboard => {
                c.t.key(Key::Character('+'));
                c.look();
            }
        };
        for count in 0..POINTS {
            add(&mut c, count);
            assert_eq!(c.there(), (0..=count).collect::<Vec<_>>(), "{by:?}");
            assert_eq!(c.chosen(), Some(count));
            assert_eq!(c.t.focused(), Some(c.parts().keys[count]));
            songs.push(c.t.studio.song().clone());
        }
        add(&mut c, POINTS);
        assert_eq!(c.says(None), "8 points is the most for now");
        assert!(c.t.studio.song() == songs.last().unwrap());
        // The next thing that is done takes the sentence back.
        let [hertz, db] = [frequency(2), gain(2)].map(|id| c.stored(id).unwrap_or(0.0));
        let third = c.screen(hertz.max(20.0), db);
        match by {
            Mouse => c.press_at(third, 1),
            Keyboard => {
                c.t.focus(c.parts().keys[2]);
                c.t.key(Key::Enter);
                c.look();
            }
        }
        assert!(c.says(None).starts_with("Bell"), "{}", c.says(None));
        for song in songs.iter().rev().skip(1) {
            assert!(c.t.undo());
            assert!(c.t.studio.song() == song);
        }
        for song in &songs[1..] {
            assert!(c.t.redo());
            assert!(c.t.studio.song() == song);
        }
        c.look();
        // Take the third away, and its number is free again.
        c.double_click(third);
        assert_eq!(c.there(), [0, 1, 3, 4, 5, 6, 7]);
        for id in [on, shape, frequency, gain, width] {
            assert_eq!(c.stored(id(2)), None, "nothing is left behind");
        }
        let [_, _, menu] = c.t.slot(0);
        c.t.pick(menu, ADD, by);
        c.look();
        assert_eq!((c.there().len(), c.chosen()), (8, Some(2)));
    }
}

#[test]
fn taking_a_point_away_chooses_the_nearest() {
    for by in BOTH {
        let mut c = With::new(LARGE);
        c.put(0, BELL, 100.0, 0.0);
        c.put(1, BELL, 1_000.0, 6.0);
        c.put(2, BELL, 1_500.0, 6.0);
        c.press_at(c.screen(1_000.0, 6.0), 1);
        assert_eq!(c.chosen(), Some(1));
        match by {
            Mouse => c.press_at(c.screen(1_000.0, 6.0), 2),
            Keyboard => {
                c.t.key(Key::Backspace);
                c.look();
            }
        }
        assert_eq!((c.there(), c.chosen()), (vec![0, 2], Some(2)));
        assert_eq!(c.t.focused(), Some(c.parts().keys[2]));
        assert!(c.t.undo());
        c.look();
        assert_eq!(c.there(), [0, 1, 2]);
        // An undo can take the chosen one away too.
        let step = c.t.studio.song().clone();
        c.double_click(c.screen(120.0, 12.0));
        assert_eq!(c.chosen(), Some(3));
        assert!(c.t.undo());
        c.look();
        assert_eq!(*c.t.studio.song(), step);
        assert_eq!(c.chosen(), Some(0));
        // And with the last one goes the keyboard.
        for _ in 0..3 {
            c.t.key(Key::Delete);
            c.look();
        }
        assert_eq!((c.there(), c.chosen()), (vec![], None));
        assert_eq!(c.t.focused(), Some(c.t.slot(0)[2]), "the menu can add one");
    }
}

#[test]
fn a_drag_moves_a_point_in_one_step() {
    let mut c = With::new(LARGE);
    c.put(0, BELL, 300.0, 0.0);
    let before = c.t.studio.song().clone();
    let from = c.screen(300.0, 0.0);
    // Beside its middle, and it does not jump.
    let from = [from[0] + 3.0, from[1] - 2.0];
    let to = c.screen(3_000.0, -6.0);
    c.t.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    let half = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    for point in [half, [to[0] + 3.0, to[1] - 2.0]] {
        c.t.send(Event::PointerMove { point });
        c.look();
    }
    c.t.send(Event::PointerUp { point: to });
    let [hertz, db] = [frequency(0), gain(0)].map(|id| c.stored(id).unwrap());
    assert!((hertz - 3_000.0).abs() < 20.0, "{hertz}");
    assert!((db + 6.0).abs() < 0.11, "{db}");
    assert!(c.t.undo());
    assert_eq!(*c.t.studio.song(), before);
}

#[test]
fn a_cut_and_a_notch_stay_on_the_line_and_keep_their_gain() {
    for kind in [CUT_LOWS, CUT_HIGHS, NOTCH] {
        let mut c = With::new(LARGE);
        c.put(0, kind, 300.0, 6.0);
        let at = c.screen(300.0, 0.0);
        let to = c.screen(600.0, 12.0);
        c.t.drag(at, to);
        c.look();
        assert!(c.stored(frequency(0)).unwrap() > 550.0);
        assert_eq!(c.stored(gain(0)), Some(6.0));
        assert_eq!(c.graph().points()[0].at[1], 0.5);
        let dials = c.parts().dials;
        assert!(c.is_faint(dials[1]));
        assert_eq!(c.is_faint(dials[2]), kind != NOTCH);
        // Up does nothing with the keyboard either.
        let before = c.t.studio.song().clone();
        c.t.focus(c.parts().keys[0]);
        c.t.key(Key::Up);
        assert_eq!(*c.t.studio.song(), before);
        c.t.key(Key::Right);
        assert_ne!(*c.t.studio.song(), before);
    }
}

#[test]
fn a_run_of_scrolling_changes_the_width_in_one_step() {
    let mut c = With::new(LARGE);
    c.put(0, BELL, 300.0, 6.0);
    c.put(1, LOW_SHELF, 3_000.0, 6.0);
    c.put(2, NOTCH, 9_000.0, 6.0);
    let before = c.t.studio.song().clone();
    let bell = c.screen(300.0, 6.0);
    for _ in 0..5 {
        c.scroll(bell, -20.0);
    }
    let wider = c.stored(width(0)).unwrap();
    assert!(wider > 1.2, "{wider}");
    assert_eq!(c.chosen(), Some(0));
    let after = c.t.studio.song().clone();
    // Another point is another step.
    let notch = c.screen(9_000.0, 0.0);
    c.scroll(notch, 20.0);
    assert!(c.stored(width(2)).unwrap() < 1.0);
    assert!(c.t.undo());
    assert_eq!(*c.t.studio.song(), after);
    assert!(c.t.undo());
    assert_eq!(*c.t.studio.song(), before);
    c.look();
    // A shelf has no width, and nor has an empty place.
    for place in [c.screen(3_000.0, 6.0), c.screen(1_000.0, -12.0)] {
        c.scroll(place, -20.0);
        assert_eq!(*c.t.studio.song(), before);
    }
}

#[test]
fn an_icon_and_the_dials_change_the_chosen_point() {
    for by in BOTH {
        let mut c = With::new(LARGE);
        c.put(0, BELL, 300.0, 6.0);
        c.put(1, BELL, 3_000.0, 6.0);
        c.press_at(c.screen(3_000.0, 6.0), 1);
        let parts = c.parts();
        let before = c.t.studio.song().clone();
        c.press(parts.types[2], by);
        assert_eq!(
            (c.stored(shape(0)), c.stored(shape(1))),
            (Some(BELL), Some(HIGH_SHELF))
        );
        assert!(c.says(None).starts_with("High shelf"));
        assert!(c.t.undo());
        assert_eq!(*c.t.studio.song(), before);
        for (dial, id) in parts
            .dials
            .iter()
            .zip([frequency(1), gain(1), width(1), LEVEL])
        {
            let (value, others) = (c.t.value_of(*dial), c.stored(frequency(0)));
            match by {
                Mouse => c.t.turn(*dial, 20.0),
                Keyboard => {
                    c.t.focus(*dial);
                    c.t.key(Key::Up);
                }
            }
            assert!(c.stored(id).unwrap() > value);
            assert_eq!(c.stored(frequency(0)), others);
        }
    }
}

#[test]
fn tab_alone_reaches_every_control_of_a_middle_point() {
    for back in [false, true] {
        let mut c = With::new(LARGE);
        for (place, hertz) in [100.0, 1_000.0, 9_000.0].into_iter().enumerate() {
            c.put(place, BELL, hertz, 6.0);
        }
        c.t.focus(c.parts().keys[1]);
        c.t.key(Key::Enter);
        c.look();
        let parts = c.parts();
        let mut wanted = vec![parts.side.unwrap()];
        wanted.extend(&parts.types);
        wanted.extend(&parts.dials);
        for _ in 0..200 {
            let modifiers = Modifiers {
                shift: back,
                ..Modifiers::default()
            };
            c.t.send(Event::KeyDown {
                key: Key::Tab,
                modifiers,
                repeat: false,
            });
            c.look();
            assert_eq!(c.chosen(), Some(1), "passing a point chooses nothing");
            wanted.retain(|id| c.t.focused() != Some(*id));
        }
        assert!(wanted.is_empty(), "{wanted:?}");
        // What the keys do is about the point that has them, and chooses it.
        c.t.focus(parts.keys[2]);
        c.t.key(Key::Left);
        c.look();
        assert_eq!(c.chosen(), Some(2));
        c.t.focus(parts.keys[0]);
        c.t.key(Key::Backspace);
        c.look();
        assert_eq!((c.there(), c.chosen()), (vec![1, 2], Some(1)));
        c.t.focus(parts.keys[2]);
        c.t.key(Key::Character('+'));
        c.look();
        assert_eq!(c.chosen(), Some(0));
        let added = c.stored(frequency(0)).unwrap();
        assert!(added > 2_500.0, "{added}");
    }
}

#[test]
fn the_ready_made_settings_are_in_the_menu() {
    let presets = effect_presets(equaliser::ID);
    assert_eq!(presets.len(), ADD);
    for by in BOTH {
        let mut c = With::new(LARGE);
        // A point that no setting has.
        c.put(7, BELL, 500.0, 6.0);
        let [_, _, menu] = c.t.slot(0);
        for (place, preset) in presets.iter().enumerate().skip(1) {
            let before = c.t.studio.song().clone();
            c.t.studio.history.end_step();
            c.t.pick(menu, place, by);
            c.look();
            let items = c.t.studio.tree.get::<MenuButton>(menu).unwrap().items();
            assert!(items[place] == items[place].clone().ticked(true));
            let count = preset.values.iter().filter(|(id, _)| id.0 % 10 == 0);
            assert_eq!(c.there().len(), count.count(), "{}", preset.name);
            for (id, value) in preset.values {
                assert_eq!(c.stored(*id), Some(*value), "{}", preset.name);
            }
            assert!(c.chosen().is_some());
            assert!(c.t.undo());
            assert_eq!(*c.t.studio.song(), before, "{}", preset.name);
            assert!(c.t.redo());
        }
        c.t.studio.history.end_step();
        // The mouse's aim does not count separators.
        c.t.pick(menu, PUT_BACK, Keyboard);
        c.look();
        assert_eq!((c.there(), c.stored(LEVEL)), (vec![], None));
        c.t.pick(menu, PUT_BACK + 1, Keyboard);
        assert!(!c.t.effects()[0].1.is_on());
    }
}

#[test]
fn two_points_in_one_place_can_be_pulled_apart() {
    let mut c = With::new(LARGE);
    c.put(0, BELL, 100.0, 6.0);
    c.put(1, BELL, 1_000.0, 6.0);
    c.press_at(c.screen(1_000.0, 6.0), 1);
    c.put(0, BELL, 1_000.0, 6.0);
    assert_eq!(c.chosen(), Some(1));
    let to = c.screen(5_000.0, 6.0);
    c.t.drag(c.screen(1_000.0, 6.0), to);
    assert!(c.stored(frequency(1)).unwrap() > 4_500.0);
    assert_eq!(c.stored(frequency(0)), Some(1_000.0));
}

#[test]
fn listen_follows_the_chosen_point_and_is_never_in_the_song() {
    let folder = Folder::new();
    let mut c = With::in_app(folder.start(), LARGE);
    c.put(0, BELL, 60.0, 6.0);
    c.put(1, BELL, 15_000.0, 6.0);
    c.press_at(c.screen(60.0, 6.0), 1);
    c.t.command_shift_k();
    c.t.play('a');
    c.t.wait(9_600);
    let all = c.t.listen(9_600);
    let journal = folder.join("Data/Unsaved/1/Untitled.echea/journal.log");
    let song = c.t.studio.song().clone();
    let written = std::fs::read(&journal).unwrap();
    let listen = c.parts().side.unwrap();
    c.t.leave();
    let off = c.fill(listen);
    c.press(listen, Mouse);
    c.t.leave();
    assert_ne!(c.fill(listen), off, "it is blue");
    assert_eq!(c.listened(), Some(1.0));
    c.press_at(c.screen(15_000.0, 6.0), 1);
    assert_eq!(c.listened(), Some(2.0));
    c.t.wait(9_600);
    let air = c.t.listen(9_600);
    assert!(air < all / 4.0, "{air} of {all}");
    assert_eq!((c.stored(LISTEN), c.t.studio.song()), (None, &song));
    assert_eq!(std::fs::read(&journal).unwrap(), written);
    // What the export and Save use is the song itself.
    c.t.save_as(folder.join("One.echea"));
    c.look();
    assert_eq!(c.listened(), Some(2.0));
    c.t.command('n', false);
    assert!(c.t.studio.sound.listening().is_none(), "in another song");
}

#[test]
fn an_export_while_listening_is_the_same() {
    let export = |listens: bool| {
        let folder = Folder::new();
        let mut t = folder.start();
        t.click(60, 0);
        let mut c = With::in_app(t, LARGE);
        c.put(0, BELL, 300.0, 6.0);
        if listens {
            c.press(c.parts().side.unwrap(), Mouse);
            assert_eq!(c.listened(), Some(1.0));
        }
        c.t.export();
        c.t.export_to(folder.join("Tune.wav"));
        c.t.finish();
        std::fs::read(folder.join("Tune.wav")).unwrap()
    };
    assert!(export(true) == export(false));
}

#[test]
fn listen_ends_with_whatever_it_is_about() {
    let listening = || {
        let mut c = With::new(LARGE);
        c.put(0, BELL, 300.0, 6.0);
        c.press(c.parts().side.unwrap(), Keyboard);
        assert_eq!(c.listened(), Some(1.0));
        c
    };
    let ends: [fn(&mut With); 5] = [
        |c| c.press(c.parts().side.unwrap(), Mouse),
        |c| c.press(c.t.slot(0)[1], Mouse),
        |c| c.t.do_to(0, ADD + 2 + REMOVE, Keyboard),
        |c| c.double_click(c.screen(300.0, 6.0)),
        |c| {
            c.t.add_track();
        },
    ];
    for (i, end) in ends.into_iter().enumerate() {
        let mut c = listening();
        end(&mut c);
        c.look();
        assert!(c.t.studio.sound.listening().is_none(), "{i}");
    }
}

#[test]
fn the_whole_card_shows_at_every_size() {
    for size in [crate::SMALLEST_WINDOW, LARGE, (1280.0, 1000.0)] {
        for count in [0, 1, POINTS] {
            let mut c = With::new(size);
            for place in 0..count {
                // The widest words.
                c.put(place, HIGH_SHELF, 19_990.0 / (place + 1) as f32, -17.5);
            }
            let parts = c.parts();
            let card = c.t.studio.sound_panel.cards()[1];
            c.t.reach(parts.dials[3]);
            c.t.reach(card);
            let whole = c.t.studio.tree.rect(card);
            let low = size == crate::SMALLEST_WINDOW;
            assert_eq!(whole.w, if low { 600.0 } else { 340.0 }, "{size:?}");
            let mut ids = vec![parts.sentence, parts.picture];
            ids.extend(parts.side);
            ids.extend(&parts.types);
            ids.extend(&parts.dials);
            ids.extend(c.t.slot(0));
            for (i, id) in ids.iter().enumerate() {
                let area = c.t.studio.tree.rect(*id);
                if *id != parts.picture {
                    // A point can be in the middle of the picture.
                    assert!(c.t.is_visible(*id), "{size:?} {i}");
                }
                assert!(area.y >= whole.y && area.y + area.h <= whole.y + whole.h);
                assert!(area.x >= whole.x && area.x + area.w <= whole.x + whole.w);
                for other in &ids[..i] {
                    let both = area.intersect(c.t.studio.tree.rect(*other));
                    assert!(both.w <= 0.01 || both.h <= 0.01, "{size:?}: they overlap");
                }
            }
            c.t.words_fit(parts.sentence);
            for id in parts.side.iter().chain(&parts.dials) {
                c.t.words_fit(*id);
            }
            if count == POINTS {
                let add = c.screen(50.0, 12.0);
                c.double_click(add);
                assert_eq!(c.says(None), "8 points is the most for now");
                c.t.words_fit(parts.sentence);
            }
            if low {
                assert_eq!(c.t.studio.tree.rect(parts.picture).w, 250.0);
            }
        }
    }
}

#[test]
fn only_the_chosen_point_is_filled() {
    let mut c = With::new(LARGE);
    c.put(0, BELL, 300.0, 6.0);
    c.put(1, BELL, 3_000.0, 6.0);
    c.press_at(c.screen(3_000.0, 6.0), 1);
    let mut scene = Scene::default();
    c.t.studio.paint(&mut scene);
    let filled = |[x, y]: [f32; 2]| {
        let middle = |rect: &Rect| [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
        let mut dots = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad {
                rect,
                fill,
                border_color,
                radius,
                ..
            } if *radius > 5.0
                && rect.w < 20.0
                && (middle(rect)[0] - x).abs() < 0.5
                && (middle(rect)[1] - y).abs() < 0.5 =>
            {
                Some(fill == border_color)
            }
            _ => None,
        });
        dots.next().expect("the point shows")
    };
    assert!(!filled(c.screen(300.0, 6.0)));
    assert!(filled(c.screen(3_000.0, 6.0)));
}

#[test]
fn nothing_is_drawn_while_nothing_moves() {
    let mut c = With::new(LARGE);
    c.put(0, BELL, 300.0, 6.0);
    c.t.leave();
    c.look();
    c.t.studio.update();
    c.look();
    assert_ne!(c.t.studio.wake(), Wake::NextFrame);
    assert!(!c.t.studio.update());
}

#[test]
fn a_ready_made_setting_bends_the_curve_to_its_place() {
    let mut c = With::new(LARGE);
    let start = Instant::now();
    c.t.studio.set_motion(Motion::Full);
    let curve = |c: &mut With, after: u64| {
        c.t.studio.set_time(start + Duration::from_millis(after));
        c.look();
        let mut scene = Scene::default();
        c.t.studio.paint(&mut scene);
        let area = c.t.studio.tree.rect(c.parts().picture);
        let lines = scene.items().filter_map(|(item, _)| match item {
            Primitive::Line { from, .. } if area.contains(*from) => Some(*from),
            _ => None,
        });
        lines.collect::<Vec<_>>()
    };
    let flat = curve(&mut c, 0);
    let [_, _, menu] = c.t.slot(0);
    c.t.pick(menu, 1, Keyboard);
    let first = curve(&mut c, 0);
    let half = curve(&mut c, 125);
    let there = curve(&mut c, 250);
    assert_ne!(there, flat);
    assert_ne!(half, there, "it is still on its way");
    assert_ne!(half, first, "and has set out");
    // Undo bends it back.
    assert!(c.t.undo());
    let back = curve(&mut c, 250);
    assert_ne!(back, flat, "it is still on its way back");
    assert_eq!(curve(&mut c, 500), flat);
}
