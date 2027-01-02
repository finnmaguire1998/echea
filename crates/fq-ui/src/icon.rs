//! Small pictures for familiar actions, drawn from lines, arcs and filled shapes.

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};

use fq_gfx::{Color, Primitive, Rect, Scene};

/// Every icon stays inside a square this many points across.
pub const SIZE: f32 = 16.0;
/// The thickness of an icon's lines.
const STROKE: f32 = 1.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Stop,
    Record,
    /// An eraser over the line that it has cleared.
    Rub,
    /// An arrow pointing down into an open box.
    Keep,
    /// A metronome.
    Click,
    /// A pencil, with its point at the bottom left.
    Draw,
    /// A horseshoe magnet with its ends up.
    Snap,
    /// Two arrows that chase each other around.
    Loop,
    /// An arrow pointing up out of an open box.
    Export,
    /// A cross.
    Cancel,
    /// Two arrows pointing apart, up and down.
    Expand,
    /// The same two arrows pointing together.
    Shrink,
    /// An arrow curving back to the left.
    Undo,
    /// Its mirror image.
    Redo,
    /// A magnifier.
    Find,
    /// Three dots, for a menu.
    More,
    /// A window with a line down its left side.
    Panel,
    /// Piano keys, for instruments.
    Piano,
    /// A folder, for files.
    Folder,
    /// An arrowhead pointing left, which puts a panel away.
    Back,
    /// A sharp sign, for the key.
    Sharp,
    /// A loudspeaker with a sound wave coming out of it.
    Speaker,
    /// A window with an arrow out of its top right corner, for one of its own.
    OwnWindow,
    /// A small arrowhead pointing right, for something folded.
    Folded,
    /// A small arrowhead pointing down, for something open.
    Unfolded,
    /// A padlock, shut, for what cannot be changed.
    Lock,
}

impl Icon {
    pub const ALL: [Self; 28] = [
        Self::Play,
        Self::Pause,
        Self::Stop,
        Self::Record,
        Self::Rub,
        Self::Keep,
        Self::Click,
        Self::Draw,
        Self::Snap,
        Self::Loop,
        Self::Export,
        Self::Cancel,
        Self::Expand,
        Self::Shrink,
        Self::Undo,
        Self::Redo,
        Self::Find,
        Self::More,
        Self::Panel,
        Self::Piano,
        Self::Folder,
        Self::Back,
        Self::Sharp,
        Self::Speaker,
        Self::OwnWindow,
        Self::Folded,
        Self::Unfolded,
        Self::Lock,
    ];

    /// Draws the icon around a point.
    pub fn paint(self, scene: &mut Scene, middle: [f32; 2], color: Color) {
        let mut pen = Pen {
            scene,
            middle,
            color,
        };
        match self {
            Self::Sharp => {
                for x in [-2.0, 2.0] {
                    pen.join(&[[x, -6.0], [x, 6.0]]);
                }
                for y in [-2.25, 2.25] {
                    pen.join(&[[-5.0, y + 0.75], [5.0, y - 0.75]]);
                }
            }
            Self::Play => pen.triangle([[-2.75, -4.25], [4.75, 0.0], [-2.75, 4.25]], 0.75),
            Self::Pause => {
                for x in [-2.25, 2.25] {
                    pen.bar(x, 2.5, 8.5);
                }
            }
            Self::Stop => pen.square(4.25, 1.25),
            Self::Record => pen.dot([0.0, 0.0], 4.75),
            Self::Click => {
                const TOP: f32 = -6.25;
                const BOTTOM: f32 = 6.25;
                pen.join(&[
                    [-1.75, TOP],
                    [1.75, TOP],
                    [4.75, BOTTOM],
                    [-4.75, BOTTOM],
                    [-1.75, TOP],
                ]);
                // The arm swings from the line across the body.
                pen.join(&[[-3.95, 2.9], [3.95, 2.9]]);
                pen.join(&[[0.0, 2.9], [5.0, -4.5]]);
            }
            Self::Draw => {
                const POINT: [f32; 2] = [-5.75, 5.75];
                // The sides run up from the ends of the cut to the blunt end.
                pen.join(&[
                    POINT,
                    [-4.75, 1.75],
                    [2.75, -5.75],
                    [5.75, -2.75],
                    [-1.75, 4.75],
                    POINT,
                ]);
                // Where the blunt end is painted another colour.
                pen.join(&[[0.75, -3.75], [3.75, -0.75]]);
            }
            Self::Snap => {
                const OUTER: f32 = 5.75;
                const INNER: f32 = 2.5;
                const TOP: f32 = -6.25;
                /// The middle of the bend.
                const BEND: f32 = 0.5;
                for radius in [OUTER, INNER] {
                    pen.arc([0.0, BEND], radius, 0.0, PI);
                }
                for side in [-1.0, 1.0] {
                    let [outer, inner] = [side * OUTER, side * INNER];
                    pen.join(&[[outer, BEND], [outer, TOP], [inner, TOP], [inner, BEND]]);
                    // Where the two ends are painted another colour.
                    pen.join(&[[outer, -2.75], [inner, -2.75]]);
                }
            }
            Self::Loop => {
                const SIDE: f32 = 6.25;
                const TOP: f32 = 3.25;
                const BEND: f32 = 2.5;
                const HEAD: f32 = 2.25;
                // Each arrow is the other one turned around.
                for turn in [1.0, -1.0] {
                    let at = |x: f32, y: f32| [turn * x, turn * y];
                    let start = if turn > 0.0 { PI } else { 0.0 };
                    pen.join(&[at(-SIDE, 0.75), at(-SIDE, BEND - TOP)]);
                    pen.arc(at(BEND - SIDE, BEND - TOP), BEND, start, FRAC_PI_2);
                    pen.join(&[at(BEND - SIDE, -TOP), at(SIDE, -TOP)]);
                    pen.join(&[
                        at(SIDE - HEAD, -TOP - HEAD),
                        at(SIDE, -TOP),
                        at(SIDE - HEAD, HEAD - TOP),
                    ]);
                }
            }
            Self::Export => {
                pen.join(&[
                    [-3.0, -0.5],
                    [-5.5, -0.5],
                    [-5.5, 6.25],
                    [5.5, 6.25],
                    [5.5, -0.5],
                    [3.0, -0.5],
                ]);
                pen.join(&[[0.0, 2.75], [0.0, -6.25]]);
                pen.join(&[[-2.75, -3.5], [0.0, -6.25], [2.75, -3.5]]);
            }
            Self::Rub => {
                // An eraser on its corner, with its rubber end below the band.
                pen.join(&[
                    [-1.5, 5.0],
                    [-6.0, 0.5],
                    [0.5, -6.0],
                    [6.0, -0.5],
                    [0.5, 5.0],
                    [-1.5, 5.0],
                ]);
                pen.join(&[[-3.0, -2.5], [2.5, 3.0]]);
                pen.join(&[[-1.5, 6.25], [6.25, 6.25]]);
            }
            Self::Keep => {
                pen.join(&[
                    [-3.0, -0.5],
                    [-5.5, -0.5],
                    [-5.5, 6.25],
                    [5.5, 6.25],
                    [5.5, -0.5],
                    [3.0, -0.5],
                ]);
                pen.join(&[[0.0, -6.25], [0.0, 2.75]]);
                pen.join(&[[-2.75, 0.0], [0.0, 2.75], [2.75, 0.0]]);
            }
            Self::Cancel => {
                pen.join(&[[-4.0, -4.0], [4.0, 4.0]]);
                pen.join(&[[-4.0, 4.0], [4.0, -4.0]]);
            }
            Self::Expand | Self::Shrink => {
                const NEAR: f32 = 1.75;
                const FAR: f32 = 6.5;
                const HEAD: f32 = 2.5;
                let (tail, tip) = if self == Self::Expand {
                    (NEAR, FAR)
                } else {
                    (FAR, NEAR)
                };
                let barb = tip + HEAD.copysign(tail - tip);
                for side in [-1.0, 1.0] {
                    let [tail, tip, barb] = [tail, tip, barb].map(|away| side * away);
                    pen.join(&[[0.0, tail], [0.0, tip]]);
                    pen.join(&[[-HEAD, barb], [0.0, tip], [HEAD, barb]]);
                }
            }
            Self::Undo | Self::Redo => {
                const HEAD: f32 = 2.75;
                const TIP: [f32; 2] = [-6.0, -2.25];
                /// The bend is half a circle around this point.
                const BEND: [f32; 2] = [2.5, 1.25];
                const RADIUS: f32 = 3.5;
                let side = if self == Self::Undo { 1.0 } else { -1.0 };
                let at = |x: f32, y: f32| [side * x, y];
                pen.join(&[at(TIP[0], TIP[1]), at(BEND[0], TIP[1])]);
                // From the top to the bottom, or from the bottom to the top.
                pen.arc(at(BEND[0], BEND[1]), RADIUS, -side * FRAC_PI_2, PI);
                let bottom = BEND[1] + RADIUS;
                pen.join(&[at(BEND[0], bottom), at(-2.0, bottom)]);
                let barb = |down| at(TIP[0] + HEAD, TIP[1] + down);
                pen.join(&[barb(-HEAD), at(TIP[0], TIP[1]), barb(HEAD)]);
            }
            Self::Find => {
                const LENS: f32 = -1.25;
                const RADIUS: f32 = 4.5;
                pen.arc([LENS, LENS], RADIUS, 0.0, 2.0 * PI);
                let edge = LENS + RADIUS * FRAC_1_SQRT_2;
                pen.join(&[[edge, edge], [5.75, 5.75]]);
            }
            Self::Panel => {
                const SIDE: f32 = 6.25;
                const TOP: f32 = -5.25;
                const BOTTOM: f32 = 5.25;
                pen.join(&[
                    [-SIDE, TOP],
                    [SIDE, TOP],
                    [SIDE, BOTTOM],
                    [-SIDE, BOTTOM],
                    [-SIDE, TOP],
                ]);
                pen.join(&[[-1.75, TOP], [-1.75, BOTTOM]]);
            }
            Self::Piano => {
                const SIDE: f32 = 6.75;
                const TOP: f32 = -5.75;
                const BOTTOM: f32 = 5.75;
                pen.join(&[
                    [-SIDE, TOP],
                    [SIDE, TOP],
                    [SIDE, BOTTOM],
                    [-SIDE, BOTTOM],
                    [-SIDE, TOP],
                ]);
                // Two white keys meet under each black key.
                for x in [-2.25, 2.25] {
                    pen.join(&[[x, 1.0], [x, BOTTOM]]);
                    pen.join(&[
                        [x - 1.0, TOP],
                        [x - 1.0, 1.0],
                        [x + 1.0, 1.0],
                        [x + 1.0, TOP],
                    ]);
                }
            }
            Self::Folder => pen.join(&[
                [-6.75, -3.5],
                [-5.5, -5.25],
                [-2.0, -5.25],
                [-0.25, -3.25],
                [5.5, -3.25],
                [6.75, -2.0],
                [6.75, 4.0],
                [5.5, 5.25],
                [-5.5, 5.25],
                [-6.75, 4.0],
                [-6.75, -3.5],
            ]),
            Self::Lock => {
                const HALF: f32 = 2.75;
                pen.arc([0.0, -2.5], HALF, PI, PI);
                for x in [-HALF, HALF] {
                    pen.join(&[[x, -2.5], [x, 0.0]]);
                }
                let [x, y] = pen.at([-4.5, -0.5]);
                pen.scene.fill(Rect::new(x, y, 9.0, 6.5), 1.25, pen.color);
            }
            Self::Back => pen.join(&[[2.5, -5.0], [-2.5, 0.0], [2.5, 5.0]]),
            Self::Folded => pen.join(&[[-2.5, -4.5], [2.5, 0.0], [-2.5, 4.5]]),
            Self::Unfolded => pen.join(&[[-4.5, -2.5], [0.0, 2.5], [4.5, -2.5]]),
            Self::Speaker => {
                const BOX: f32 = 2.0;
                const BELL: f32 = 5.0;
                pen.join(&[
                    [-5.0, -BOX],
                    [-2.25, -BOX],
                    [1.0, -BELL],
                    [1.0, BELL],
                    [-2.25, BOX],
                    [-5.0, BOX],
                    [-5.0, -BOX],
                ]);
                pen.arc([0.75, 0.0], 4.25, -FRAC_PI_4, FRAC_PI_2);
            }
            Self::OwnWindow => {
                const TIP: [f32; 2] = [5.75, -5.75];
                pen.join(&[
                    [-0.25, -4.5],
                    [-5.75, -4.5],
                    [-5.75, 5.75],
                    [4.5, 5.75],
                    [4.5, 0.25],
                ]);
                pen.join(&[[-0.75, 0.75], TIP]);
                pen.join(&[[1.5, -5.75], TIP, [5.75, -1.5]]);
            }
            Self::More => {
                for x in [-5.0, 0.0, 5.0] {
                    pen.dot([x, 0.0], 1.25);
                }
            }
        }
    }
}

/// Draws in one colour, with points measured from the middle of the icon.
struct Pen<'a> {
    scene: &'a mut Scene,
    middle: [f32; 2],
    color: Color,
}

impl Pen<'_> {
    fn at(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [self.middle[0] + x, self.middle[1] + y]
    }

    /// Lines from each point to the next.
    fn join(&mut self, points: &[[f32; 2]]) {
        for ends in points.windows(2) {
            self.scene.push(Primitive::Line {
                from: self.at(ends[0]),
                to: self.at(ends[1]),
                width: STROKE,
                color: self.color,
            });
        }
    }

    fn arc(&mut self, center: [f32; 2], radius: f32, start: f32, sweep: f32) {
        self.scene.push(Primitive::Arc {
            center: self.at(center),
            radius,
            width: STROKE,
            start,
            sweep,
            color: self.color,
        });
    }

    /// A filled triangle. The rounding reaches outside its corners.
    fn triangle(&mut self, corners: [[f32; 2]; 3], rounding: f32) {
        self.scene.push(Primitive::Triangle {
            corners: corners.map(|corner| self.at(corner)),
            rounding,
            color: self.color,
        });
    }

    /// A filled square around the middle, which reaches this far to each side.
    fn square(&mut self, reach: f32, radius: f32) {
        let [x, y] = self.at([-reach, -reach]);
        let area = Rect::new(x, y, 2.0 * reach, 2.0 * reach);
        self.scene.fill(area, radius, self.color);
    }

    /// An upright bar in the middle of the height.
    fn bar(&mut self, x: f32, w: f32, h: f32) {
        let [x, y] = self.at([x - w / 2.0, -h / 2.0]);
        self.scene.fill(Rect::new(x, y, w, h), 0.75, self.color);
    }

    fn dot(&mut self, middle: [f32; 2], radius: f32) {
        let [x, y] = self.at(middle.map(|middle| middle - radius));
        let area = Rect::new(x, y, 2.0 * radius, 2.0 * radius);
        self.scene.fill(area, radius, self.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::assert_finite;

    const INK: Color = Color([1.0; 4]);

    fn drawing(icon: Icon) -> Vec<Primitive> {
        let mut scene = Scene::default();
        icon.paint(&mut scene, [0.0, 0.0], INK);
        assert_finite(&scene);
        scene.items().map(|(item, _)| item.clone()).collect()
    }

    /// The left, top, right and bottom edges of everything drawn. For an arc, those of its
    /// whole circle.
    fn edges(icon: Icon) -> [f32; 4] {
        let mut edges = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        let mut add = |[x, y]: [f32; 2], reach: f32| {
            edges[0] = edges[0].min(x - reach);
            edges[1] = edges[1].min(y - reach);
            edges[2] = edges[2].max(x + reach);
            edges[3] = edges[3].max(y + reach);
        };
        for item in drawing(icon) {
            match item {
                Primitive::Line {
                    from,
                    to,
                    width,
                    color,
                } => {
                    assert_eq!((width, color), (1.25, INK));
                    add(from, width / 2.0);
                    add(to, width / 2.0);
                }
                Primitive::Arc {
                    center,
                    radius,
                    width,
                    color,
                    ..
                } => {
                    assert_eq!((width, color), (1.25, INK));
                    add(center, radius + width / 2.0);
                }
                Primitive::Triangle {
                    corners,
                    rounding,
                    color,
                } => {
                    assert_eq!(color, INK);
                    corners.into_iter().for_each(|corner| add(corner, rounding));
                }
                Primitive::Quad { rect, fill, .. } => {
                    assert_eq!(fill, INK);
                    add([rect.x, rect.y], 0.0);
                    add([rect.x + rect.w, rect.y + rect.h], 0.0);
                }
                _ => panic!("{item:?} in {icon:?}"),
            }
        }
        edges
    }

    #[test]
    fn every_icon_stays_inside_its_square_and_near_the_middle() {
        for icon in Icon::ALL {
            let [left, top, right, bottom] = edges(icon);
            for edge in [-left, -top, right, bottom] {
                assert!(edge <= SIZE / 2.0, "{icon:?}: {edge}");
            }
            assert!(right - left >= 6.0, "{icon:?} is easy to see");
            // The eye finds the middle of a triangle nearer to its flat side.
            let allowed = if icon == Icon::Play { 1.25 } else { 0.5 };
            assert!((left + right).abs() / 2.0 <= allowed, "{icon:?}");
            assert!((top + bottom).abs() / 2.0 <= 0.5, "{icon:?}");
        }
    }

    #[test]
    fn no_two_icons_are_drawn_the_same() {
        let all = Icon::ALL.map(|icon| format!("{:?}", drawing(icon)));
        for (i, one) in all.iter().enumerate() {
            assert!(!all[..i].contains(one), "{:?}", Icon::ALL[i]);
        }
    }

    #[test]
    fn play_stop_and_record_are_solid() {
        for icon in [Icon::Play, Icon::Stop, Icon::Record] {
            let items = drawing(icon);
            assert_eq!(items.len(), 1, "{icon:?}");
            let is_solid = matches!(
                items[0],
                Primitive::Triangle { .. } | Primitive::Quad { .. }
            );
            assert!(is_solid, "{icon:?}");
        }
    }

    /// The ends of an icon's lines.
    fn lines(icon: Icon) -> Vec<[[f32; 2]; 2]> {
        let lines = drawing(icon).into_iter().filter_map(|item| match item {
            Primitive::Line { from, to, .. } => Some([from, to]),
            _ => None,
        });
        lines.collect()
    }

    /// Points along an icon's arcs, from the start of each to its end.
    fn along_arcs(icon: Icon) -> Vec<[f32; 2]> {
        let arcs = drawing(icon).into_iter().filter_map(|item| match item {
            Primitive::Arc {
                center: [x, y],
                radius,
                start,
                sweep,
                ..
            } => Some([0.0, 0.25, 0.5, 0.75, 1.0].map(|part| {
                let (sin, cos) = (start + sweep * part).sin_cos();
                [x + radius * cos, y + radius * sin]
            })),
            _ => None,
        });
        arcs.flatten().collect()
    }

    #[test]
    fn redo_is_undo_in_a_mirror() {
        let mirrored =
            |a: &[f32; 2], b: &[f32; 2]| (a[0] + b[0]).abs() < 1e-4 && (a[1] - b[1]).abs() < 1e-4;
        let (undo, redo) = (lines(Icon::Undo), lines(Icon::Redo));
        assert_eq!(undo.len(), redo.len());
        for (undo, redo) in undo.iter().flatten().zip(redo.iter().flatten()) {
            assert!(mirrored(undo, redo), "{undo:?} {redo:?}");
        }
        // They run the same way round, so one starts where the other ends.
        let (undo_bend, mut redo_bend) = (along_arcs(Icon::Undo), along_arcs(Icon::Redo));
        redo_bend.reverse();
        assert_eq!((undo_bend.len(), redo_bend.len()), (5, 5));
        for (undo, redo) in undo_bend.iter().zip(&redo_bend) {
            assert!(mirrored(undo, redo), "{undo:?} {redo:?}");
        }
        // The arrow's head, where three lines meet, is at the left. The bend is at the right.
        let is_tip = |point: &[f32; 2]| undo.iter().flatten().filter(|p| *p == point).count() == 3;
        let tip = undo.iter().flatten().find(|point| is_tip(point)).unwrap();
        assert!(undo.iter().flatten().all(|point| point[0] >= tip[0]));
        assert!(undo_bend.iter().all(|point| point[0] > 0.0));
    }

    #[test]
    fn expand_points_apart_and_shrink_together() {
        // How far each arrow's head is from the middle.
        let tips = |icon| {
            let ends: Vec<_> = lines(icon).into_iter().flatten().collect();
            let mut tips: Vec<_> = ends
                .iter()
                .filter(|point| ends.iter().filter(|other| other == point).count() == 3)
                .map(|point| point[1])
                .collect();
            tips.sort_by(f32::total_cmp);
            tips.dedup();
            tips
        };
        let (apart, together) = (tips(Icon::Expand), tips(Icon::Shrink));
        assert_eq!((apart.len(), together.len()), (2, 2));
        assert!((apart[0] + apart[1]).abs() < 1e-4);
        assert!((together[0] + together[1]).abs() < 1e-4);
        assert!(apart[0] < together[0] && together[0] < 0.0);
    }
}
