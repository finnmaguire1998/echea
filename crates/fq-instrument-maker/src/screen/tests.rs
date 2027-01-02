use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use fq_engine::player::LiveKey;
use fq_gfx::Primitive;
use fq_ui::tree::{Clipboard, Modifiers};

use super::*;
use crate::testing::{Device, Folder, Pretend, sine, tone, wav};

/// The window that opens first.
const FIRST: Size = Size::new(1280.0, 800.0);
const SMALLEST: Size = Size::new(SMALLEST_WINDOW.0, SMALLEST_WINDOW.1);

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn write(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A new folder that does not exist yet.
fn folder(name: &str) -> PathBuf {
    let name = format!("fq-maker-{name}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&folder);
    folder
}

/// The app as it is when opened again.
fn again(folder: &Path) -> Screen {
    Screen::new(Some(folder), Box::new(Pretend::default()))
}

struct Shown {
    screen: Screen,
    text: TextSystem,
    size: Size,
}

impl Shown {
    fn new(folder: Option<&Path>, size: Size) -> Self {
        let mut shown = Self {
            screen: Screen::new(folder, Box::new(Pretend::default())),
            text: TextSystem::default(),
            size,
        };
        shown.layout();
        shown
    }

    fn layout(&mut self) {
        self.screen.layout(self.size, &mut self.text);
    }

    fn send(&mut self, event: Event) -> bool {
        let redraw = self.screen.event(&event, &mut self.text, &mut NoClipboard);
        self.layout();
        redraw
    }

    fn key(&mut self, key: char) -> bool {
        let modifiers = Modifiers {
            command: true,
            ..Modifiers::default()
        };
        self.send(Event::KeyDown {
            key: Key::Character(key),
            modifiers,
            repeat: false,
        })
    }

    /// Every text that is drawn, with its area.
    fn texts(&self) -> Vec<Rect> {
        let mut scene = Scene::default();
        self.screen.paint(&mut scene);
        let texts = scene.items().filter_map(|(item, _)| match item {
            Primitive::Text { layout, origin, .. } => {
                let [x, y] = *origin;
                Some(Rect::new(x, y, layout.width(), layout.height()))
            }
            _ => None,
        });
        texts.collect()
    }

    fn colors(&self) -> Vec<Color> {
        let mut scene = Scene::default();
        self.screen.paint(&mut scene);
        let fills = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad { fill, .. } => Some(*fill),
            _ => None,
        });
        fills.collect()
    }
}

#[test]
fn everything_fits_the_smallest_window_and_the_first_one() {
    for size in [SMALLEST, FIRST, Size::new(2400.0, 1300.0)] {
        let shown = Shown::new(None, size);
        let texts = shown.texts();
        // The name, the button, the heading and the paragraph's lines.
        assert!(texts.len() >= 5, "{size:?}: {}", texts.len());
        for area in &texts {
            assert!(area.x >= 0.0 && area.y >= 0.0, "{size:?} {area:?}");
            assert!(area.x + area.w <= size.w, "{size:?} {area:?}");
            assert!(area.y + area.h <= size.h, "{size:?} {area:?}");
        }
        for (i, one) in texts.iter().enumerate() {
            for other in &texts[i + 1..] {
                assert!(one.intersect(*other).is_empty(), "{one:?} {other:?}");
            }
        }
        // The box is in the middle of the space between the bar and the status line.
        let area = shown.screen.drop_box();
        assert!((area.x + area.w / 2.0 - size.w / 2.0).abs() <= 1.0);
        let middle = BAR_HEIGHT + (size.h - BAR_HEIGHT - STATUS_HEIGHT) / 2.0;
        assert!((area.y + area.h / 2.0 - middle).abs() <= 1.0);
    }
}

#[test]
fn a_theme_is_shown_and_remembered() {
    let folder = folder("theme");
    let mut shown = Shown::new(Some(&folder), FIRST);
    assert_eq!(shown.screen.theme(), Theme::Charcoal);
    for theme in [Theme::Light, Theme::Black] {
        assert!(shown.screen.choose(Choice::Theme(theme)));
        shown.layout();
        assert!(shown.colors().contains(&theme.panel()), "{theme:?}");
        assert_eq!(again(&folder).theme(), theme);
    }
    assert!(!shown.screen.choose(Choice::Theme(Theme::Black)));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn command_keys_zoom_and_the_size_is_remembered() {
    let folder = folder("zoom");
    let mut shown = Shown::new(Some(&folder), FIRST);
    assert_eq!(shown.screen.zoom_for(FIRST), 1.0);
    assert!(shown.key('='));
    assert!(shown.key('+'));
    assert_eq!(shown.screen.zoom_for(FIRST), 1.25);
    assert_eq!(again(&folder).zoom_for(FIRST), 1.25);
    assert!(shown.key('-'));
    assert_eq!(shown.screen.zoom_for(FIRST), 1.1);
    assert!(shown.key('0'));
    assert_eq!(shown.screen.zoom_for(FIRST), 1.0);
    // Nothing bigger fits the smallest window.
    assert_eq!(shown.screen.zoom_for(SMALLEST), 1.0);
    assert!(!shown.screen.choose(Choice::ZoomIn));
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn files_held_over_light_the_box() {
    let mut shown = Shown::new(None, FIRST);
    // The box's edge is drawn in the accent, and nothing else in the box.
    let edge = |shown: &Shown| {
        let area = shown.screen.drop_box();
        let mut scene = Scene::default();
        shown.screen.paint(&mut scene);
        scene.items().any(|(item, _)| {
            matches!(item, Primitive::Quad { rect, fill, .. }
                if *fill == Theme::Charcoal.accent() && area.contains([rect.x, rect.y]))
        })
    };
    assert!(!edge(&shown));
    assert!(shown.screen.hover_files(true));
    assert!(!shown.screen.hover_files(true));
    shown.layout();
    assert!(edge(&shown));
    assert!(shown.screen.hover_files(false));
    shown.layout();
    assert!(!edge(&shown));
}

/// A window with these recordings dropped on it and read.
fn with(files: &[(&str, Vec<u8>)], name: &str, size: Size) -> (Shown, Device, Folder) {
    let folder = Folder::new(name);
    for (name, bytes) in files {
        folder.write(name, bytes);
    }
    let (output, device) = Pretend::new();
    let mut shown = Shown {
        screen: Screen::new(None, Box::new(output)),
        text: TextSystem::default(),
        size,
    };
    shown.layout();
    shown.drop(&[folder.path()]);
    (shown, device, folder)
}

/// Four recordings: two of one note at two strengths, one higher, and one whose name and
/// sound disagree.
fn four() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("C4.wav", wav(&sine(60, 0.5))),
        ("C4 soft.wav", wav(&tone(60, 0.5, 0.05))),
        ("E4.wav", wav(&sine(64, 0.5))),
        ("G4.wav", wav(&sine(69, 0.5))),
    ]
}

impl Shown {
    fn drop(&mut self, paths: &[PathBuf]) {
        self.screen.drop_files(paths);
        let started = Instant::now();
        while self.screen.loader.is_busy() {
            assert!(started.elapsed() < Duration::from_secs(60), "it hangs");
            self.screen.update(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        self.screen.update(Instant::now());
        self.layout();
    }

    fn rect(&self, id: impl Fn(&Ids) -> WidgetId) -> Rect {
        self.screen.tree.rect(id(&self.screen.ids))
    }

    fn click(&mut self, point: [f32; 2]) {
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        self.send(Event::PointerUp { point });
    }

    fn press(&mut self, key: Key) {
        self.send(Event::KeyDown {
            key,
            modifiers: Modifiers::default(),
            repeat: false,
        });
    }

    fn map(&self) -> &Map {
        self.screen.tree.get::<Map>(self.screen.ids.map).unwrap()
    }

    fn facts(&self) -> &Facts {
        let detail = self.screen.tree.get::<Detail>(self.screen.ids.detail);
        detail.unwrap().facts()
    }

    /// The middle of the block of a recording with this file name.
    fn block(&mut self, file: &str) -> [f32; 2] {
        let rows = self.screen.instrument.rows();
        let id = rows
            .iter()
            .find(|row| row.item.name == file)
            .unwrap()
            .item
            .id;
        let area = self.rect(|ids| ids.map);
        let block = self.map().blocks().iter().find(|b| b.id == id).unwrap();
        let rect = self.map().block_rect(area, block);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    /// The middle of the lower or upper half of a key.
    fn key_point(&self, pitch: u8, soft: bool) -> [f32; 2] {
        let area = self.rect(|ids| ids.keys);
        let key = Range::default().key_rect(area, pitch);
        let y = if soft { 0.25 } else { 0.75 };
        [key.x + key.w / 2.0, key.y + key.h * y]
    }
}

/// Whether the next blocks of the device have any sound.
fn heard(device: &Device) -> bool {
    let mut device = device.lock().unwrap();
    let render = device.as_mut().expect("the device is open");
    let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
    let mut any = false;
    for _ in 0..8 {
        render(
            &mut left,
            &mut right,
            fq_platform::audio::Extra {
                time: 0,
                more: &mut [],
            },
        );
        any |= left.iter().any(|sample| *sample != 0.0);
    }
    any
}

/// Renders until what was let go has faded away.
fn quiet(device: &Device) {
    let mut device = device.lock().unwrap();
    let render = device.as_mut().expect("the device is open");
    let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
    for _ in 0..2_000 {
        render(
            &mut left,
            &mut right,
            fq_platform::audio::Extra {
                time: 0,
                more: &mut [],
            },
        );
    }
}

#[test]
fn dropped_recordings_appear_in_the_list_and_on_the_map() {
    for size in [SMALLEST, FIRST] {
        let (shown, _, _folder) = with(&four(), &format!("map-{}", size.w), size);
        assert_eq!(shown.screen.instrument.len(), 4);
        assert_eq!(
            shown.screen.status(),
            "3 of 4 recordings are placed. One needs a look: the note isn't certain."
        );
        let map = shown.rect(|ids| ids.map);
        let blocks = shown.map().blocks();
        assert_eq!(blocks.len(), 4);
        let mut areas = Vec::new();
        for block in blocks {
            let area = shown.map().block_rect(map, block);
            assert!(
                area.x >= map.x && area.x + area.w <= map.x + map.w,
                "{area:?}"
            );
            assert!(
                area.y >= map.y && area.y + area.h <= map.y + map.h,
                "{area:?}"
            );
            areas.push(area);
        }
        for (i, one) in areas.iter().enumerate() {
            for other in &areas[i + 1..] {
                assert!(one.intersect(*other).is_empty(), "{one:?} {other:?}");
            }
        }
        // Everything is inside the window, and the parts do not overlap.
        let parts = [
            shown.rect(|ids| ids.list),
            map,
            shown.rect(|ids| ids.keys),
            shown.rect(|ids| ids.detail),
        ];
        for (i, one) in parts.iter().enumerate() {
            assert!(one.w > 0.0 && one.h > 0.0, "{size:?} {one:?}");
            assert!(one.y + one.h <= size.h - STATUS_HEIGHT, "{size:?} {one:?}");
            for other in &parts[i + 1..] {
                assert!(one.intersect(*other).is_empty(), "{one:?} {other:?}");
            }
        }
    }
}

#[test]
fn the_first_note_that_is_not_certain_is_chosen_after_a_drop() {
    let (shown, _, _folder) = with(&four(), "unsure", FIRST);
    assert_eq!(shown.facts().file, "G4.wav");
}

#[test]
fn a_long_list_starts_at_its_top_and_follows_the_choice() {
    let (mut shown, _, folder) = with(&four(), "long", SMALLEST);
    for i in 0..30 {
        folder.write(&format!("more/{i:02}.wav"), &wav(&sine(30 + i, 0.2)));
    }
    shown.drop(&[folder.path().join("more")]);
    let list = shown.rect(|ids| ids.list);
    let top = |shown: &mut Shown| {
        // The first row, below the header.
        shown.click([list.x + 30.0, list.y + 55.0]);
        shown.facts().values[0].clone()
    };
    assert_eq!(top(&mut shown), "F♯1");
    shown.press(Key::End);
    assert_eq!(shown.facts().values[0], "A4, not certain");
    assert_ne!(top(&mut shown), "F♯1");
    shown.press(Key::End);
    shown.press(Key::Home);
    assert_eq!(top(&mut shown), "F♯1");
}

#[test]
fn a_click_on_a_key_plays_and_lights_what_it_plays() {
    let (mut shown, device, _folder) = with(&four(), "keys", FIRST);
    assert!(!heard(&device));
    for (soft, file) in [(false, "C4.wav"), (true, "C4 soft.wav")] {
        let point = shown.key_point(60, soft);
        shown.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        assert!(heard(&device), "{file}");
        let lit: Vec<_> = shown.map().blocks().iter().filter(|b| b.lit).collect();
        assert_eq!(lit.len(), 1);
        assert_eq!(lit[0].soft, soft);
        shown.send(Event::PointerUp { point });
        assert!(shown.map().blocks().iter().all(|b| !b.lit));
        quiet(&device);
        assert!(!heard(&device));
    }
}

#[test]
fn letters_play_as_in_echea() {
    let (mut shown, device, _folder) = with(&four(), "letters", FIRST);
    assert!(shown.screen.letter(Letter::OctaveUp, true));
    assert!(shown.screen.letter(Letter::Note(0), true));
    assert_eq!(shown.screen.held, [(LiveKey(2), 60, 100)]);
    assert!(heard(&device));
    // The octave moves while it is down, and it still ends.
    shown.screen.letter(Letter::OctaveUp, true);
    shown.screen.letter(Letter::Note(0), false);
    assert_eq!(shown.screen.held, []);
    quiet(&device);
    assert!(!heard(&device));
    for _ in 0..2 {
        shown.screen.letter(Letter::Softer, true);
    }
    shown.screen.letter(Letter::Note(4), true);
    assert_eq!(shown.screen.held, [(LiveKey(6), 76, 60)]);
    assert!(shown.screen.release_all());
    assert_eq!(shown.screen.held, []);
}

#[test]
fn a_click_on_a_block_chooses_it_and_plays_it_and_the_keyboard_goes_on_from_there() {
    let (mut shown, device, _folder) = with(&four(), "choose", FIRST);
    let point = shown.block("E4.wav");
    shown.click(point);
    assert!(heard(&device));
    assert_eq!(shown.facts().file, "E4.wav");
    assert_eq!(shown.facts().values[0], "E4");
    assert_eq!(shown.screen.status(), "E4, loud.");
    shown.press(Key::Right);
    assert_eq!(shown.facts().file, "G4.wav");
    assert_eq!(shown.facts().values[0], "A4, not certain");
    assert!(shown.screen.status().starts_with("This sounds like A4"));
    shown.press(Key::Left);
    assert_eq!(shown.facts().file, "E4.wav");
}

#[test]
fn removing_and_undo_work_by_keyboard() {
    let (mut shown, _, _folder) = with(&four(), "remove", FIRST);
    let point = shown.block("E4.wav");
    shown.click(point);
    shown.press(Key::Delete);
    assert_eq!(shown.screen.instrument.len(), 3);
    assert!(shown.screen.status().starts_with("Removed “E4.wav”."));
    assert!(shown.key('z'));
    assert_eq!(shown.screen.instrument.len(), 4);
    let shift = Modifiers {
        command: true,
        shift: true,
        ..Modifiers::default()
    };
    shown.send(Event::KeyDown {
        key: Key::Character('z'),
        modifiers: shift,
        repeat: false,
    });
    assert_eq!(shown.screen.instrument.len(), 3);
    // Back to before anything was dropped.
    assert!(shown.key('z'));
    assert!(shown.key('z'));
    assert!(shown.screen.instrument.is_empty());
    assert!(shown.screen.drop_box().w > 0.0);
    assert!(shown.screen.can(Choice::Redo));
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_the_others_are_added() {
    let mut files = four();
    files.push(("broken.wav", b"not a sound".to_vec()));
    let (shown, _, folder) = with(&files, "broken", FIRST);
    assert_eq!(shown.screen.instrument.len(), 4);
    let status = shown.screen.status();
    assert!(
        status.starts_with("Couldn't read “broken.wav”: "),
        "{status}"
    );
    drop(folder);
}

#[test]
fn more_files_are_added_to_those_there() {
    let (mut shown, _, folder) = with(&four(), "more", FIRST);
    let more = folder.write("later/C5.wav", &wav(&sine(72, 0.5)));
    shown.drop(&[more]);
    assert_eq!(shown.screen.instrument.len(), 5);
    let empty = folder.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    shown.drop(&[empty]);
    assert_eq!(shown.screen.status(), "There are no sound files in that.");
    assert_eq!(shown.screen.instrument.len(), 5);
}

#[test]
fn the_top_bar_moves_the_window_apart_from_its_controls() {
    let shown = Shown::new(None, FIRST);
    assert!(shown.screen.moves_window([640.0, 26.0]));
    assert!(!shown.screen.moves_window([640.0, 400.0]));
    let name = shown.screen.rect_of_name();
    assert!(!shown.screen.moves_window([name.x + 5.0, name.y + 5.0]));
}

#[test]
fn the_name_leaves_room_for_the_windows_buttons() {
    let mut shown = Shown::new(None, SMALLEST);
    shown.screen.set_window_buttons(84.0);
    shown.layout();
    assert!(shown.screen.rect_of_name().x >= 84.0);
}
