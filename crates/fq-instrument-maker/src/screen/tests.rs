use std::{fs, path::PathBuf};

use fq_gfx::Primitive;
use fq_ui::tree::{Clipboard, Modifiers};

use super::*;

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

struct Shown {
    screen: Screen,
    text: TextSystem,
    size: Size,
}

impl Shown {
    fn new(folder: Option<&Path>, size: Size) -> Self {
        let mut shown = Self {
            screen: Screen::new(folder),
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
        assert_eq!(Screen::new(Some(&folder)).theme(), theme);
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
    assert_eq!(Screen::new(Some(&folder)).zoom_for(FIRST), 1.25);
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
fn files_held_over_light_the_box_and_dropping_says_they_cannot_be_read_yet() {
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

    let before = shown.texts().len();
    shown.screen.hover_files(true);
    shown.screen.drop_files(&["Piano C3.wav".into()]);
    shown.layout();
    assert!(!edge(&shown));
    assert_eq!(shown.screen.status(), CANNOT_READ);
    assert_eq!(shown.texts().len(), before + 1);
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
