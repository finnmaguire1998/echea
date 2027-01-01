#[path = "../../tests/common/mod.rs"]
mod common;
#[path = "test_font.rs"]
mod test_font;

use parley::{FontData, fontique::Blob};

use crate::{
    Primitive, Rect, Scene, TextLayout,
    text::{Glyph, GlyphRun},
};
use common::{Canvas, WHITE};
use test_font::{PICTURE, RED_SQUARE, SPACE, SQUARE};

/// Glyphs from the test font at one size, each at its own place.
fn glyphs(size: f32, glyphs: &[(u16, f32)]) -> TextLayout {
    let run = GlyphRun {
        font: FontData::new(Blob::from(test_font::build()), 0),
        font_key: 1,
        size,
        coords: Vec::new(),
        embolden: false,
        skew: None,
        glyphs: glyphs
            .iter()
            .map(|&(id, x)| Glyph { id, x, y: size })
            .collect(),
    };
    let right = glyphs.iter().map(|&(_, x)| x + size);
    TextLayout::from_run(run, right.fold(0.0, f32::max), size)
}

fn add(scene: &mut Scene, layout: &TextLayout, x: f32, y: f32) {
    scene.push(Primitive::Text {
        layout: layout.clone(),
        origin: [x, y],
        color: WHITE,
    });
}

fn scene_of(layouts: &[TextLayout]) -> Scene {
    let mut scene = Scene::default();
    for layout in layouts {
        add(&mut scene, layout, 0.0, 0.0);
    }
    scene
}

#[test]
fn soft_edges_of_colour_outlines_are_not_darkened() {
    // The square ends halfway across a pixel.
    let scene = scene_of(&[glyphs(10.5, &[(RED_SQUARE, 0.0)])]);
    let image = Canvas::new().draw(&scene, 20, 20, 1.0);
    assert_eq!(image.at(5, 5)[1..3], [0, 0]);
    assert!(image.at(5, 5)[0] >= 250, "{:?}", image.at(5, 5));
    // Half of full linear light is 188 once converted for the screen.
    let edge = image.at(10, 5);
    assert!(edge[0].abs_diff(188) <= 2, "{edge:?}");
}

#[test]
fn both_textures_can_be_refilled_in_one_frame() {
    // Each of these fills most of its texture at the largest size allowed.
    let frame = |extra: f32| {
        scene_of(&[
            glyphs(3_000.0 + extra, &[(SQUARE, 20.0)]),
            glyphs(1_500.0 + extra, &[(RED_SQUARE, 0.0)]),
        ])
    };
    let mut canvas = Canvas::new();
    for extra in [0.0, 1.0] {
        let image = canvas.draw(&frame(extra), 40, 40, 1.0);
        assert_eq!(image.stats.instances, 2, "frame {extra}");
        assert!(image.at(5, 5)[0] >= 250, "frame {extra} has no emoji");
        // White shows here if the emoji on top of it is missing.
        assert!(image.at(30, 5)[1] < 60, "frame {extra} has no emoji");
    }
}

#[test]
fn glyphs_too_big_to_store_do_not_disturb_the_others() {
    // Images are memory, so an oversized one must not even be drawn.
    for (glyph, size) in [(SQUARE, 5_000.0), (RED_SQUARE, 3_000.0), (PICTURE, 3_000.0)] {
        let scene = scene_of(&[
            glyphs(10.0, &[(glyph, 0.0)]),
            glyphs(size, &[(glyph, 20.0)]),
        ]);
        let mut canvas = Canvas::new();
        canvas.draw(&scene, 40, 40, 1.0);
        let second = canvas.draw(&scene, 40, 40, 1.0);
        assert_eq!(second.stats.new_glyphs, 0, "glyph {glyph}");
        assert_eq!(second.stats.instances, 1, "glyph {glyph}");
        assert_eq!(canvas.renderer.atlas.images_drawn, 1, "glyph {glyph}");
    }
}

/// Guards against skipping a glyph that only just reaches the screen.
#[test]
fn glyphs_are_drawn_when_only_their_edge_is_visible() {
    let mut canvas = Canvas::new();
    for glyph in [SQUARE, RED_SQUARE, PICTURE] {
        let layout = glyphs(10.0, &[(glyph, 0.0)]);
        for (x, y, seen) in [
            (-9.0, 5.0, [0, 10]),
            (19.0, 5.0, [19, 10]),
            (5.0, -9.0, [10, 0]),
            (5.0, 19.0, [10, 19]),
        ] {
            let mut scene = Scene::default();
            add(&mut scene, &layout, x, y);
            let image = canvas.draw(&scene, 20, 20, 1.0);
            let red = image.at(seen[0], seen[1])[0];
            assert!(red >= 250, "glyph {glyph} at {x},{y} gave {red}");
        }
    }
}

#[test]
fn off_screen_glyphs_take_no_atlas_space_until_they_are_seen() {
    // Each is at a different part of a pixel, so none can share an image.
    let places = [0.0, 30.25, 60.5, 90.75].map(|x| (SQUARE, x));
    let layout = glyphs(10.0, &places);
    let mut canvas = Canvas::new();
    let first = canvas.draw(&scene_of(std::slice::from_ref(&layout)), 45, 20, 1.0);
    assert_eq!((first.stats.new_glyphs, first.stats.instances), (2, 2));

    let mut scrolled = Scene::default();
    add(&mut scrolled, &layout, -60.0, 0.0);
    let second = canvas.draw(&scrolled, 45, 20, 1.0);
    assert_eq!((second.stats.new_glyphs, second.stats.instances), (2, 2));
    assert_eq!(second.at(5, 5), [255; 4]);

    let mut clipped = Scene::default();
    clipped.push_clip(Rect::new(0.0, 0.0, 20.0, 20.0));
    // Another size, so that nothing is stored yet.
    add(&mut clipped, &glyphs(11.0, &places), 0.0, 0.0);
    let third = canvas.draw(&clipped, 45, 20, 1.0);
    assert_eq!((third.stats.new_glyphs, third.stats.instances), (1, 1));
}

#[test]
fn a_reset_forgets_glyphs_without_an_image() {
    let mut canvas = Canvas::new();
    let spaces: Vec<_> = (1..=100)
        .map(|size| glyphs(size as f32, &[(SPACE, 0.0)]))
        .collect();
    canvas.draw(&scene_of(&spaces), 40, 40, 1.0);
    assert_eq!(canvas.renderer.atlas.slots.len(), 100);
    // The first of these grows the atlas, and the second empties it.
    for size in [3_000.0, 3_001.0] {
        let square = glyphs(size, &[(SQUARE, 0.0)]);
        canvas.draw(&scene_of(&[square]), 40, 40, 1.0);
    }
    assert_eq!(canvas.renderer.atlas.slots.len(), 1);
}

/// Part of a pixel must not make a glyph count as one pixel too wide.
#[test]
fn an_emoji_that_only_just_fits_is_drawn_wherever_it_lands() {
    for x in [0.0, 0.75] {
        let scene = scene_of(&[glyphs(2_047.5, &[(RED_SQUARE, x)])]);
        let image = Canvas::new().draw(&scene, 40, 40, 1.0);
        assert_eq!(image.stats.instances, 1, "at {x}");
    }
}
