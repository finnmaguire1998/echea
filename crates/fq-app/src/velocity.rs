//! The bars below the grid, which show how loud each note is, and dragging them. Each is drawn
//! as a thin stem with a dot on top. This knows nothing about the grid beyond where each note
//! starts.

use std::collections::BTreeMap;

use fq_gfx::{Rect, Scene};
use fq_model::{MIDI_MAX, NoteId};
use fq_ui::look::Theme;

/// The height of the bars' area.
pub const HEIGHT: f32 = 72.0;
/// The width of what can be held, and of the dot.
const WIDTH: f32 = 5.0;
const STEM: f32 = 1.0;
/// The height of the loudest bar, which leaves a gap below the grid.
const LOUDEST: f32 = HEIGHT - 6.0;
/// How far outside a bar it can still be held.
const REACH: f32 = 3.0;

/// What the height of a bar stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    /// How loud a note is, its velocity.
    #[default]
    Loudness,
    /// Its chance of playing, in percent.
    Chance,
}

impl Scale {
    /// What the highest bar stands for.
    pub fn most(self) -> u8 {
        match self {
            Self::Loudness => MIDI_MAX,
            Self::Chance => 100,
        }
    }

    fn least(self) -> u8 {
        match self {
            Self::Loudness => 1,
            Self::Chance => 0,
        }
    }

    /// A value that is higher or lower, as far as there is.
    pub fn stepped(self, value: u8, by: i32) -> u8 {
        let stepped = (i32::from(value) + by).clamp(self.least().into(), self.most().into());
        u8::try_from(stepped).unwrap_or(value)
    }

    /// How much more a point this much higher is.
    fn from_height(self, height: f32) -> i32 {
        (height / LOUDEST * f32::from(self.most())).round() as i32
    }
}

/// How loud one note is, or how likely it is to play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub id: NoteId,
    pub scale: Scale,
    pub value: u8,
    pub chosen: bool,
    /// Its left edge.
    pub x: f32,
}

impl Bar {
    /// What can be held.
    pub fn rect(self, area: Rect) -> Rect {
        let height = f32::from(self.value) / f32::from(self.scale.most()) * LOUDEST;
        Rect::new(self.x, area.y + area.h - height, WIDTH, height)
    }
}

/// Puts the bars in the order to draw them. Chosen ones are in front of the others, and
/// short ones in front of tall ones, so that a chord shows them all.
pub fn sort(bars: &mut [Bar]) {
    bars.sort_by_key(|bar| (bar.chosen, bar.scale.most().saturating_sub(bar.value)));
}

/// Draws the bars of a track with this place in the palette.
pub fn paint(area: Rect, bars: &[Bar], place: u8, theme: Theme, scene: &mut Scene) {
    let usual = theme.track_note(place, MIDI_MAX);
    for bar in bars {
        let color = if bar.chosen {
            theme.chosen_note()
        } else {
            usual
        };
        let Rect { x, y, w, h } = bar.rect(area);
        scene.fill(Rect::new(x + (w - STEM) / 2.0, y, STEM, h), 0.0, color);
        // The softest dots would otherwise reach below the area.
        let top = (y - w / 2.0).min(area.y + area.h - w);
        scene.fill(Rect::new(x, top, w, w), w / 2.0, color);
    }
}

/// The bar that a press would hold: the nearest within reach, and the one in front if some
/// are equally near.
pub fn held(area: Rect, bars: &[Bar], [x, y]: [f32; 2]) -> Option<Bar> {
    let away = |bar: &Bar| {
        let rect = bar.rect(area);
        let across = (rect.x - x).max(x - rect.x - rect.w).max(0.0);
        across.max((rect.y - y).max(0.0))
    };
    let near = bars.iter().rev().filter(|bar| away(bar) <= REACH);
    near.min_by(|a, b| away(a).total_cmp(&away(b))).copied()
}

/// A velocity that is louder or softer, as far as there is.
pub fn louder(velocity: u8, by: i32) -> u8 {
    Scale::Loudness.stepped(velocity, by)
}

/// Loudness or chance that is being changed with the pointer. The song has not changed yet.
pub struct Drag {
    pub scale: Scale,
    kind: Kind,
    /// What each note would have if the button were released now.
    now: BTreeMap<NoteId, u8>,
    /// The note whose loudness to show and play.
    last: Option<NoteId>,
}

enum Kind {
    /// A bar is held at this height, and these notes change with it from where they were.
    Hold(f32, Vec<(NoteId, u8)>),
    /// Every bar that the pointer passes gets its height. It was last here.
    Sweep([f32; 2]),
}

impl Drag {
    /// Holds the bar of a note, which is one of `group`.
    pub fn hold(scale: Scale, id: NoteId, group: Vec<(NoteId, u8)>, y: f32) -> Self {
        Self {
            scale,
            kind: Kind::Hold(y, group),
            now: BTreeMap::new(),
            last: Some(id),
        }
    }

    pub fn sweep(scale: Scale, point: [f32; 2]) -> Self {
        Self {
            scale,
            kind: Kind::Sweep(point),
            now: BTreeMap::new(),
            last: None,
        }
    }

    pub fn move_to(&mut self, area: Rect, bars: &[Bar], [x, y]: [f32; 2]) {
        let scale = self.scale;
        match &mut self.kind {
            Kind::Hold(from, group) => {
                let by = scale.from_height(*from - y);
                if by != 0 || !self.now.is_empty() {
                    let changed = group.iter().map(|(id, old)| (*id, scale.stepped(*old, by)));
                    self.now = changed.collect();
                }
            }
            Kind::Sweep(from) => {
                // Only bars that can be seen change.
                let x = x.clamp(area.x, area.x + area.w);
                let [old_x, old_y] = std::mem::replace(from, [x, y]);
                let (left, right) = (x.min(old_x), x.max(old_x));
                let mut nearest = f32::INFINITY;
                for bar in bars {
                    if bar.x > right || bar.x + WIDTH < left {
                        continue;
                    }
                    // Where the pointer left the bar, or where it is now.
                    let end = if x >= old_x { bar.x + WIDTH } else { bar.x };
                    let at = end.clamp(left, right);
                    let along = if x == old_x {
                        1.0
                    } else {
                        (at - old_x) / (x - old_x)
                    };
                    let y = old_y + (y - old_y) * along;
                    self.now
                        .insert(bar.id, scale.stepped(0, scale.from_height(area.y + area.h - y)));
                    if (x - at).abs() <= nearest {
                        nearest = (x - at).abs();
                        self.last = Some(bar.id);
                    }
                }
            }
        }
    }

    /// What a note would have, if this changes it.
    pub fn value(&self, id: NoteId) -> Option<u8> {
        self.now.get(&id).copied()
    }

    /// The held note, or the last that the pointer passed.
    pub fn last(&self) -> Option<NoteId> {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use fq_gfx::Primitive;

    use super::*;

    const AREA: Rect = Rect {
        x: 10.0,
        y: 100.0,
        w: 200.0,
        h: HEIGHT,
    };

    fn bar(id: u64, x: f32, velocity: u8) -> Bar {
        Bar {
            id: NoteId::new(id),
            scale: Scale::Loudness,
            value: velocity,
            chosen: false,
            x,
        }
    }

    /// The point at the top of a bar with this velocity.
    fn top(velocity: u8) -> f32 {
        bar(0, 0.0, velocity).rect(AREA).y
    }

    fn velocities(drag: &Drag) -> Vec<(u64, u8)> {
        drag.now.iter().map(|(id, v)| (id.number(), *v)).collect()
    }

    #[test]
    fn a_bar_is_as_high_as_its_note_is_loud() {
        let loudest = bar(0, 40.0, 127).rect(AREA);
        assert_eq!(loudest, Rect::new(40.0, 106.0, 5.0, 66.0));
        let softest = bar(0, 40.0, 1).rect(AREA);
        assert!(softest.h > 0.5 && softest.y + softest.h == 172.0);
    }

    #[test]
    fn a_bar_is_drawn_as_a_stem_with_a_dot_on_top() {
        let theme = Theme::Charcoal;
        for (velocity, dot_y) in [(1, 167.0), (64, top(64) - 2.5), (127, 103.5)] {
            for chosen in [false, true] {
                let bar = Bar {
                    chosen,
                    ..bar(0, 40.0, velocity)
                };
                let mut scene = Scene::default();
                paint(AREA, &[bar], 2, theme, &mut scene);
                let color = if chosen {
                    theme.chosen_note()
                } else {
                    theme.track_note(2, 127)
                };
                let quads = scene.items().map(|(item, _)| match item {
                    Primitive::Quad {
                        rect, radius, fill, ..
                    } => (*rect, *radius, *fill),
                    other => panic!("{other:?}"),
                });
                let quads: Vec<_> = quads.collect();
                let held = bar.rect(AREA);
                let stem = Rect::new(42.0, held.y, 1.0, held.h);
                let dot = Rect::new(40.0, dot_y, 5.0, 5.0);
                assert_eq!(quads, [(stem, 0.0, color), (dot, 2.5, color)], "{velocity}");
                for (rect, ..) in quads {
                    let bottom = AREA.y + AREA.h;
                    assert!(rect.y >= AREA.y && rect.y + rect.h <= bottom, "{velocity}");
                }
            }
        }
    }

    #[test]
    fn the_nearest_bar_is_held_and_then_the_one_in_front() {
        let chord = [bar(0, 40.0, 50), bar(1, 40.0, 100), bar(2, 40.0, 100)];
        let mut bars = [&chord[..], &[bar(3, 47.0, 100)]].concat();
        bars[1].chosen = true;
        sort(&mut bars);
        let held = |x, y| held(AREA, &bars, [x, y]).map(|bar| bar.id.number());
        assert_eq!(held(42.0, top(80)), Some(1), "the chosen one is in front");
        assert_eq!(held(48.0, top(80)), Some(3));
        assert_eq!(held(38.0, top(80)), Some(1), "a little beside it");
        assert_eq!(held(36.0, top(80)), None);
        assert_eq!(held(42.0, top(100) - 2.0), Some(1), "a little above it");
        assert_eq!(held(42.0, top(100) - 4.0), None);
        bars.iter_mut().for_each(|bar| bar.chosen = false);
        sort(&mut bars);
        let low = super::held(AREA, &bars, [42.0, top(20)]);
        assert_eq!(low.unwrap().id.number(), 0, "the shortest is in front");
    }

    #[test]
    fn a_group_gets_its_differences_back() {
        let group = vec![(NoteId::new(0), 20), (NoteId::new(1), 100)];
        let mut drag = Drag::hold(Scale::Loudness, NoteId::new(1), group, top(100));
        drag.move_to(AREA, &[], [0.0, top(100)]);
        assert!(drag.now.is_empty(), "a click changes nothing");
        drag.move_to(AREA, &[], [0.0, top(110)]);
        assert_eq!(velocities(&drag), [(0, 30), (1, 110)]);
        drag.move_to(AREA, &[], [0.0, -500.0]);
        assert_eq!(velocities(&drag), [(0, 127), (1, 127)]);
        drag.move_to(AREA, &[], [0.0, 900.0]);
        assert_eq!(velocities(&drag), [(0, 1), (1, 1)]);
        drag.move_to(AREA, &[], [0.0, top(100)]);
        assert_eq!(velocities(&drag), [(0, 20), (1, 100)]);
    }

    #[test]
    fn a_sweep_sets_every_bar_that_it_passes() {
        let bars = [
            bar(0, 20.0, 5),
            bar(1, 60.0, 5),
            bar(2, 100.0, 5),
            bar(3, 160.0, 5),
        ];
        let mut drag = Drag::sweep(Scale::Loudness, [40.0, top(20)]);
        drag.move_to(AREA, &bars, [40.0, top(20)]);
        assert!(drag.now.is_empty() && drag.last().is_none());
        // One quick move passes two, on a line between its ends.
        drag.move_to(AREA, &bars, [140.0, top(120)]);
        assert_eq!(velocities(&drag), [(1, 45), (2, 85)]);
        assert_eq!(drag.last(), Some(NoteId::new(2)));
        // Inside a bar, the pointer's own height counts.
        for velocity in [30, 90] {
            drag.move_to(AREA, &bars, [102.0, top(velocity)]);
            assert_eq!(velocities(&drag), [(1, 45), (2, velocity)]);
        }
        // Outside the area it stops at the edge.
        drag.move_to(AREA, &bars, [-900.0, 900.0]);
        assert_eq!(velocities(&drag)[0], (0, 1));
        assert_eq!(drag.last(), Some(NoteId::new(0)));
    }

    #[test]
    fn a_bar_of_chance_goes_from_nothing_to_a_hundred() {
        let chance = |value| Bar {
            scale: Scale::Chance,
            ..bar(0, 40.0, value)
        };
        assert_eq!(chance(100).rect(AREA), bar(0, 40.0, 127).rect(AREA));
        assert_eq!(chance(0).rect(AREA).h, 0.0);
        let group = vec![(NoteId::new(0), 40)];
        let mut drag = Drag::hold(Scale::Chance, NoteId::new(0), group, chance(40).rect(AREA).y);
        drag.move_to(AREA, &[], [0.0, -500.0]);
        assert_eq!(velocities(&drag), [(0, 100)]);
        drag.move_to(AREA, &[], [0.0, 900.0]);
        assert_eq!(velocities(&drag), [(0, 0)]);
    }
}
