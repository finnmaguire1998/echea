mod common;

use common::{BLACK, Canvas, GREEN, Image, RED, WHITE};
use fq_gfx::{CaretSide, Color, Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};

const BODY: TextStyle = TextStyle {
    size: 20.0,
    weight: 400.0,
};

fn is_lit(p: [u8; 4]) -> bool {
    p[..3].iter().any(|&c| c > 40)
}

fn text(layout: &TextLayout, x: f32, y: f32) -> Primitive {
    Primitive::Text {
        layout: layout.clone(),
        origin: [x, y],
        color: WHITE,
    }
}

fn draw_text(canvas: &mut Canvas, content: &str, style: TextStyle) -> Image {
    draw_with(canvas, &mut TextSystem::default(), content, style)
}

/// Fonts are identified by the system that loaded them, so tests about reusing
/// glyphs must share one system.
fn draw_with(
    canvas: &mut Canvas,
    system: &mut TextSystem,
    content: &str,
    style: TextStyle,
) -> Image {
    let layout = system.layout(content, style, None);
    let mut scene = Scene::default();
    scene.push(text(&layout, 0.0, 0.0));
    canvas.draw(&scene, 200, 60, 1.0)
}

#[test]
fn longer_text_is_wider() {
    let mut system = TextSystem::default();
    let short = system.layout("Kick", BODY, None);
    let long = system.layout("Kick Kick", BODY, None);
    assert!(short.width() > 0.0 && short.height() >= BODY.size);
    assert!(long.width() > short.width() * 1.8);
}

#[test]
fn text_wraps_at_the_maximum_width() {
    let mut system = TextSystem::default();
    let one_line = system.layout("Kick Snare Hat", BODY, None);
    let wrapped = system.layout("Kick Snare Hat", BODY, Some(60.0));
    assert!(one_line.width() > 60.0 && wrapped.width() <= 60.0);
    assert!(wrapped.height() >= one_line.height() * 1.9);
}

#[test]
fn carets_follow_the_text_and_its_spaces() {
    let layout = TextSystem::default().layout("Hi  ", BODY, None);
    let x = |offset| layout.caret(offset, CaretSide::Next).x;
    assert_eq!(x(0), 0.0);
    assert!((0..4).all(|i| x(i) < x(i + 1)));
    assert!(layout.caret(0, CaretSide::Next).h >= BODY.size);
}

#[test]
fn an_empty_text_still_has_a_caret() {
    let layout = TextSystem::default().layout("", BODY, None);
    let caret = layout.caret(0, CaretSide::Next);
    assert!(caret.x == 0.0 && caret.h >= BODY.size, "{caret:?}");
    assert_eq!(layout.offset_at([50.0, 5.0]), 0);
}

#[test]
fn clicks_find_the_nearest_caret() {
    let text = "aé日👩‍👩‍👧z";
    let layout = TextSystem::default().layout(text, BODY, None);
    let after_family = text.len() - 1;
    for offset in [0, 1, 3, 6, after_family, text.len()] {
        let caret = layout.caret(offset, CaretSide::Next);
        let middle = caret.y + caret.h / 2.0;
        for nudge in [-1.0, 1.0] {
            assert_eq!(layout.offset_at([caret.x + nudge, middle]), offset);
        }
    }
    assert_eq!(layout.offset_at([-50.0, 5.0]), 0);
    assert_eq!(layout.offset_at([999.0, 5.0]), text.len());
}

/// Needs a Hebrew font.
#[cfg(target_os = "macos")]
#[test]
fn carets_have_two_places_where_directions_meet() {
    let layout = TextSystem::default().layout("abאב", BODY, None);
    let previous = layout.caret(2, CaretSide::Previous).x;
    let next = layout.caret(2, CaretSide::Next).x;
    assert!(next > previous + 5.0, "previous {previous}, next {next}");
}

#[test]
fn text_is_drawn_inside_its_measured_area() {
    let layout = TextSystem::default().layout("Hxg", BODY, None);
    let mut scene = Scene::default();
    scene.push(text(&layout, 50.0, 10.0));
    let image = Canvas::new().draw(&scene, 200, 60, 1.0);
    let right = 50 + layout.width().ceil() as u32;
    let bottom = 10 + layout.height().ceil() as u32;
    let inside = image.count(50..right, 10..bottom, is_lit);
    let everywhere = image.count(0..200, 0..60, is_lit);
    assert!(inside > 50, "only {inside} pixels lit");
    // Letters may lean a pixel past their measured width.
    assert!(
        everywhere - inside <= 5,
        "{} pixels outside",
        everywhere - inside
    );
}

#[test]
fn text_takes_the_requested_colour() {
    let layout = TextSystem::default().layout("Hello", BODY, None);
    let mut scene = Scene::default();
    scene.push(Primitive::Text {
        layout,
        origin: [0.0, 0.0],
        color: RED,
    });
    let image = Canvas::new().draw(&scene, 200, 60, 1.0);
    assert!(image.count(0..200, 0..60, |p| p[0] > 200) > 20);
    assert_eq!(image.count(0..200, 0..60, |p| p[1] > 0 || p[2] > 0), 0);
}

/// Draws the same words, in the same place, in any colours.
fn draw_words(canvas: &mut Canvas, color: Color, background: Color) -> Image {
    let layout = TextSystem::default().layout("Snare 808, waves", BODY, None);
    let mut scene = Scene::default();
    scene.fill(Rect::new(0.0, 0.0, 200.0, 60.0), 0.0, background);
    scene.push(Primitive::Text {
        layout,
        origin: [4.0, 4.0],
        color,
    });
    canvas.draw(&scene, 200, 60, 1.0)
}

/// A screen value from 0 to 255, as an amount of light from 0 to 1.
fn light(value: u8) -> f32 {
    Color::hex(u32::from(value)).0[2]
}

#[test]
fn light_and_dark_text_are_equally_thick() {
    let mut canvas = Canvas::new();
    let white = draw_words(&mut canvas, WHITE, BLACK);
    let black = draw_words(&mut canvas, BLACK, WHITE);
    let mut soft = 0;
    for (i, (w, b)) in white.pixels.iter().zip(&black.pixels).enumerate() {
        soft += u32::from((1..255).contains(&w[0]));
        let sum = i32::from(w[0]) + i32::from(b[0]);
        assert!((252..=258).contains(&sum), "pixel {i}: {w:?} and {b:?}");
    }
    assert!(soft >= 50, "only {soft} soft pixels");
}

#[test]
fn soft_edges_stay_between_the_text_and_its_background() {
    let mut canvas = Canvas::new();
    for (text, background) in [(0xA0A0A3, 0x151516), (0x606064, 0xFFFFFF)] {
        let image = draw_words(&mut canvas, Color::hex(text), Color::hex(background));
        let [_, text @ ..] = u32::to_be_bytes(text);
        let [_, background @ ..] = u32::to_be_bytes(background);
        let mut soft = 0;
        for pixel in &image.pixels {
            for i in 0..3 {
                let (low, high) = (text[i].min(background[i]), text[i].max(background[i]));
                assert!((low..=high).contains(&pixel[i]), "{pixel:?}");
            }
            soft += u32::from(pixel[0] != text[0] && pixel[0] != background[0]);
        }
        assert!(soft >= 50, "only {soft} soft pixels");
    }
}

#[test]
fn see_through_text_has_the_same_shape_as_solid_text() {
    let mut canvas = Canvas::new();
    let solid = draw_words(&mut canvas, WHITE, BLACK);
    let half = draw_words(&mut canvas, WHITE.with_opacity(0.5), BLACK);
    // Half the light of white is 187.5 on screen, and graphics drivers round it either
    // way. The Mac's gives 188. The software one used on Linux gives 187.
    let brightest = half.pixels.iter().map(|p| p[0]).max().unwrap();
    let lowest = if cfg!(target_os = "macos") { 188 } else { 187 };
    assert!((lowest..=188).contains(&brightest), "{brightest}");
    for (s, h) in solid.pixels.iter().zip(&half.pixels) {
        let difference = light(s[0]) * 0.5 - light(h[0]);
        assert!(difference.abs() < 0.01, "solid {s:?}, half {h:?}");
    }
}

/// Text near middle grey gives no clue about what is behind it.
#[test]
fn middle_grey_text_has_no_missing_or_stray_pixels() {
    let mut canvas = Canvas::new();
    let white = draw_words(&mut canvas, WHITE, BLACK);
    for grey in [0x76, 0x7F, 0x80] {
        let image = draw_words(&mut canvas, Color::hex(grey * 0x010101), BLACK);
        for (w, g) in white.pixels.iter().zip(&image.pixels) {
            let (w, g) = (u32::from(w[0]), u32::from(g[0]));
            // The faintest edges may round to nothing in either picture.
            assert!(w > 0 || g <= 16, "{grey:#x}: stray pixel of {g}");
            assert!(w <= 16 || g > 0, "{grey:#x}: missing pixel, {w} in white");
            assert!(g <= grey, "{grey:#x}: too bright at {g}");
            assert!(w < 255 || g == grey, "{grey:#x}: {g} inside a letter");
        }
    }
}

#[test]
fn bolder_text_covers_more_pixels() {
    let mut canvas = Canvas::new();
    let light = |image: Image| -> u32 { image.pixels.iter().map(|p| u32::from(p[0])).sum() };
    let regular = light(draw_text(&mut canvas, "minimum", BODY));
    let bold = light(draw_text(
        &mut canvas,
        "minimum",
        TextStyle {
            weight: 700.0,
            ..BODY
        },
    ));
    assert!(bold > regular * 11 / 10, "bold {bold}, regular {regular}");
}

#[test]
fn clip_applies_to_text() {
    let layout = TextSystem::default().layout("HHHHHHHH", BODY, None);
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(0.0, 0.0, 30.0, 60.0));
    scene.push(text(&layout, 0.0, 0.0));
    scene.pop_clip();
    let image = Canvas::new().draw(&scene, 200, 60, 1.0);
    assert!(image.count(0..30, 0..60, is_lit) > 30);
    assert_eq!(image.count(30..200, 0..60, is_lit), 0);
}

#[test]
fn text_keeps_its_place_in_the_painting_order() {
    let layout = TextSystem::default().layout("HHHH", BODY, None);
    let cover = Rect::new(0.0, 0.0, 200.0, 60.0);
    let mut scene = Scene::default();
    scene.push(text(&layout, 0.0, 0.0));
    scene.fill(cover, 0.0, GREEN);
    let mut canvas = Canvas::new();
    let hidden = canvas.draw(&scene, 200, 60, 1.0);
    assert_eq!(hidden.count(0..200, 0..60, |p| p != [0, 255, 0, 255]), 0);
    scene.push(text(&layout, 0.0, 0.0));
    let visible = canvas.draw(&scene, 200, 60, 1.0);
    assert!(visible.count(0..200, 0..60, |p| p[0] > 200) > 20);
    assert_eq!(visible.stats.draw_calls, 1);
}

#[test]
fn glyphs_are_prepared_once_and_reused() {
    let mut canvas = Canvas::new();
    let mut system = TextSystem::default();
    let first = draw_with(&mut canvas, &mut system, "abc", BODY);
    let second = draw_with(&mut canvas, &mut system, "abc", BODY);
    assert_eq!(first.stats.new_glyphs, 3);
    assert_eq!(second.stats.new_glyphs, 0);
    assert!(first.pixels == second.pixels);
}

#[test]
fn text_stays_correct_after_the_atlas_overflows() {
    let expected = draw_text(&mut Canvas::new(), "Echea", BODY);
    let mut canvas = Canvas::new();
    let mut system = TextSystem::default();
    draw_with(&mut canvas, &mut system, "Echea", BODY);
    // About 40 million pixels of glyphs: far more than any atlas holds.
    // Glyphs off screen are not stored, so every letter goes in one place.
    for size in 0..40 {
        let style = TextStyle {
            size: 200.0 + size as f32,
            weight: 400.0,
        };
        let mut scene = Scene::default();
        for letter in 'A'..='Z' {
            let layout = system.layout(&letter.to_string(), style, None);
            scene.push(text(&layout, 0.0, -100.0));
        }
        canvas.draw(&scene, 200, 60, 1.0);
    }
    let after = draw_with(&mut canvas, &mut system, "Echea", BODY);
    assert!(after.stats.new_glyphs > 0, "the atlas never overflowed");
    assert!(after.pixels == expected.pixels);
}

#[test]
fn growing_the_atlas_mid_frame_does_not_disturb_earlier_text() {
    let mut system = TextSystem::default();
    let small = system.layout("Echea", BODY, None);
    let expected = draw_text(&mut Canvas::new(), "Echea", BODY);
    let mut scene = Scene::default();
    scene.push(text(&small, 0.0, 0.0));
    let huge = system.layout(
        "ABCDEFGHIJKLMNOP",
        TextStyle {
            size: 500.0,
            weight: 400.0,
        },
        None,
    );
    scene.push(text(&huge, 0.0, 60.0));
    let image = Canvas::new().draw(&scene, 6000, 660, 1.0);
    // Growing starts the frame again, so some glyphs are drawn twice.
    let glyphs = "EcheaABCDEFGHIJKLMNOP".len() as u32;
    let drawn = image.stats.new_glyphs;
    assert!(drawn > glyphs, "the atlas never grew: {drawn} drawn");
    assert!(expected.count(0..200, 0..40, is_lit) > 50);
    // Compare above the huge text, which starts lower down.
    for y in 0..40 {
        for x in 0..200 {
            assert_eq!(image.at(x, y), expected.at(x, y), "pixel {x},{y}");
        }
    }
}

/// Other systems may not have fonts for every script installed.
#[cfg(target_os = "macos")]
#[test]
fn system_fonts_cover_other_scripts_and_emoji() {
    let mut system = TextSystem::default();
    for sample in ["Ünïcödé", "Привет", "سلام", "日本語", "한국어", "नमस्ते", "👩‍👩‍👧"]
    {
        let layout = system.layout(sample, BODY, None);
        assert!(layout.width() > 0.0, "{sample}");
        assert_eq!(layout.missing_glyphs(), 0, "{sample}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn emoji_keep_their_own_colours() {
    let image = draw_text(
        &mut Canvas::new(),
        "🍎",
        TextStyle {
            size: 40.0,
            weight: 400.0,
        },
    );
    let red = image.count(0..200, 0..60, |[r, g, b, _]| r > 150 && g < 100 && b < 100);
    assert!(red > 100, "{red} red pixels");
}

/// Saves a picture of everything the renderer can draw, for checking by eye:
/// `cargo test -p fq-gfx --test text -- --ignored save_gallery`
#[test]
#[ignore = "writes a picture for a person to look at"]
fn save_gallery() {
    let mut system = TextSystem::default();
    let mut scene = Scene::default();
    let mut y = 16.0;
    for (sample, size) in [
        ("Echea — Latin with ligatures: office, 0123456789", 22.0),
        (
            "Small label text at 11 points: Kick 808, Bass, Lead Synth",
            11.0,
        ),
        ("Ünïcödé, Ελληνικά, Привет, мир", 16.0),
        ("العربية: مرحبا بالعالم 123", 20.0),
        ("日本語の音楽制作 · 한국어 · 中文", 20.0),
        ("नमस्ते · ไทย · עברית", 20.0),
        ("Emoji: 🎹🥁🎧🎸 👩‍👩‍👧 🇬🇧 ❤️", 24.0),
    ] {
        let layout = system.layout(
            sample,
            TextStyle {
                size,
                weight: 400.0,
            },
            None,
        );
        scene.push(text(&layout, 16.0, y));
        y += layout.height() + 8.0;
    }
    let mut x = 16.0;
    for (radius, border) in [(0.0, 0.0), (6.0, 0.0), (6.0, 1.0), (20.0, 2.0)] {
        scene.push(Primitive::Quad {
            rect: Rect::new(x, y, 80.0, 40.0),
            radius,
            fill: fq_gfx::Color::hex(0x2D6CDF),
            border,
            border_color: WHITE,
        });
        x += 96.0;
    }
    for i in 0..8 {
        let end = [x + 80.0, y + i as f32 * 6.0];
        scene.push(Primitive::Line {
            from: [x, y],
            to: end,
            width: 0.5 + i as f32 * 0.25,
            color: GREEN,
        });
    }
    let image = Canvas::new().draw(&scene, 1200, 660, 2.0);

    // An uncompressed BMP needs no image library.
    let size = image.width * image.height * 4;
    let mut file = b"BM".to_vec();
    for value in [
        size + 54,
        0,
        54,
        40,
        image.width,
        image.height.wrapping_neg(),
    ] {
        file.extend(value.to_le_bytes());
    }
    file.extend([1, 0, 32, 0]);
    for value in [0, size, 2835, 2835, 0, 0] {
        file.extend(u32::to_le_bytes(value));
    }
    file.extend(image.pixels.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]));
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("gallery.bmp");
    std::fs::write(&path, file).unwrap();
    println!("saved {}", path.display());
}

/// The macOS interface font has designs for different sizes. Small text needs
/// wider spacing to stay readable.
#[cfg(target_os = "macos")]
#[test]
fn small_text_uses_wider_spacing() {
    let mut system = TextSystem::default();
    let mut width = |size| {
        let style = TextStyle {
            size,
            weight: 400.0,
        };
        system
            .layout("Kick 808, Bass, Lead Synth", style, None)
            .width()
            / size
    };
    let (small, large) = (width(11.0), width(28.0));
    assert!(small > large * 1.05, "small {small}, large {large}");
}

#[test]
fn numbers_with_the_same_number_of_digits_are_equally_wide() {
    let mut text = TextSystem::default();
    let style = TextStyle {
        size: 13.0,
        weight: 400.0,
    };
    let mut width = |number: &str| text.layout(number, style, None).width();
    let narrowest = width("111");
    for number in ["000", "247", "888"] {
        assert_eq!(width(number), narrowest, "{number}");
    }
}
