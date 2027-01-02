//! Values on their way from one place to another, such as a colour that fades.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::tree::WidgetId;

/// When the pointer arrives.
const FADE_IN: Duration = Duration::from_millis(120);
/// When the pointer leaves.
const FADE_OUT: Duration = Duration::from_millis(160);
/// When a press ends: long enough to notice a quick click.
const RELEASE: Duration = Duration::from_millis(240);
/// When something turns on or off.
pub const SWITCH: Duration = Duration::from_millis(160);
/// The line below the tabs.
pub const SLIDE: Duration = Duration::from_millis(200);
pub const MENU: Duration = Duration::from_millis(140);
/// When rows, cards and panels make room.
pub const REFLOW: Duration = Duration::from_millis(220);
/// When a dial or a curve travels to another sound's setting.
pub const TRAVEL: Duration = Duration::from_millis(250);
/// When the shape of a wave bends into another.
pub const BEND: Duration = Duration::from_millis(300);
/// For what must feel direct.
pub const AT_ONCE: Duration = Duration::ZERO;

/// A movement that a widget keeps for itself, for a view or for many things at once. It
/// slows down like the values of [`PaintCtx::ease`](crate::tree::PaintCtx::ease). It starts
/// at the first time that it is asked about, so that what begins between two frames is
/// first drawn where it was.
#[derive(Clone, Copy, Debug)]
pub struct Glide {
    time: Duration,
    start: Option<Instant>,
}

impl Glide {
    pub fn new(time: Duration) -> Self {
        Self { time, start: None }
    }

    /// How long it has been going.
    pub fn passed(&mut self, now: Instant) -> Duration {
        let start = *self.start.get_or_insert(now);
        now.saturating_duration_since(start)
    }

    /// How much of the way is behind it, from 0 to 1.
    pub fn progress(&mut self, now: Instant) -> f32 {
        let passed = self.passed(now);
        if passed >= self.time {
            return 1.0;
        }
        let left = 1.0 - passed.as_secs_f32() / self.time.as_secs_f32();
        1.0 - left.powi(3)
    }
}

/// How long it takes to show whether the pointer is over something.
pub fn hover(on: bool) -> Duration {
    if on { FADE_IN } else { FADE_OUT }
}

/// How long it takes to show whether something is pressed.
pub fn press(down: bool) -> Duration {
    if down { AT_ONCE } else { RELEASE }
}

/// How much of the way is done after this part of the time: fast at first, then slower.
pub fn ease_out(part: f32) -> f32 {
    1.0 - (1.0 - part.clamp(0.0, 1.0)).powi(3)
}

/// How much of `time` has passed since `start`, eased. 1 once it is over.
pub fn progress(start: Instant, time: Duration, now: Instant) -> f32 {
    let gone = now.saturating_duration_since(start);
    if gone >= time {
        return 1.0;
    }
    ease_out(gone.as_secs_f32() / time.as_secs_f32())
}

/// One value, which starts fast and slows down.
struct Moving {
    from: f32,
    target: f32,
    start: Instant,
    time: Duration,
    /// The value drawn last.
    shown: f32,
    /// Something asked for it in this frame.
    asked: bool,
}

impl Moving {
    fn still(at: f32, now: Instant) -> Self {
        Self {
            from: at,
            target: at,
            start: now,
            time: AT_ONCE,
            shown: at,
            asked: true,
        }
    }

    /// False from the moment when it arrives, whether or not that was drawn.
    fn is_moving(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) < self.time
    }

    fn at(&self, now: Instant) -> f32 {
        if !self.is_moving(now) {
            return self.target;
        }
        self.from + (self.target - self.from) * progress(self.start, self.time, now)
    }
}

/// The values of every widget, each named by its widget and a number.
#[derive(Default)]
pub(crate) struct Movements(HashMap<(WidgetId, u8), Moving>);

impl Movements {
    /// What to draw now for a value that should become `target`. One that is new is there
    /// already. Another target than before starts from the value drawn last.
    pub fn ask(&mut self, id: (WidgetId, u8), target: f32, time: Duration, now: Instant) -> f32 {
        let entry = self.0.entry(id);
        let value = entry.or_insert_with(|| Moving::still(target, now));
        if time.is_zero() || value.shown == target && value.target != target {
            *value = Moving::still(target, now);
        } else if value.target != target {
            *value = Moving {
                from: value.shown,
                target,
                start: now,
                time,
                ..*value
            };
        }
        value.asked = true;
        value.shown = value.at(now);
        value.shown
    }

    /// Moves on from `value`, as if the last frame had shown it.
    pub fn start_from(&mut self, id: (WidgetId, u8), value: f32, now: Instant) {
        self.0.insert(id, Moving::still(value, now));
    }

    /// Forgets what nothing asked for since this was last called.
    pub fn end_frame(&mut self) {
        self.0.retain(|_, value| std::mem::take(&mut value.asked));
    }

    pub fn is_moving(&self, now: Instant) -> bool {
        self.0.values().any(|value| value.is_moving(now))
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.0.len()
    }
}

/// Whole widgets on their way: drawn away from their place, or not yet solid.
#[derive(Default)]
pub(crate) struct Arrivals {
    /// How far from its place each set out, and when.
    glides: HashMap<WidgetId, ([f32; 2], Instant)>,
    /// When each began to appear.
    fades: HashMap<WidgetId, Instant>,
}

impl Arrivals {
    pub fn glide(&mut self, id: WidgetId, from: [f32; 2], now: Instant) {
        if from == [0.0; 2] {
            self.glides.remove(&id);
        } else {
            self.glides.insert(id, (from, now));
        }
    }

    pub fn fade(&mut self, id: WidgetId, now: Instant) {
        self.fades.insert(id, now);
    }

    pub fn end_fade(&mut self, id: WidgetId) {
        self.fades.remove(&id);
    }

    /// How far from its place to draw it now.
    pub fn offset(&self, id: WidgetId, now: Instant) -> [f32; 2] {
        self.glides.get(&id).map_or([0.0; 2], |(from, start)| {
            let left = 1.0 - progress(*start, REFLOW, now);
            from.map(|distance| distance * left)
        })
    }

    /// How solid to draw it now.
    pub fn opacity(&self, id: WidgetId, now: Instant) -> f32 {
        let start = self.fades.get(&id);
        start.map_or(1.0, |start| progress(*start, REFLOW, now))
    }

    pub fn is_moving(&self, now: Instant) -> bool {
        let glides = self.glides.values().map(|(_, start)| start);
        let mut starts = glides.chain(self.fades.values());
        starts.any(|start| now.saturating_duration_since(*start) < REFLOW)
    }

    /// Forgets what has arrived.
    pub fn end_arrived(&mut self, now: Instant) {
        let going = |start: Instant| now.saturating_duration_since(start) < REFLOW;
        self.glides.retain(|_, (_, start)| going(*start));
        self.fades.retain(|_, start| going(*start));
    }

    pub fn clear(&mut self) {
        self.glides.clear();
        self.fades.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: (WidgetId, u8) = (WidgetId(1), 0);
    const TIME: Duration = Duration::from_millis(100);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// A value at 0 that has just been sent to 1.
    fn started() -> (Movements, Instant) {
        let (mut values, start) = (Movements::default(), Instant::now());
        assert_eq!(values.ask(ID, 0.0, TIME, start), 0.0);
        assert_eq!(values.ask(ID, 1.0, TIME, start), 0.0);
        (values, start)
    }

    #[test]
    fn a_glide_starts_when_first_asked_and_ends_exactly() {
        let (mut glide, start) = (Glide::new(TIME), Instant::now());
        assert_eq!(glide.progress(start + ms(500)), 0.0);
        let halfway = glide.progress(start + ms(550));
        assert!((halfway - 0.875).abs() < 1e-5, "{halfway}");
        assert_eq!(glide.progress(start + ms(600)), 1.0);
        assert_eq!(glide.passed(start + ms(900)), ms(400));
        assert_eq!(Glide::new(AT_ONCE).progress(start), 1.0);
    }

    #[test]
    fn a_new_value_is_at_its_target() {
        let (mut values, now) = (Movements::default(), Instant::now());
        assert_eq!(values.ask(ID, 7.0, TIME, now), 7.0);
        assert!(!values.is_moving(now));
        // Each part of each widget is a value of its own.
        assert_eq!(values.ask((ID.0, 1), 3.0, TIME, now), 3.0);
        assert_eq!(values.ask((WidgetId(2), 0), 4.0, TIME, now), 4.0);
        assert_eq!(values.ask(ID, 7.0, TIME, now), 7.0);
    }

    #[test]
    fn it_slows_down_and_ends_exactly_on_its_target() {
        for [from, to] in [[0.0, 1.0], [1.0, 0.0], [-3.3, 120.7]] {
            let (mut values, start) = (Movements::default(), Instant::now());
            values.ask(ID, from, TIME, start);
            let mut last = values.ask(ID, to, TIME, start);
            assert_eq!(last, from);
            let mut last_step = f32::INFINITY;
            for i in 1..10 {
                let value = values.ask(ID, to, TIME, start + ms(i * 10));
                let step = (value - last) / (to - from);
                assert!(step > 0.0 && step < last_step, "{step} after {last_step}");
                assert!((value - from) / (to - from) < 1.0);
                (last, last_step) = (value, step);
            }
            assert_eq!(values.ask(ID, to, TIME, start + TIME), to);
            assert_eq!(values.ask(ID, to, TIME, start + ms(5_000)), to);
        }
    }

    #[test]
    fn halfway_through_the_time_most_of_the_way_is_done() {
        let (mut values, start) = started();
        let value = values.ask(ID, 1.0, TIME, start + ms(50));
        assert!((value - 0.875).abs() < 1e-5, "{value}");
    }

    #[test]
    fn a_new_target_starts_from_where_it_is() {
        let (mut values, start) = started();
        let turn = start + ms(30);
        let there = values.ask(ID, 1.0, TIME, turn);
        assert_eq!(values.ask(ID, 0.0, FADE_OUT, turn), there);
        let later = values.ask(ID, 0.0, FADE_OUT, turn + ms(10));
        assert!(later < there && later > 0.0);
        // It gets all of the new time.
        assert!(values.is_moving(turn + FADE_OUT - ms(1)));
        assert_eq!(values.ask(ID, 0.0, FADE_OUT, turn + FADE_OUT), 0.0);
        assert!(!values.is_moving(turn + FADE_OUT));
    }

    #[test]
    fn turning_back_before_anything_moved_is_no_movement() {
        let (mut values, start) = started();
        assert_eq!(values.ask(ID, 0.0, TIME, start), 0.0);
        assert!(!values.is_moving(start));
    }

    #[test]
    fn no_time_means_at_once_even_during_a_movement() {
        let (mut values, start) = started();
        let turn = start + ms(30);
        values.ask(ID, 1.0, TIME, turn);
        assert_eq!(values.ask(ID, 1.0, AT_ONCE, turn), 1.0);
        assert!(!values.is_moving(turn));
    }

    #[test]
    fn time_that_stands_still_or_goes_backwards_is_safe() {
        let (mut values, start) = started();
        let there = values.ask(ID, 1.0, TIME, start + ms(50));
        assert_eq!(values.ask(ID, 1.0, TIME, start + ms(50)), there);
        let earlier = start.checked_sub(ms(50)).unwrap_or(start);
        assert_eq!(values.ask(ID, 1.0, TIME, earlier), 0.0);
        assert_eq!(values.ask(ID, 1.0, TIME, start + TIME), 1.0);
    }

    #[test]
    fn it_stops_moving_by_the_clock_without_more_frames() {
        let (values, start) = started();
        assert!(values.is_moving(start));
        assert!(values.is_moving(start + TIME - ms(1)));
        assert!(!values.is_moving(start + TIME));
    }

    #[test]
    fn a_value_that_nothing_asked_for_is_forgotten() {
        let (mut values, start) = started();
        values.end_frame();
        assert_eq!(values.count(), 1);
        values.end_frame();
        assert_eq!(values.count(), 0);
        assert!(!values.is_moving(start));
        assert_eq!(values.ask(ID, 5.0, TIME, start), 5.0);
    }
}
