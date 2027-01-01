//! A tall level meter with a bar for each side, to stand beside a [`Fader`](crate::fader::Fader).

use std::time::{Duration, Instant};

use fq_gfx::{Rect, Scene};

use crate::{
    fader,
    tree::{
        Action, Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget,
    },
};

/// Of the bar for one side.
const BAR: f32 = 5.0;
const GAP: f32 = 2.0;
/// The width it takes.
pub const WIDTH: f32 = 2.0 * BAR + GAP;
/// The mark that stays after the sound has reached full level.
const MARK: f32 = 5.0;
/// The bottom of the meter, as of a fader. Anything quieter shows nothing.
const QUIETEST_DB: f32 = -60.0;
/// How fast a bar comes down, as on the effect cards.
const FALL_DB_PER_SECOND: f32 = 40.0;

/// What a meter shows. It can be kept while another meter shows something else.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Levels {
    /// Left and right, where 1 is full level.
    shown: [f32; 2],
    /// Full level was reached, and nobody has pressed the meter since.
    marked: bool,
    since: Option<Instant>,
}

impl Levels {
    /// Takes in what was heard since the last time, and lets the bars fall. Returns whether
    /// anything changed.
    pub fn hear(&mut self, peak: [f32; 2], now: Instant) -> bool {
        let passed = self
            .since
            .map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        self.since = Some(now);
        let kept = 10f32.powf(-FALL_DB_PER_SECOND * passed.as_secs_f32() / 20.0);
        let before = (self.shown, self.marked);
        for (shown, heard) in self.shown.iter_mut().zip(peak) {
            let level = (*shown * kept).max(heard);
            *shown = if decibels(level) > QUIETEST_DB {
                level
            } else {
                0.0
            };
        }
        self.marked |= peak.iter().any(|level| *level >= 1.0);
        before != (self.shown, self.marked)
    }

    /// Whether a bar is still up, so that it has to come down.
    pub fn is_up(&self) -> bool {
        self.shown != [0.0; 2]
    }

    /// Removes the mark.
    pub fn unmark(&mut self) {
        self.marked = false;
    }

    /// Both sides, and whether there is a mark.
    pub fn shown(&self) -> ([f32; 2], bool) {
        (self.shown, self.marked)
    }
}

/// A level as decibels below or above full.
fn decibels(level: f32) -> f32 {
    20.0 * level.log10()
}

/// While it has a mark, a press sends [`Action::Pressed`], to remove it. It never takes the
/// keyboard.
#[derive(Default)]
pub struct Meter {
    pub levels: Levels,
    held: bool,
}

impl Widget for Meter {
    fn layout(&mut self, _: &mut LayoutCtx, max: Size) -> Size {
        let height = if max.h.is_finite() { max.h } else { 144.0 };
        Size::new(WIDTH.min(max.w), height)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::PointerDown { .. } if self.levels.marked => self.held = true,
            Event::PointerUp { point } if self.held => {
                self.held = false;
                if ctx.size().area().contains(*point) {
                    ctx.emit(Action::Pressed);
                }
            }
            Event::PointerCancel => self.held = false,
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.levels.marked {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        // As high as the fader's knob goes, so that the two agree.
        let (bottom, height) = fader::travel(area);
        let top = bottom - height;
        for (side, level) in self.levels.shown.into_iter().enumerate() {
            let x = area.x + side as f32 * (BAR + GAP);
            scene.fill(
                Rect::new(x, top, BAR, height),
                BAR / 2.0,
                theme.slider_track(),
            );
            let up = height * fader::along(decibels(level));
            if up > 0.0 {
                let color = if level >= 1.0 {
                    theme.recording()
                } else {
                    theme.accent()
                };
                scene.fill(Rect::new(x, bottom - up, BAR, up), BAR / 2.0, color);
            }
        }
        let zero = bottom - height * fader::along(0.0);
        let line = Rect::new(area.x, zero - 0.5, WIDTH, 1.0);
        scene.fill(line, 0.0, theme.faint_text());
        if self.levels.marked {
            scene.fill(Rect::new(area.x, top, WIDTH, MARK), 1.0, theme.recording());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label("Level");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fixture, NONE, actions};

    #[test]
    fn it_rises_at_once_and_falls_at_the_same_speed_however_often_it_is_drawn() {
        let start = Instant::now();
        let after = |frames: u32, rate: u32| {
            let mut levels = Levels::default();
            assert!(levels.hear([0.5, 0.25], start));
            for frame in 1..=frames {
                levels.hear([0.0, 0.0], start + Duration::from_secs(1) * frame / rate);
            }
            levels.shown().0
        };
        let (slow, fast) = (after(15, 30), after(60, 120));
        for (slow, fast) in slow.into_iter().zip(fast) {
            assert!((slow - fast).abs() < 1e-5, "{slow} {fast}");
        }
        // 40 dB a second is 20 dB in half of one.
        assert!((20.0 * (slow[0] / 0.5).log10() + 20.0).abs() < 0.01);
    }

    #[test]
    fn it_says_when_it_has_stopped_moving() {
        let start = Instant::now();
        let mut levels = Levels::default();
        assert!(!levels.hear([0.0, 0.0], start));
        assert!(levels.hear([0.8, 0.8], start));
        assert!(levels.is_up());
        assert!(levels.hear([0.0, 0.0], start + Duration::from_secs(5)));
        assert!(!levels.is_up());
        assert!(!levels.hear([0.0, 0.0], start + Duration::from_secs(6)));
    }

    #[test]
    fn full_level_leaves_a_mark_that_a_press_is_for() {
        let (mut f, id) = Fixture::with(Meter::default());
        let point = f.at(id, 0.5, 0.5);
        assert_eq!(actions(f.down(point, 1, NONE)), []);
        f.up(point);
        let now = Instant::now();
        f.change::<Meter>(id, |meter, _| {
            meter.levels.hear([1.0, 0.2], now);
        });
        f.down(point, 1, NONE);
        assert_eq!(actions(f.up(point)), [Action::Pressed]);
        f.change::<Meter>(id, |meter, _| meter.levels.unmark());
        assert!(!f.tree.get::<Meter>(id).unwrap().levels.shown().1);
    }

    #[test]
    fn a_meter_with_a_mark_is_a_hand_and_without_one_the_arrow() {
        let mut meter = Meter::default();
        let at = Pointing {
            size: Size::new(WIDTH, 144.0),
            point: [WIDTH / 2.0, 20.0],
            popup: None,
        };
        assert_eq!(meter.pointer_shape(at), PointerShape::Usual);
        meter.levels.hear([1.5, 0.0], Instant::now());
        assert_eq!(meter.pointer_shape(at), PointerShape::Hand);
    }
}
