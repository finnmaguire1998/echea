//! The meter down the right side of a card: how loud the sound is after that device.

use std::time::{Duration, Instant};

use fq_engine::meter::Peak;
use fq_gfx::{Rect, Scene};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, PointerShape, Pointing, Size, Widget},
};

/// The room a meter takes, which is inside the padding of a card.
pub const WIDTH: f32 = 12.0;
/// Of the bar for one side.
const BAR: f32 = 3.0;
const GAP: f32 = 2.0;
/// The mark that stays after the sound has reached full level.
const MARK: f32 = 5.0;
/// The bottom of the meter. Anything quieter shows nothing.
const QUIETEST_DB: f32 = -48.0;
/// How fast a bar comes down.
const FALL_DB_PER_SECOND: f32 = 40.0;
/// After a longer wait, a bar falls as if it had been this long.
const LONGEST_WAIT: Duration = Duration::from_millis(100);

pub struct Level {
    /// Left and right, where 1 is full level.
    shown: [f32; 2],
    /// Full level was reached, and nobody has pressed the meter since.
    marked: bool,
    since: Option<Instant>,
    /// Knows when it is pressed.
    button: Button,
}

impl Default for Level {
    fn default() -> Self {
        Self {
            shown: [0.0; 2],
            marked: false,
            since: None,
            button: Button::new("Level"),
        }
    }
}

/// How far up the meter a level reaches, from 0 to 1.
fn height(level: f32) -> f32 {
    ((20.0 * level.log10() - QUIETEST_DB) / -QUIETEST_DB).clamp(0.0, 1.0)
}

impl Level {
    /// Takes in what was heard since the last time, and lets the bars fall. Returns whether
    /// anything changed.
    pub fn hear(&mut self, peak: Peak, now: Instant) -> bool {
        let passed = self.since.map_or(Duration::ZERO, |since| {
            now.saturating_duration_since(since).min(LONGEST_WAIT)
        });
        self.since = Some(now);
        let kept = 10f32.powf(-FALL_DB_PER_SECOND * passed.as_secs_f32() / 20.0);
        let before = (self.shown, self.marked);
        for (shown, heard) in self.shown.iter_mut().zip([peak.left, peak.right]) {
            let level = (*shown * kept).max(heard);
            *shown = if height(level) > 0.0 { level } else { 0.0 };
        }
        self.marked |= peak.left >= 1.0 || peak.right >= 1.0;
        before != (self.shown, self.marked)
    }

    /// Whether a bar is still up, so that it has to come down.
    pub fn is_up(&self) -> bool {
        self.shown != [0.0; 2]
    }

    /// Puts the bars down, and keeps the mark. Returns whether that is a change.
    pub fn rest(&mut self) -> bool {
        self.since = None;
        std::mem::replace(&mut self.shown, [0.0; 2]) != [0.0; 2]
    }

    /// Forgets everything, such as for another effect.
    pub fn clear(&mut self) {
        self.rest();
        self.marked = false;
    }

    /// Removes the mark.
    pub fn unmark(&mut self) {
        self.marked = false;
    }

    #[cfg(test)]
    pub fn shown(&self) -> ([f32; 2], bool) {
        (self.shown, self.marked)
    }
}

impl Widget for Level {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        // There is only something to press while it is marked.
        if self.marked {
            ctx.accept_focus();
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.marked {
            self.button.event(ctx, event)
        } else {
            Handled::No
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let left = area.x + (area.w - 2.0 * BAR - GAP) / 2.0;
        for (side, level) in self.shown.into_iter().enumerate() {
            let x = left + side as f32 * (BAR + GAP);
            let bar = Rect::new(x, area.y, BAR, area.h);
            scene.fill(bar, BAR / 2.0, theme.slider_track());
            let up = area.h * height(level);
            if up > 0.0 {
                let color = if level >= 1.0 {
                    theme.recording()
                } else {
                    theme.accent()
                };
                let part = Rect::new(x, area.y + area.h - up, BAR, up);
                scene.fill(part, BAR / 2.0, color);
            }
        }
        if self.marked {
            let mark = Rect::new(left, area.y, 2.0 * BAR + GAP, MARK);
            scene.fill(mark, 1.0, theme.recording());
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.marked {
            self.button.pointer_shape(at)
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(left: f32, right: f32) -> Peak {
        Peak { left, right }
    }

    #[test]
    fn a_bar_rises_at_once_and_falls_slowly_to_nothing() {
        let mut level = Level::default();
        let start = Instant::now();
        assert!(level.hear(peak(0.5, 0.25), start));
        assert_eq!(level.shown(), ([0.5, 0.25], false));
        // 40 dB a second is 4 dB in a tenth.
        assert!(level.hear(Peak::default(), start + LONGEST_WAIT));
        let [left, right] = level.shown().0;
        assert!((20.0 * (left / 0.5).log10() + 4.0).abs() < 0.01, "{left}");
        assert!(right < left);
        let later = (2..40).map(|i| start + i * LONGEST_WAIT);
        later.for_each(|now| {
            level.hear(Peak::default(), now);
        });
        assert!(!level.is_up());
        assert!(!level.hear(Peak::default(), start + 41 * LONGEST_WAIT));
    }

    #[test]
    fn full_level_stays_marked_until_it_is_cleared() {
        let mut level = Level::default();
        let now = Instant::now();
        level.hear(peak(0.999, 0.0), now);
        assert!(!level.shown().1);
        level.hear(peak(0.0, 1.0), now);
        assert!(level.shown().1);
        assert!(level.rest());
        assert_eq!(level.shown(), ([0.0; 2], true));
        level.unmark();
        assert!(!level.shown().1);
    }

    #[test]
    fn the_height_is_in_decibels() {
        assert_eq!(height(1.0), 1.0);
        assert_eq!(height(2.0), 1.0);
        assert_eq!(height(0.0), 0.0);
        assert!((height(10f32.powf(-24.0 / 20.0)) - 0.5).abs() < 1e-5);
    }
}
