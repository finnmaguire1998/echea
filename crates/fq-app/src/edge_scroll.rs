//! Scrolling a view while something is dragged near one of its sides.

use std::time::Instant;

/// How close to a side of the view something can be dragged before the view scrolls.
const ZONE: f32 = 24.0;
/// Points a second, for each point past the edge of that zone.
const SPEED: f32 = 12.0;
const FASTEST: f32 = 2_400.0;
/// The longest that one step of scrolling counts, after a pause.
const LONGEST_STEP: f32 = 0.05;

/// How fast a pointer at `x`, in a view this wide, asks to scroll towards the left side and
/// towards the right one, in points a second. 0 for a side that it is not near.
pub fn speeds(x: f32, width: f32) -> [f32; 2] {
    [ZONE - x, x - (width - ZONE)].map(|past| (past * SPEED).clamp(0.0, FASTEST))
}

/// How long this step of scrolling counts, in seconds. The first step counts nothing.
/// `scrolled_at` is when the view last scrolled during the drag.
pub fn step(scrolled_at: &mut Option<Instant>, now: Instant) -> f32 {
    let since = scrolled_at.replace(now);
    since.map_or(0.0, |then| {
        now.saturating_duration_since(then)
            .as_secs_f32()
            .min(LONGEST_STEP)
    })
}
