//! How the rows of the list of tracks look, and what they say.

use fq_devices::presets::PRESETS;
use fq_gfx::{Color, Primitive, TextLayout};
use fq_model::{Track, TrackInfo};

use super::{
    tests::{Test, drawn},
    theme_tests::contrast,
    *,
};
use crate::track_list::Choice;

/// Track rows, and "Add track" below them.
const ROW: f32 = 46.0;
const ADD: f32 = 36.0;
/// Room for a focus ring above the first row.
const TOP: f32 = 4.0;
const SIZES: [(f32, f32); 3] = [crate::SMALLEST_WINDOW, (1000.0, 700.0), (1280.0, 800.0)];

/// A line of text: what it is, its area, its colour and what shows of it.
struct Line {
    text: TextLayout,
    area: Rect,
    color: Color,
    clip: Rect,
}

impl Test {
    /// A song of this many tracks, with the first of them chosen.
    fn with_tracks(count: usize, size: (f32, f32)) -> Self {
        let mut t = Self::new();
        for _ in 1..count {
            t.studio.add_track(Track::SYNTH, &mut t.text);
        }
        t.studio.choose_place(0, &mut t.text);
        t.resize(size);
        t
    }

    /// Lays out again after something changed without an event.
    fn settle(&mut self) {
        self.studio.layout(self.size, &mut self.text);
    }

    fn area(&self, id: WidgetId) -> Rect {
        self.studio.tree.rect(id)
    }

    fn plays(&self, place: usize) -> &str {
        self.studio.tracks.list.plays(&self.studio.tree, place)
    }

    fn times_named(&self) -> usize {
        self.studio.tracks.list.times_named(&self.studio.tree)
    }

    fn has_list(&self) -> bool {
        self.studio.tracks.list.is_shown(&self.studio.tree)
    }

    /// The text drawn inside a widget, from the top.
    fn lines_in(&self, id: WidgetId) -> Vec<Line> {
        let inside = self.area(id);
        let mut scene = Scene::default();
        self.studio.paint(&mut scene);
        let lines = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Text {
                layout,
                origin: [x, y],
                color,
            } => Some(Line {
                text: layout.clone(),
                area: Rect::new(*x, *y, layout.width(), layout.height()),
                color: *color,
                clip,
            }),
            _ => None,
        });
        lines.filter(|line| contains(inside, line.area)).collect()
    }

    /// Every focus ring, and what shows of it.
    pub fn rings_drawn(&self) -> Vec<(Rect, Rect)> {
        let ring = self.studio.theme().focus_ring();
        let mut scene = Scene::default();
        self.studio.paint(&mut scene);
        let rings = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Quad {
                rect,
                border,
                border_color,
                ..
            } if *border > 0.0 && *border_color == ring => Some((*rect, rect.intersect(clip))),
            _ => None,
        });
        rings.collect()
    }
}

fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - 0.01
        && inner.y >= outer.y - 0.01
        && inner.x + inner.w <= outer.x + outer.w + 0.01
        && inner.y + inner.h <= outer.y + outer.h + 0.01
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn middle(area: Rect) -> f32 {
    area.y + area.h / 2.0
}

#[test]
fn the_second_line_follows_the_sound() {
    let mut t = Test::new();
    assert_eq!(t.plays(0), PRESETS[0].name);
    t.show_sound_tab();
    t.choose_preset(2);
    assert_eq!(t.plays(0), PRESETS[2].name);
    assert!(t.undo());
    assert_eq!(t.plays(0), PRESETS[0].name);
    assert!(t.redo());
    assert_eq!(t.plays(0), PRESETS[2].name);
    t.add_with(1);
    assert_eq!([0, 1].map(|i| t.plays(i)), [PRESETS[2].name, "Plain Oak"]);
    // A row belongs to a place, so it changes when tracks change places.
    t.use_menu(0, Choice::Down);
    assert_eq!([0, 1].map(|i| t.plays(i)), ["Plain Oak", PRESETS[2].name]);
}

#[test]
fn editing_notes_does_not_work_out_what_a_track_plays() {
    let mut t = Test::new();
    t.add_with(1);
    t.click_clip(0);
    let before = t.times_named();
    assert!(before >= 2, "each track was named once");
    for step in 0..100 {
        let song = t.studio.song().clone();
        t.click(60 + (step / 32) as u8, step % 32);
        assert_ne!(*t.studio.song(), song, "{step} is an edit");
    }
    assert_eq!(t.times_named(), before);
}

#[test]
fn rows_fit_at_every_size() {
    for size in SIZES {
        for count in [1, 16] {
            let mut t = Test::with_tracks(count, size);
            for place in [0, count - 1] {
                t.studio.choose_place(place, &mut t.text);
                let mut info = t.infos()[place].clone();
                info.name = "Wide names".repeat(10);
                assert_eq!(info.name.len(), TrackInfo::MOST_NAME);
                t.studio.apply(Command::ChangeTrack(t.ids()[place], info));
                t.settle();
                if !t.has_list() {
                    assert_eq!(size, crate::SMALLEST_WINDOW);
                    check_strip(&t);
                    continue;
                }
                check_rows(&t, place, count);
            }
        }
    }
}

/// Checks the menu and the block that take the list's place in a small window.
fn check_strip(t: &Test) {
    let song = t.area(t.studio.ids.song);
    let ids = t.studio.tracks.list.strip();
    assert!(ids.iter().all(|id| t.is_visible(*id)));
    let [menu, block] = ids.map(|id| t.area(id));
    assert!(contains(song, menu) && contains(song, block));
    assert!(!overlaps(menu, block));
    let lines = t.lines_in(ids[0]);
    assert_eq!(lines.len(), 1, "the name fits in the menu");
    assert!(contains(lines[0].clip, lines[0].area), "nothing is cut off");
}

/// Checks every row, and that this one is in sight.
fn check_rows(t: &Test, seen: usize, count: usize) {
    let song = t.area(t.studio.ids.song);
    let add = t.area(t.studio.tracks.list.add());
    let first = t.area(t.row(0)[0]).y;
    let mut all = vec![add];
    for place in 0..count {
        let ids = t.row(place);
        let [name, mute, volume, menu, block] = ids.map(|id| t.area(id));
        let top = first + place as f32 * ROW;
        for area in [name, block] {
            assert_eq!((area.y, area.h), (top, ROW));
        }
        for area in [mute, volume, menu] {
            assert_eq!((middle(area), area.h), (top + ROW / 2.0, 24.0));
        }
        all.extend([name, mute, volume, menu, block]);
        if place == seen {
            assert!(ids.iter().all(|id| t.is_visible(*id)));
            assert!(ids.iter().all(|id| contains(song, t.area(*id))));
            let lines = t.lines_in(ids[0]);
            assert_eq!(lines.len(), 2, "its name and what it plays");
            for line in &lines {
                // Clear of the arrow that folds the row.
                assert_eq!(line.area.x, name.x + 20.0);
                assert!(line.area.x + line.area.w <= mute.x - 8.0);
                assert!(contains(line.clip, line.area), "nothing is cut off");
            }
            let (above, below) = (lines[0].area, lines[1].area);
            assert!(above.y + above.h <= below.y + 0.01);
            let both = Rect::new(0.0, above.y, 1.0, below.y + below.h - above.y);
            assert!((middle(both) - middle(name)).abs() < 0.01);
            assert!(lines[0].text.height() > lines[1].text.height());
        }
    }
    assert_eq!(middle(add), first + count as f32 * ROW + ADD / 2.0);
    for (i, a) in all.iter().enumerate() {
        assert!(!all[i + 1..].iter().any(|b| overlaps(*a, *b)), "{a:?}");
    }
}

#[test]
fn three_tracks_show_at_once() {
    let t = Test::with_tracks(3, (1280.0, 800.0));
    let song = t.area(t.studio.ids.song);
    assert_eq!(song.h, 184.0);
    let name = t.area(t.row(0)[0]);
    assert_eq!(name.y, song.y + crate::timeline::RULER + TOP);
    assert!((0..3).all(|place| contains(song, t.area(t.row(place)[0]))));
}

#[test]
fn no_row_hides_the_scroll_bar() {
    let mut t = Test::with_tracks(Song::MOST_TRACKS, (1280.0, 800.0));
    t.leave();
    t.settle();
    let theme = t.studio.theme();
    let song = t.area(t.studio.ids.song);
    let bars = drawn(&t, theme.scroll_bar());
    let bar = bars.into_iter().find(|bar| overlaps(*bar, song));
    let bar = bar.expect("they do not fit");
    let rows = [theme.chosen_row(), theme.beat_line()].map(|color| drawn(&t, color));
    let rows: Vec<_> = rows.concat();
    assert!(!rows.is_empty());
    for row in rows.into_iter().filter(|row| overlaps(*row, song)) {
        assert!(row.x + row.w <= bar.x, "{row:?} reaches {bar:?}");
    }
}

#[test]
fn a_row_looks_calm_in_every_theme() {
    for theme in Theme::ALL {
        let mut t = Test::with_tracks(3, (1280.0, 800.0));
        t.close_instruments();
        t.studio.choose_theme(theme);
        t.click_on(t.row(2)[1]);
        t.leave();
        t.settle();
        let rows = [0, 1, 2].map(|place| t.row(place).map(|id| t.area(id)));
        let end = rows[0][4].x + rows[0][4].w;
        assert_eq!((rows[0][0].x, end), (crate::rail::WIDTH, t.size.w - 12.0));
        let width = end - rows[0][0].x;

        // Only the first is chosen, from the side of the window to the end of its block.
        let [name, ..] = rows[0];
        let chosen = drawn(&t, theme.chosen_row());
        assert_eq!(chosen, [Rect::new(name.x, name.y, width, ROW)]);
        let square = |rect: Rect| {
            let mut scene = Scene::default();
            t.studio.paint(&mut scene);
            scene.items().any(|(item, _)| {
                matches!(item, Primitive::Quad { rect: r, radius, .. } if *r == rect && *radius == 0.0)
            })
        };
        assert!(square(chosen[0]));

        for (place, [name, ..]) in rows.into_iter().enumerate() {
            let color = t.infos()[place].color;
            let edge = Rect::new(name.x, name.y, 2.0, ROW);
            assert_eq!(drawn(&t, theme.track(color)), [edge], "{theme:?}");
            let line = Rect::new(name.x, name.y + ROW - 1.0, width, 1.0);
            assert!(drawn(&t, theme.beat_line()).contains(&line), "{theme:?}");

            let muted = place == 2;
            let ink = if muted {
                theme.faint_text()
            } else {
                theme.text()
            };
            let lines = t.lines_in(t.row(place)[0]);
            let colors: Vec<_> = lines.iter().map(|line| line.color).collect();
            assert_eq!(colors, [ink, theme.faint_text()], "{theme:?} {place}");
            for back in [theme.panel(), theme.chosen_row()] {
                assert!(colors.iter().all(|color| contrast(*color, back) >= 4.5));
            }

            let [_, mute, ..] = t.row(place);
            let letter = t.lines_in(mute)[0].color;
            let filled = drawn(&t, theme.accent()).contains(&t.area(mute));
            let plain = drawn(&t, theme.control()).contains(&t.area(mute));
            let expected = if muted {
                (theme.on_accent(), true, false)
            } else {
                (theme.faint_text(), false, false)
            };
            assert_eq!((letter, filled, plain), expected, "{theme:?} {place}");
        }
    }
}

#[test]
fn a_line_as_high_as_the_song_divides_the_list_from_the_blocks() {
    for theme in Theme::ALL {
        for count in [1, 3, 16] {
            let mut t = Test::with_tracks(count, (1280.0, 800.0));
            t.studio.choose_theme(theme);
            let song = t.area(t.studio.ids.song);
            let [name, _, _, menu, block] = t.row(0).map(|id| t.area(id));
            let mut lines = drawn(&t, theme.field_edge());
            lines.retain(|line| {
                line.w == 1.0 && line.x >= menu.x + menu.w && line.x + line.w <= block.x
            });
            let whole = Rect::new(block.x - 3.0, song.y, 1.0, song.h);
            assert!(lines.contains(&whole), "{theme:?} {count}");
            assert!(lines.iter().all(|line| line.x == whole.x));
            // The chosen row does not cover it.
            let beside = |line: &Rect| line.y <= name.y && line.y + line.h >= name.y + ROW;
            assert!(beside(lines.last().unwrap()), "{theme:?} {count}");
            t.resize(crate::SMALLEST_WINDOW);
            assert!(!drawn(&t, theme.field_edge()).contains(&Rect::new(
                whole.x,
                song.y,
                1.0,
                crate::shell::STRIP
            )));
        }
    }
}

#[test]
fn blocks_fill_their_row_but_not_the_strip() {
    for (size, space) in [((1280.0, 800.0), 2.0), (crate::SMALLEST_WINDOW, 6.0)] {
        let t = Test::with_tracks(2, size);
        let area = if t.has_list() {
            t.area(t.row(0)[4])
        } else {
            t.area(t.studio.tracks.list.strip()[1])
        };
        let block = drawn(&t, t.studio.theme().clip(t.infos()[0].color))[0];
        assert_eq!((block.y, block.h), (area.y + space, area.h - 2.0 * space));
    }
}

#[test]
fn either_line_opens_and_renames() {
    for line in [0, 1] {
        let mut t = Test::with_tracks(2, (1280.0, 800.0));
        let name = t.row(1)[0];
        let area = t.lines_in(name)[line].area;
        let point = [area.x + 2.0, middle(area)];
        for clicks in [1, 2] {
            t.send(Event::PointerDown {
                point,
                clicks,
                modifiers: Default::default(),
            });
            t.send(Event::PointerUp { point });
            assert_eq!(t.chosen_track(), 1, "a click opens it");
        }
        let field = t.studio.tracks.list.field();
        assert_eq!(t.focused(), Some(field), "a double click renames it");
    }
}

#[test]
fn the_field_for_a_name_is_in_the_middle_of_its_row() {
    let mut t = Test::with_tracks(2, (1280.0, 800.0));
    let [name, _, _, menu, _] = t.row(1).map(|id| t.area(id));
    t.focus(t.row(1)[0]);
    t.key(Key::Enter);
    let field = t.studio.tracks.list.field();
    let area = t.area(field);
    // Its label is above it, out of sight.
    let shown = Rect::new(area.x, area.y + area.h - 24.0, area.w, 24.0);
    assert_eq!(middle(shown), middle(name));
    assert_eq!((area.x, area.x + area.w), (name.x + 12.0, menu.x - 4.0));
    assert!(area.y + area.h - 24.0 > name.y);
    let row = Rect::new(name.x, name.y, menu.x - name.x, ROW);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let texts = scene.items().filter(|(item, clip)| match item {
        Primitive::Text { layout, origin, .. } => {
            let [x, y] = *origin;
            let text = Rect::new(x, y, layout.width(), layout.height());
            !text.intersect(*clip).intersect(row).is_empty()
        }
        _ => false,
    });
    assert_eq!(texts.count(), 1, "only what is typed");
    // The colour stays.
    let color = t.studio.theme().track(t.infos()[1].color);
    let mut stripes = drawn(&t, color);
    // The instruments have marks in the colour too.
    stripes.retain(|stripe| stripe.x >= name.x - 12.0);
    assert_eq!(stripes.len(), 1);
}

#[test]
fn focus_rings_are_whole_in_the_first_and_last_rows() {
    let mut t = Test::with_tracks(Song::MOST_TRACKS, (1280.0, 800.0));
    for place in [0, Song::MOST_TRACKS - 1] {
        t.studio.choose_place(place, &mut t.text);
        t.settle();
        for id in t.row(place) {
            t.focus_by_key(id);
            let rings = t.rings_drawn();
            assert_eq!(rings.len(), 1, "{place}");
            let (whole, shown) = rings[0];
            assert_eq!(whole, shown, "{place}");
            // Later rows are drawn on top of it.
            let blocks = t.infos().into_iter().enumerate();
            for (other, info) in blocks.filter(|(other, _)| *other > place) {
                let block = t.area(t.row(other)[4]);
                let fill = Rect::new(block.x, block.y + 2.0, block.w, ROW - 4.0);
                assert!(!overlaps(whole, fill), "{} covers it", info.name);
            }
        }
    }
}

#[test]
fn the_keys_reach_the_last_of_64_tracks() {
    let mut t = Test::with_tracks(Song::MOST_TRACKS, (1000.0, 700.0));
    t.focus(t.row(0)[0]);
    for place in 1..Song::MOST_TRACKS {
        t.key(Key::Down);
        t.settle();
        assert_eq!(t.studio.tree.focused(), Some(t.row(place)[0]));
        let song = t.area(t.studio.ids.song);
        let name = t.area(t.row(place)[0]);
        assert!(contains(song, name), "{place}");
        assert_eq!(name.x, song.x, "the names stay at the left");
    }
    // The smallest window shows one track at a time, and a list of them all.
    t.resize(crate::SMALLEST_WINDOW);
    let [menu, _] = t.studio.tracks.list.strip();
    for (key, place) in [(Key::Home, 0), (Key::End, Song::MOST_TRACKS - 1)] {
        t.focus(menu);
        t.key(Key::Enter);
        t.key(key);
        let (_, list) = t.studio.tree.popup().expect("the list is open");
        let window = Rect::new(0.0, 0.0, t.size.w, t.size.h);
        assert!(contains(window, list), "{list:?}");
        t.key(Key::Enter);
        t.settle();
        assert_eq!(t.chosen_track(), place);
    }
}

/// How long the processor takes to work out each picture while the tracks and the Mixer scroll,
/// with a few tracks and with the most. Sending it to the screen is not counted. Run with
/// `--release -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn how_long_a_picture_takes_while_many_tracks_scroll() {
    for count in [3, Song::MOST_TRACKS] {
        let mut t = Test::with_tracks(count, (1280.0, 800.0));
        t.show_mixer();
        let rows = t.middle(t.studio.ids.song);
        let strips = t.middle(t.studio.mixer.area());
        for (name, point) in [("tracks", rows), ("Mixer", strips)] {
            let mut times = Vec::new();
            for i in 0..600 {
                let by = if i / 100 % 2 == 0 { 8.0 } else { -8.0 };
                let delta = [0.0, by];
                let start = std::time::Instant::now();
                t.send(Event::Scroll { point, delta });
                t.settle();
                t.studio.paint(&mut Scene::default());
                times.push(start.elapsed());
            }
            times.sort();
            println!(
                "{count} tracks, {name}: middle {:?}, longest {:?}",
                times[300], times[599]
            );
        }
    }
}

#[test]
fn the_chosen_row_fits_in_the_smallest_song() {
    let mut t = Test::with_tracks(Song::MOST_TRACKS, (1000.0, 700.0));
    t.focus(t.studio.ids.divider);
    t.key(Key::Home);
    let song = t.area(t.studio.ids.song);
    assert_eq!(song.h, 88.0);
    for place in (0..Song::MOST_TRACKS).chain([7, 0]) {
        t.studio.choose_place(place, &mut t.text);
        t.settle();
        assert!(contains(song, t.area(t.row(place)[0])), "{place}");
    }
}
