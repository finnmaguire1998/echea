//! Chooses which part of a sound plays as a person would, with real files.

use std::{f32::consts::TAU, path::PathBuf, slice::from_ref};

use fq_gfx::Primitive;
use fq_media::peaks::Peaks;
use fq_model::{ControlId, DeviceId, SoundFile, Track, Zone};
use fq_ui::{look, tree::Key};

use super::{
    drop_tests::{kick, wav, write},
    file_tests::Folder,
    tests::Test,
    *,
};
use crate::{
    sound_panel::PLAY,
    waveform::{Edge, Waveform, with_edge},
};

const LOOP: ControlId = ControlId(8);
const SMALL: (f32, f32) = crate::SMALLEST_WINDOW;
const LARGE: (f32, f32) = (1280.0, 800.0);
/// The first drum of a new rack.
const PAD: u8 = 36;
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..PLAIN
};
/// Option on a Mac.
const WORD: Modifiers = Modifiers {
    word: true,
    ..PLAIN
};
const PLAIN: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: false,
    control: false,
};
const STILL: [f32; 2] = [0.0, 0.0];

/// A steady sine of 480 Hz.
fn sine(frames: usize) -> Vec<f32> {
    let sample = |i| 0.25 * (i as f32 * TAU / 100.0).sin();
    (0..frames).map(sample).collect()
}

impl Test {
    /// A new song with this sound on a track of its own.
    fn with_sound(folder: &Folder, samples: &[f32]) -> Self {
        let mut t = folder.start();
        t.resize(LARGE);
        t.bring_in_sound(&write(&folder.join("Sound.wav"), samples));
        t
    }

    /// The same, held and looped.
    fn with_loop(folder: &Folder, samples: &[f32]) -> Self {
        let mut t = Self::with_sound(folder, samples);
        t.set_sound_loop(true);
        t
    }

    /// The same, on a pad of a drum rack.
    fn with_pad(folder: &Folder, samples: &[f32]) -> Self {
        let mut t = folder.start();
        t.resize(LARGE);
        t.add_with(1);
        t.show_sound_tab();
        let file = write(&folder.join("Sound.wav"), samples);
        t.on_to_pad(&file, PAD);
        t
    }

    fn on_to_pad(&mut self, file: &PathBuf, note: u8) {
        let point = self.middle(self.pad(note));
        self.drop_at(from_ref(file), Some(point));
        self.wait_for_sounds();
        self.wait(20_000);
    }

    fn bring_in_sound(&mut self, file: &PathBuf) {
        self.drop_files(from_ref(file));
        self.wait_for_sounds();
        // It plays once by itself.
        self.wait(20_000);
    }

    fn shown_device(&self) -> DeviceId {
        let song = self.studio.song();
        match self.studio.sound_panel.pad() {
            Some(pad) => song.pad(pad).unwrap().instrument().0,
            None => {
                let track = song.track(self.studio.tracks.chosen).unwrap();
                track.instrument().0
            }
        }
    }

    fn zone(&self) -> Zone {
        self.studio
            .song()
            .zone(self.shown_device())
            .unwrap()
            .clone()
    }

    fn places(&self) -> [u64; 4] {
        let zone = self.zone();
        [zone.start, zone.loop_start, zone.loop_end, zone.end]
    }

    fn apply_all(&mut self, commands: impl IntoIterator<Item = Command>) {
        for command in commands {
            self.studio.apply(command);
        }
        self.studio.history.end_step();
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn set_sound_loop(&mut self, on: bool) {
        let (device, on) = (self.shown_device(), f32::from(on));
        let set = |control| Command::SetControl(device, control, Some(on));
        self.apply_all([set(PLAY), set(LOOP)]);
    }

    fn set_sound_part(&mut self, start: u64, loops: [u64; 2], end: u64) {
        let zone = Zone {
            start,
            end,
            loop_start: loops[0],
            loop_end: loops[1],
            ..self.zone()
        };
        self.apply_all([Command::SetZone(self.shown_device(), Some(Box::new(zone)))]);
    }

    /// Chooses a track and shows its instrument.
    fn show_sound_of(&mut self, place: usize) {
        self.studio.choose_place(place, &mut self.text);
        self.studio.show_panel(SOUND, true);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn picture(&self) -> &Waveform {
        let (wave, _) = self.studio.sound_panel.wave();
        self.studio.tree.get::<Waveform>(wave).unwrap()
    }

    fn picture_area(&self) -> Rect {
        let (wave, _) = self.studio.sound_panel.wave();
        self.studio.tree.rect(wave)
    }

    /// The handle of an edge, if it shows.
    fn handle_of(&mut self, edge: Edge) -> Option<[f32; 2]> {
        // Beside the pads it can be partly out of sight.
        self.reach(self.studio.sound_panel.wave().0);
        self.picture().hold(self.picture_area(), edge)
    }

    fn edges(&self) -> Vec<Edge> {
        let (picture, area) = (self.picture(), self.picture_area());
        let shows = |edge: &Edge| picture.hold(area, *edge).is_some();
        Edge::ALL.into_iter().filter(shows).collect()
    }

    fn press_with(&mut self, point: [f32; 2], clicks: u32, modifiers: Modifiers) {
        self.send(Event::PointerDown {
            point,
            clicks,
            modifiers,
        });
    }

    fn lift_edge(&mut self, point: [f32; 2]) {
        self.send(Event::PointerUp { point });
    }

    /// Drags an edge this far, in three moves.
    fn pull_edge(&mut self, edge: Edge, by: f32, modifiers: Modifiers) {
        let [x, y] = self.handle_of(edge).expect("it shows");
        self.press_with([x, y], 1, modifiers);
        for part in [0.3, 0.7, 1.0] {
            let point = [x + by * part, y];
            self.send(Event::PointerMove { point });
        }
        self.lift_edge([x + by, y]);
    }

    fn double_click_edge(&mut self, edge: Edge) {
        let point = self.handle_of(edge).expect("it shows");
        for clicks in [1, 2] {
            self.press_with(point, clicks, PLAIN);
            self.lift_edge(point);
        }
    }

    fn zoom_picture(&mut self, by: f32, x: f32) {
        let area = self.picture_area();
        let point = [x, area.y + area.h / 2.0];
        let amount = [by, by];
        self.send(Event::Zoom { point, amount });
    }

    fn scroll_picture(&mut self, delta: [f32; 2]) {
        let area = self.picture_area();
        let point = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.send(Event::Scroll { point, delta });
    }

    /// The sample under the pointer.
    fn sample_at(&self, x: f32) -> f64 {
        let (seen, scale) = self.picture().view();
        seen.start + f64::from(x - self.picture_area().x - 12.0) / scale
    }

    /// Whether the line below the picture says just this.
    fn line_says(&mut self, wanted: &[&str]) -> bool {
        let area = self.picture_area();
        let mut scene = Scene::default();
        self.studio.paint(&mut scene);
        let below = Rect::new(area.x - 1.0, area.y + area.h - 20.0, area.w + 2.0, 20.0);
        let widths = scene.items().filter_map(|(item, _)| match item {
            Primitive::Text { layout, origin, .. } if below.contains(*origin) => {
                Some(layout.width())
            }
            _ => None,
        });
        let widths: Vec<_> = widths.collect();
        let text = &mut self.text;
        let mut width = |words: &&str| text.layout(words, look::SMALL_TEXT, None).width();
        widths == wanted.iter().map(&mut width).collect::<Vec<_>>()
    }

    /// Whether anything is heard in the next tenth of a second.
    fn is_heard(&mut self) -> bool {
        self.studio.update();
        let heard = self.listen(4_800) > 0.001;
        self.wait(60_000);
        heard
    }

    fn edge_keys(&self) -> [WidgetId; 4] {
        self.studio.sound_panel.wave().1
    }
}

#[test]
fn a_drag_follows_the_pointer_without_jumping() {
    let folder = Folder::new();
    for in_rack in [false, true] {
        let make = if in_rack {
            Test::with_pad
        } else {
            Test::with_sound
        };
        let mut t = make(&folder, &kick());
        t.set_sound_loop(true);
        t.set_sound_part(2_000, [4_000, 8_000], 10_000);
        assert_eq!(t.edges(), Edge::ALL);
        let (_, scale) = t.picture().view();
        for (place, edge) in Edge::ALL.into_iter().enumerate() {
            for (modifiers, finer) in [(PLAIN, 1.0), (SHIFT, 10.0)] {
                let (before, from) = (t.studio.song().clone(), t.places()[place]);
                // Held beside its line, and not where the others are.
                let [x, y] = t.handle_of(edge).unwrap();
                let held = [x + 3.0, y];
                t.press_with(held, 1, modifiers);
                assert_eq!(t.places()[place], from, "a press does not move it");
                let to = [held[0] + 20.0, y + 30.0];
                t.send(Event::PointerMove { point: to });
                t.lift_edge(to);
                let moved = t.places()[place] as f64 - from as f64;
                let wanted = 20.0 / scale / finer;
                assert!((moved - wanted).abs() <= 1.0, "{edge:?} {moved} {wanted}");
                t.is_one_step(&before);
                t.undo();
            }
        }
    }
}

#[test]
fn what_an_edge_pushed_comes_back_with_it() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &kick());
    t.set_sound_part(0, [4_000, 8_000], 12_000);
    let before = t.studio.song().clone();
    let [x, y] = t.handle_of(Edge::Start).unwrap();
    let (_, scale) = t.picture().view();
    let at = |samples: f64| [x + (samples * scale) as f32, y];
    t.press_with([x, y], 1, PLAIN);
    t.send(Event::PointerMove { point: at(7_000.0) });
    let [start, loop_start, loop_end, end] = t.places();
    assert!((6_950..=7_050).contains(&start));
    assert_eq!((loop_start, loop_end, end), (start, 8_000, 12_000));
    t.send(Event::PointerMove { point: at(2_000.0) });
    assert_eq!(t.places()[1..], [4_000, 8_000, 12_000]);
    t.lift_edge(at(2_000.0));
    t.is_one_step(&before);
}

#[test]
fn a_drag_stops_at_the_side_of_the_picture() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &kick());
    t.set_sound_part(0, [4_000, 8_000], 12_000);
    let x = t.handle_of(Edge::LoopStart).unwrap()[0];
    t.zoom_picture(8.0, x);
    let (seen, _) = t.picture().view();
    t.pull_edge(Edge::LoopStart, -3_000.0, PLAIN);
    assert_eq!(t.places()[1], seen.start.ceil() as u64);
    assert_eq!(t.picture().view().0, seen, "it did not scroll");
}

#[test]
fn edges_in_their_first_places_can_each_be_held() {
    let folder = Folder::new();
    for (edge, by) in [
        (Edge::Start, 30.0),
        (Edge::LoopStart, 30.0),
        (Edge::LoopEnd, -30.0),
        (Edge::End, -30.0),
    ] {
        let mut t = Test::with_loop(&folder, &kick());
        let old = t.zone();
        t.pull_edge(edge, by, PLAIN);
        let new = t.zone();
        assert_ne!(new, old);
        assert_eq!(new, with_edge(&old, edge, edge.of(&new)), "{edge:?}");
        if edge == Edge::LoopStart {
            assert_eq!(new.start, 0);
        }
        if edge == Edge::LoopEnd {
            assert_eq!(new.end, old.end);
        }
    }
    // The start and the end of a loop in one place can both be held, each from its side.
    let mut t = Test::with_loop(&folder, &kick());
    t.set_sound_part(0, [6_000, 6_064], 12_000);
    let [x, y] = t.handle_of(Edge::LoopStart).unwrap();
    t.drag([x - 8.0, y], [x - 48.0, y]);
    assert!(t.places()[1] < 6_000 && t.places()[2] == 6_064);
    t.undo();
    let [x, y] = t.handle_of(Edge::LoopEnd).unwrap();
    t.drag([x + 8.0, y], [x + 48.0, y]);
    assert!(t.places()[1] == 6_000 && t.places()[2] > 6_064);
}

#[test]
fn a_double_click_takes_an_edge_to_its_end() {
    let folder = Folder::new();
    for (edge, wanted) in [
        (Edge::Start, [0, 4_000, 8_000, 10_000]),
        (Edge::LoopStart, [2_000, 2_000, 8_000, 10_000]),
        (Edge::LoopEnd, [2_000, 4_000, 10_000, 10_000]),
        (Edge::End, [2_000, 4_000, 8_000, 12_000]),
    ] {
        let mut t = Test::with_loop(&folder, &kick());
        t.set_sound_part(2_000, [4_000, 8_000], 10_000);
        let before = t.studio.song().clone();
        t.double_click_edge(edge);
        assert_eq!(t.places(), wanted, "{edge:?}");
        t.is_one_step(&before);
    }
}

#[test]
fn a_hand_that_shakes_does_not_spoil_a_double_click() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    t.set_sound_part(3_000, [3_000, 10_000], 10_000);
    let [x, _] = t.handle_of(Edge::Start).unwrap();
    t.zoom_picture(4.0, x);
    t.scroll_picture([40.0, 0.0]);
    let point = t.handle_of(Edge::Start).unwrap();
    t.press_with(point, 1, PLAIN);
    t.lift_edge(point);
    t.press_with(point, 2, PLAIN);
    let beside = [point[0] + 2.0, point[1]];
    t.send(Event::PointerMove { point: beside });
    t.lift_edge(beside);
    assert_eq!(t.places()[0], 0);
}

#[test]
fn an_edge_out_of_sight_cannot_be_held() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    t.set_sound_part(3_000, [3_000, 10_000], 10_000);
    let [x, y] = t.handle_of(Edge::Start).unwrap();
    t.zoom_picture(4.0, x);
    let left = t.picture_area().x + 12.0;
    // The line is 4 points left of the middle of its handle.
    let line = t.handle_of(Edge::Start).unwrap()[0] - 4.0;
    t.scroll_picture([line - left + 6.0, 0.0]);
    assert_eq!(t.edges(), []);
    let before = t.studio.song().clone();
    t.drag([left + 1.0, y], [left + 30.0, y]);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_end_reaches_the_last_sample_whatever_the_length() {
    let folder = Folder::new();
    for frames in (5_000..5_010).chain([44_099, 47_999]) {
        let mut t = Test::with_sound(&folder, &vec![0.1; frames]);
        let before = t.studio.song().clone();
        t.pull_edge(Edge::End, 30.0, PLAIN);
        assert_eq!(*t.studio.song(), before, "{frames}");
        t.pull_edge(Edge::End, -60.0, PLAIN);
        t.pull_edge(Edge::End, 90.0, PLAIN);
        assert_eq!(t.places()[3], frames as u64);
    }
}

#[test]
fn a_click_on_an_edge_changes_nothing() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &kick());
    let before = t.studio.song().clone();
    for edge in Edge::ALL {
        let point = t.handle_of(edge).unwrap();
        t.drag(point, point);
        t.double_click_edge(edge);
    }
    assert_eq!(*t.studio.song(), before);
    t.undo();
    assert_ne!(*t.studio.song(), before, "there was no empty step");
}

#[test]
fn arrow_keys_move_an_edge() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &kick());
    t.set_sound_part(2_000, [4_000, 8_000], 10_000);
    let (_, scale) = t.picture().view();
    let keys = t.edge_keys();
    for (place, key_widget) in keys.into_iter().enumerate() {
        t.focus_by_key(key_widget);
        let points = |points: f64| (points / scale).round() as i64;
        for (modifiers, by) in [(PLAIN, points(1.0)), (SHIFT, points(10.0)), (WORD, 1)] {
            for (key, by) in [(Key::Right, by), (Key::Left, -by)] {
                let (before, from) = (t.studio.song().clone(), t.places()[place]);
                t.key_with(key, modifiers);
                assert_eq!(t.places()[place] as i64, from as i64 + by);
                assert_eq!(t.focused(), Some(key_widget));
                t.is_one_step(&before);
                // Each press is a step of its own.
                t.key_with(key, modifiers);
                t.undo();
                assert_eq!(t.places()[place] as i64, from as i64 + by);
                t.undo();
            }
        }
    }
}

#[test]
fn zoomed_in_an_arrow_key_still_moves_a_sample() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    t.set_sound_part(2_000, [2_000, 10_000], 10_000);
    let x = t.handle_of(Edge::Start).unwrap()[0];
    t.zoom_picture(1e6, x);
    assert_eq!(t.picture().view().1, 8.0);
    t.focus_by_key(t.edge_keys()[0]);
    t.key(Key::Right);
    assert_eq!(t.places()[0], 2_001);
    t.key_with(Key::Left, SHIFT);
    assert_eq!(t.places()[0], 2_000);
}

#[test]
fn tab_goes_through_the_edges_that_show() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    let [start, loop_start, loop_end, end] = t.edge_keys();
    let after = |t: &mut Test, count: usize| {
        t.focus(t.studio.sound_panel.replace().unwrap());
        let mut all = Vec::new();
        for _ in 0..count {
            t.key(Key::Tab);
            all.push(t.focused().unwrap());
        }
        all
    };
    let first_dial = t.dial(ControlId(1));
    assert_eq!(after(&mut t, 3), [start, end, first_dial]);
    t.set_sound_loop(true);
    let all = [start, loop_start, loop_end, end, first_dial];
    assert_eq!(after(&mut t, 5), all);
}

#[test]
fn the_edges_of_the_loop_show_with_hold_and_loop_only() {
    let folder = Folder::new();
    for make in [Test::with_sound, Test::with_pad] {
        let mut t = make(&folder, &kick());
        for (hold, repeat) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let device = t.shown_device();
            let set = |control, value| Command::SetControl(device, control, Some(value));
            t.apply_all([set(PLAY, hold), set(LOOP, repeat)]);
            let both = hold == 1.0 && repeat == 1.0;
            let wanted = if both {
                Edge::ALL.to_vec()
            } else {
                vec![Edge::Start, Edge::End]
            };
            assert_eq!(t.edges(), wanted, "{hold} {repeat}");
            if !both {
                // Near the bottom, the line of the start can still be held.
                let (old, area) = (t.zone(), t.picture_area());
                let low = [area.x + 14.0, area.y + area.h - 27.0];
                t.drag(low, [low[0] + 30.0, low[1]]);
                assert!(t.zone().start > 0);
                t.undo();
                assert_eq!(t.zone(), old);
            }
        }
    }
}

#[test]
fn the_pointer_is_an_arrow_over_an_edge() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &kick());
    for edge in Edge::ALL {
        let point = t.handle_of(edge).unwrap();
        t.move_to(point);
        assert_eq!(t.studio.tree.pointer_shape(), PointerShape::Sideways);
    }
    t.move_to(t.middle(t.studio.sound_panel.wave().0));
    assert_eq!(t.studio.tree.pointer_shape(), PointerShape::Usual);
}

#[test]
fn zooming_keeps_what_is_under_the_pointer() {
    let folder = Folder::new();
    for frames in [1, 64, 12_000, 300 * 48_000] {
        let mut t = Test::with_sound(&folder, &vec![0.1; frames]);
        let (seen, fitted) = t.picture().view();
        assert_eq!((seen.start, seen.end), (0.0, frames as f64), "it fits");
        let area = t.picture_area();
        let x = area.x + 12.0 + (area.w - 24.0) * 0.4;
        let under = t.sample_at(x);
        t.zoom_picture(3.0, x);
        let (_, scale) = t.picture().view();
        if fitted < 8.0 {
            assert!(scale > fitted);
            assert!((t.sample_at(x) - under).abs() < 1.0);
        }
        t.zoom_picture(1e9, x);
        assert_eq!(t.picture().view().1, 8.0, "{frames}");
        t.zoom_picture(1e-9, x);
        assert_eq!(t.picture().view().0, seen);
    }
}

#[test]
fn scrolling_moves_along_the_sound_if_it_is_zoomed_in() {
    let folder = Folder::new();
    for frames in [1, 12_000, 300 * 48_000] {
        let mut t = Test::with_sound(&folder, &vec![0.1; frames]);
        // Enough cards to scroll.
        for _ in 0..Track::MOST_EFFECTS {
            let echo = ActionId::AddEffect(fq_devices::echo::ID);
            t.studio.run(echo, false, &mut t.text);
            t.studio.refresh();
        }
        t.studio.run(ActionId::ShowInstrument, false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(t.chain_scroll(), STILL);
        t.scroll_picture([30.0, 2.0]);
        assert_eq!(t.chain_scroll(), [30.0, 0.0], "the cards scroll");
        t.scroll_picture([-30.0, 2.0]);
        assert_eq!(t.chain_scroll(), STILL);

        let area = t.picture_area();
        t.zoom_picture(10.0, area.x + area.w / 2.0);
        let (before, scale) = t.picture().view();
        t.scroll_picture([30.0, 2.0]);
        let (after, _) = t.picture().view();
        if frames == 1 {
            assert_eq!(t.chain_scroll(), [30.0, 0.0], "it cannot be zoomed in");
            continue;
        }
        assert_eq!(t.chain_scroll(), STILL);
        let moved = after.start - before.start;
        assert!((moved - 30.0 / scale).abs() < 1.0);
        // At its end the cards stay as well.
        t.scroll_picture([1e9, 2.0]);
        t.scroll_picture([30.0, 2.0]);
        assert_eq!(t.picture().view().0.end, frames as f64);
        assert_eq!(t.chain_scroll(), STILL);
        // Up and down is for the cards.
        t.scroll_picture([2.0, 30.0]);
        assert_eq!(t.chain_scroll(), [30.0, 0.0]);
    }
}

#[test]
fn nothing_scrolls_or_zooms_during_a_drag() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    let area = t.picture_area();
    t.zoom_picture(4.0, area.x + 12.0);
    let (seen, _) = t.picture().view();
    let [x, y] = t.handle_of(Edge::Start).unwrap();
    t.press_with([x, y], 1, PLAIN);
    t.send(Event::PointerMove {
        point: [x + 50.0, y],
    });
    let zone = t.zone();
    t.scroll_picture([40.0, 0.0]);
    t.zoom_picture(2.0, x);
    assert_eq!((t.picture().view().0, t.zone()), (seen, zone));
    t.lift_edge([x + 50.0, y]);
}

#[test]
fn an_edge_out_of_sight_comes_into_view_for_the_keyboard() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    let area = t.picture_area();
    t.zoom_picture(20.0, area.x + 12.0);
    assert_eq!(t.edges(), [Edge::Start]);
    t.focus(t.edge_keys()[0]);
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.edge_keys()[3]));
    assert_eq!(t.edges(), [Edge::End]);
    // It stays in view as it moves.
    let shown = t.picture().view().0;
    for _ in 0..80 {
        t.key_with(Key::Left, SHIFT);
        assert_eq!(t.edges(), [Edge::End]);
    }
    assert_ne!(t.picture().view().0, shown);
}

#[test]
fn a_tiny_sound_has_edges_that_cannot_move() {
    let folder = Folder::new();
    for frames in [1, 64] {
        let mut t = Test::with_loop(&folder, &vec![0.2; frames]);
        let before = t.studio.song().clone();
        assert_eq!(t.edges(), Edge::ALL);
        for (edge, keys) in Edge::ALL.into_iter().zip(t.edge_keys()) {
            for by in [-25.0, 25.0] {
                t.pull_edge(edge, by, PLAIN);
            }
            t.double_click_edge(edge);
            t.focus(keys);
            for key in [Key::Left, Key::Right] {
                for modifiers in [PLAIN, SHIFT, WORD] {
                    t.key_with(key, modifiers);
                }
            }
        }
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn the_line_says_where_the_edges_are() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &vec![0.1; 48_000 * 70]);
    t.set_sound_part(1_536, [5_760, 20_000], 3_036_000);
    t.leave();
    assert!(t.line_says(&["Start 0.032 s", "End 1 min 3.250 s"]));
    t.focus_by_key(t.edge_keys()[1]);
    assert!(t.line_says(&["Loop start 0.120 s"]));
    t.key_with(Key::Right, WORD);
    assert!(t.line_says(&["Loop start 0.120 s"]));
    t.focus(t.dial(ControlId(1)));
    let point = t.handle_of(Edge::End).unwrap();
    t.press_with(point, 1, PLAIN);
    assert!(t.line_says(&["End 1 min 3.250 s"]));
    t.lift_edge(point);
    t.focus(t.dial(ControlId(1)));
    assert!(t.line_says(&["Start 0.032 s", "End 1 min 3.250 s"]));
}

#[test]
fn letting_go_plays_the_sound_once() {
    let folder = Folder::new();
    for make in [Test::with_sound, Test::with_pad] {
        let mut t = make(&folder, &kick());
        t.wait(60_000);
        assert!(!t.is_heard());
        let [x, y] = t.handle_of(Edge::End).unwrap();
        t.press_with([x, y], 1, PLAIN);
        t.send(Event::PointerMove {
            point: [x - 20.0, y],
        });
        assert!(!t.is_heard(), "it is still held");
        t.lift_edge([x - 20.0, y]);
        assert!(t.is_heard());
        assert!(!t.is_heard(), "only once");
        t.focus(t.edge_keys()[3]);
        t.key(Key::Left);
        assert!(!t.is_heard(), "the keyboard makes no sound");
        t.double_click_edge(Edge::End);
        assert!(t.is_heard());
        // While the song plays, that is what is heard.
        t.key(Key::Space);
        assert!(t.studio.is_playing());
        t.pull_edge(Edge::End, -20.0, PLAIN);
        assert!(!t.is_heard());
    }
}

/// The largest step between two samples.
fn largest_step(heard: &[f32]) -> f32 {
    let steps = heard.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn a_held_note_follows_the_loop_and_never_clicks() {
    let folder = Folder::new();
    let mut t = Test::with_loop(&folder, &sine(48_000));
    t.set_sound_part(0, [10_000, 30_000], 48_000);
    t.play('a');
    t.device.record(4_800);
    let steady = t.device.record(48_000).0;
    let loudest = steady.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    assert!(loudest > 0.005, "a note is held");
    // A tone moves this far between two samples. A fade between two places in it, or from
    // silence, adds a little. A click would be about 16 times as much.
    let tone = loudest * TAU / 100.0;
    let most = 1.8 * tone;
    assert!(largest_step(&steady) < most);
    let mut heard = vec![*steady.last().unwrap()];
    for edge in [Edge::LoopStart, Edge::LoopEnd, Edge::Start, Edge::End] {
        let [x, y] = t.handle_of(edge).unwrap();
        t.press_with([x, y], 1, PLAIN);
        for step in 0..120 {
            let far = 90.0 * (step as f32 * 0.37).sin();
            t.send(Event::PointerMove {
                point: [x + far, y],
            });
            heard.extend(t.device.record(200 + 37 * step).0);
            t.studio.update();
        }
        t.lift_edge([x, y]);
    }
    let step = largest_step(&heard);
    assert!(step < most, "{step} {most}");
    // It repeats as it would if the loop had been there from the start.
    t.set_sound_part(0, [10_000, 10_480], 48_000);
    // What letting go played has ended by then.
    t.wait(96_000);
    let (now, _) = t.device.record(4_800);
    let far = (now.windows(481)).map(|pair| (pair[0] - pair[480]).abs());
    let far = far.fold(0.0, f32::max);
    assert!(far < 0.05 * loudest, "{far} {loudest}");
    assert!(largest_step(&now) > 0.0, "it is still heard");
}

#[test]
fn a_held_note_changes_while_the_loop_is_dragged() {
    let folder = Folder::new();
    let heard = |by: f32| {
        // Quiet at first, and loud from the middle on.
        let mut samples: Vec<_> = sine(48_000).iter().map(|s| s * 0.1).collect();
        samples.extend(sine(48_000));
        let mut t = Test::with_loop(&folder, &samples);
        t.set_sound_part(0, [0, 20_000], 96_000);
        t.wait(120_000);
        t.play('a');
        t.listen(4_800);
        let [x, y] = t.handle_of(Edge::LoopEnd).unwrap();
        t.press_with([x, y], 1, PLAIN);
        t.send(Event::PointerMove { point: [x + by, y] });
        // The button is still down.
        t.wait(48_000);
        t.listen(24_000)
    };
    let (still, dragged) = (heard(0.0), heard(300.0));
    assert!(still > 0.0005 && dragged > 5.0 * still, "{still} {dragged}");
}

#[test]
fn a_part_without_silence_that_repeats_is_saved() {
    let folder = Folder::new();
    let mut samples = vec![0.0; 24_000];
    samples.extend(sine(24_000));
    let mut t = Test::with_loop(&folder, &samples);
    t.wait(100_000);
    let before = {
        t.play('a');
        let heard = t.listen(9_600);
        t.lift('a');
        t.wait(60_000);
        heard
    };
    assert!(before < 0.001, "it starts with silence");
    let (_, scale) = t.picture().view();
    t.pull_edge(Edge::Start, (24_500.0 * scale) as f32, PLAIN);
    t.pull_edge(Edge::LoopEnd, (-9_000.0 * scale) as f32, PLAIN);
    t.wait(60_000);
    t.play('a');
    assert!(t.listen(2_400) > 0.005, "it starts at once");
    t.device.record(96_000);
    assert!(t.listen(4_800) > 0.005, "it is held");
    t.lift('a');
    let (zone, project) = (t.zone(), folder.join("Tune.echea"));
    t.save_as(project.clone());
    drop(t);
    let mut t = folder.start();
    t.resize(LARGE);
    t.open(project);
    t.wait_for_sounds();
    t.show_sound_of(1);
    assert_eq!(t.zone(), zone);
    assert_eq!(t.edges(), Edge::ALL);
}

#[test]
fn the_zoom_stays_after_an_edit_and_goes_with_the_sound() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    let whole = t.picture().view().0;
    let zoomed = |t: &mut Test| {
        let area = t.picture_area();
        t.zoom_picture(4.0, area.x + 12.0);
        t.picture().view().0
    };
    let close = zoomed(&mut t);
    assert_ne!(close, whole);
    t.pull_edge(Edge::Start, 40.0, PLAIN);
    assert_eq!(t.picture().view().0, close);
    t.undo();
    assert_eq!(t.picture().view().0, close);

    // Another track, and back.
    let first = t.studio.tracks.chosen;
    t.bring_in_sound(&write(&folder.join("Other.wav"), &kick()[..6_000]));
    assert_eq!(t.picture().view().0, 0.0..6_000.0);
    t.studio.choose_place(1, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.tracks.chosen, first);
    assert_eq!(t.picture().view().0, whole);

    // Another sound in its place, and undoing that.
    zoomed(&mut t);
    let other = write(&folder.join("New.wav"), &kick()[..9_000]);
    let point = t.middle(t.studio.sound_panel.wave().0);
    t.drop_at(&[other], Some(point));
    t.wait_for_sounds();
    assert_eq!(t.picture().view().0, 0.0..9_000.0);
    t.undo();
    t.wait_for_sounds();
    assert_eq!(t.picture().view().0, whole);
}

#[test]
fn each_pad_shows_its_own_sound() {
    let folder = Folder::new();
    let mut t = Test::with_pad(&folder, &kick());
    t.on_to_pad(&write(&folder.join("Other.wav"), &kick()[..6_000]), PAD + 2);
    assert_eq!(t.picture().view().0, 0.0..6_000.0);
    t.pull_edge(Edge::Start, 40.0, PLAIN);
    assert!(t.zone().start > 0);
    t.tap_pad(PAD);
    assert_eq!(t.picture().view().0, 0.0..12_000.0);
    assert_eq!(t.zone().start, 0);
}

#[test]
fn tab_reaches_the_picture_of_a_pad_before_the_pad_itself() {
    let folder = Folder::new();
    let mut t = Test::with_pad(&folder, &kick());
    t.focus(t.studio.sound_panel.replace().unwrap());
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.edge_keys()[0]));
    let (volume, own) = (
        t.studio.sound_panel.pad_card().card,
        t.studio.sound_panel.cards()[0],
    );
    let x = |t: &Test, id| t.studio.tree.rect(id).x;
    assert!(x(&t, own) < x(&t, volume));
    // A drum without a sound file keeps the card of the pad first.
    t.tap_pad(PAD + 2);
    assert!(x(&t, t.studio.sound_panel.cards()[0]) > x(&t, volume));
}

#[test]
fn a_sound_that_is_missing_or_being_read_has_no_edges() {
    let folder = Folder::new();
    let mut t = Test::with_sound(&folder, &kick());
    let sound: SoundFile = t.zone().sound;
    let project = folder.join("Tune.echea");
    t.save_as(project.clone());
    drop(t);
    let file = project.join("media").join(&sound.file);
    let bytes = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();

    let mut t = folder.start();
    t.resize(LARGE);
    t.open(project);
    t.wait_for_sounds();
    t.show_sound_of(1);
    assert!(t.picture().is_empty());
    let (wave, _) = t.studio.sound_panel.wave();
    assert!(!t.is_visible(wave), "a message is in its place");

    // The same file brings it back.
    std::fs::write(&file, &bytes).unwrap();
    let back = write(&folder.join("Sound.wav"), &kick());
    let card = t.middle(t.studio.sound_panel.cards()[0]);
    t.drop_at(&[back], Some(card));
    t.wait_for_sounds();
    assert!(t.is_visible(wave));
    assert_eq!(t.edges(), [Edge::Start, Edge::End]);

    // Until it has been read, there is nothing to hold.
    t.studio.loader.forget_all();
    t.set_sound_part(0, [0, 12_000], 11_000);
    assert!(t.picture().is_empty() && t.edges().is_empty());
    assert!(t.is_visible(wave) && t.line_says(&[]));
    let point = t.middle(wave);
    t.drag(point, [point[0] + 30.0, point[1]]);
    t.wait_for_sounds();
    assert_eq!(t.edges(), [Edge::Start, Edge::End]);
    assert_eq!(t.places(), [0, 0, 12_000, 11_000]);
}

#[test]
fn the_picture_fits_in_every_window() {
    let folder = Folder::new();
    for (size, expanded) in [(SMALL, false), (SMALL, true), (LARGE, false), (LARGE, true)] {
        for make in [Test::with_sound, Test::with_pad] {
            for effects in [0, Track::MOST_EFFECTS] {
                let mut t = make(&folder, &kick());
                t.set_sound_loop(true);
                t.resize(size);
                t.expand(expanded);
                for _ in 0..effects {
                    let echo = ActionId::AddEffect(fq_devices::echo::ID);
                    t.studio.run(echo, false, &mut t.text);
                    t.studio.refresh();
                }
                t.studio.run(ActionId::ShowInstrument, false, &mut t.text);
                t.studio.refresh();
                t.studio.layout(t.size, &mut t.text);
                let (wave, _) = t.studio.sound_panel.wave();
                let area = t.picture_area();
                let panel = t.studio.tree.rect(t.studio.ids.sound.id);
                let what = format!("{size:?} {expanded} {effects} {area:?} {panel:?}");
                assert!(area.h >= 56.0 + 20.0, "{what}");
                let has_pads = t.studio.sound_panel.pad().is_some();
                if !has_pads {
                    assert_eq!(area.intersect(panel), area, "{what}");
                    assert!(area.w >= 480.0, "{what}");
                }
                assert_eq!(t.edges(), Edge::ALL, "{what}");
                assert!(t.is_visible(wave), "{what}");
                let dials: Vec<_> = t.studio.sound_panel.controls().map(|c| c.0).collect();
                let area = t.studio.tree.rect(wave);
                // All of it shows beside the pads, without scrolling.
                let mut room = panel;
                if has_pads {
                    let board = t.studio.tree.rect(t.studio.sound_panel.board.holder);
                    room.x = board.x + board.w;
                    room.w = panel.x + panel.w - room.x;
                    assert!(area.w >= 480.0_f32.min(room.w - 56.0), "{what}");
                }
                assert_eq!(area.intersect(room), area, "{what}");
                for dial in &dials {
                    let dial = t.studio.tree.rect(*dial);
                    assert!(area.intersect(dial).is_empty(), "{what} {dial:?}");
                }
                // Nothing on the card is cut off by it, or overlaps.
                let panel = &t.studio.sound_panel;
                let [name, about] = panel.file().unwrap();
                let mut parts = vec![wave, panel.name(None), name, about];
                parts.push(panel.replace().unwrap());
                parts.extend(&dials);
                let card = t.studio.tree.rect(panel.cards()[0]);
                let areas: Vec<_> = parts.iter().map(|id| t.studio.tree.rect(*id)).collect();
                for (place, area) in areas.iter().enumerate() {
                    assert_eq!(area.intersect(card), *area, "{what} {card:?}");
                    for other in &areas[..place] {
                        let shared = area.intersect(*other);
                        assert!(shared.is_empty(), "{what} {area:?} {other:?}");
                    }
                }
                // One line of main dials.
                let top = t.studio.tree.rect(dials[0]).y;
                for dial in &dials[..4] {
                    assert_eq!(t.studio.tree.rect(*dial).y, top);
                }
                println!("{what}");
            }
        }
    }
}

/// Run with `cargo test --release -p fq-app sound_is_drawn -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, which needs a release build"]
fn a_long_sound_is_drawn_fast_enough() {
    let folder = Folder::new();
    let frames = 300 * 48_000;
    let mono = wav(48_000, &sine(2 * frames));
    // The same bytes as two sides.
    let mut stereo = mono;
    stereo[22..24].copy_from_slice(&2_u16.to_le_bytes());
    stereo[28..32].copy_from_slice(&(48_000_u32 * 8).to_le_bytes());
    stereo[32..34].copy_from_slice(&8_u16.to_le_bytes());
    let file = folder.join("Long.wav");
    std::fs::write(&file, stereo).unwrap();
    let mut t = folder.start();
    t.resize((2_560.0, 1_440.0));
    t.bring_in_sound(&file);
    t.set_sound_loop(true);
    t.expand(true);
    assert_eq!(t.zone().sound.frames, frames as u64);
    let side = sine(frames);
    let mut times: Vec<_> = (0..9)
        .map(|_| {
            let started = Instant::now();
            std::hint::black_box(Peaks::new(&side, Some(&side)));
            started.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("finding its peaks: {:.1} ms", times[4]);
    let (wave, _) = t.studio.sound_panel.wave();
    let mut worst = 0.0_f64;
    for zoom in 0..26 {
        let area = t.studio.tree.rect(wave);
        let mut times: Vec<_> = (0..40)
            .map(|_| {
                let mut scene = Scene::default();
                let started = Instant::now();
                t.studio.paint(&mut scene);
                started.elapsed().as_secs_f64() * 1_000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let (_, scale) = t.picture().view();
        println!("{zoom}: {scale:.6} points a sample, {:.3} ms", times[20]);
        worst = worst.max(times[20]);
        t.zoom_picture(2.0, area.x + area.w / 3.0);
    }
    println!(
        "the whole window, at worst {worst:.3} ms, picture {:?}",
        t.picture_area()
    );
    assert!(worst <= 2.0);
}
