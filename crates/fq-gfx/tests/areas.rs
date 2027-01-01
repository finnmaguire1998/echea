//! One scene can be shown in several windows, each with its own part of it.

mod common;

use common::{Canvas, GREEN, RED, WHITE};
use fq_gfx::{Color, Primitive, Rect, Scene, TextStyle, TextSystem};

/// How far along the second window's part of the scene is, in points.
const ALONG: f32 = 16_384.0;

/// One of everything, from this corner.
fn add_one_of_each(scene: &mut Scene, text: &mut TextSystem, [x, y]: [f32; 2], color: Color) {
    scene.push_clip(Rect::new(x, y, 90.0, 56.0));
    scene.push(Primitive::Shadow {
        rect: Rect::new(x + 6.0, y + 6.0, 30.0, 16.0),
        radius: 4.0,
        blur: 6.0,
        color: WHITE,
    });
    scene.push(Primitive::Quad {
        rect: Rect::new(x + 4.0, y + 4.0, 30.0, 16.0),
        radius: 4.0,
        fill: color,
        border: 1.0,
        border_color: WHITE,
    });
    scene.push(Primitive::Line {
        from: [x + 40.0, y + 4.0],
        to: [x + 70.0, y + 20.0],
        width: 2.0,
        color,
    });
    scene.push(Primitive::Triangle {
        corners: [
            [x + 4.0, y + 50.0],
            [x + 20.0, y + 50.0],
            [x + 12.0, y + 34.0],
        ],
        rounding: 1.0,
        color,
    });
    scene.push(Primitive::Arc {
        center: [x + 80.0, y + 44.0],
        radius: 14.0,
        width: 3.0,
        start: 0.5,
        sweep: 4.0,
        color,
    });
    let style = TextStyle {
        size: 12.0,
        weight: 400.0,
    };
    scene.push(Primitive::Text {
        layout: text.layout("Mixer", style, None),
        origin: [x + 28.0, y + 30.0],
        color: WHITE,
    });
    scene.pop_clip();
}

#[test]
fn two_areas_of_one_scene_make_two_pictures_at_their_own_scales() {
    let mut text = TextSystem::default();
    let mut scene = Scene::default();
    add_one_of_each(&mut scene, &mut text, [0.0; 2], RED);
    add_one_of_each(&mut scene, &mut text, [ALONG, 0.0], GREEN);
    let mut canvas = Canvas::new();
    let first = canvas.draw(&scene, 100, 60, 1.0);
    let second = canvas.draw_from(&scene, [ALONG, 0.0], 200, 120, 2.0);
    let again = canvas.draw(&scene, 100, 60, 1.0);
    assert!(
        first.pixels == again.pixels,
        "the second window changes nothing in the first"
    );

    // Each is what a renderer of its own would draw, with nothing of the other.
    for (picture, color, scale) in [(first, RED, 1.0), (second, GREEN, 2.0)] {
        let mut alone = Scene::default();
        add_one_of_each(&mut alone, &mut text, [0.0; 2], color);
        let (width, height) = (picture.width, picture.height);
        let expected = Canvas::new().draw(&alone, width, height, scale);
        assert_eq!(picture.stats.instances, expected.stats.instances);
        let furthest = picture.pixels.iter().zip(&expected.pixels);
        let furthest = furthest.flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)));
        // So far along, a place is only known to a 500th of a point.
        let furthest = furthest.max().unwrap();
        assert!(furthest <= 3, "{furthest} of 255 at {scale}");
    }
}

#[test]
fn nothing_between_the_areas_is_drawn() {
    let mut scene = Scene::default();
    scene.fill(Rect::new(200.0, 0.0, ALONG - 400.0, 60.0), 0.0, RED);
    let mut canvas = Canvas::new();
    for corner in [[0.0; 2], [ALONG, 0.0]] {
        let picture = canvas.draw_from(&scene, corner, 100, 60, 1.0);
        assert_eq!(picture.stats.instances, 0);
    }
}
