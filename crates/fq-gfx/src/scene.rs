//! The list of things to draw in one frame.
//!
//! Positions and sizes are in logical points. The renderer converts them to
//! pixels, so views never need to know the display's scale.

use crate::image::Image;
use crate::text::TextLayout;

/// An axis-aligned rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// The area covered by both rectangles. Its size is zero if they do not meet.
    pub fn intersect(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = (self.x + self.w).min(other.x + other.w);
        let bottom = (self.y + self.h).min(other.y + other.h);
        Self::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    /// Whether a point is inside. The right and bottom edges are outside.
    pub fn contains(self, [x, y]: [f32; 2]) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// Red, green, blue and opacity. Linear light, with colour already multiplied
/// by opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color(pub [f32; 4]);

/// From a part of a colour as screens count it, where equal steps look alike.
fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn to_screen(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

impl Color {
    pub const TRANSPARENT: Self = Self([0.0; 4]);

    /// Converts an ordinary `0xRRGGBB` colour, as used in design tools.
    pub fn hex(rgb: u32) -> Self {
        let channel = |shift: u32| to_linear(((rgb >> shift) & 0xff) as f32 / 255.0);
        Self([channel(16), channel(8), channel(0), 1.0])
    }

    /// Returns this colour at a fraction of its opacity.
    pub fn with_opacity(self, opacity: f32) -> Self {
        Self(self.0.map(|c| c * opacity))
    }

    /// The colour part of the way from this one to another: this at 0, and the other at 1.
    pub fn mix(self, other: Self, part: f32) -> Self {
        let [from, to] = [self.0, other.0];
        // Exact at both ends.
        Self(std::array::from_fn(|i| {
            from[i] * (1.0 - part) + to[i] * part
        }))
    }

    /// The same, but by how light it looks, as design tools do it. A faint colour then looks as
    /// faint on a light background as on a dark one.
    pub fn blend(self, other: Self, part: f32) -> Self {
        let screen = |Self([r, g, b, a])| Self([to_screen(r), to_screen(g), to_screen(b), a]);
        let Self([r, g, b, a]) = screen(self).mix(screen(other), part);
        Self([to_linear(r), to_linear(g), to_linear(b), a])
    }
}

#[derive(Clone, Debug)]
pub enum Primitive {
    /// A rectangle with optional rounded corners and an inner border.
    Quad {
        rect: Rect,
        radius: f32,
        fill: Color,
        border: f32,
        border_color: Color,
    },
    /// A straight line with rounded ends.
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
        color: Color,
    },
    /// A filled triangle. Rounding softens the corners and moves every edge
    /// outwards by the same distance.
    Triangle {
        corners: [[f32; 2]; 3],
        rounding: f32,
        color: Color,
    },
    /// Part of a circle, with rounded ends. Angles are in radians, clockwise from the
    /// right. A sweep below 0 runs the other way.
    Arc {
        center: [f32; 2],
        /// To the middle of the line.
        radius: f32,
        width: f32,
        start: f32,
        sweep: f32,
        color: Color,
    },
    /// A soft shadow of a rounded rectangle. It fades from solid to nothing across `blur`,
    /// half of it on each side of the edge.
    Shadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Color,
    },
    /// Part of a picture, stretched to fill `rect`.
    Image {
        rect: Rect,
        image: Image,
        /// The part of the picture to show, in its own dots.
        source: Rect,
        opacity: f32,
    },
    /// Text whose top left corner is at `origin`. Emoji keep their own colours.
    Text {
        layout: TextLayout,
        origin: [f32; 2],
        color: Color,
    },
}

impl Primitive {
    fn fade(&mut self, opacity: f32) {
        let fade = |color: &mut Color| *color = color.with_opacity(opacity);
        match self {
            Self::Quad {
                fill, border_color, ..
            } => {
                fade(fill);
                fade(border_color);
            }
            Self::Line { color, .. }
            | Self::Triangle { color, .. }
            | Self::Arc { color, .. }
            | Self::Shadow { color, .. }
            | Self::Text { color, .. } => fade(color),
            Self::Image { opacity: own, .. } => *own *= opacity,
        }
    }
}

/// Clip that hides nothing. Finite, so it stays exact in shader arithmetic.
const NO_CLIP: Rect = Rect::new(-1.0e6, -1.0e6, 2.0e6, 2.0e6);

/// Primitives in painting order. Later ones cover earlier ones.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub(crate) items: Vec<(Primitive, Rect)>,
    clips: Vec<Rect>,
    /// Each already multiplied by those before it.
    opacities: Vec<f32>,
}

impl Scene {
    pub fn clear(&mut self) {
        self.items.clear();
        self.clips.clear();
        self.opacities.clear();
    }

    /// Everything to be drawn, each with the area it is clipped to.
    pub fn items(&self) -> impl Iterator<Item = (&Primitive, Rect)> {
        self.items
            .iter()
            .map(|(primitive, clip)| (primitive, *clip))
    }

    /// Adds a primitive, unless the current clip hides everything.
    pub fn push(&mut self, mut primitive: Primitive) {
        let clip = self.clip();
        if !clip.is_empty() {
            if let Some(opacity) = self.opacities.last() {
                primitive.fade(*opacity);
            }
            self.items.push((primitive, clip));
        }
    }

    /// Adds a plain rectangle.
    pub fn fill(&mut self, rect: Rect, radius: f32, fill: Color) {
        self.push(Primitive::Quad {
            rect,
            radius,
            fill,
            border: 0.0,
            border_color: Color::TRANSPARENT,
        });
    }

    /// Hides later drawing outside `rect`, until the matching [`Scene::pop_clip`].
    pub fn push_clip(&mut self, rect: Rect) {
        self.clips.push(self.clip().intersect(rect));
    }

    pub fn pop_clip(&mut self) {
        debug_assert!(!self.clips.is_empty(), "pop_clip without push_clip");
        self.clips.pop();
    }

    /// Draws everything fainter, until the matching [`Scene::pop_opacity`].
    pub fn push_opacity(&mut self, opacity: f32) {
        let outer = self.opacities.last().copied().unwrap_or(1.0);
        self.opacities.push(outer * opacity);
    }

    pub fn pop_opacity(&mut self) {
        debug_assert!(
            !self.opacities.is_empty(),
            "pop_opacity without push_opacity"
        );
        self.opacities.pop();
    }

    fn clip(&self) -> Rect {
        self.clips.last().copied().unwrap_or(NO_CLIP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_come_in_painting_order_with_their_clips() {
        let [first, second] = [1.0, 2.0].map(|x| Rect::new(x, 0.0, 10.0, 10.0));
        let clip = Rect::new(0.0, 0.0, 5.0, 5.0);
        let mut scene = Scene::default();
        scene.fill(first, 0.0, Color::TRANSPARENT);
        scene.push_clip(clip);
        scene.fill(second, 0.0, Color::TRANSPARENT);
        scene.pop_clip();
        let items = scene.items().map(|(item, clip)| match item {
            Primitive::Quad { rect, .. } => (*rect, clip),
            other => panic!("{other:?} was never added"),
        });
        assert_eq!(
            items.collect::<Vec<_>>(),
            [(first, NO_CLIP), (second, clip)]
        );
    }

    #[test]
    fn mixing_goes_from_one_colour_to_the_other() {
        let red = Color([0.8, 0.1, 0.0, 1.0]);
        let blue = Color([0.0, 0.3, 0.6, 1.0]);
        // Half see-through, so its colour is already halved.
        let glass = Color([0.0, 0.5, 0.0, 0.5]);
        for [from, to] in [[red, blue], [blue, glass], [Color::TRANSPARENT, red]] {
            assert_eq!(from.mix(to, 0.0), from);
            assert_eq!(from.mix(to, 1.0), to);
            let half = from.mix(to, 0.5);
            for i in 0..4 {
                assert!((half.0[i] - (from.0[i] + to.0[i]) / 2.0).abs() < 1e-6);
            }
        }
        // Appearing is the same as becoming less see-through.
        let part = Color::TRANSPARENT.mix(red, 0.25);
        assert_eq!(part, red.with_opacity(0.25));
    }

    /// The opacity of everything drawn.
    fn opacities(scene: &Scene) -> Vec<[f32; 2]> {
        let items = scene.items().map(|(item, _)| match item {
            Primitive::Quad {
                fill, border_color, ..
            } => [fill.0[3], border_color.0[3]],
            Primitive::Line { color, .. }
            | Primitive::Triangle { color, .. }
            | Primitive::Arc { color, .. }
            | Primitive::Shadow { color, .. }
            | Primitive::Text { color, .. } => [color.0[3]; 2],
            Primitive::Image { opacity, .. } => [*opacity; 2],
        });
        items.collect()
    }

    #[test]
    fn opacities_inside_each_other_multiply() {
        let area = Rect::new(0.0, 0.0, 10.0, 10.0);
        let color = Color([1.0; 4]);
        let draw = |scene: &mut Scene| {
            scene.push(Primitive::Quad {
                rect: area,
                radius: 0.0,
                fill: color,
                border: 1.0,
                border_color: color,
            });
        };
        let mut scene = Scene::default();
        draw(&mut scene);
        scene.push_opacity(0.5);
        draw(&mut scene);
        scene.push_opacity(0.5);
        draw(&mut scene);
        scene.pop_opacity();
        draw(&mut scene);
        scene.pop_opacity();
        draw(&mut scene);
        let expected = [1.0, 0.5, 0.25, 0.5, 1.0].map(|opacity| [opacity; 2]);
        assert_eq!(opacities(&scene), expected);
        // One that was never popped does not reach the next frame.
        scene.push_opacity(0.5);
        scene.clear();
        draw(&mut scene);
        assert_eq!(opacities(&scene), [[1.0; 2]]);
    }

    #[test]
    fn every_kind_of_shape_becomes_fainter() {
        let color = Color([1.0; 4]);
        let area = Rect::new(0.0, 0.0, 10.0, 10.0);
        let style = crate::TextStyle {
            size: 12.0,
            weight: 400.0,
        };
        let layout = crate::TextSystem::default().layout("Play", style, None);
        let mut scene = Scene::default();
        scene.push_opacity(0.5);
        for item in [
            Primitive::Line {
                from: [0.0; 2],
                to: [1.0; 2],
                width: 1.0,
                color,
            },
            Primitive::Triangle {
                corners: [[0.0; 2]; 3],
                rounding: 1.0,
                color,
            },
            Primitive::Arc {
                center: [0.0; 2],
                radius: 1.0,
                width: 1.0,
                start: 0.0,
                sweep: 1.0,
                color,
            },
            Primitive::Shadow {
                rect: area,
                radius: 0.0,
                blur: 1.0,
                color,
            },
            Primitive::Text {
                layout,
                origin: [0.0; 2],
                color,
            },
        ] {
            scene.push(item);
        }
        assert_eq!(opacities(&scene), [[0.5; 2]; 5]);
    }
}
