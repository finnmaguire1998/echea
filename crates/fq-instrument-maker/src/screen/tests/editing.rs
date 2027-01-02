//! Tests of changing a recording.

use super::*;

impl Shown {
    pub(super) fn middle(&self, id: impl Fn(&Ids) -> WidgetId) -> [f32; 2] {
        let rect = self.rect(id);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    fn press_on(&mut self, id: impl Fn(&Ids) -> WidgetId) {
        let point = self.middle(id);
        self.click(point);
    }

    fn chosen_row(&self) -> Row {
        let id = self.screen.chosen.unwrap();
        self.screen.instrument.row(id).unwrap().clone()
    }

    /// Whether the control is on the screen.
    fn shows(&self, id: impl Fn(&Ids) -> WidgetId) -> bool {
        let point = self.middle(&id);
        self.screen.tree.hit_test(point) == Some(id(&self.screen.ids))
    }
}

#[test]
fn every_control_fits_and_nothing_covers_another() {
    for size in [SMALLEST, FIRST] {
        let (shown, _, _folder) = with(&four(), &format!("controls-{}", size.w), size);
        let controls: [fn(&Ids) -> WidgetId; 9] = [
            |i| i.wave,
            |i| i.down,
            |i| i.up,
            |i| i.yes,
            |i| i.soft,
            |i| i.loud,
            |i| i.tuning,
            |i| i.loudness,
            |i| i.even,
        ];
        let areas: Vec<_> = controls.iter().map(|id| shown.rect(id)).collect();
        for (i, one) in areas.iter().enumerate() {
            assert!(shown.shows(controls[i]), "{size:?} {i} {one:?}");
            assert!(one.x + one.w <= size.w && one.y + one.h <= size.h - STATUS_HEIGHT);
            for other in &areas[i + 1..] {
                assert!(one.intersect(*other).is_empty(), "{one:?} {other:?}");
            }
        }
    }
}

#[test]
fn the_note_moves_by_one_key_is_heard_and_yes_removes_the_mark() {
    let (mut shown, device, _folder) = with(&four(), "move", FIRST);
    let before = shown.chosen_row().placed;
    assert!(!before.sure && shown.shows(|i| i.yes));
    shown.press_on(|i| i.up);
    let moved = shown.chosen_row();
    assert_eq!(moved.item.name, "G4.wav");
    assert_eq!(moved.placed.key, before.key + 1);
    assert!(heard(&device));
    shown.press_on(|i| i.down);
    assert_eq!(shown.chosen_row().placed.key, before.key);
    // The mark stays until someone says so.
    assert!(!shown.chosen_row().placed.sure);
    shown.press_on(|i| i.yes);
    assert!(shown.chosen_row().placed.sure);
    assert!(!shown.shows(|i| i.yes));
    assert!(!shown.facts().ask);
}

#[test]
fn soft_and_loud_move_it_between_the_rows() {
    let (mut shown, _, _folder) = with(&four(), "rows", FIRST);
    shown.press_on(|i| i.soft);
    assert!(shown.chosen_row().placed.soft && shown.facts().soft);
    shown.press_on(|i| i.loud);
    assert!(!shown.chosen_row().placed.soft);
}

#[test]
fn a_drag_of_a_slider_is_one_step_and_a_double_click_puts_it_back() {
    let (mut shown, device, _folder) = with(&four(), "sliders", FIRST);
    let area = shown.rect(|i| i.loudness);
    let y = area.y + area.h / 2.0;
    shown.send(Event::PointerDown {
        point: [area.x + area.w / 2.0, y],
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    for x in [0.6, 0.8, 1.0] {
        shown.send(Event::PointerMove {
            point: [area.x + area.w * x, y],
        });
    }
    shown.send(Event::PointerUp {
        point: [area.x + area.w, y],
    });
    assert_eq!(shown.chosen_row().edit.gain_db, 12.0);
    assert_eq!(shown.facts().values[3], "+12.0 dB");
    assert!(heard(&device));
    assert!(shown.key('z'));
    assert_eq!(shown.chosen_row().edit.gain_db, 0.0);

    // By keyboard, each press is a step.
    let point = shown.middle(|i| i.tuning);
    shown.click(point);
    shown.press(Key::End);
    assert_eq!(shown.chosen_row().edit.tuning, 50.0);
    shown.press(Key::Left);
    assert_eq!(shown.chosen_row().edit.tuning, 49.0);
    shown.key('z');
    assert_eq!(shown.chosen_row().edit.tuning, 50.0);

    let area = shown.rect(|i| i.tuning);
    let point = [area.x + area.w * 0.8, area.y + area.h / 2.0];
    shown.click(point);
    shown.send(Event::PointerDown {
        point,
        clicks: 2,
        modifiers: Modifiers::default(),
    });
    shown.send(Event::PointerMove {
        point: [area.x, point[1]],
    });
    shown.send(Event::PointerUp { point });
    assert_eq!(shown.chosen_row().edit.tuning, 0.0);
    assert_eq!(shown.facts().values[2], "In tune");
}

/// A tone with half a second of silence on each side.
fn padded() -> Vec<u8> {
    let mut samples = vec![0.0; 24_000];
    samples.extend(sine(60, 0.5));
    samples.extend(vec![0.0; 24_000]);
    wav(&samples)
}

#[test]
fn silence_is_cut_off_and_the_edges_move_by_mouse_and_keyboard() {
    let (mut shown, _, _folder) = with(&[("C4.wav", padded())], "edges", FIRST);
    let row = shown.chosen_row();
    assert!(
        row.cut.start > 20_000 && row.cut.end < 52_000,
        "{}",
        row.cut.start
    );
    let area = shown.rect(|i| i.wave);
    let y = area.y + 10.0;
    let [start, end] = shown.facts().edges;
    // Drag the start to the very beginning.
    shown.send(Event::PointerDown {
        point: [area.x + area.w * start, y],
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    shown.send(Event::PointerMove { point: [area.x, y] });
    // Nothing changes until it is let go.
    assert_eq!(shown.chosen_row().cut.start, row.cut.start);
    shown.send(Event::PointerUp { point: [area.x, y] });
    assert_eq!(shown.chosen_row().cut.start, 0);
    assert_eq!(shown.facts().edges, [0.0, end]);
    shown.press(Key::Right);
    assert_eq!(shown.chosen_row().cut.start, 480);
    let before = shown.chosen_row().cut.end;
    shown.send(Event::KeyDown {
        key: Key::Left,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!(shown.chosen_row().cut.end, before - 480);
    for _ in 0..3 {
        shown.key('z');
    }
    assert_eq!(shown.chosen_row().cut.start, row.cut.start);
    assert_eq!(shown.chosen_row().cut.end, row.cut.end);
}

#[test]
fn the_button_evens_out_the_loudness() {
    let files = [
        ("C4.wav", wav(&sine(60, 0.5))),
        ("E4.wav", wav(&tone(64, 0.5, 0.2))),
    ];
    let (mut shown, _, _folder) = with(&files, "even", FIRST);
    shown.press_on(|i| i.even);
    let rows = shown.screen.instrument.rows();
    let loud: Vec<_> = rows
        .iter()
        .filter(|r| !r.placed.soft)
        .map(Row::loudness_db)
        .collect();
    assert!(
        loud.windows(2).all(|two| (two[0] - two[1]).abs() <= 1.0),
        "{loud:?}"
    );
    assert!(
        shown
            .screen
            .status()
            .starts_with("The lines on the map are level")
    );
}

#[test]
fn changing_a_note_that_sounds_makes_no_click() {
    let (mut shown, device, _folder) = with(&four(), "click", FIRST);
    shown.screen.letter(Letter::Note(12), true);
    let render = |blocks: usize| {
        let mut all = Vec::new();
        let mut device = device.lock().unwrap();
        let render = device.as_mut().unwrap();
        for _ in 0..blocks {
            let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
            render(&mut left, &mut right, 0);
            all.extend(left);
        }
        all
    };
    let mut sound = render(8);
    let mut loud = shown.chosen_row().edit.gain_db;
    for _ in 0..6 {
        loud -= 2.0;
        shown.screen.change(Change::Gain(loud));
        shown.screen.update(Instant::now());
        sound.extend(render(4));
    }
    assert!(sound.iter().any(|sample| sample.abs() > 0.01), "silence");
    // A tone of half level never moves further than this from one sample to the next.
    let most = sound
        .windows(2)
        .map(|two| (two[1] - two[0]).abs())
        .fold(0.0, f32::max);
    assert!(most < 0.1, "a step of {most}");
}

#[test]
fn the_line_of_the_loudest_recording_moves_too() {
    // Only one, so it is the loudest.
    let (mut shown, _device, _folder) = with(&four()[..1], "line", FIRST);
    let id = shown.screen.chosen.unwrap();
    let line = |shown: &Shown| {
        let map = shown.screen.tree.get::<Map>(shown.screen.ids.map);
        map.unwrap().level(id).unwrap()
    };
    let found = line(&shown);
    shown.screen.change(Change::Gain(6.0));
    let up = line(&shown);
    shown.screen.change(Change::Gain(-6.0));
    assert!(
        up > found && line(&shown) < found,
        "{found} {up} {}",
        line(&shown)
    );
}
