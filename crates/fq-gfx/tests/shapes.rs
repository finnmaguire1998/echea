mod common;

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use common::{Canvas, GREEN, RED, WHITE};
use fq_gfx::{Color, Primitive, Rect, Scene};

const IS_BLACK: [u8; 4] = [0, 0, 0, 255];
const IS_RED: [u8; 4] = [255, 0, 0, 255];
const IS_GREEN: [u8; 4] = [0, 255, 0, 255];

#[test]
fn quad_fills_exactly_its_own_pixels() {
    let mut scene = Scene::default();
    scene.fill(Rect::new(10.0, 10.0, 20.0, 20.0), 0.0, RED);
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    assert_eq!(image.count(0..40, 0..40, |p| p == IS_RED), 400);
    assert_eq!(image.count(0..40, 0..40, |p| p == IS_BLACK), 1200);
    assert_eq!(image.at(10, 10), IS_RED);
    assert_eq!(image.at(29, 29), IS_RED);
}

#[test]
fn rounded_corner_leaves_the_background_visible() {
    let mut scene = Scene::default();
    scene.fill(Rect::new(0.0, 0.0, 40.0, 40.0), 12.0, RED);
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    for (x, y) in [(0, 0), (39, 0), (0, 39), (39, 39)] {
        assert_eq!(image.at(x, y), IS_BLACK, "corner {x},{y}");
    }
    assert_eq!(image.at(20, 0), IS_RED);
    assert_eq!(image.at(20, 20), IS_RED);
}

#[test]
fn border_is_drawn_inside_the_edge() {
    let mut scene = Scene::default();
    scene.push(Primitive::Quad {
        rect: Rect::new(10.0, 10.0, 20.0, 20.0),
        radius: 0.0,
        fill: RED,
        border: 2.0,
        border_color: GREEN,
    });
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    assert_eq!(image.at(9, 20), IS_BLACK);
    assert_eq!(image.at(10, 20), IS_GREEN);
    assert_eq!(image.at(11, 20), IS_GREEN);
    assert_eq!(image.at(12, 20), IS_RED);
}

#[test]
fn later_primitives_cover_earlier_ones_of_any_kind() {
    let line = Primitive::Line {
        from: [0.0, 20.0],
        to: [40.0, 20.0],
        width: 10.0,
        color: GREEN,
    };
    let square = Rect::new(10.0, 10.0, 20.0, 20.0);
    let mut canvas = Canvas::new();

    let mut line_on_top = Scene::default();
    line_on_top.fill(square, 0.0, RED);
    line_on_top.push(line.clone());
    assert_eq!(canvas.draw(&line_on_top, 40, 40, 1.0).at(20, 20), IS_GREEN);

    let mut square_on_top = Scene::default();
    square_on_top.push(line);
    square_on_top.fill(square, 0.0, RED);
    assert_eq!(canvas.draw(&square_on_top, 40, 40, 1.0).at(20, 20), IS_RED);
}

#[test]
fn line_follows_its_path_and_width() {
    let mut scene = Scene::default();
    scene.push(Primitive::Line {
        from: [5.0, 5.0],
        to: [35.0, 35.0],
        width: 4.0,
        color: WHITE,
    });
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    assert_eq!(image.at(20, 20), [255; 4]);
    assert_eq!(image.at(26, 14), IS_BLACK);
    assert_eq!(image.at(1, 1), IS_BLACK);
}

#[test]
fn clip_hides_everything_outside_it_and_can_be_nested() {
    let everywhere = Rect::new(0.0, 0.0, 40.0, 40.0);
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(0.0, 0.0, 20.0, 40.0));
    scene.push_clip(Rect::new(10.0, 10.0, 30.0, 10.0));
    scene.fill(everywhere, 0.0, RED);
    scene.pop_clip();
    scene.pop_clip();
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    // The two clips overlap in a 10 by 10 square.
    assert_eq!(image.count(10..20, 10..20, |p| p == IS_RED), 100);
    assert_eq!(image.count(0..40, 0..40, |p| p == IS_BLACK), 1500);
}

#[test]
fn popping_a_clip_restores_the_previous_one() {
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(0.0, 0.0, 5.0, 5.0));
    scene.pop_clip();
    scene.fill(Rect::new(0.0, 0.0, 40.0, 40.0), 0.0, RED);
    assert_eq!(Canvas::new().draw(&scene, 40, 40, 1.0).at(39, 39), IS_RED);
}

#[test]
fn translucent_colour_blends_with_what_is_below() {
    let mut scene = Scene::default();
    let square = Rect::new(0.0, 0.0, 10.0, 10.0);
    scene.fill(square, 0.0, GREEN);
    scene.fill(square, 0.0, RED.with_opacity(0.5));
    // Half of full linear light is 188 once converted for the screen.
    let [r, g, b, _] = Canvas::new().draw(&scene, 10, 10, 1.0).at(5, 5);
    assert!(
        r.abs_diff(188) <= 1 && g.abs_diff(188) <= 1 && b == 0,
        "{r} {g} {b}"
    );
}

#[test]
fn scale_enlarges_points_to_display_pixels() {
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(0.0, 0.0, 15.0, 40.0));
    scene.fill(Rect::new(10.0, 10.0, 10.0, 10.0), 0.0, RED);
    scene.pop_clip();
    let image = Canvas::new().draw(&scene, 80, 80, 2.0);
    assert_eq!(image.count(20..30, 20..40, |p| p == IS_RED), 200);
    assert_eq!(image.count(0..80, 0..80, |p| p == IS_RED), 200);
}

#[test]
fn hex_colour_reaches_the_screen_unchanged() {
    let mut scene = Scene::default();
    scene.fill(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, Color::hex(0x3A7BD5));
    let image = Canvas::new().draw(&scene, 10, 10, 1.0);
    assert_eq!(image.at(5, 5), [0x3A, 0x7B, 0xD5, 255]);
}

#[test]
fn ten_thousand_mixed_primitives_need_at_most_four_draw_calls() {
    let mut scene = Scene::default();
    for i in 0..5_000 {
        let (x, y) = ((i % 100) as f32, (i / 100) as f32);
        scene.fill(Rect::new(x, y, 1.0, 1.0), 0.0, RED);
        scene.push(Primitive::Line {
            from: [x, y],
            to: [x + 1.0, y],
            width: 1.0,
            color: GREEN,
        });
    }
    let image = Canvas::new().draw(&scene, 100, 100, 1.0);
    assert_eq!(image.stats.instances, 10_000);
    assert!(
        (1..=4).contains(&image.stats.draw_calls),
        "{} draw calls",
        image.stats.draw_calls
    );
}

#[test]
fn one_renderer_draws_scenes_of_changing_size() {
    let mut canvas = Canvas::new();
    for count in [1, 3_000, 0, 50_000, 2] {
        let mut scene = Scene::default();
        for _ in 0..count {
            scene.fill(Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, RED);
        }
        let expected = if count == 0 { IS_BLACK } else { IS_RED };
        assert_eq!(
            canvas.draw(&scene, 10, 10, 1.0).at(5, 5),
            expected,
            "{count} quads"
        );
    }
}

#[test]
fn off_screen_primitives_are_not_sent_to_the_gpu() {
    let mut scene = Scene::default();
    scene.fill(Rect::new(500.0, 0.0, 10.0, 10.0), 0.0, RED);
    scene.fill(Rect::new(0.0, -500.0, 10.0, 10.0), 0.0, RED);
    scene.fill(Rect::new(5.0, 5.0, 10.0, 10.0), 0.0, RED);
    assert_eq!(Canvas::new().draw(&scene, 40, 40, 1.0).stats.instances, 1);
}

#[test]
fn gpu_time_is_reported_after_a_few_frames() {
    let mut canvas = Canvas::new();
    if !canvas.can_measure_gpu_time() {
        // Every Mac we support can, so there it would be a fault. The virtual Macs
        // that run the checks on GitHub cannot.
        if cfg!(target_os = "macos") && std::env::var_os("GITHUB_ACTIONS").is_none() {
            panic!("this Mac's graphics driver cannot measure time");
        }
        eprintln!("skipped: this graphics driver cannot measure time");
        return;
    }
    let mut scene = Scene::default();
    scene.fill(Rect::new(0.0, 0.0, 500.0, 500.0), 0.0, RED);
    let readings: Vec<_> = (0..40)
        .map(|_| canvas.draw(&scene, 500, 500, 1.0).stats.gpu_ms)
        .collect();
    let times: Vec<_> = readings.iter().copied().flatten().collect();
    assert!(!times.is_empty(), "no measurement arrived");
    // Repeating a reading would count one frame several times. Two real ones
    // can be equal, but each takes several frames, so never arrive in a row.
    let repeated = readings
        .windows(2)
        .any(|pair| pair[0].and(pair[1]).is_some());
    assert!(!repeated, "a reading was repeated: {readings:?}");
    // Apple chips once gave an end time from an earlier frame, reported as 0.
    for time in &times {
        assert!(
            *time > 0.0 && *time < 1000.0,
            "impossible time in {times:?}"
        );
    }
}

/// Linear light in one column, where 1.0 is one fully lit pixel.
fn light(image: &common::Image, x: u32) -> f32 {
    let linear = |value: u8| {
        let v = f32::from(value) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    (0..image.height).map(|y| linear(image.at(x, y)[0])).sum()
}

/// Otherwise thin shapes look too heavy, and shimmer while scrolling.
#[test]
fn thin_shapes_are_as_bright_as_their_size_wherever_they_land() {
    let mut canvas = Canvas::new();
    for size in [0.1, 0.5, 1.0, 1.5] {
        for offset in [0.0, 0.25, 0.5, 0.8] {
            let y = 10.0 + offset;
            let mut scene = Scene::default();
            scene.fill(Rect::new(0.0, y, 10.0, size), 0.0, WHITE);
            scene.fill(Rect::new(10.0, y, 10.0, size), 3.0, WHITE);
            scene.push(Primitive::Line {
                from: [20.0, y],
                to: [30.0, y],
                width: size,
                color: WHITE,
            });
            let image = canvas.draw(&scene, 30, 20, 1.0);
            for (name, x) in [("quad", 5), ("rounded quad", 15), ("line", 25)] {
                let light = light(&image, x);
                assert!(
                    (light - size).abs() < 0.02,
                    "{name} of size {size} at {y} gave {light}"
                );
            }
        }
    }
}

#[test]
fn a_triangle_covers_its_inside_and_softens_its_corners() {
    let mut scene = Scene::default();
    scene.push(Primitive::Triangle {
        corners: [[10.0, 10.0], [30.0, 20.0], [10.0, 30.0]],
        rounding: 2.0,
        color: RED,
    });
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    for (x, y) in [(10, 11), (10, 28), (15, 20), (28, 20)] {
        assert_eq!(image.at(x, y), IS_RED, "inside at {x},{y}");
    }
    // The rounding reaches outside the corners, but not into a square.
    assert_eq!(image.at(8, 20), IS_RED);
    for (x, y) in [(6, 20), (7, 7), (25, 12), (25, 27), (34, 20)] {
        assert_eq!(image.at(x, y), IS_BLACK, "outside at {x},{y}");
    }
}

#[test]
fn a_triangle_looks_the_same_whichever_way_its_corners_run() {
    let mut canvas = Canvas::new();
    let mut draw = |corners| {
        let mut scene = Scene::default();
        scene.push(Primitive::Triangle {
            corners,
            rounding: 0.0,
            color: RED,
        });
        canvas.draw(&scene, 40, 40, 1.0).pixels
    };
    let [a, b, c] = [[10.0, 10.0], [30.0, 20.0], [10.0, 30.0]];
    assert_eq!(draw([a, b, c]), draw([c, b, a]));
}

/// Linear light in a whole picture, where 1.0 is one fully lit pixel.
fn all_light(image: &common::Image) -> f32 {
    (0..image.width).map(|x| light(image, x)).sum()
}

fn arc(radius: f32, width: f32, start: f32, sweep: f32) -> Primitive {
    Primitive::Arc {
        center: [20.0, 20.0],
        radius,
        width,
        start,
        sweep,
        color: WHITE,
    }
}

#[test]
fn an_arc_covers_only_its_part_of_a_circle() {
    let mut canvas = Canvas::new();
    // On the ring at the right, bottom, left and top, and halfway between them.
    let places = [
        (34, 20),
        (30, 30),
        (20, 34),
        (9, 30),
        (5, 20),
        (9, 9),
        (20, 5),
        (30, 9),
    ];
    for (name, start, sweep, seen) in [
        ("a circle", 1.0, TAU, [true; 8]),
        (
            "a quarter",
            0.0,
            FRAC_PI_2,
            [true, true, true, false, false, false, false, false],
        ),
        (
            "past half",
            0.75 * PI,
            1.5 * PI,
            [true, true, false, true, true, true, true, true],
        ),
        (
            "backwards",
            0.0,
            -FRAC_PI_2,
            [true, false, false, false, false, false, true, true],
        ),
    ] {
        let mut scene = Scene::default();
        scene.push(arc(14.5, 4.0, start, sweep));
        let image = canvas.draw(&scene, 40, 40, 1.0);
        for ((x, y), seen) in places.into_iter().zip(seen) {
            let expected = if seen { [255; 4] } else { IS_BLACK };
            assert_eq!(image.at(x, y), expected, "{name} at {x},{y}");
        }
        for (x, y) in [(20, 20), (20, 12), (1, 1), (38, 38)] {
            assert_eq!(image.at(x, y), IS_BLACK, "{name} at {x},{y}");
        }
    }
}

#[test]
fn an_arc_stops_at_its_rounded_ends() {
    // From the right to the bottom. Its ends reach 2 points further.
    let mut scene = Scene::default();
    scene.push(arc(14.0, 4.0, 0.0, FRAC_PI_2));
    let image = Canvas::new().draw(&scene, 40, 40, 1.0);
    assert_eq!(image.at(33, 18), image.at(34, 18), "an end is symmetrical");
    assert!(image.at(33, 18)[0] > 100);
    assert_eq!(image.count(0..40, 0..17, |p| p != IS_BLACK), 0);
    assert_eq!(image.count(0..17, 0..40, |p| p != IS_BLACK), 0);
    // The corners of a square end would be here.
    for (x, y) in [(31, 17), (36, 17), (17, 31), (17, 36)] {
        assert_eq!(image.at(x, y), IS_BLACK, "{x},{y}");
    }
}

#[test]
fn an_arc_covers_as_much_as_it_should() {
    let mut canvas = Canvas::new();
    for scale in [1.0, 2.0] {
        for width in [1.25, 1.5, 4.0] {
            for (sweep, ends) in [(TAU, 0.0), (FRAC_PI_2, 1.0), (1.5 * PI, 1.0)] {
                let mut scene = Scene::default();
                scene.push(arc(14.0, width, 0.3, sweep));
                let size = (40.0 * scale) as u32;
                let covered = all_light(&canvas.draw(&scene, size, size, scale));
                // Two round ends make one whole circle.
                let expected = sweep * 14.0 * width + ends * PI * (width / 2.0).powi(2);
                let expected = expected * scale * scale;
                assert!(
                    (covered / expected - 1.0).abs() < 0.02,
                    "{covered}, not {expected}: {width} wide, {sweep} long, at {scale}x"
                );
            }
        }
    }
}

const SHADOWED: Rect = Rect::new(30.0, 30.0, 60.0, 60.0);
const BLUR: f32 = 20.0;

fn shadow() -> Primitive {
    Primitive::Shadow {
        rect: SHADOWED,
        radius: 4.0,
        blur: BLUR,
        color: WHITE,
    }
}

#[test]
fn a_shadow_fades_across_its_edge() {
    let mut canvas = Canvas::new();
    for scale in [1, 2] {
        let mut scene = Scene::default();
        scene.push(shadow());
        let size = 120 * scale;
        let image = canvas.draw(&scene, size, size, scale as f32);
        let row = 60 * scale;
        assert_eq!(image.at(60 * scale, row), [255; 4]);
        let light = |value: u8| (f32::from(value) / 255.0).powf(2.2);
        let edge = light(image.at(90 * scale, row)[0]);
        assert!((edge - 0.5).abs() < 0.06, "{edge} at the edge");
        // Half of the blur is outside.
        let end = 100 * scale;
        assert!(image.at(end - 4 * scale, row)[0] > 0);
        assert_eq!(image.count(end..size, 0..size, |p| p != IS_BLACK), 0);
        assert_eq!(image.count(0..size, end..size, |p| p != IS_BLACK), 0);
        assert_eq!(image.count(0..20 * scale, 0..size, |p| p != IS_BLACK), 0);
        // Out from the middle, straight and through a corner.
        for down in [0, 1] {
            let line = (60 * scale..size).map(|x| image.at(x, row + (x - row) * down)[0]);
            assert!(line.is_sorted_by(|near, far| near >= far), "at {scale}x");
        }
    }
}

#[test]
fn a_shadow_is_cut_by_a_clip() {
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(0.0, 0.0, 60.0, 120.0));
    scene.push(shadow());
    scene.pop_clip();
    let image = Canvas::new().draw(&scene, 120, 120, 1.0);
    assert_eq!(image.at(59, 60), [255; 4]);
    assert_eq!(image.count(60..120, 0..120, |p| p != IS_BLACK), 0);
}

#[test]
fn a_shadow_shows_when_only_its_blur_is_in_view() {
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(92.0, 0.0, 28.0, 120.0));
    scene.push(shadow());
    scene.pop_clip();
    let image = Canvas::new().draw(&scene, 120, 120, 1.0);
    assert_eq!(image.stats.instances, 1);
    assert!(image.at(93, 60)[0] > 0);
    // Past the blur, there is nothing to draw.
    let mut scene = Scene::default();
    scene.push_clip(Rect::new(101.0, 0.0, 19.0, 120.0));
    scene.push(shadow());
    scene.pop_clip();
    let image = Canvas::new().draw(&scene, 120, 120, 1.0);
    assert_eq!(image.stats.instances, 0);
}

#[test]
fn a_new_size_is_used_at_once_and_then_kept() {
    let mut scene = Scene::default();
    scene.fill(Rect::new(10.0, 10.0, 30.0, 20.0), 0.0, RED);
    let mut canvas = Canvas::new();
    for [width, height] in [[100, 50], [60, 90], [60, 90], [100, 50]] {
        let image = canvas.draw(&scene, width, height, 1.0);
        let red = |x, y| image.at(x, y)[0] > 200;
        let shown = [
            red(11, 11),
            red(38, 28),
            red(8, 11),
            red(42, 28),
            red(11, 32),
        ];
        assert_eq!(
            shown,
            [true, true, false, false, false],
            "at {width} by {height}"
        );
    }
}

#[test]
fn part_of_a_picture_fills_its_rectangle() {
    // Red on the left, green on the right.
    let row = [[255, 0, 0, 255].repeat(2), [0, 255, 0, 255].repeat(2)].concat();
    let picture = fq_gfx::Image::new(4, 4, &row.repeat(4)).unwrap();
    let mut canvas = Canvas::new();
    for (source, left, right) in [
        (Rect::new(0.0, 0.0, 4.0, 4.0), IS_RED, IS_GREEN),
        (Rect::new(2.0, 0.0, 2.0, 4.0), IS_GREEN, IS_GREEN),
    ] {
        let mut scene = Scene::default();
        scene.push(Primitive::Image {
            rect: Rect::new(10.0, 10.0, 20.0, 20.0),
            image: picture.clone(),
            source,
            opacity: 1.0,
        });
        let drawn = canvas.draw(&scene, 40, 40, 1.0);
        assert_eq!(drawn.at(10, 10), left);
        assert_eq!(drawn.at(29, 29), right);
        assert_eq!(drawn.count(0..40, 0..40, |p| p == IS_BLACK), 1200);
    }
}
