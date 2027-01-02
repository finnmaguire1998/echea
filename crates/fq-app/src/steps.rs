//! Boxes to click a beat together: one for each step of the grid, lit if a hit starts in it.
//! This finds which are lit, follows a drag across them and draws them. It knows nothing
//! about the window, or about songs beyond their notes.

use std::collections::BTreeMap;

use fq_gfx::{Color, Primitive, Rect, Scene};
use fq_model::{MIDI_MAX, Note};
use fq_time::{TICKS_PER_QUARTER, grid::GridSize};
use fq_ui::look::Theme;

use crate::piano_roll::{OFF_BORDER, OFF_EDGE, OFF_FILL};

/// The narrowest that a step is at first.
pub const FIRST_WIDTH: f64 = 14.0;
/// Empty steps any narrower than this are left out.
pub const LEAST_WIDTH: f32 = 6.0;
/// The highest that a row of steps gets.
pub const HIGHEST_ROW: f64 = 44.0;

/// Around a box, inside its step.
const GAP: f32 = 1.5;
const CORNER: f32 = 2.5;
/// The least height of the colour that shows loudness.
const LEAST_FILL: f32 = 3.0;
/// The width of the line where a hit is, if it is not on its step.
const MARK: f32 = 2.0;
/// How far the line stays from the sides of the box, or a hit that is only a little late would
/// not show.
const MARK_INSET: f32 = 3.0;
/// How far the pointer moves before this is more than a click, in points.
const SLACK: f32 = 4.0;
/// How far the pointer moves between the softest and the loudest, as in the bars below.
const TRAVEL: f32 = 66.0;

/// The hits that start in one step.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lit {
    /// Of the loudest.
    pub velocity: u8,
    /// Whether any of them is chosen.
    pub chosen: bool,
    /// Where each hit starts that is not on the step.
    pub off: Vec<i64>,
}

/// Every lit step, by its pitch and where it starts. Each hit comes with whether it is chosen.
pub fn lit(
    hits: impl IntoIterator<Item = (Note, bool)>,
    grid: GridSize,
) -> BTreeMap<(u8, i64), Lit> {
    let mut steps = BTreeMap::<_, Lit>::new();
    for (note, chosen) in hits {
        let start = grid.before(note.start);
        let step = steps.entry((note.pitch, start)).or_default();
        step.velocity = step.velocity.max(note.velocity);
        step.chosen |= chosen;
        if note.start != start {
            step.off.push(note.start);
        }
    }
    steps
}

/// Beats take turns between two colours. If steps are longer than beats, steps do.
pub fn is_between(start: i64, grid: GridSize) -> bool {
    if grid.ticks() > TICKS_PER_QUARTER {
        grid.index(start) % 2 == 1
    } else {
        start.div_euclid(TICKS_PER_QUARTER) % 2 == 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Add,
    /// The step is lit, and the pointer has not gone far enough to say which it is.
    Undecided,
    Clear,
    Loudness,
}

/// A drag along one row, which began at a step. Steps are counted from the start.
#[derive(Debug)]
pub struct Drag {
    kind: Kind,
    /// Where the pointer went down.
    from: [f32; 2],
    /// The pointer has gone far enough for this to be more than a click.
    moved: bool,
    /// Every step so far, in the order that the pointer passed them.
    passed: Vec<i64>,
    last: i64,
    louder: i32,
}

/// What a drag would do if the button were released now.
#[derive(Debug, PartialEq)]
pub enum Change<'a> {
    Nothing,
    /// Adds a hit to those of these steps that have none.
    Add(&'a [i64]),
    Clear(&'a [i64]),
    /// By this much, or softer if it is below 0.
    Louder(i32),
}

impl Drag {
    pub fn new(step: i64, is_lit: bool, point: [f32; 2]) -> Self {
        Self {
            kind: if is_lit { Kind::Undecided } else { Kind::Add },
            from: point,
            moved: false,
            passed: vec![step],
            last: step,
            louder: 0,
        }
    }

    /// The pointer is here now, at this step. It may have passed others since the last time.
    pub fn move_to(&mut self, step: i64, [x, y]: [f32; 2]) {
        let (across, up) = (x - self.from[0], self.from[1] - y);
        self.moved |= across.hypot(up) >= SLACK;
        if !self.moved {
            return;
        }
        if self.kind == Kind::Undecided {
            self.kind = if across.abs() > up.abs() {
                Kind::Clear
            } else {
                Kind::Loudness
            };
        }
        if self.kind == Kind::Loudness {
            self.louder = (up / TRAVEL * f32::from(MIDI_MAX)).round() as i32;
            return;
        }
        while self.last != step {
            self.last += (step - self.last).signum();
            if !self.passed.contains(&self.last) {
                self.passed.push(self.last);
            }
        }
    }

    pub fn change(&self) -> Change<'_> {
        match self.kind {
            Kind::Undecided => Change::Nothing,
            Kind::Add => Change::Add(&self.passed),
            Kind::Clear => Change::Clear(&self.passed),
            Kind::Loudness => Change::Louder(self.louder),
        }
    }

    /// The button was released. A click on a lit step clears it.
    pub fn release(&mut self) {
        if self.kind == Kind::Undecided {
            self.kind = Kind::Clear;
        }
    }

    /// Where the pointer is, or the step that it holds to change loudness.
    pub fn step(&self) -> i64 {
        self.last
    }
}

/// The box inside a step. A narrow step keeps most of its width.
fn inside(step: Rect) -> Rect {
    let gap = GAP.min(step.w / 6.0);
    let (w, h) = (step.w - 2.0 * gap, step.h - 2.0 * GAP);
    Rect::new(step.x + gap, step.y + GAP, w.max(0.0), h.max(0.0))
}

pub fn paint_empty(step: Rect, is_between: bool, theme: Theme, scene: &mut Scene) {
    let color = if is_between {
        theme.step_between()
    } else {
        theme.step()
    };
    scene.fill(inside(step), CORNER, color);
}

/// A step whose hits are all switched off: a hollow box.
pub fn paint_off(step: Rect, chosen: bool, place: u8, theme: Theme, scene: &mut Scene) {
    let color = if chosen {
        theme.chosen_note()
    } else {
        theme.track_note(place, MIDI_MAX)
    };
    scene.push(Primitive::Quad {
        rect: inside(step),
        radius: CORNER,
        fill: color.with_opacity(OFF_FILL),
        border: OFF_EDGE,
        border_color: color.with_opacity(OFF_BORDER),
    });
}

/// Shows that a click would add a hit here, on a track with this place in the palette.
pub fn paint_pointed(step: Rect, place: u8, theme: Theme, scene: &mut Scene) {
    scene.fill(inside(step), CORNER, theme.faint_track_note(place));
}

/// What is left of the step of a hit that was removed.
pub fn paint_faded(step: Rect, color: Color, scene: &mut Scene) {
    scene.fill(inside(step), CORNER, color);
}

/// `off` has where each hit is that is not on the step, across the window. `strength` is the
/// part of its colour that a hit which is not chosen keeps.
pub fn paint_lit(
    step: Rect,
    lit: &Lit,
    off: &[f32],
    place: u8,
    // The part of its colour that it keeps, and how much of it shows while it comes in.
    [strength, shows]: [f32; 2],
    theme: Theme,
    scene: &mut Scene,
) {
    let whole = inside(step);
    scene.fill(whole, CORNER, theme.clip(place).with_opacity(shows));
    let height = f32::from(lit.velocity) / f32::from(MIDI_MAX) * whole.h;
    let height = height.max(LEAST_FILL).min(whole.h);
    let color = if lit.chosen {
        theme.chosen_note()
    } else {
        theme.resting(theme.track_note(place, MIDI_MAX), strength)
    };
    // Only the lower part of the same shape, so that the corners stay round.
    let top = whole.y + whole.h - height;
    scene.push_clip(Rect::new(whole.x, top, whole.w, height));
    scene.fill(whole, CORNER, color.with_opacity(shows));
    scene.pop_clip();
    let inset = MARK_INSET.min(whole.w / 4.0);
    let (left, right) = (whole.x + inset, whole.x + whole.w - inset - MARK);
    for x in off {
        let x = (x - MARK / 2.0).min(right).max(left);
        let mark = Rect::new(x, whole.y, MARK.min(whole.w), whole.h);
        scene.fill(mark, 0.0, theme.panel().with_opacity(shows));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(start: i64, velocity: u8) -> Note {
        Note {
            pitch: 36,
            velocity,
            start,
            length: 10,
        }
    }

    /// Goes through these steps, each 10 points wide, at one height.
    fn across(is_lit: bool, steps: &[i64]) -> Drag {
        let point = |step: i64| [step as f32 * 10.0 + 5.0, 50.0];
        let mut drag = Drag::new(steps[0], is_lit, point(steps[0]));
        for step in &steps[1..] {
            drag.move_to(*step, point(*step));
        }
        drag
    }

    #[test]
    fn a_step_is_lit_if_a_hit_starts_in_it_at_every_size() {
        for grid in GridSize::ALL {
            let hits = [grid.line(3), grid.line(5) + 1, grid.line(8) - 1];
            let lit = lit(hits.map(|start| (hit(start, 100), false)), grid);
            let found: Vec<_> = lit
                .iter()
                .map(|((_, start), lit)| (grid.index(*start), &lit.off[..]))
                .collect();
            let expected: [(i64, &[i64]); 3] = [(3, &[]), (5, &hits[1..2]), (7, &hits[2..])];
            assert_eq!(found, expected, "{}", grid.name());
        }
    }

    #[test]
    fn a_step_with_several_hits_shows_the_loudest_and_where_each_is() {
        let step = GridSize::Eighth.ticks();
        let hits = [
            (hit(0, 40), false),
            (hit(step / 2, 90), true),
            (hit(step / 2 + 7, 60), false),
        ];
        let lit = lit(hits, GridSize::Eighth);
        let expected = Lit {
            velocity: 90,
            chosen: true,
            off: vec![step / 2, step / 2 + 7],
        };
        assert_eq!(lit, BTreeMap::from([((36, 0), expected)]));
    }

    #[test]
    fn beats_take_turns_and_so_do_longer_steps() {
        let between = |grid: GridSize, count| {
            let steps = (0..count).map(|step| is_between(step * grid.ticks(), grid));
            steps.map(u8::from).collect::<Vec<_>>()
        };
        assert_eq!(between(GridSize::Sixteenth, 9), [0, 0, 0, 0, 1, 1, 1, 1, 0]);
        assert_eq!(between(GridSize::EighthTriplet, 7), [0, 0, 0, 1, 1, 1, 0]);
        assert_eq!(between(GridSize::Half, 4), [0, 1, 0, 1]);
        assert_eq!(between(GridSize::Bar, 4), [0, 1, 0, 1]);
    }

    #[test]
    fn a_fast_drag_misses_no_step_and_going_back_keeps_them() {
        assert_eq!(
            across(false, &[2, 6]).change(),
            Change::Add(&[2, 3, 4, 5, 6])
        );
        assert_eq!(across(true, &[4, 1]).change(), Change::Clear(&[4, 3, 2, 1]));
        let there_and_back = across(false, &[2, 5, 1]);
        assert_eq!(there_and_back.change(), Change::Add(&[2, 3, 4, 5, 1]));
        assert_eq!(there_and_back.step(), 1);
    }

    #[test]
    fn a_shaky_click_is_still_a_click() {
        // At the edge of two steps.
        for (is_lit, expected) in [(false, Change::Add(&[1])), (true, Change::Clear(&[1]))] {
            let mut drag = Drag::new(1, is_lit, [19.0, 50.0]);
            drag.move_to(2, [21.0, 53.0]);
            drag.release();
            assert_eq!(drag.change(), expected);
        }
    }

    #[test]
    fn the_first_points_say_what_a_drag_on_a_hit_does() {
        let mut drag = Drag::new(1, true, [15.0, 50.0]);
        drag.move_to(1, [16.0, 48.0]);
        assert_eq!(drag.change(), Change::Nothing);
        drag.move_to(1, [16.0, 40.0]);
        assert_eq!(drag.change(), Change::Louder(19));
        // It stays so, wherever the pointer goes.
        drag.move_to(6, [65.0, 116.0]);
        assert_eq!((drag.change(), drag.step()), (Change::Louder(-127), 1));
        drag.move_to(1, [15.0, 50.0]);
        drag.release();
        assert_eq!(drag.change(), Change::Louder(0));

        let mut drag = Drag::new(1, true, [15.0, 50.0]);
        drag.move_to(1, [19.0, 51.0]);
        drag.move_to(2, [22.0, 0.0]);
        assert_eq!(drag.change(), Change::Clear(&[1, 2]));
    }

    #[test]
    fn a_line_shows_a_hit_that_is_only_a_little_off() {
        let step = Rect::new(100.0, 20.0, 30.0, 33.0);
        let mut scene = Scene::default();
        let off = [100.1, 115.0, 129.9];
        paint_lit(
            step,
            &Lit::default(),
            &off,
            0,
            [1.0; 2],
            Theme::Charcoal,
            &mut scene,
        );
        let lines = scene.items().skip(2).map(|(item, _)| match item {
            fq_gfx::Primitive::Quad { rect, .. } => (rect.x, rect.w),
            other => panic!("{other:?}"),
        });
        assert_eq!(
            lines.collect::<Vec<_>>(),
            [(104.5, 2.0), (114.0, 2.0), (123.5, 2.0)]
        );
    }

    #[test]
    fn the_colour_is_as_high_as_the_hit_is_loud() {
        let step = Rect::new(100.0, 20.0, 30.0, 33.0);
        for (velocity, height) in [(127, 30.0), (64, 30.0 * 64.0 / 127.0), (1, 3.0)] {
            let mut scene = Scene::default();
            let lit = Lit {
                velocity,
                ..Lit::default()
            };
            paint_lit(step, &lit, &[], 0, [1.0; 2], Theme::Charcoal, &mut scene);
            let clip = scene.items().nth(1).unwrap().1;
            assert!((clip.h - height).abs() < 0.01, "{velocity}: {clip:?}");
            assert!((clip.y + clip.h - 51.5).abs() < 0.01);
        }
    }
}
