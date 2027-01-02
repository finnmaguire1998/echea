//! Where everything goes, at every size of window.

use fq_gfx::{Color, Primitive};
use fq_platform::audio::RateChange;
use fq_ui::tree::Modifiers;
#[cfg(target_os = "macos")]
use fq_ui::tree::Widget;

use super::{file_tests::Folder, tests::Test, *};

const SMALLEST: (f32, f32) = crate::SMALLEST_WINDOW;
/// Places in the menu behind the song's name.
pub const NEW: usize = 0;
pub const OPEN: usize = 1;
pub const SAVE: usize = 2;

impl Test {
    pub fn resize(&mut self, (w, h): (f32, f32)) {
        self.size = Size::new(w, h);
        self.studio.layout(self.size, &mut self.text);
    }

    /// A hidden widget keeps its old place, but cannot be clicked there.
    pub fn is_visible(&self, id: WidgetId) -> bool {
        let [x, y] = self.middle(id);
        self.studio.tree.hit_test([x, y]) == Some(id)
    }

    /// Scrolls the Sound tab until this shows, if it is there.
    pub fn reach(&mut self, id: WidgetId) {
        let panel = self.studio.tree.rect(self.studio.ids.sound.id);
        let mut inside = vec![self.studio.ids.sound.id];
        let mut place = 0;
        while let Some(id) = inside.get(place) {
            inside.extend(self.studio.tree.children(*id).to_vec());
            place += 1;
        }
        let area = self.studio.tree.rect(id);
        let is_in = area.x >= panel.x && area.x + area.w <= panel.x + panel.w;
        if !inside.contains(&id) || is_in {
            return;
        }
        // Below the map that a synth has, and beside the pads of a rack.
        let point = [panel.x + panel.w - 2.0, panel.y + panel.h - 2.0];
        let delta = [area.x + area.w / 2.0 - panel.x - panel.w / 2.0, 0.0];
        self.send(Event::Scroll { point, delta });
        self.studio.layout(self.size, &mut self.text);
    }

    pub fn middle(&self, id: WidgetId) -> [f32; 2] {
        let rect = self.studio.tree.rect(id);
        [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
    }

    fn height(&self, id: WidgetId) -> f32 {
        self.studio.tree.rect(id).h
    }

    pub fn focus(&mut self, id: WidgetId) {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut *self.studio.clipboard,
        };
        self.studio.tree.focus(id, &mut services);
        assert_eq!(self.focused(), Some(id));
    }

    pub fn focused(&self) -> Option<WidgetId> {
        self.studio.tree.focused()
    }

    /// The same, as if a key had moved it, so that the ring shows.
    pub fn focus_by_key(&mut self, id: WidgetId) {
        self.key(Key::Tab);
        self.focus(id);
    }

    pub fn type_text(&mut self, text: &str) {
        self.send(Event::Text(text.into()));
    }

    pub fn expand(&mut self, expanded: bool) {
        self.studio.set_expanded(expanded);
        self.studio.layout(self.size, &mut self.text);
    }

    pub fn show_keys(&mut self, shown: bool) {
        if self.is_visible(self.studio.ids.keys) != shown {
            self.studio.toggle_keys();
            self.studio.layout(self.size, &mut self.text);
        }
        assert_eq!(self.is_visible(self.studio.ids.keys), shown);
    }

    /// Chooses from the menu behind the song's name with the pointer and the keyboard.
    pub fn choose_song(&mut self, item: usize) {
        self.choose_in(self.studio.ids.song_menu, item);
    }

    fn choose_in(&mut self, menu: WidgetId, item: usize) {
        self.click_on(menu);
        self.key(Key::Home);
        (0..item).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    fn is_expanded(&mut self) -> bool {
        self.studio.shell().is_expanded()
    }

    pub fn move_to(&mut self, point: [f32; 2]) {
        self.send(Event::PointerMove { point });
    }

    /// Moves the pointer to where nothing is.
    /// For what is measured from the left side of the window.
    pub fn close_instruments(&mut self) {
        if self.studio.shell().instruments_open() {
            self.studio.toggle_instruments();
            self.studio.layout(self.size, &mut self.text);
        }
    }

    pub fn leave(&mut self) {
        self.move_to([1.0, self.size.h - 1.0]);
    }
}

#[test]
fn nothing_overlaps_or_leaves_the_window() {
    let sizes = [
        SMALLEST,
        // On each side of where the middle is centred, with the window's own buttons.
        (649.0, 471.0),
        (650.0, 472.0),
        (651.0, 500.0),
        (900.0, 420.0),
        (1000.0, 700.0),
        // On each side of where the output's button has room for its text.
        (1119.0, 700.0),
        (1120.0, 700.0),
        (1280.0, 800.0),
        (1728.0, 1117.0),
    ];
    // The last shows the starter loop's note.
    let folder = Folder::new();
    for (mut t, buttons) in [
        (Test::new(), 0.0),
        (Test::new(), crate::WINDOW_BUTTONS),
        (folder.launch(), 0.0),
    ] {
        t.studio.set_window_buttons(buttons);
        for (w, h) in sizes {
            for (expanded, keys) in [(false, false), (true, false), (false, true), (true, true)] {
                t.expand(expanded);
                t.show_keys(keys);
                t.resize((w, h));
                let tree = &t.studio.tree;
                let ids = tree.children(tree.root()).iter();
                let ids = ids.chain(tree.children(t.studio.ids.notes)).copied();
                // The song is covered by its own parts.
                let shown = ids.filter(|id| t.is_visible(*id) || *id == t.studio.ids.song);
                let shown: Vec<_> = shown.map(|id| tree.rect(id)).collect();
                assert!(
                    shown.len() >= 18 + usize::from(keys),
                    "{} shown in {w} × {h}",
                    shown.len()
                );
                for (i, a) in shown.iter().enumerate() {
                    let inside = a.x >= 0.0 && a.x + a.w <= w && a.y + a.h <= h;
                    assert!(inside, "{a:?} in {w} × {h}");
                    for b in &shown[i + 1..] {
                        let beside = a.x + a.w <= b.x || b.x + b.w <= a.x;
                        let apart = beside || a.y + a.h <= b.y || b.y + b.h <= a.y;
                        assert!(apart, "{a:?} and {b:?} in {w} × {h}");
                    }
                }
            }
        }
    }
}

/// The top bar's controls from left to right, without the song's name.
fn bar(t: &Test) -> Vec<WidgetId> {
    let parts = t.studio.ids.parts();
    let items = parts.middle.iter().chain(&parts.right);
    // In a narrow window, Record's menu has Rub out and the speeds, and the menu beside Export is
    // not there while it does not fit. The speed itself only shows when the song plays slower.
    let export_menu = t.studio.ids.export_menu;
    let folds = [
        parts.bar_gives_way,
        parts.speed_menu,
        parts.slow,
        export_menu,
    ];
    let items = items.filter(|item| t.is_visible(item.id) || !folds.contains(&item.id));
    items.map(|item| item.id).collect()
}

fn bar_rects(t: &Test) -> Vec<Rect> {
    let ids = [vec![t.studio.ids.song_menu], bar(t)].concat();
    ids.into_iter().map(|id| t.studio.tree.rect(id)).collect()
}

#[test]
fn playback_is_in_the_middle_of_the_window() {
    let mut t = Test::new();
    t.close_instruments();
    let Ids {
        song_menu,
        play,
        tempo,
        click,
        find,
        ..
    } = t.studio.ids;
    for buttons in [0.0, crate::WINDOW_BUTTONS] {
        t.studio.set_window_buttons(buttons);
        for size in [SMALLEST, (1000.0, 700.0), (1280.0, 800.0), (1728.0, 1117.0)] {
            t.resize(size);
            let rect = |id| t.studio.tree.rect(id);
            // The menu of speeds ends the middle, where the bar has room for it.
            let speed = t.studio.ids.speed_menu;
            let last = if t.is_visible(speed) { speed } else { tempo };
            let (left, right) = (rect(play).x, rect(last).x + rect(last).w);
            let off = (left + right - size.0) / 2.0;
            // In the smallest window, the buttons beside Record and the key's icon leave too
            // little room to centre.
            let least = if size == SMALLEST { -24.5 } else { -0.5 };
            assert!((least..=0.5).contains(&off), "{off} in {size:?}");
            assert!(right <= rect(click).x - 8.0);
            let room = left - 8.0 - rect(song_menu).x;
            let least = if size == SMALLEST { 76.0 } else { 80.0 };
            assert!(room >= least, "the name has {room}");
            assert_eq!(rect(song_menu).x, buttons.max(12.0));
            assert_eq!(rect(find).x + rect(find).w, size.0 - 12.0);
            for (i, pair) in bar_rects(&t).windows(2).enumerate() {
                let gap = pair[1].x - pair[0].x - pair[0].w;
                assert!(gap >= 4.0, "{gap} after {i} in {size:?}");
            }
            let parts = t.studio.ids.parts();
            let shown = bar(&t);
            let items = parts.middle.iter().chain(&parts.right);
            for item in items.filter(|item| shown.contains(&item.id)) {
                assert!(t.is_visible(item.id) || item.id == t.studio.ids.position);
                assert_eq!(rect(item.id).w, item.width);
            }
            assert!(t.is_visible(song_menu));
        }
    }
}

#[test]
fn nothing_in_the_top_bar_moves() {
    for size in [SMALLEST, (1280.0, 800.0)] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
        t.click(60, 0);
        t.resize(size);
        let before = bar_rects(&t);
        t.click_on(t.studio.ids.record);
        assert!(t.studio.live.is_recording() && t.studio.is_playing());
        assert_eq!(bar_rects(&t), before);
        t.key(Key::Space);
        assert!(!t.studio.is_playing());
        let position = t.studio.ids.position;
        let mut width = 0.0;
        for text in ["1.1.1", "128.4.4"] {
            let label = t.studio.tree.get_mut::<Position>(position).unwrap();
            label.set(text);
            t.studio.layout(t.size, &mut t.text);
            assert_eq!(bar_rects(&t), before);
            let shaped = t.text.layout(text, fq_ui::look::POSITION_TEXT, None);
            width = shaped.width();
        }
        assert!(width <= t.studio.tree.rect(position).w, "{width}");
        t.export();
        t.export_to(folder.join("Tune.wav"));
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(bar_rects(&t), before);
    }
}

#[test]
fn a_long_name_is_cut_but_still_says_that_it_was_edited() {
    let folder = Folder::new();
    let name = "A long song name ".repeat(4)[..60].to_owned();
    let mut t = folder.start();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.click(60, 0);
    t.save_as(folder.join(&format!("{name}.echea")));
    let song_menu = t.studio.ids.song_menu;
    for (pitch, size, mark) in [(62, SMALLEST, "•"), (64, (1000.0, 700.0), "(edited)")] {
        t.resize(size);
        let saved = t.studio.song_menu().shown();
        let start = saved.strip_suffix('…').expect("it is cut");
        assert!(name.starts_with(start) && start.len() > 3, "{saved}");
        t.click(pitch, 0);
        let edited = t.studio.song_menu().shown();
        let start = edited.strip_suffix(&format!("… {mark}"));
        let start = start.unwrap_or_else(|| panic!("{edited} in {size:?}"));
        assert!(name.starts_with(start));
        let [menu, play] = [song_menu, t.studio.ids.play].map(|id| t.studio.tree.rect(id));
        assert!(menu.x + menu.w <= play.x - 8.0);
        // All of the mark shows.
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        let whole = scene.items().any(|(item, clip)| match item {
            Primitive::Text { layout, origin, .. }
                if menu.x < origin[0] && origin[0] < menu.x + menu.w && origin[1] < 52.0 =>
            {
                let mark = t.text.layout(mark, fq_ui::look::TEXT, None).width();
                let right = origin[0] + layout.width();
                layout.width() == mark && right <= clip.x + clip.w && right <= menu.x + menu.w
            }
            _ => false,
        });
        assert!(whole, "{size:?}");
        t.command('s', false);
        t.nothing_asked();
        t.studio.layout(t.size, &mut t.text);
        assert_eq!(t.studio.song_menu().shown(), saved);
    }
    // A short one is whole, and the button is only as wide as it needs.
    let mut t = folder.start();
    t.click(60, 0);
    t.resize((1280.0, 800.0));
    assert_eq!(t.studio.song_menu().shown(), "Untitled (edited)");
    assert!(t.studio.tree.rect(song_menu).w < 180.0);
}

/// Every line drawn right across the window: its top, and whether it is the usual colour.
fn lines_across(t: &Test) -> Vec<Rect> {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let lines = scene.items().filter_map(|(item, _)| match item {
        Primitive::Quad { rect, fill, .. }
            if *fill == Theme::Charcoal.field_edge()
                && rect.x + rect.w == t.size.w
                && (rect.x == 0.0 || rect.x == crate::rail::WIDTH)
                && rect.h == 1.0 =>
        {
            Some(*rect)
        }
        _ => None,
    });
    let mut lines: Vec<_> = lines.collect();
    lines.sort_by(|a, b| a.y.total_cmp(&b.y));
    lines
}

#[test]
fn four_lines_divide_the_window_from_side_to_side() {
    let mut t = Test::new();
    t.close_instruments();
    t.click(60, 0);
    for sound in [false, true] {
        if sound {
            t.show_sound_tab();
        }
        for size in [SMALLEST, (1000.0, 700.0), (1280.0, 800.0)] {
            for expanded in [false, true] {
                for keys in [false, !sound] {
                    t.expand(expanded);
                    t.resize(size);
                    if !sound {
                        t.show_keys(keys);
                    }
                    let lines = lines_across(&t);
                    let rect = |id| t.studio.tree.rect(id);
                    let song = rect(t.studio.ids.song);
                    let id = t.studio.shell().panel().unwrap().id;
                    let panel = t.studio.tree.rect(id);
                    let under_song = song.y + song.h;
                    let tabs = under_song + 8.0 + 40.0;
                    let tops = [51.0, under_song, tabs - 1.0, size.1 - 28.0];
                    assert_eq!(
                        lines.iter().map(|line| line.y).collect::<Vec<_>>(),
                        tops,
                        "{size:?}"
                    );
                    let rail = if size.0 >= 960.0 {
                        crate::rail::WIDTH
                    } else {
                        0.0
                    };
                    for whole in [song, panel] {
                        assert_eq!((whole.x, whole.w), (rail, size.0 - rail));
                    }
                    assert_eq!((song.y, panel.y), (52.0, tabs));
                    assert!(panel.y + panel.h <= size.1 - 28.0);

                    // Only the tabs and the divider reach over theirs.
                    let tree = &t.studio.tree;
                    let shown = tree.children(tree.root()).iter().copied();
                    let own = [tree.root(), t.studio.ids.tabs, t.studio.ids.divider];
                    for id in shown.filter(|id| t.is_visible(*id) && !own.contains(id)) {
                        for line in &lines {
                            let both = tree.rect(id).intersect(*line);
                            assert!(both.is_empty(), "{:?} is under a line", tree.rect(id));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_line_under_the_chosen_tab_is_on_the_rows_line() {
    let mut t = Test::new();
    t.close_instruments();
    let tabs = t.studio.tree.rect(t.studio.ids.tabs);
    let line = lines_across(&t)[2];
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let mut quads = scene.items().filter_map(|(item, _)| match item {
        Primitive::Quad { rect, fill, .. } if *fill == Theme::Charcoal.text() => Some(*rect),
        _ => None,
    });
    // With this many tools the tabs move closer together, and the line starts further left.
    let starts = tabs.x..=tabs.x + 12.0;
    let under = quads.find(|rect| rect.h == 1.0 && starts.contains(&rect.x));
    let under = under.expect("the chosen tab has a line");
    assert_eq!((under.y, tabs.x), (line.y, crate::rail::WIDTH + 12.0));
    t.leave();
}

/// The focus ring of a control, and whether anything hides part of it.
fn has_whole_ring(t: &mut Test, id: WidgetId) -> bool {
    t.focus_by_key(id);
    t.studio.layout(t.size, &mut t.text);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let window = Rect::new(0.0, 0.0, t.size.w, t.size.h);
    let items: Vec<_> = scene.items().collect();
    let place = items.iter().position(|(item, _)| {
        matches!(item, Primitive::Quad { border, border_color, .. }
            if *border > 0.0 && *border_color == Theme::Charcoal.focus_ring())
    });
    let Some(place) = place else { return false };
    let (Primitive::Quad { rect: ring, .. }, clip) = items[place] else {
        return false;
    };
    let covered = items[place + 1..].iter().any(|(item, _)| match item {
        Primitive::Quad { rect, fill, .. } if *fill != Color::TRANSPARENT => {
            // What is inside the ring is the control itself.
            let both = rect.intersect(*ring);
            !both.is_empty() && both.w > ring.w - 4.0 && both.h > 4.0
        }
        _ => false,
    });
    ring.intersect(window).intersect(clip) == *ring && !covered
}

#[test]
fn rings_are_whole_at_the_edges_of_the_window() {
    let folder = Folder::new();
    // This has "Start empty".
    let mut t = folder.launch();
    t.close_instruments();
    let Ids {
        song_menu,
        find,
        divider,
        tabs,
        expand,
        note_menu,
        show_keys,
        start_empty,
        ..
    } = t.studio.ids;
    let row = t.row(0);
    let add = t.studio.tracks.list.add();
    let strip = t.studio.tracks.list.strip();
    let mut large = vec![
        song_menu,
        find,
        divider,
        tabs,
        expand,
        show_keys,
        start_empty,
        add,
    ];
    large.extend(row);
    let mut small = vec![song_menu, find, tabs, note_menu, show_keys, start_empty];
    small.extend(strip);
    for (size, ids) in [((1280.0, 800.0), large), (SMALLEST, small)] {
        t.resize(size);
        for (i, id) in ids.into_iter().enumerate() {
            assert!(has_whole_ring(&mut t, id), "{i} in {size:?}");
        }
    }
    t.show_sound_tab();
    t.resize((1280.0, 800.0));
    let row = &t.studio.sound_panel;
    let (name, add) = (row.name(None), row.add_panel()[0]);
    assert!(has_whole_ring(&mut t, name) && has_whole_ring(&mut t, add));
    let card = t.studio.sound_panel.cards()[0];
    assert_eq!(t.studio.tree.rect(card).x, crate::rail::WIDTH + 12.0);
}

#[test]
fn text_and_controls_start_at_the_same_distance_from_the_sides() {
    let mut t = Test::new();
    t.close_instruments();
    t.show_keys(true);
    for size in [SMALLEST, (1280.0, 800.0)] {
        t.resize(size);
        let ids = &t.studio.ids;
        let [strip, _] = t.studio.tracks.list.strip();
        // A wide window keeps the rail at the left, below the top bar.
        let rail = if size == SMALLEST {
            0.0
        } else {
            crate::rail::WIDTH
        };
        let beside = if size == SMALLEST {
            strip
        } else {
            t.studio.tracks.list.add()
        };
        for id in [ids.song_menu, ids.show_keys] {
            assert_eq!(t.studio.tree.rect(id).x, 12.0);
        }
        for id in [ids.tabs, ids.keys, beside] {
            assert_eq!(t.studio.tree.rect(id).x, rail + 12.0);
        }
        let last = if size == SMALLEST {
            ids.note_menu
        } else {
            ids.expand
        };
        for id in [ids.find, last, ids.keys, ids.output] {
            let rect = t.studio.tree.rect(id);
            assert_eq!(rect.x + rect.w, size.0 - 12.0);
        }
    }
    // Nor does any text come closer, such as the names of notes, loudness and drums.
    t.show_keys(false);
    for drums in [false, true] {
        if drums {
            let add = ActionId::AddTrack(drum_kit::ID);
            t.studio.run(add, false, &mut t.text);
        }
        for (size, expanded) in [
            (SMALLEST, false),
            ((1280.0, 800.0), false),
            ((1280.0, 800.0), true),
        ] {
            t.resize(size);
            t.expand(expanded);
            let mut scene = Scene::default();
            t.studio.paint(&mut scene);
            for (item, _) in scene.items() {
                if let Primitive::Text { origin, .. } = item {
                    assert!(origin[0] >= 12.0, "{origin:?} in {size:?}, {drums}");
                }
            }
        }
    }
}

#[test]
fn the_empty_parts_of_the_top_bar_move_the_window() {
    let mut t = Test::new();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    for (w, h) in [(1000.0, 700.0), (1280.0, 800.0)] {
        t.resize((w, h));
        let rects = bar_rects(&t);
        let [name, play] = [rects[0], rects[1]];
        let [tempo, speed, click] = [rects[7], rects[8], rects[9]];
        let key = t.studio.tree.rect(t.studio.ids.key);
        assert!(speed.x >= tempo.x + tempo.w);
        assert!(key.x >= speed.x + speed.w, "the key follows the tempo");
        for (left, right) in [(name.x + name.w, play.x), (key.x + key.w, click.x)] {
            // In a window of 1000 points, the menus beside Record and the tempo leave less room
            // after the key. The rest of the bar's empty room is as it was.
            let after_key = right == click.x && w == 1000.0;
            let least = if after_key { 16.0 } else { 40.0 };
            assert!(right - left > least, "{left} to {right}");
            for x in [left + 1.0, (left + right) / 2.0, right - 1.0] {
                assert!(t.studio.moves_window([x, 26.0]), "{x}");
                assert!(t.studio.moves_window([x, 51.0]));
                assert!(!t.studio.moves_window([x, 53.0]));
            }
        }
        assert!(t.studio.moves_window(t.middle(t.studio.ids.position)));
        for id in [t.studio.ids.song_menu, t.studio.ids.play, t.studio.ids.find] {
            assert!(!t.studio.moves_window(t.middle(id)));
        }
    }
}

#[test]
fn the_tools_sit_beside_expand() {
    let mut t = Test::new();
    let Ids {
        tabs,
        length,
        grid,
        draw,
        snap,
        quantise,
        reshape,
        choose_notes,
        others,
        note_menu,
        expand,
        ..
    } = t.studio.ids;
    let tools = [
        length,
        grid,
        draw,
        snap,
        quantise,
        reshape,
        choose_notes,
        others,
        note_menu,
    ];
    // There is something to quantise.
    t.click(60, 0);
    for (size, expands) in [((1280.0, 800.0), true), (SMALLEST, false)] {
        t.resize(size);
        let rect = |id| t.studio.tree.rect(id);
        // The smallest window has no room for Reshape beside the tabs, so it is in More.
        let mut shown = tools.to_vec();
        let mut widths = vec![92.0, 108.0, 28.0, 28.0, 70.0, 72.0, 76.0, 100.0, 28.0];
        // With the buttons for steps and rows as well, Choose and Other tracks are in the
        // menu at the first window size, and Reshape too in the smallest one.
        let folded = if expands { 6..8 } else { 5..8 };
        shown.drain(folded.clone());
        widths.drain(folded);
        assert_eq!(t.is_visible(reshape), expands);
        assert_eq!(
            shown.iter().map(|id| rect(*id).w).collect::<Vec<_>>(),
            widths
        );
        for pair in shown.windows(2) {
            assert_eq!(rect(pair[1]).x, rect(pair[0]).x + rect(pair[0]).w + 8.0);
        }
        let end = if expands {
            rect(expand).x - 16.0
        } else {
            size.0 - 12.0
        };
        assert_eq!(rect(note_menu).x + 28.0, end);
        for id in shown {
            assert!(t.is_visible(id));
            // In the middle of the row.
            assert_eq!(rect(id).y, rect(tabs).y + 8.0);
        }
    }
    // Other tracks, Choose, the rows, Steps, Reshape and Quantise go first, in that order,
    // and all are in the menu then. After that, the
    // one at the right goes first, and never over the tabs.
    // Before a tool that cannot be folded goes, the tabs close up as far as they can.
    // The widest of these would open the list of instruments, which takes room.
    t.close_instruments();
    t.resize((420.0, 420.0));
    let close = t.studio.tree.rect(tabs).w;
    t.resize((1280.0, 800.0));
    let usual = t.studio.tree.rect(tabs).w;
    assert!(close < usual);
    let width = |(tabs, tools): (f32, f32)| tabs + 24.0 + 16.0 + tools;
    let widths = [
        (close, 92.0),
        (close, 208.0),
        (close, 244.0),
        (close, 280.0),
        (close, 316.0),
        // They already close up a little before Quantise goes.
        (200.0, 394.0),
        (usual, 474.0),
        // Steps and the choice of rows come back between Reshape and Choose. A window this
        // wide also has the rail down its left side.
        (usual, 742.0 + crate::rail::WIDTH),
        (usual, 850.0 + crate::rail::WIDTH),
    ]
    .map(width);
    let [one, two, three, four, five, six, seven, eight, all] = widths;
    let shows = |shown: &str| [0, 1, 2, 3, 4, 5, 6, 7, 8].map(|i| &shown[i..=i] == "x");
    for (width, shown) in [
        (all, "xxxxxxxxx"),
        (all - 1.0, "xxxxxxx.x"),
        (eight, "xxxxxxx.x"),
        (eight - 1.0, "xxxxxx..x"),
        (seven, "xxxxxx..x"),
        (seven - 1.0, "xxxxx...x"),
        (six, "xxxxx...x"),
        (six - 1.0, "xxxx....x"),
        (five, "xxxx....x"),
        (five - 1.0, "xxxx....."),
        (four, "xxxx....."),
        (four - 1.0, "xxx......"),
        (three, "xxx......"),
        (three - 1.0, "xx......."),
        (two, "xx......."),
        (two - 1.0, "x........"),
        (one, "x........"),
        (one - 1.0, "........."),
        (all, "xxxxxxxxx"),
    ] {
        let shown = shows(shown);
        t.resize((width, 420.0));
        assert_eq!(tools.map(|id| t.is_visible(id)), shown, "{width}");
        let menu = t.studio.tree.get::<MenuButton>(note_menu).unwrap();
        let items = NoteAction::ALL.len() + usize::from(!shown[4]) + usize::from(!shown[5]);
        // Steps and the four about rows go there before either.
        let items = items + usize::from(!t.is_visible(t.studio.ids.steps));
        let items = items + 4 * usize::from(!t.is_visible(t.studio.ids.rows));
        // And four each for Timing, a MIDI keyboard's touch, and its knobs and buttons.
        assert_eq!(menu.items().len(), items + 12, "{width}");
    }
}

#[test]
fn a_button_says_what_it_does_while_the_pointer_rests_on_it() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let Ids {
        play,
        record,
        click,
        undo,
        redo,
        export,
        find,
        show_keys,
        draw,
        snap,
        note_menu,
        expand,
        ..
    } = t.studio.ids;
    let usual = t.studio.status().to_owned();
    let [grid, quantise] = [t.studio.ids.grid, t.studio.ids.quantise];
    let mute = t.row(0)[1];
    // The name, and how the explanation starts, if there is one.
    for (id, help, explained) in [
        (play, "Play Space", false),
        (record, "Record ⌘R Records the notes", true),
        (click, "Turn the metronome on A click", true),
        (undo, "Undo ⌘Z", false),
        (redo, "Redo ⇧⌘Z", false),
        (export, "Export ⌘E Saves the song", true),
        (find, "Find ⌘K Search", true),
        (grid, "Grid How far apart", true),
        (draw, "Turn draw off ⌘B While this is lit", true),
        (snap, "Turn snap off While this is lit", true),
        // Faint, because there are no notes.
        (quantise, "Quantise ⌘U Tidies timing. Moves", true),
        (note_menu, "More Copy, paste", true),
        (expand, "Expand Gives the notes", true),
        (show_keys, "Keys ⇧⌘K Play notes", true),
        (mute, "Mute Silences this track.", true),
    ] {
        t.leave();
        t.move_to(t.middle(id));
        t.rest();
        let said = t.help().expect(help);
        assert!(said.starts_with(help), "{said}");
        assert_eq!(said != help, explained, "{said}");
        assert_eq!(t.studio.status(), usual, "it is not said twice");
    }
    t.leave();
    t.rest();
    assert_eq!(t.help(), None);
    // It follows what the button does now.
    for (id, help) in [(snap, "Turn snap on"), (play, "Stop Space")] {
        t.click_on(id);
        t.leave();
        t.move_to(t.middle(id));
        t.rest();
        assert!(t.help().unwrap().starts_with(help));
    }
    t.click_on(expand);
    t.leave();
    t.move_to(t.middle(expand));
    t.rest();
    let help = "Shrink Shares the window with the song again.";
    assert_eq!(t.help().as_deref(), Some(help));
}

#[test]
fn help_wakes_the_window_once_and_not_while_finding() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let point = t.middle(t.studio.ids.undo);
    t.move_to(point);
    let Wake::After(wait) = t.studio.wake() else {
        panic!("it wakes to show the box")
    };
    assert!(wait <= Duration::from_millis(500));
    t.rest();
    assert!(t.help().is_some());
    assert_eq!(t.studio.wake(), Wake::Never);
    t.shortcut('k');
    t.move_to(point);
    t.rest();
    assert_eq!(t.help(), None);
}

/// How far the words of a widget are from its left and right edges.
#[cfg(target_os = "macos")]
fn space_beside_words(widget: impl Widget, text: &mut TextSystem) -> [f32; 2] {
    let mut tree = Tree::new(widget);
    tree.layout(Size::new(1000.0, 100.0), text);
    let mut scene = Scene::default();
    tree.paint(&mut scene);
    let words = scene.items().filter_map(|(item, _)| match item {
        Primitive::Text { layout, origin, .. } => Some([origin[0], origin[0] + layout.width()]),
        _ => None,
    });
    let [left, right] = words
        .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])])
        .expect("there are words");
    [left, tree.rect(tree.root()).w - right]
}

/// This is about the Mac's font. Others can be wider.
#[cfg(target_os = "macos")]
#[test]
fn every_fixed_width_is_as_wide_as_its_words_need() {
    let mut text = TextSystem::default();
    let plain = |name: &str, width| vec![Button::new(name).width(width)];
    for (names, buttons) in [
        (
            "Quantise",
            [false, true]
                .map(|can| quantise_button(can, &Shortcuts::default()))
                .into(),
        ),
        ("Keys", plain("Keys", KEYS_WIDTH)),
        ("Start empty", plain("Start empty", START_EMPTY_WIDTH)),
    ] {
        let spaces = buttons.into_iter().map(|button| {
            let [left, right] = space_beside_words(button, &mut text);
            assert!((left - right).abs() < 0.01, "{names} is in the middle");
            right
        });
        let least = spaces.fold(f32::MAX, f32::min);
        // Widths are even, so there can be up to one point more at each side.
        assert!((8.0..9.0).contains(&least), "{names} has {least}");
    }
    // The triangle and the space before it take 16 points at the right.
    let grids = GridSize::ALL.map(|size| space_beside_words(grid_button(size), &mut text)[1]);
    let least = grids.into_iter().fold(f32::MAX, f32::min) - 16.0;
    assert!((12.0..14.0).contains(&least), "the grid has {least}");
    let tempos = (Tempo::MIN as u32..=Tempo::MAX as u32).map(|bpm| {
        let mut song = Song::default();
        let tempo = Tempo::new(bpm.into()).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
        space_beside_words(tempo_field(&song), &mut text)[1]
    });
    let least = tempos.fold(f32::MAX, f32::min);
    assert!((12.0..13.0).contains(&least), "the tempo has {least}");
}

#[test]
fn familiar_actions_are_icons_without_words() {
    let mut t = Test::new();
    let Ids {
        play,
        record,
        click,
        undo,
        redo,
        export,
        find,
        draw,
        snap,
        note_menu,
        expand,
        ..
    } = t.studio.ids;
    let always = vec![
        play, record, click, undo, redo, export, find, draw, snap, note_menu,
    ];
    let all = [always.clone(), vec![expand]].concat();
    for (size, expanded, ids) in [
        ((1280.0, 800.0), false, all.clone()),
        ((1280.0, 800.0), true, all),
        (SMALLEST, false, always),
    ] {
        t.resize(size);
        t.expand(expanded);
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        for id in ids {
            assert!(t.is_visible(id));
            let rect = t.studio.tree.rect(id);
            assert_eq!((rect.w, rect.h), (28.0, 24.0));
            let has_words = scene.items().any(|(item, _)| match item {
                Primitive::Text { origin, .. } => {
                    (rect.x..rect.x + rect.w).contains(&origin[0])
                        && (rect.y..rect.y + rect.h).contains(&origin[1])
                }
                _ => false,
            });
            assert!(!has_words, "{rect:?}");
        }
    }
}

#[test]
fn every_control_in_a_row_has_the_same_height() {
    let mut t = Test::new();
    for size in [SMALLEST, (1000.0, 700.0), (1280.0, 800.0)] {
        t.resize(size);
        let [_, mute, volume, menu, _] = t.row(0);
        let Ids {
            play,
            record,
            tempo,
            click,
            click_menu,
            undo,
            redo,
            song_menu,
            export,
            find,
            grid,
            draw,
            snap,
            quantise,
            reshape,
            note_menu,
            expand,
            ..
        } = t.studio.ids;
        let mut seen = 0;
        for row in [
            vec![
                song_menu, play, record, tempo, click, click_menu, undo, redo, export, find,
            ],
            vec![grid, draw, snap, quantise, reshape, note_menu, expand],
            vec![mute, volume, menu],
        ] {
            let rects = row.into_iter().filter(|id| t.is_visible(*id));
            let rects: Vec<_> = rects.map(|id| t.studio.tree.rect(id)).collect();
            seen += rects.len();
            for rect in &rects {
                assert_eq!((rect.y, rect.h), (rects[0].y, 24.0), "{size:?}");
            }
        }
        assert!(seen >= 13, "{seen} in {size:?}");
        let strip = t
            .studio
            .tracks
            .list
            .strip()
            .map(|id| t.studio.tree.rect(id));
        if size == SMALLEST {
            let middle = strip.map(|rect| rect.y + rect.h / 2.0);
            assert_eq!((strip[0].h, middle[0]), (24.0, middle[1]));
        }
    }
}

#[test]
fn the_tools_belong_to_the_notes() {
    let mut t = Test::new();
    let Ids {
        grid,
        draw,
        snap,
        quantise,
        reshape,
        note_menu,
        ..
    } = t.studio.ids;
    t.click(60, 0);
    t.studio.shell().show_panel(NOTES + 1);
    t.resize((1280.0, 800.0));
    assert!(
        [grid, draw, snap, quantise, reshape, note_menu]
            .iter()
            .all(|id| !t.is_visible(*id))
    );
}

#[test]
fn the_song_and_the_panel_share_the_height() {
    let mut t = Test::new();
    let Ids { song, roll, .. } = t.studio.ids;
    for (size, expanded, heights) in [
        ((1280.0, 800.0), false, (184.0, 456.0)),
        ((1280.0, 800.0), true, (28.0, 612.0)),
        (SMALLEST, false, (28.0, 264.0)),
        (SMALLEST, true, (28.0, 264.0)),
    ] {
        t.expand(expanded);
        t.resize(size);
        assert_eq!((t.height(song), t.height(roll)), heights, "{size:?}");
    }
}

#[test]
fn the_keys_take_their_room_from_the_grid() {
    let mut t = Test::new();
    let Ids {
        song, roll, keys, ..
    } = t.studio.ids;
    for size in [SMALLEST, (900.0, 420.0), (1280.0, 800.0)] {
        t.resize(size);
        let before = t.height(roll);
        let song_height = t.height(song);
        t.show_keys(true);
        assert_eq!((t.height(keys), t.height(song)), (96.0, song_height));
        assert_eq!(t.height(roll), before - 96.0 - 8.0);
        t.show_keys(false);
        assert_eq!(t.height(roll), before);
    }
}

#[test]
fn hints_and_messages_fit_the_smallest_window() {
    let mut t = Test::new();
    t.resize(SMALLEST);
    let status = t.studio.ids.status;
    let mut shaping = TextSystem::default();
    let mut width = |text: &str| shaping.layout(text, fq_ui::look::SMALL_TEXT, None).width();
    // The longest names of sample rates.
    let rate = crate::sound::rate_message(RateChange {
        from: 176_400,
        to: 88_200,
    });
    let messages = [
        rate.as_str(),
        "The sound device stopped responding. Trying again.",
        "The sound device was disconnected. Sound returns when you connect one.",
        "The sound stopped because of a fault. Press Play to try again.",
        "This song’s project was moved or deleted. Choose Save to keep the song.",
        live::FULL,
        crate::piano_roll::FULL,
        crate::track_list::FULL,
        crate::piano_roll::NONE_CAN_MOVE,
        "4095 notes did not fit.",
        "Arrows move the chosen notes. Hold Shift to change their length or octave.",
        "Arrows move the chosen hits.",
        "Another clip is in the way, so the length has not changed.",
        "This clip is now 12 bars long, and repeats to fill the loop.",
        "This clip is now 12 bars long. Notes after that are hidden, not deleted.",
    ]
    .map(&mut width);
    let empty = width(t.studio.status());
    t.studio.toggle_recording();
    let recording = width(
        &t.studio
            .live
            .hint(false, false, (48, 71), false, false)
            .unwrap(),
    );
    t.studio.toggle_playing();
    t.show_keys(true);
    // In every octave.
    let hints = (0..=108).step_by(12).map(|first: u8| {
        let range = (first, (first + 23).min(127));
        width(
            &t.studio
                .live
                .hint(false, false, range, false, false)
                .unwrap(),
        )
    });
    let keys = hints.fold(0.0, f32::max);
    t.show_keys(false);
    let hint = |t: &Test| t.studio.tree.rect(status).w;
    for text in [empty, recording, keys] {
        assert!(text <= hint(&t), "{text}");
    }
    t.click(60, 0);
    let usual = t.studio.status().to_owned();
    let usual = t.text.layout(&usual, fq_ui::look::SMALL_TEXT, None).width();
    assert!(usual <= hint(&t), "{usual}");
    for message in messages {
        assert!(message <= hint(&t), "{message}");
    }
}

#[test]
fn what_is_said_about_outputs_fits_and_leaves_their_button_showing() {
    let name = "Studio Display Speakers";
    let device = |name: &str| fq_platform::outputs::OutputDevice {
        id: fq_platform::outputs::OutputId(name.into()),
        name: name.into(),
    };
    let list = fq_platform::outputs::OutputList {
        devices: vec![device("Built in"), device(name)],
        default: Some(fq_platform::outputs::OutputId("Built in".into())),
    };
    let mut t = Test::new();
    t.studio.outputs_changed(list);
    t.studio.outputs.choose(2);
    let messages = [
        "was disconnected. Press Play to use another output.",
        "was disconnected. Sound plays on the Mac’s output for now.",
        "is not connected. Sound plays on the Mac’s output for now.",
        "cannot be used right now. Trying again, or choose another.",
        "is connected again. Sound returns to it when you stop.",
    ];
    let mut messages: Vec<String> = messages.map(|end| format!("{name} {end}")).into();
    messages.push(format!("Sound plays on {name} again."));
    let mut shaping = TextSystem::default();
    for (width, button) in [
        (640.0, 28.0),
        (920.0, 28.0),
        (1119.0, 28.0),
        (1120.0, 216.0),
    ] {
        t.resize((width, 700.0));
        let Ids { status, output, .. } = t.studio.ids;
        assert!(t.is_visible(output), "{width}");
        assert_eq!(t.studio.tree.rect(output).w, button, "{width}");
        let room = t.studio.tree.rect(status).w;
        for message in &messages {
            let wide = shaping
                .layout(message, fq_ui::look::SMALL_TEXT, None)
                .width();
            assert!(wide <= room, "{width}: {wide} {message}");
        }
    }
}

#[test]
fn the_song_opens_its_notes() {
    let mut t = Test::new();
    let roll = t.studio.ids.roll;
    let [.., clips] = t.row(0);
    t.click_clip(0);
    assert_eq!(t.focused(), Some(clips));
    t.key(Key::Space);
    assert!(t.studio.is_playing(), "space still plays");
    t.key(Key::Enter);
    assert_eq!(t.focused(), Some(roll));
    assert_eq!(t.notes(), [], "the same key does not add a note");
}

#[test]
fn both_playheads_agree() {
    let mut t = Test::new();
    t.key(Key::Space);
    t.listen(60_000);
    assert!(t.studio.update());
    let playhead = t.studio.tracks.list.timeline().playhead();
    assert!(playhead.is_some());
    assert_eq!(playhead, t.studio.playhead());
}

#[test]
fn the_divider_follows_the_pointer_between_its_limits() {
    let mut t = Test::new();
    let Ids {
        song,
        divider,
        roll,
        ..
    } = t.studio.ids;
    let [x, y] = t.middle(divider);
    t.down([x, y]);
    t.move_to([x, y + 25.0]);
    assert_eq!(t.height(song), 209.0);
    // Two moves before the next layout.
    for by in [60.0, 40.0] {
        let point = [x, y + by];
        t.studio.event(&Event::PointerMove { point }, &mut t.text);
    }
    t.resize((1000.0, 700.0));
    assert_eq!(t.height(song), 224.0);
    // Far past each limit and back.
    t.move_to([x, 5000.0]);
    assert_eq!(t.height(roll), 280.0);
    t.move_to([x, -5000.0]);
    assert_eq!(t.height(song), 88.0);
    t.move_to([x, y + 10.0]);
    assert_eq!(t.height(song), 194.0);
    t.send(Event::PointerUp { point: [x, y] });
    t.move_to([x, y + 90.0]);
    assert_eq!(t.height(song), 194.0);
    assert_eq!(t.studio.title(), ("Untitled".into(), true));
    assert!(!t.undo(), "there is nothing to undo");
}

#[test]
fn the_divider_is_held_at_its_line_and_just_below() {
    let mut t = Test::new();
    t.close_instruments();
    let Ids { song, divider, .. } = t.studio.ids;
    for below in [0.0, 7.0] {
        t.leave();
        let line = lines_across(&t)[1].y;
        assert_eq!(line, t.studio.tree.rect(divider).y);
        let height = t.height(song);
        let from = [500.0, line + below];
        t.down(from);
        t.move_to([500.0, from[1] + 10.0]);
        assert_eq!(t.height(song), height + 10.0, "{below} below");
        t.send(Event::PointerUp { point: from });
    }
    // It is brighter under the pointer.
    t.leave();
    assert_eq!(lines_across(&t).len(), 4);
    t.move_to(t.middle(divider));
    assert_eq!(lines_across(&t).len(), 3);
}

#[test]
fn keys_move_the_divider() {
    let mut t = Test::new();
    let Ids {
        song,
        divider,
        roll,
        ..
    } = t.studio.ids;
    t.focus(divider);
    t.key(Key::Down);
    assert_eq!(t.height(song), 194.0);
    t.key(Key::Up);
    t.key(Key::Up);
    assert_eq!(t.height(song), 174.0);
    t.key(Key::End);
    t.key(Key::Down);
    assert_eq!(t.height(roll), 280.0);
    t.key(Key::Home);
    t.key(Key::Up);
    assert_eq!(t.height(song), 88.0);
    t.key(Key::Space);
    assert!(t.studio.is_playing());
}

#[test]
fn a_smaller_window_does_not_forget_the_chosen_height() {
    let mut t = Test::new();
    let Ids { song, divider, .. } = t.studio.ids;
    t.focus(divider);
    t.key(Key::Down);
    for (size, height) in [
        ((1000.0, 500.0), 92.0),
        (SMALLEST, 28.0),
        ((1000.0, 700.0), 194.0),
    ] {
        t.resize(size);
        assert_eq!(t.height(song), height);
    }
}

#[test]
fn expand_and_escape_change_the_layout() {
    let mut t = Test::new();
    let Ids {
        expand,
        divider,
        song,
        ..
    } = t.studio.ids;
    t.key(Key::Escape);
    assert!(!t.is_expanded(), "escape never expands");
    t.click_on(expand);
    assert!(t.is_expanded() && !t.is_visible(divider));
    assert_eq!(t.height(song), 28.0);
    t.key(Key::Escape);
    assert!(!t.is_expanded() && t.is_visible(divider));
    assert_eq!(t.height(song), 184.0);
    // The button still has the keyboard.
    t.key(Key::Enter);
    assert!(t.is_expanded());
    t.key(Key::Enter);
    assert!(!t.is_expanded());
}

#[test]
fn escape_does_the_nearest_thing_first() {
    let mut t = Test::new();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.expand(true);
    t.click_on(t.studio.ids.tempo);
    t.type_text("9");
    t.key(Key::Escape);
    assert!(t.is_expanded(), "it forgot the tempo");
    // Not while a note is being dragged.
    t.down(t.point(60, 4, 0.5));
    t.key(Key::Escape);
    assert!(t.is_expanded());
    let point = t.point(60, 4, 0.5);
    t.send(Event::PointerUp { point });
    t.resize((640.0, 700.0));
    t.click_on(t.studio.ids.note_menu);
    t.key(Key::Escape);
    assert!(t.is_expanded(), "it closed the menu");
    t.key(Key::Escape);
    assert!(!t.is_expanded());
}

#[test]
fn a_low_window_keeps_the_choice_to_expand() {
    let mut t = Test::new();
    let Ids {
        expand, divider, ..
    } = t.studio.ids;
    t.expand(true);
    t.resize(SMALLEST);
    assert!(!t.is_visible(expand) && !t.is_visible(divider));
    t.key(Key::Escape);
    t.resize((1000.0, 700.0));
    assert!(t.is_expanded() && t.is_visible(expand));
}

#[test]
fn tab_visits_everything_in_order() {
    let mut t = Test::new();
    let Ids {
        play,
        record,
        record_menu,
        position,
        tempo,
        key,
        click,
        click_menu,
        undo,
        redo,
        song_menu,
        export,
        export_menu,
        find,
        divider,
        tabs,
        grid,
        draw,
        snap,
        quantise,
        reshape,
        note_menu,
        own_window,
        turn_loop,
        expand,
        roll,
        show_keys,
        output,
        ..
    } = t.studio.ids;
    // An empty song has nothing to quantise, so Tab would pass over that.
    t.click(60, 0);
    let [name, mute, volume, menu, block] = t.row(0);
    let add = t.studio.tracks.list.add();
    let speed_menu = t.studio.ids.speed_menu;
    let arrow = t.studio.tracks.list.arrow(0);
    let [strip_menu, strip_block] = t.studio.tracks.list.strip();
    // The note is chosen, so the line above the grid has its values.
    let [start, long, pitch, loudness] = t.studio.info.boxes;
    let values = t.studio.info.values_button();
    let (steps, length) = (t.studio.ids.steps, t.studio.ids.length);
    let search = t.studio.instruments.field();
    let [instruments, files] = [0, 1].map(|tab| t.studio.rail.button(tab));
    let sounds = t.studio.instruments.list();
    let (close, edge) = (t.studio.instruments.close(), t.studio.instruments.edge());
    let large = vec![
        instruments,
        files,
        song_menu,
        play,
        record,
        record_menu,
        position,
        tempo,
        speed_menu,
        key,
        click,
        click_menu,
        undo,
        redo,
        export,
        export_menu,
        find,
        close,
        search,
        sounds,
        edge,
        turn_loop,
        name,
        arrow,
        mute,
        volume,
        menu,
        add,
        block,
        divider,
        tabs,
        steps,
        length,
        grid,
        draw,
        snap,
        quantise,
        reshape,
        note_menu,
        own_window,
        expand,
        roll,
        start,
        long,
        pitch,
        loudness,
        show_keys,
        output,
    ];
    let small = vec![
        song_menu,
        play,
        record,
        record_menu,
        position,
        tempo,
        key,
        click,
        click_menu,
        undo,
        redo,
        export,
        find,
        strip_menu,
        strip_block,
        tabs,
        length,
        grid,
        draw,
        snap,
        quantise,
        note_menu,
        own_window,
        roll,
        values,
        show_keys,
        output,
    ];
    for (size, order) in [((1100.0, 700.0), large), (SMALLEST, small)] {
        t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
        t.resize(size);
        t.focus(output);
        for id in &order {
            t.key(Key::Tab);
            assert_eq!(
                t.focused(),
                Some(*id),
                "{size:?} at {:?} of {order:?}",
                order.iter().position(|o| o == id)
            );
            // The list of sounds is longer than its view, so its middle is out of sight.
            if *id == sounds {
                let view = t.studio.tree.rect(t.studio.instruments.sounds_scroll());
                let middle = [view.x + view.w / 2.0, view.y + view.h / 2.0];
                assert_eq!(t.studio.tree.hit_test(middle), Some(sounds));
            } else {
                assert!(t.is_visible(*id));
            }
        }
        for id in order.iter().rev().skip(1) {
            t.send(Event::KeyDown {
                key: Key::Tab,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
                repeat: false,
            });
            assert_eq!(t.focused(), Some(*id));
        }
    }
}

/// How many focus rings are drawn.
fn rings(t: &Test) -> usize {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let rings = scene.items().filter(|(item, _)| {
        matches!(item, Primitive::Quad { border, border_color, .. }
            if *border > 0.0 && *border_color == Theme::Charcoal.focus_ring())
    });
    rings.count()
}

#[test]
fn only_keys_bring_the_ring() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let Ids {
        snap, tempo, roll, ..
    } = t.studio.ids;
    // Beside the hint at the bottom.
    let empty = [700.0, 782.0];
    assert_eq!((rings(&t), t.focused()), (0, Some(roll)), "at launch");
    t.click_on(snap);
    assert_eq!((rings(&t), t.focused()), (0, Some(snap)));
    t.drag(empty, empty);
    assert_eq!((rings(&t), t.focused()), (0, Some(roll)));
    t.key(Key::Right);
    assert_eq!(rings(&t), 1);

    // A click on the on-screen keys is elsewhere too, and so is playing them.
    t.show_keys(true);
    t.click_on(snap);
    t.click_on(t.studio.ids.keys);
    assert_eq!((rings(&t), t.focused()), (0, Some(roll)));
    t.show_keys(false);

    // A tempo that was being typed is kept, and is one step to undo.
    let before = t.shown_tempo();
    t.click_on(tempo);
    t.type_text("93");
    assert_eq!(rings(&t), 1);
    t.drag(empty, empty);
    assert_eq!((rings(&t), t.shown_tempo()), (0, 93.0));
    assert!(t.undo());
    assert_eq!(t.shown_tempo(), before);
}

#[test]
fn moving_the_window_hides_the_ring() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let Ids { tempo, roll, .. } = t.studio.ids;
    let mut across = (0..1280).map(|x| [x as f32, 24.0]);
    let bar = across.find(|point| t.studio.moves_window(*point)).unwrap();
    t.click_on(tempo);
    t.type_text("93");
    // The window sends these two when it takes a press to move itself.
    t.down(bar);
    t.send(Event::PointerCancel);
    assert_eq!((rings(&t), t.focused()), (0, Some(roll)));
    assert_eq!(t.shown_tempo(), 93.0);
}

#[test]
fn quantise_leaves_no_ring_behind() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.click(60, 1);
    let Ids { quantise, roll, .. } = t.studio.ids;
    t.click_on(quantise);
    assert_eq!((rings(&t), t.focused()), (0, Some(roll)));
    t.key(Key::Up);
    assert_eq!(rings(&t), 1);
}

#[test]
fn clicks_among_the_dials_show_no_ring() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.show_sound_tab();
    let presets = t.studio.sound_panel.presets();
    let (dial, _) = t.controls()[0];
    t.click_on(dial);
    assert_eq!((rings(&t), t.focused()), (0, Some(dial)));
    t.key(Key::Up);
    assert_eq!(rings(&t), 1);
    // The top line of the card, after the list of sounds.
    let card = t.studio.tree.rect(t.studio.sound_panel.cards()[0]);
    let empty = [card.x + card.w - 200.0, card.y + 20.0];
    t.drag(empty, empty);
    assert_eq!((rings(&t), t.focused()), (0, Some(presets)));
    // Space plays and stops, instead of opening the list that nobody can see is chosen.
    for playing in [true, false] {
        t.key(Key::Space);
        assert_eq!(t.studio.is_playing(), playing);
        assert_eq!((rings(&t), t.studio.tree.popup()), (0, None));
    }
    // Once the list shows that it has the keyboard, Space opens it.
    t.key(Key::Tab);
    t.send(Event::KeyDown {
        key: Key::Tab,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!((rings(&t), t.focused()), (1, Some(presets)));
    t.key(Key::Space);
    assert!(t.studio.tree.popup().is_some());
}

#[test]
fn space_plays_after_a_click_and_presses_after_tab() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    let Ids {
        snap, note_menu, ..
    } = t.studio.ids;
    let row = t.row(0);
    let mut playing = false;
    for id in [snap, row[0], row[1], row[2]] {
        t.click_on(id);
        assert_eq!(rings(&t), 0);
        let before = t.studio.history.song().clone();
        t.key(Key::Space);
        playing = !playing;
        assert_eq!(t.studio.is_playing(), playing);
        assert_eq!(*t.studio.history.song(), before, "nothing was pressed");
    }
    // A menu that is open keeps Space.
    t.click_on(note_menu);
    t.key(Key::Space);
    assert_eq!(t.studio.is_playing(), playing);
    t.key(Key::Escape);

    t.focus_by_key(row[1]);
    assert_eq!(rings(&t), 1);
    let before = t.studio.history.song().clone();
    t.key(Key::Space);
    assert_eq!(t.studio.is_playing(), playing);
    assert_ne!(*t.studio.history.song(), before, "it was pressed");
}

#[test]
fn the_keyboard_never_stays_on_something_hidden() {
    let mut t = Test::new();
    let Ids {
        expand,
        divider,
        roll,
        ..
    } = t.studio.ids;
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    let large = (1100.0, 700.0);
    for (id, before, after) in [(expand, large, SMALLEST), (divider, large, (1100.0, 420.0))] {
        t.resize(before);
        t.focus(id);
        t.resize(after);
        assert_eq!(t.focused(), Some(roll));
    }
    // An open menu does not come back by itself.
    let [strip_menu, _] = t.studio.tracks.list.strip();
    t.resize(SMALLEST);
    t.click_on(strip_menu);
    assert!(t.studio.tree.popup().is_some());
    t.resize(large);
    t.resize(SMALLEST);
    assert!(t.studio.tree.popup().is_none());
}

#[test]
fn the_songs_menu_does_what_the_buttons_did() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    for size in [SMALLEST, (1280.0, 800.0)] {
        t.resize(size);
        let item = |name, keys| MenuItem::new(name).shortcut(keys);
        let items = [
            item("New", "⌘N"),
            item("Open", "⌘O"),
            item("Save", "⌘S"),
            item("Earlier saves", "Save first").disabled(),
            MenuItem::new("Second copy…"),
            MenuItem::new("Import MIDI file…").line_above(),
            MenuItem::new("Save clip as MIDI file…").disabled(),
            MenuItem::new("Save song as MIDI file…").disabled(),
            MenuItem::new("Sounds in this song…").line_above(),
            MenuItem::new("Use this song for new songs").line_above(),
            item("Export", "⌘E").line_above(),
            MenuItem::new("Song details…"),
        ];
        // After these come the choices of the menu beside Export, while that does not fit.
        assert_eq!(t.studio.song_menu().menu.items()[..items.len()], items);
        let choose = |t: &mut Test, item: usize| {
            t.focus(t.studio.ids.song_menu);
            t.key(Key::Enter);
            (0..item).for_each(|_| t.key(Key::Down));
            t.key(Key::Enter);
            t.studio.next_request()
        };
        assert_eq!(
            choose(&mut t, NEW),
            None,
            "a new song replaces an empty one"
        );
        assert!(matches!(choose(&mut t, OPEN), Some(Request::ChooseProject)));
        t.studio.reply(Reply::Path(None), &mut t.text);
        t.click(60, 4);
        let save = choose(&mut t, SAVE);
        assert!(matches!(save, Some(Request::ChoosePlace { .. })));
        t.studio.reply(Reply::Path(None), &mut t.text);
        let new = choose(&mut t, NEW);
        assert!(matches!(new, Some(Request::Ask { .. })), "it asks first");
        t.studio.reply(Reply::Path(None), &mut t.text);
        t.undo();
    }
}

#[test]
fn space_plays_after_a_click_in_the_songs_menu() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.save_as(folder.join("Tune.echea"));
    t.click(62, 0);
    t.click_on(t.studio.ids.song_menu);
    let (_, menu) = t.studio.tree.popup().unwrap();
    // Save is the third.
    let point = [menu.x + 40.0, menu.y + 4.0 + 2.5 * 26.0];
    t.drag(point, point);
    assert!(t.title().1, "it saved");
    t.key(Key::Space);
    assert!(t.studio.is_playing() && t.studio.tree.popup().is_none());
}

#[test]
fn a_shortcut_saves_the_tempo_on_screen() {
    let mut t = Test::new();
    t.click_on(t.studio.ids.tempo);
    t.type_text("9");
    t.type_text("5");
    assert_eq!(t.shown_tempo(), 120.0);
    t.send(Event::KeyDown {
        key: Key::Character('s'),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!(t.studio.song().tempo().bpm(), 95.0);
}

#[test]
fn playback_carries_on_through_every_layout_change() {
    let mut t = Test::new();
    t.click(60, 0);
    t.key(Key::Space);
    let Ids {
        divider,
        expand,
        tabs,
        ..
    } = t.studio.ids;
    t.resize(SMALLEST);
    t.resize((1000.0, 700.0));
    let from = t.middle(divider);
    t.drag(from, [from[0], from[1] + 30.0]);
    for id in [expand, expand, tabs] {
        t.click_on(id);
    }
    t.studio.update();
    assert!(t.studio.is_playing());
    assert_eq!(t.device_starts(), 1);
}

#[test]
fn the_grid_controls_and_the_keys_fit_the_smallest_window() {
    let mut t = Test::new();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.command_shift_k();
    t.resize(SMALLEST);
    let ids = &t.studio.ids;
    let shown = [
        ids.song_menu,
        ids.play,
        ids.record,
        ids.tempo,
        ids.key,
        ids.click,
        ids.click_menu,
        ids.undo,
        ids.redo,
        ids.export,
        ids.find,
        ids.tabs,
        ids.grid,
        ids.draw,
        ids.snap,
        ids.quantise,
        ids.note_menu,
        ids.roll,
        ids.keys,
        ids.show_keys,
    ];
    for (i, one) in shown.iter().enumerate() {
        assert!(t.is_visible(*one), "{i}");
        let a = t.studio.tree.rect(*one);
        assert!(a.x >= 0.0 && a.y >= 0.0);
        assert!(a.x + a.w <= SMALLEST.0 && a.y + a.h <= SMALLEST.1, "{i}");
        for (j, other) in shown.iter().enumerate().skip(i + 1) {
            let both = a.intersect(t.studio.tree.rect(*other));
            assert!(both.is_empty(), "{i} and {j} overlap");
        }
    }
    // There is still room to write, and the controls still work.
    let (grid, snap) = (ids.grid, ids.snap);
    t.click(60, 3);
    assert_eq!(t.notes(), [(60, 3, 1)]);
    t.click_on(snap);
    assert!(!t.studio.roll().snap());
    t.click_on(grid);
    assert!(t.studio.tree.popup().is_some());
}

#[test]
fn loudness_shows_below_the_grid_when_there_is_room() {
    let mut t = Test::new();
    t.click(60, 0);
    // The height of the grid with the panel shared or expanded, without and with the keys.
    for (size, heights) in [
        ((1280.0, 800.0), [[428.0, 324.0], [512.0, 408.0]]),
        // Below four rows, the bars give way.
        (SMALLEST, [[236.0, 132.0], [164.0, 132.0]]),
    ] {
        for expanded in [false, true] {
            for keys in [false, true] {
                t.resize(size);
                t.expand(expanded);
                t.show_keys(keys);
                let [grid, loudness] = t.areas();
                let height = heights[usize::from(expanded)][usize::from(keys)];
                assert_eq!(grid.h, height, "{size:?} {expanded} {keys}");
                assert!(grid.h >= 4.0 * 18.0);
                let shown = expanded && (size != SMALLEST || !keys);
                assert_eq!(loudness.h, if shown { 72.0 } else { 0.0 });
                assert_eq!(loudness.y, grid.y + grid.h);
                let roll = t.studio.tree.rect(t.studio.ids.roll);
                assert_eq!(loudness.y + loudness.h + 8.0, roll.y + roll.h);
            }
        }
    }
}

#[test]
fn the_smallest_window_has_the_metronome_and_every_track() {
    let mut t = Test::new();
    t.add_track();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.resize(SMALLEST);
    let click = t.studio.ids.click;
    let [menu, block] = t.studio.tracks.list.strip();
    let shown = [click, menu, block];
    for id in shown {
        assert!(t.is_visible(id));
        let rect = t.studio.tree.rect(id);
        assert!(rect.x + rect.w <= SMALLEST.0 && rect.y + rect.h <= SMALLEST.1);
    }
    let second = t.studio.tracks.chosen;
    t.click_on(click);
    assert!(t.studio.sound.has_metronome());
    assert_eq!(t.studio.tracks.chosen, second);
    // The first of the two names.
    t.focus(menu);
    for key in [Key::Enter, Key::Up, Key::Enter] {
        t.key(key);
    }
    assert_ne!(t.studio.tracks.chosen, second);
    assert!(t.studio.sound.has_metronome());
    assert!(shown.into_iter().all(|id| t.is_visible(id)));
}

#[test]
fn a_narrow_expanded_panel_keeps_more_and_a_wider_one_shows_the_lane_menu_too() {
    let mut t = Test::new();
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.expand(true);
    // The menu of lanes is offered once the studio has seen the panel.
    for (width, lane) in [(640.0, false), (700.0, true)] {
        t.resize((width, 700.0));
        t.studio.update();
        t.resize((width, 700.0));
        assert_eq!(
            t.is_visible(t.studio.ids.lane),
            lane,
            "the lane menu at {width}"
        );
        assert!(t.is_visible(t.studio.ids.note_menu), "More at {width}");
    }
}
