//! Changing the theme.

use fq_gfx::{Color, Primitive};
use fq_platform::menu::Item;

use super::{
    file_tests::Folder,
    tests::{Test, drawn},
    *,
};
use crate::{song_area::MUTED, synth_panels::Panel};

const SMALLEST: (f32, f32) = crate::SMALLEST_WINDOW;
const LARGE: (f32, f32) = (1280.0, 800.0);

/// Something to look at, and how to get there.
type View = (&'static str, fn(&mut Test));

impl Test {
    /// The names in the menu bar that have a tick.
    fn ticked(&mut self) -> Vec<String> {
        let menus = self.studio.menus(false);
        let items = menus.into_iter().flat_map(|menu| menu.items);
        let ticked = items.filter_map(|item| match item {
            Item::Choice {
                name, ticked: true, ..
            } => Some(name),
            _ => None,
        });
        ticked.filter(|name| name.starts_with("Theme: ")).collect()
    }
}

/// Every colour that a theme has.
fn palette(theme: Theme) -> Vec<Color> {
    let roles = [
        Theme::window,
        Theme::panel,
        Theme::card,
        Theme::black_keys,
        Theme::lit_row,
        Theme::control,
        Theme::control_hovered,
        Theme::control_pressed,
        Theme::control_on,
        Theme::accent,
        Theme::accent_hovered,
        Theme::accent_pressed,
        Theme::on_accent,
        Theme::text,
        Theme::faint_text,
        Theme::selection,
        Theme::field_edge,
        Theme::focus_ring,
        Theme::slider_track,
        Theme::scroll_bar,
        Theme::step_line,
        Theme::beat_line,
        Theme::bar_line,
        Theme::chosen_note,
        Theme::playhead,
        Theme::recording,
        Theme::shadow,
        Theme::chosen_row,
        Theme::white_key,
        Theme::black_key,
    ];
    let roles = roles.into_iter().map(|role| role(theme));
    let tracks = (0..fq_ui::look::TRACKS).flat_map(|place| {
        let notes = (1..=127).map(move |velocity| theme.track_note(place, velocity));
        let others = [
            theme.track(place),
            theme.wave(place, 1),
            theme.clip(place),
            theme.faint_track_note(place),
        ];
        others.into_iter().chain(notes)
    });
    let notes = (1..=127).map(|velocity| theme.chosen_note_at(velocity));
    let edges = (0..fq_ui::look::TRACKS).filter_map(|place| theme.muted_clip_edge(place));
    let solid = roles.chain(tracks).chain(notes).chain(edges);
    let solid: Vec<_> = solid.collect();
    let opacities = [1.0, 0.15, MUTED];
    let all = opacities.map(|opacity| solid.iter().map(move |color| color.with_opacity(opacity)));
    // The icon of a button that is faint.
    let faint = theme.faint_text().with_opacity(0.45);
    all.into_iter().flatten().chain([faint]).collect()
}

/// Whether this is part of the way from a surface to a track's colour, as pictures are.
fn is_tint(color: Color, theme: Theme) -> bool {
    // A picture that does nothing now is grey.
    let grey = (theme.field_edge(), theme.card());
    let tracks = (0..fq_ui::look::TRACKS)
        .flat_map(|place| [0, 1].map(|wave| (theme.wave(place, wave), theme.clip(place))));
    let mut tracks = tracks.chain([grey]);
    tracks.any(|(track, clip)| {
        // The filter's pictures have a darker surface.
        let surfaces = [theme.card(), theme.panel(), theme.window(), clip];
        surfaces.iter().any(|surface| {
            let steps = (0..=1_000).map(|step| surface.mix(track, step as f32 / 1_000.0));
            steps.into_iter().any(|tint| {
                let mut parts = tint.0.iter().zip(color.0);
                parts.all(|(a, b)| (a - b).abs() < 0.001)
            })
        })
    })
}

/// Every colour on the screen.
fn colors(t: &Test) -> Vec<Color> {
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let mut colors = Vec::new();
    for (item, _) in scene.items() {
        match item {
            Primitive::Quad {
                fill,
                border,
                border_color,
                ..
            } => {
                colors.push(*fill);
                if *border > 0.0 {
                    colors.push(*border_color);
                }
            }
            Primitive::Line { color, .. }
            | Primitive::Arc { color, .. }
            | Primitive::Shadow { color, .. }
            | Primitive::Triangle { color, .. }
            | Primitive::Text { color, .. } => colors.push(*color),
            // A picture keeps its own colours.
            Primitive::Image { .. } => {}
        }
    }
    colors.retain(|color| *color != Color::TRANSPARENT);
    colors
}

#[test]
fn choosing_a_theme_changes_only_the_colours() {
    for size in [LARGE, SMALLEST] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
        t.click(60, 0);
        t.key(Key::Space);
        t.resize(size);
        let song = t.studio.song().clone();
        assert_eq!(t.studio.theme(), Theme::Charcoal);

        assert_eq!(t.ticked(), ["Theme: Charcoal"]);
        assert!(
            t.choose_menu(ActionId::Theme(Theme::Light)),
            "it draws again"
        );
        assert_eq!(t.studio.theme(), Theme::Light);
        assert_eq!(t.ticked(), ["Theme: Light"]);
        assert!(t.studio.is_playing());
        assert_eq!(t.device_starts(), 1);
        assert_eq!(*t.studio.song(), song);
        assert!(t.undo());
        assert_eq!(t.notes(), [], "the note is still the last step");
        t.redo();

        // It is there after a restart, and so is another choice.
        let mut again = folder.launch();
        assert_eq!(again.studio.theme(), Theme::Light);
        again.studio.set_window_buttons(crate::WINDOW_BUTTONS);
        again.resize(size);
        again.choose_menu(ActionId::Theme(Theme::Black));
        assert_eq!(folder.launch().studio.theme(), Theme::Black);
    }
}

#[test]
fn nothing_keeps_the_colours_of_another_theme() {
    let views: [View; 12] = [
        ("at first", |_| {}),
        ("a chosen note and the keys", |t| {
            t.click(60, 0);
            t.click(64, 4);
            t.show_keys(true);
        }),
        ("loudness while playing", |t| {
            t.click(60, 0);
            t.expand(true);
            t.key(Key::Space);
            t.listen(4_800);
            t.studio.update();
        }),
        ("a played note", |t| {
            t.show_keys(true);
            t.play('a');
        }),
        ("the box that finds actions", |t| {
            t.shortcut('k');
            assert!(t.studio.shell().is_finder_open());
        }),
        ("the sound", |t| t.show_sound_tab()),
        ("every panel of the sound, one of them off", |t| {
            t.show_sound_tab();
            for panel in Panel::ALL {
                t.studio.run(ActionId::AddPanel(panel), false, &mut t.text);
            }
            let switch = t.studio.sound_panel.synth().panel(Panel::Filter).switch;
            t.studio.layout(t.size, &mut t.text);
            t.reach(switch);
            t.click_on(switch);
        }),
        ("effects, one of them off", |t| {
            t.show_sound_tab();
            let add = ActionId::AddEffect(fq_devices::echo::ID);
            for _ in 0..2 {
                t.studio.run(add, false, &mut t.text);
            }
            let off = ActionId::Effect(crate::effect_row::Choice::Switch);
            t.studio.run(off, false, &mut t.text);
        }),
        ("a list of presets", |t| {
            t.show_sound_tab();
            t.click_on(t.studio.sound_panel.presets());
        }),
        ("a menu", |t| t.click_on(t.studio.ids.note_menu)),
        ("a tempo being typed", |t| {
            t.click_on(t.studio.ids.tempo);
            t.type_text("9");
        }),
        ("a small window with a menu", |t| {
            t.resize(SMALLEST);
            t.click_on(t.studio.ids.note_menu);
        }),
    ];
    for (name, prepare) in views {
        let mut t = Test::new();
        t.resize(LARGE);
        prepare(&mut t);
        assert_eq!(t.studio.theme(), Theme::Charcoal);
        let mut before = Vec::new();
        for theme in Theme::ALL {
            t.studio.choose_theme(theme);
            t.studio.layout(t.size, &mut t.text);
            let (now, own) = (colors(&t), palette(theme));
            for color in &now {
                let is_own = own.contains(color) || is_tint(*color, theme);
                assert!(is_own, "{color:?} in {theme:?}, {name}");
            }
            // This would mean that nothing had changed.
            assert_ne!(now, before, "{theme:?}, {name}");
            before = now;
        }
    }
}

/// How different two colours look, from 1 for the same.
pub fn contrast(a: Color, b: Color) -> f32 {
    let light = |Color([r, g, b, _])| 0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05;
    let (a, b): (f32, f32) = (light(a), light(b));
    a.max(b) / a.min(b)
}

#[test]
fn blocks_are_tints_and_stripes_are_not() {
    for theme in Theme::ALL {
        for size in [LARGE, SMALLEST] {
            let mut t = Test::new();
            t.studio.choose_theme(theme);
            t.resize(size);
            let in_list = size == LARGE;
            let block = if in_list {
                t.row(0)[4]
            } else {
                t.studio.tracks.list.strip()[1]
            };
            let area = t.studio.tree.rect(block);
            let inside = |rect: &Rect| area.intersect(*rect) == *rect;
            let tint = drawn(&t, theme.clip(0));
            assert!(tint.len() == 1 && inside(&tint[0]), "{theme:?} {size:?}");
            let mut stripes = drawn(&t, theme.track(0));
            // The instruments have marks in the colour too.
            let panel = t.studio.tree.rect(t.studio.instruments.id());
            let marks = |rect: &Rect| in_list && panel.intersect(*rect) == *rect;
            stripes.retain(|rect| !marks(rect));
            assert_eq!(stripes.len(), usize::from(in_list), "{theme:?} {size:?}");
            assert!(!stripes.iter().any(inside), "it is beside the name");
        }
    }
}

#[test]
fn a_muted_block_is_fainter_and_still_shows() {
    for theme in Theme::ALL {
        let mut t = Test::new();
        t.studio.choose_theme(theme);
        // As it looks once it has arrived.
        t.studio.set_motion(fq_ui::tree::Motion::Off);
        // Or the shade outside the loop is what is on top.
        t.click_on(t.studio.ids.turn_loop);
        t.resize(LARGE);
        // The chosen clip has another edge.
        t.studio.tracks.clip = None;
        t.studio.show_song();
        let [_, mute, _, _, block] = t.row(0);
        let area = t.studio.tree.rect(block);
        t.click_on(mute);
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        let fills = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad {
                rect,
                fill,
                border,
                border_color,
                ..
            } if area.intersect(*rect) == *rect && rect.w > 10.0 => {
                Some((*fill, (*border > 0.0).then_some(*border_color)))
            }
            _ => None,
        });
        let (Color(muted), edge) = fills.last().unwrap();
        assert_eq!(edge, theme.muted_clip_edge(0), "{theme:?}");
        for place in 0..fq_ui::look::TRACKS {
            let (Color(panel), tint) = (theme.panel(), theme.clip(place));
            // As it looks on the panel. Every track is as see-through as this one.
            let part = muted[3];
            let Color(tinted) = tint;
            let seen = Color([0, 1, 2, 3].map(|i| tinted[i] * part + panel[i] * (1.0 - part)));
            if place == 0 {
                assert_eq!(Color(muted), tint.with_opacity(part), "{theme:?}");
            }
            assert!(contrast(seen, Color(panel)) >= 1.15, "{theme:?} {place}");
            assert!(contrast(seen, tint) >= 1.2, "{theme:?} {place}");
            // The line around it is easy to see, even on the chosen track's row.
            for back in [theme.panel(), theme.chosen_row()] {
                let (Some(Color(edge)), Color(behind)) = (theme.muted_clip_edge(place), back)
                else {
                    assert!(theme.is_dark(), "the tint alone is too faint on white");
                    continue;
                };
                let seen = [0, 1, 2, 3].map(|i| edge[i] + behind[i] * (1.0 - edge[3]));
                assert!(contrast(Color(seen), back) >= 2.0, "{theme:?} {place}");
            }
        }
    }
}

#[test]
fn the_box_finds_the_themes() {
    let mut t = Test::new();
    t.shortcut('k');
    t.type_text("theme light");
    t.key(Key::Enter);
    assert!(!t.studio.shell().is_finder_open());
    assert_eq!(t.studio.theme(), Theme::Light);
    assert_eq!(t.ticked(), ["Theme: Light"]);
}

#[test]
fn matching_the_mac_turns_light_and_dark_with_it_until_a_theme_is_chosen() {
    let mut t = Test::new();
    t.studio
        .run(ActionId::Theme(Theme::Black), false, &mut t.text);
    assert!(!t.studio.set_mac_dark(false), "a chosen theme stays");
    assert_eq!(t.studio.theme(), Theme::Black);
    t.studio.run(ActionId::MatchMac, false, &mut t.text);
    assert!(t.studio.follows_mac());
    assert_eq!(t.studio.theme(), Theme::Light);
    assert_eq!(t.ticked(), ["Theme: Match the Mac"]);
    assert!(t.studio.set_mac_dark(true));
    assert_eq!(t.studio.theme(), Theme::Black, "the dark one used last");
    assert!(!t.studio.set_mac_dark(true));
    t.studio
        .run(ActionId::Theme(Theme::Charcoal), false, &mut t.text);
    assert!(!t.studio.follows_mac());
    assert!(!t.studio.set_mac_dark(false));
    assert_eq!(t.studio.theme(), Theme::Charcoal);
    assert_eq!(t.ticked(), ["Theme: Charcoal"]);
}

#[test]
fn matching_the_mac_is_remembered() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio
        .run(ActionId::Theme(Theme::Black), false, &mut t.text);
    t.studio.run(ActionId::MatchMac, false, &mut t.text);
    t.studio.set_mac_dark(false);
    let mut t = folder.start();
    assert!(t.studio.follows_mac());
    assert_eq!(t.studio.theme(), Theme::Black, "until the window has said");
    t.studio.set_mac_dark(false);
    assert_eq!(t.studio.theme(), Theme::Light);
    assert!(t.studio.set_mac_dark(true));
    assert_eq!(t.studio.theme(), Theme::Black);
}
