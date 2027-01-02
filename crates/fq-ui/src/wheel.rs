//! Whether scrolling turns what is under the pointer, or scrolls what holds it.
//!
//! Scrolling turns a control only if it began there after the pointer had rested on it, so
//! that a panel keeps scrolling while its controls pass under the pointer. What the
//! scrolling began on keeps it until it ends.

use std::time::{Duration, Instant};

use crate::tree::WidgetId;

/// How long the pointer rests on a control before scrolling turns it.
const REST: Duration = Duration::from_millis(333);
/// A pause this long ends the scrolling of fingers.
const GAP: Duration = Duration::from_millis(250);
/// The notches of a wheel can be further apart.
const WHEEL_GAP: Duration = Duration::from_secs(1);
/// A pointer that moves less than this is resting, in points.
const STILL: f32 = 3.0;
/// How far to scroll for the whole range, in points.
const TRAVEL: f64 = 600.0;
/// How much finer it is with Shift.
const FINE: f64 = 10.0;

/// What is scrolling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollKind {
    /// Notches of a mouse wheel.
    Wheel,
    /// Fingers on a trackpad or on a mouse that feels them.
    #[default]
    Fingers,
    /// What carries on by itself after the fingers have left.
    Glide,
}

/// Where scrolling is from, which its distances do not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollSource {
    pub kind: ScrollKind,
    /// The Mac's natural scrolling is on, so what shows moves the way the fingers do.
    pub natural: bool,
    /// Shift is held, for finer steps.
    pub fine: bool,
}

impl Default for ScrollSource {
    fn default() -> Self {
        Self {
            kind: ScrollKind::default(),
            natural: true,
            fine: false,
        }
    }
}

impl ScrollSource {
    /// The part of a range that scrolling this far is.
    pub(crate) fn part(self, distance: f32) -> f64 {
        let travel = if self.fine { TRAVEL * FINE } else { TRAVEL };
        f64::from(distance) / travel
    }
}

/// Where a turn has got to.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    /// What was last asked for, which a control that moves in steps may only be near.
    wanted: f64,
    /// Where that left it.
    left: f64,
}

impl Place {
    /// Where to carry on from, for a control that is now at `place`.
    pub(crate) fn asked(self, place: f64) -> f64 {
        if place == self.left {
            self.wanted
        } else {
            place
        }
    }
}

/// Scrolling that has not ended.
struct Gesture {
    last: Instant,
    /// Something else happened, so the fingers' next move starts afresh.
    interrupted: bool,
    /// The control that it turns, if it does.
    turning: Option<(WidgetId, Place)>,
}

#[derive(Default)]
pub(crate) struct Scrolling {
    /// Scrolling turns controls.
    pub on: bool,
    pub source: ScrollSource,
    /// What the pointer rests on, where, and since when. After scrolling something else,
    /// whatever has come under the pointer.
    resting: Option<(Option<WidgetId>, [f32; 2], Instant)>,
    gesture: Option<Gesture>,
}

impl Scrolling {
    /// The pointer is here, over this.
    pub fn pointed(&mut self, over: Option<WidgetId>, point: [f32; 2], now: Instant) {
        let moved = self.resting.is_none_or(|(on, from, _)| {
            let far = (point[0] - from[0]).hypot(point[1] - from[1]) > STILL;
            far || on.is_some_and(|on| Some(on) != over)
        });
        if moved {
            self.resting = Some((over, point, now));
            self.interrupt();
        }
    }

    pub fn interrupt(&mut self) {
        if let Some(gesture) = &mut self.gesture {
            gesture.interrupted = true;
        }
    }

    /// Whether this scrolling is the start of a new one.
    pub fn begins(&self, now: Instant) -> bool {
        // A glide carries on what came before it.
        if self.source.kind == ScrollKind::Glide {
            return false;
        }
        let gap = match self.source.kind {
            ScrollKind::Wheel => WHEEL_GAP,
            _ => GAP,
        };
        self.gesture
            .as_ref()
            .is_none_or(|g| g.interrupted || now.saturating_duration_since(g.last) >= gap)
    }

    /// Whether scrolling this way may turn this control, as far as the pointer goes.
    pub fn claims(&self, id: WidgetId, [x, y]: [f32; 2], now: Instant) -> bool {
        // Sideways scrolling is for what holds the control. A Mac turns a wheel's notches
        // sideways while Shift is held.
        let upright = self.source.fine || y.abs() >= x.abs();
        let rested = self.resting.is_some_and(|(on, _, since)| {
            on.is_none_or(|on| on == id) && now.saturating_duration_since(since) >= REST
        });
        self.on && upright && rested
    }

    pub fn start(&mut self, claimed: Option<(WidgetId, f64)>, now: Instant) {
        let turning = claimed.map(|(id, place)| {
            let place = Place {
                wanted: place,
                left: place,
            };
            (id, place)
        });
        self.gesture = Some(Gesture {
            last: now,
            interrupted: false,
            turning,
        });
    }

    /// The control that this scrolling turns. If it is none, whatever scrolls instead
    /// moves what is under the pointer, which then has to be rested on again.
    pub fn turning(&mut self, now: Instant) -> Option<(WidgetId, Place)> {
        let turning = self.gesture.as_mut().and_then(|gesture| {
            gesture.last = now;
            gesture.turning
        });
        if turning.is_none()
            && let Some((on, _, since)) = &mut self.resting
        {
            (*on, *since) = (None, now);
        }
        turning.filter(|_| self.on)
    }

    pub fn left(&mut self, wanted: f64, left: f64) {
        if let Some((_, place)) = self.gesture.as_mut().and_then(|g| g.turning.as_mut()) {
            *place = Place { wanted, left };
        }
    }

    /// How far up the fingers or the wheel went.
    pub fn upward(&self, [x, y]: [f32; 2]) -> f32 {
        let along = if y == 0.0 && self.source.fine { x } else { y };
        // Positive distances show what is further down, which is what fingers that move
        // up do with natural scrolling.
        if self.source.natural { along } else { -along }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::{
        dial::{Dial, DialRange},
        fader::Fader,
        number::NumberField,
        scroll::ScrollArea,
        slider::Slider,
        testing::Fixture,
        tree::{Action, Outcome, Tree, Widget},
    };

    const RANGE: DialRange = DialRange {
        min: 0.0,
        max: 100.0,
        default: 0.0,
        exponential: false,
        whole: false,
    };

    fn dial() -> Dial {
        Dial::new("Cutoff", RANGE, |v| format!("{v}"), 50.0).about("Brightness.")
    }

    /// A window with one control, a clock and scrolling turned on.
    struct Turning {
        f: Fixture,
        id: WidgetId,
        now: Instant,
    }

    impl Turning {
        fn with(control: impl Widget) -> Self {
            let (mut f, id) = Fixture::with(control);
            f.tree.set_scroll_turns(true);
            let now = Instant::now();
            f.tree.set_clock(now);
            Self { f, id, now }
        }

        fn wait(&mut self, millis: u64) {
            self.now += Duration::from_millis(millis);
            self.f.tree.set_clock(self.now);
        }

        fn source(&mut self, kind: ScrollKind, natural: bool, fine: bool) {
            self.f.tree.set_scroll_source(ScrollSource {
                kind,
                natural,
                fine,
            });
        }

        fn middle(&self) -> [f32; 2] {
            let rect = self.f.tree.rect(self.id);
            [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]
        }

        fn point_at(&mut self) {
            let point = self.middle();
            self.f.send(crate::tree::Event::PointerMove { point });
        }

        /// Rests on the control, long enough.
        fn rest(&mut self) {
            self.point_at();
            self.wait(400);
        }

        fn scroll(&mut self, x: f32, y: f32) -> Outcome {
            let point = self.middle();
            self.wait(10);
            self.f.wheel(point, [x, y])
        }

        fn number(&mut self) -> f64 {
            self.f.tree.turn(self.id).expect("it turns").number()
        }
    }

    #[test]
    fn a_dial_turns_once_the_pointer_has_rested_on_it() {
        let mut t = Turning::with(dial());
        t.point_at();
        t.wait(200);
        let outcome = t.scroll(0.0, 60.0);
        assert_eq!(t.number(), 50.0, "not rested yet");
        assert_eq!(outcome.turned, None);
        t.wait(2_000);
        let outcome = t.scroll(0.0, 60.0);
        assert!((t.number() - 60.0).abs() < 1e-9, "{}", t.number());
        assert_eq!(outcome.turned, Some(t.id));
        assert_eq!(outcome.actions, [(t.id, Action::ValueChanged(t.number()))]);
        assert!(outcome.used && outcome.redraw);
    }

    #[test]
    fn the_whole_range_is_600_points_and_shift_is_ten_times_finer() {
        let mut t = Turning::with(dial());
        t.rest();
        for _ in 0..30 {
            t.scroll(0.0, -10.0);
        }
        assert!(t.number().abs() < 1e-9, "{}", t.number());
        for _ in 0..60 {
            t.scroll(0.0, 10.0);
        }
        assert_eq!(t.number(), 100.0);
        t.source(ScrollKind::Fingers, true, true);
        t.scroll(0.0, -60.0);
        assert!((t.number() - 99.0).abs() < 1e-9, "{}", t.number());
        // A Mac turns a wheel sideways while Shift is held.
        t.wait(2_000);
        t.scroll(-60.0, 0.0);
        assert!((t.number() - 98.0).abs() < 1e-9, "{}", t.number());
    }

    #[test]
    fn fingers_moving_up_turn_it_up_with_either_way_of_scrolling() {
        let mut t = Turning::with(dial());
        t.rest();
        // Without natural scrolling, fingers that move up give a negative distance.
        t.source(ScrollKind::Fingers, false, false);
        t.scroll(0.0, -60.0);
        assert!((t.number() - 60.0).abs() < 1e-9, "{}", t.number());
    }

    #[test]
    fn scrolling_a_travelling_dial_starts_from_where_the_hand_is() {
        for (kind, fine) in [(ScrollKind::Fingers, false), (ScrollKind::Wheel, true)] {
            let mut t = Turning::with(dial());
            t.f.tree.set_motion(crate::tree::Motion::Full);
            let start = Instant::now();
            t.f.tree.set_time(start);
            t.f.painted();
            let dial = t.f.tree.get_mut::<Dial>(t.id).unwrap();
            assert!(dial.travel_to(100.0));
            t.f.painted();
            t.f.tree.set_time(start + crate::motion::TRAVEL / 2);
            t.f.painted();
            t.source(kind, true, fine);
            t.rest();
            t.scroll(0.0, -6.0);
            let number = t.number();
            assert!((50.0..99.0).contains(&number), "{kind:?}: {number}");
        }
    }

    #[test]
    fn a_notch_of_a_wheel_is_an_arrow_key_press() {
        let mut t = Turning::with(dial());
        t.rest();
        t.source(ScrollKind::Wheel, true, false);
        t.scroll(0.0, 26.0);
        assert!((t.number() - 51.0).abs() < 1e-9, "{}", t.number());
        // A Mac can count one notch as a little, or as several lines.
        t.scroll(0.0, -2.6);
        t.scroll(0.0, -104.0);
        assert!((t.number() - 49.0).abs() < 1e-9, "{}", t.number());
    }

    #[test]
    fn small_moves_add_up_on_a_control_that_moves_in_steps() {
        let mut t = Turning::with(Slider::new("Pan", "", -100.0..=100.0, 1.0, 0.0));
        t.rest();
        for _ in 0..30 {
            // A sixth of a step.
            t.scroll(0.0, 0.5);
        }
        assert_eq!(t.number(), 5.0);
    }

    #[test]
    fn faders_and_number_boxes_turn() {
        let mut t = Turning::with(Fader::new("Volume", 0.0));
        t.rest();
        t.source(ScrollKind::Wheel, true, false);
        t.scroll(0.0, 26.0);
        assert_eq!(t.number(), 0.5);
        let mut t = Turning::with(NumberField::new("Tempo", " bpm", 20..=300, 120));
        t.rest();
        t.source(ScrollKind::Wheel, true, false);
        let outcome = t.scroll(0.0, -26.0);
        assert_eq!(outcome.actions, [(t.id, Action::ValueChanged(119.0))]);
    }

    #[test]
    fn a_glide_turns_nothing_and_moves_nothing_that_a_turn_began() {
        let mut t = Turning::with(dial());
        t.rest();
        t.source(ScrollKind::Glide, true, false);
        assert_eq!(t.scroll(0.0, 60.0).turned, None, "it begins nothing");
        // It moved whatever holds the dial, so the pointer rests afresh.
        t.wait(400);
        t.source(ScrollKind::Fingers, true, false);
        t.scroll(0.0, 60.0);
        t.source(ScrollKind::Glide, true, false);
        t.wait(600);
        let outcome = t.scroll(0.0, 60.0);
        assert!(outcome.used, "nothing else may scroll");
        assert!((t.number() - 60.0).abs() < 1e-9, "{}", t.number());
    }

    #[test]
    fn it_can_be_switched_off() {
        let mut t = Turning::with(dial());
        t.f.tree.set_scroll_turns(false);
        t.rest();
        assert!(!t.scroll(0.0, 60.0).used);
        assert_eq!(t.number(), 50.0);
    }

    #[test]
    fn a_disabled_slider_does_not_turn() {
        let mut slider = Slider::new("Pan", "", -100.0..=100.0, 1.0, 0.0);
        slider.set_disabled(true);
        let mut t = Turning::with(slider);
        t.rest();
        assert!(!t.scroll(0.0, 60.0).used);
    }

    #[test]
    fn the_help_of_a_dial_mentions_it_while_it_is_on() {
        for (on, expected) in [(true, true), (false, false)] {
            let mut t = Turning::with(dial());
            t.f.tree.set_scroll_turns(on);
            t.point_at();
            t.f.tree
                .update_help(Instant::now() + Duration::from_secs(1));
            t.f.layout();
            let text = t.f.tree.help_text().expect("it has help");
            assert_eq!(text.contains("Scroll to turn it."), expected, "{text}");
        }
    }

    /// A panel of dials that scrolls, with the pointer over the first.
    fn panel() -> (Fixture, WidgetId, [WidgetId; 2], Instant) {
        let mut f = Fixture::new();
        f.size.h = 150.0;
        f.tree = Tree::new(ScrollArea::new("Sound"));
        let dials = [f.add(dial()), f.add(dial())];
        for _ in 0..3 {
            f.add(dial());
        }
        f.layout();
        f.tree.set_scroll_turns(true);
        let now = Instant::now();
        f.tree.set_clock(now);
        let panel = f.tree.root();
        (f, panel, dials, now)
    }

    #[test]
    fn a_panel_keeps_scrolling_as_dials_pass_under_the_pointer() {
        let (mut f, panel, [first, second], mut now) = panel();
        // Between the edge and the dials.
        let at = |f: &Fixture, id| {
            let rect = f.tree.rect(id);
            [rect.x + rect.w / 2.0, rect.y + 40.0]
        };
        let beside = [2.0, 60.0];
        f.send(crate::tree::Event::PointerMove { point: beside });
        now += Duration::from_secs(1);
        f.tree.set_clock(now);
        let point = at(&f, first);
        f.send(crate::tree::Event::PointerMove { point });
        // The pointer has only just arrived, and the panel scrolls.
        for _ in 0..12 {
            now += Duration::from_millis(100);
            f.tree.set_clock(now);
            assert_eq!(f.wheel(point, [0.0, 8.0]).turned, None);
            f.layout();
        }
        assert_eq!(f.tree.get::<ScrollArea>(panel).unwrap().scroll(), 96.0);
        for id in [first, second] {
            assert_eq!(f.tree.get::<Dial>(id).unwrap().value(), 50.0);
        }
        // Having rested on what is there now, the next scroll turns it, and the panel
        // stays.
        now += Duration::from_millis(400);
        f.tree.set_clock(now);
        assert_eq!(f.wheel(point, [0.0, 8.0]).turned, Some(second));
        f.layout();
        assert_eq!(f.tree.get::<ScrollArea>(panel).unwrap().scroll(), 96.0);
    }

    #[test]
    fn a_panel_never_moves_while_a_dial_is_turned() {
        let (mut f, panel, [first, _], mut now) = panel();
        let rect = f.tree.rect(first);
        let point = [rect.x + rect.w / 2.0, rect.y + 40.0];
        f.send(crate::tree::Event::PointerMove { point });
        now += Duration::from_millis(400);
        f.tree.set_clock(now);
        // Past the end of the dial, and back sideways.
        for delta in [[0.0, 400.0], [0.0, 400.0], [90.0, 3.0]] {
            now += Duration::from_millis(20);
            f.tree.set_clock(now);
            assert!(f.wheel(point, delta).used);
        }
        f.layout();
        assert_eq!(f.tree.get::<ScrollArea>(panel).unwrap().scroll(), 0.0);
        assert_eq!(f.tree.get::<Dial>(first).unwrap().value(), 100.0);
    }

    #[test]
    fn fingers_that_touch_without_moving_do_not_restart_the_rest() {
        let mut t = Turning::with(dial());
        t.rest();
        assert!(!t.scroll(0.0, 0.0).used);
        assert_eq!(t.scroll(0.0, 60.0).turned, Some(t.id));
    }

    #[test]
    fn sideways_scrolling_is_not_for_a_dial() {
        let mut t = Turning::with(dial());
        t.rest();
        assert!(!t.scroll(60.0, 10.0).used);
        assert_eq!(t.number(), 50.0);
    }
}
