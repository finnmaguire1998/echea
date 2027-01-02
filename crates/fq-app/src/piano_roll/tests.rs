use fq_gfx::TextSystem;
use fq_ui::tree::{Services, Tree};

use super::*;
use crate::keys::tests::NoClipboard;

const BARS: i64 = 64;
const WINDOW: Size = Size { w: 800.0, h: 400.0 };

/// A roll that is 64 bars long, which no song can be yet.
struct Long {
    tree: Tree,
    text: TextSystem,
}

impl Long {
    /// The one note is given in steps.
    fn new(start: i64, length: i64) -> Self {
        let mut roll = PianoRoll::new(&Song::default(), TrackId::new(0), Some(ClipId::new(0)));
        // The song's part is shorter than this roll, and is not what is tested here.
        roll.growth = None;
        roll.set_length(bar_start(BARS));
        let note = Note {
            pitch: 60,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
            velocity: VELOCITY,
        };
        roll.notes.push((NoteId::new(7), note));
        let mut long = Self {
            tree: Tree::new(roll),
            text: TextSystem::default(),
        };
        long.tree.layout(WINDOW, &mut long.text);
        let mut services = Services {
            text: &mut long.text,
            clipboard: &mut NoClipboard,
        };
        let _ = long.tree.focus(long.tree.root(), &mut services);
        long
    }

    fn roll(&mut self) -> &mut PianoRoll {
        self.tree.get_mut(self.tree.root()).unwrap()
    }

    fn send(&mut self, event: Event) {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut NoClipboard,
        };
        let _ = self.tree.event(&event, &mut services);
        let roll = self.roll();
        for command in roll.take_commands() {
            if let Command::AddNote(_, _, note) = command {
                roll.notes[0].1 = note;
            }
        }
        self.tree.layout(WINDOW, &mut self.text);
    }

    fn point(&mut self, step: i64, along: f32) -> [f32; 2] {
        let cell = self.roll().cell(WINDOW.area(), 60, step);
        [cell.x + cell.w * along, cell.y + cell.h / 2.0]
    }

    fn down(&mut self, step: i64, along: f32) {
        let point = self.point(step, along);
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
    }

    fn end(&mut self) {
        self.send(Event::KeyDown {
            key: Key::End,
            modifiers: Modifiers::default(),
            repeat: false,
        });
    }

    /// The note's first step and length.
    fn note(&mut self) -> (i64, i64) {
        let note = self.roll().result()[0];
        let steps = |ticks| ticks / TICKS_PER_SIXTEENTH;
        (steps(note.start), steps(note.length))
    }

    fn notes_drawn(&self) -> Vec<Rect> {
        let mut scene = Scene::default();
        self.tree.paint(&mut scene);
        let quads = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. }
                if [
                    Theme::Charcoal.track_note(0, VELOCITY),
                    Theme::Charcoal.chosen_note_at(VELOCITY),
                ]
                .contains(fill) =>
            {
                Some(*rect)
            }
            _ => None,
        });
        quads.collect()
    }
}

#[test]
fn every_drum_has_a_named_row() {
    let rows = Rows::Drums;
    let names: Vec<_> = (0..rows.len()).map(|row| rows.name(row)).collect();
    assert_eq!(
        names,
        ["Tom", "Open hat", "Closed hat", "Clap", "Snare", "Kick"]
    );
    for place in PLACES {
        let row = rows.row(place.pitch).unwrap();
        assert_eq!(rows.pitch(row), Some(place.pitch));
        assert_eq!(rows.name(row), place.name);
    }
    assert_eq!(rows.row(60), None);
    assert_eq!((rows.pitch(6), rows.name(6)), (None, String::new()));
    let mut text = TextSystem::default();
    for name in names {
        let width = text.layout(&name, look::TINY_TEXT, None).width();
        // There are 10 points between a name and the grid.
        assert!(width + 10.0 + 12.0 <= DRUM_NAMES, "{name} is {width} wide");
    }
}

/// The lit rows, and what is behind the lit names.
fn lit(long: &Long) -> [Vec<Rect>; 2] {
    let mut scene = Scene::default();
    long.tree.paint(&mut scene);
    [Theme::Charcoal.lit_row(), Theme::Charcoal.accent()].map(|color| {
        let quads = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == color => Some(rect.intersect(clip)),
            _ => None,
        });
        quads.filter(|rect| !rect.is_empty()).collect()
    })
}

#[test]
fn a_played_note_lights_its_row_and_name() {
    let mut long = Long::new(0, 1);
    // The highest and lowest rows too, at the usual height and the least.
    for lowest in [false, true] {
        if lowest {
            long.send(Event::Zoom {
                point: [400.0, 200.0],
                amount: [1.0, 0.01],
            });
            assert_eq!(long.roll().down.scale(), LOWEST_ROW);
        }
        for pitch in [127, 0, 61, 60] {
            assert_eq!(lit(&long), [vec![], vec![]]);
            long.roll().show_pitch(pitch);
            assert!(long.roll().light(1 << pitch));
            assert!(!long.roll().light(1 << pitch), "nothing new");
            long.tree.layout(WINDOW, &mut long.text);
            let cell = long.roll().cell(WINDOW.area(), pitch, 0);
            let [rows, names] = lit(&long);
            let ([row], [name]) = (&rows[..], &names[..]) else {
                panic!("{pitch}: {rows:?} {names:?}")
            };
            assert!((row.y - cell.y).abs() < 0.01 && (row.h - cell.h).abs() < 0.01);
            assert_eq!((row.x, row.x + row.w), (NAMES, WINDOW.w - 8.0));
            assert!(name.x >= 0.0 && name.x + name.w <= NAMES);
            // At the edge of the grid, only part of it fits beside such a low row.
            let middle = cell.y + cell.h / 2.0;
            assert!(name.y < middle && middle < name.y + name.h);
            assert!(long.roll().light(0));
        }
    }
    // Its text is on top of everything else, so that no neighbour's name covers it.
    long.roll().light(1 << 59);
    let mut scene = Scene::default();
    long.tree.paint(&mut scene);
    let items: Vec<_> = scene.items().map(|(item, _)| item).collect();
    let behind = items.iter().position(
        |item| matches!(item, Primitive::Quad { fill, .. } if *fill == Theme::Charcoal.accent()),
    );
    let behind = behind.unwrap();
    assert!(matches!(
        items[behind + 1],
        Primitive::Text { color, .. } if *color == Theme::Charcoal.on_accent()
    ));
    let names_after = items[behind + 2..].iter().filter(|item| {
        matches!(item, Primitive::Text { origin, .. } if origin[0] < NAMES && origin[1] > NUMBERS)
    });
    assert_eq!(names_after.count(), 0);
}

#[test]
fn a_long_loop_starts_at_a_readable_size() {
    let mut long = Long::new(0, 1);
    let cell = long.roll().cell(WINDOW.area(), 60, 0);
    assert_eq!((cell.x, cell.w), (NAMES, 6.0));
}

#[test]
fn notes_show_and_move_at_the_end_of_a_long_loop() {
    let last = BARS * 16 - 1;
    let mut long = Long::new(last, 1);
    assert_eq!(long.notes_drawn(), []);
    long.end();
    assert_eq!(long.notes_drawn().len(), 1);
    long.down(last, 0.5);
    let point = long.point(last - 20, 0.5);
    long.send(Event::PointerMove { point });
    assert_eq!(long.note(), (last - 20, 1));
    let point = long.point(last + 50, 0.5);
    long.send(Event::PointerMove { point });
    assert_eq!(long.note(), (last, 1));
}

#[test]
fn a_note_longer_than_the_view_can_be_moved_and_stretched() {
    let mut long = Long::new(0, 640);
    let [drawn] = long.notes_drawn()[..] else {
        panic!("it is drawn once")
    };
    assert!(drawn.w < 1000.0, "its far end is cropped");
    long.down(10, 0.5);
    let point = long.point(30, 0.5);
    long.send(Event::PointerMove { point });
    assert_eq!(long.note(), (20, 640));
    // Past the end of the loop, one movement after another.
    for _ in 0..500 {
        let point = [5000.0, point[1]];
        long.send(Event::PointerMove { point });
    }
    assert_eq!(long.note(), (384, 640));
    long.send(Event::PointerUp { point });
    long.end();
    long.down(BARS * 16 - 1, 0.95);
    let point = long.point(BARS * 16 - 40, 0.5);
    long.send(Event::PointerMove { point });
    assert_eq!(long.note(), (384, 601));
}

#[test]
fn a_note_longer_than_the_loop_does_not_crash() {
    let mut long = Long::new(0, 2000);
    long.down(3, 0.5);
    let point = long.point(9, 0.5);
    long.send(Event::PointerMove { point });
    assert_eq!(long.note(), (0, 2000));
}

#[test]
fn close_lines_and_numbers_are_left_out() {
    // How many ticks apart neighbours must be, for each width of a quarter note.
    let bar = bar_start(1);
    let quarter = TICKS_PER_QUARTER;
    for (width, lines, numbers) in [
        (24.0, quarter / 4, 1),
        (23.0, quarter, 1),
        (6.0, quarter, 2),
        (5.0, bar, 2),
        (1.4, 4 * bar, 8),
        (0.3, 16 * bar, 64),
    ] {
        let mut long = Long::new(0, 1);
        let roll = long.roll();
        roll.set_length(bar_start(4096));
        roll.first_middle = None;
        roll.across.set_scale(width / quarter as f64);
        long.tree.layout(WINDOW, &mut long.text);
        let roll = long.roll();
        let shown = roll.lines(Theme::Charcoal);
        assert_eq!((shown[0].0, shown[1].0), (0, lines), "{width}");
        let bars = &roll.numbers;
        assert_eq!((bars[0].0, bars[1].0), (0, numbers), "{width}");
    }
}
