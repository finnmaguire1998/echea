//! Controls that something other than the pointer and the keys can turn, such as a knob on a
//! music keyboard. [`Dial`](crate::dial::Dial), [`Slider`](crate::slider::Slider) and
//! [`Fader`](crate::fader::Fader) are the ones that can.

use fq_gfx::{Rect, Scene};

use crate::{look::Theme, tree::Action};

/// How wide the mark of a linked control is.
const MARK: f32 = 5.0;

pub trait Turn {
    /// How far along its range the value is, from 0 to 1.
    fn place(&self) -> f64;
    /// How far along a turn starts from. It differs from [`place`](Self::place) while the
    /// control is still on the way to its value.
    fn turns_from(&self) -> f64 {
        self.place()
    }
    /// Moves to this far along the range. Returns what the control would have reported if
    /// someone had done this to it, or `None` if nothing changed or it cannot be moved.
    fn turn_to(&mut self, place: f64) -> Option<Action>;
    /// Moves by this many arrow-key steps up, or down if negative, and returns what
    /// [`turn_to`](Self::turn_to) would.
    fn step(&mut self, steps: i32) -> Option<Action>;
    /// Shows or hides the mark that a knob is linked. Returns whether that is a change.
    fn set_linked(&mut self, linked: bool) -> bool;
    /// The value itself, which is not rounded as the one on screen may be.
    fn number(&self) -> f64;
    /// The value as the control shows it.
    fn words(&self) -> String;
    /// The lowest and highest values.
    fn ends(&self) -> (f64, f64);
    /// The value that it returns to, if it has one.
    fn usual(&self) -> Option<f64>;
    /// Moves to this value, or the nearest that it can have. Reports as
    /// [`turn_to`](Self::turn_to) does.
    fn put(&mut self, value: f64) -> Option<Action>;
    /// One press of an arrow key up or down, or a tenth of one with `fine` where there is
    /// anything finer. Reports as [`turn_to`](Self::turn_to) does.
    fn notch(&mut self, up: bool, fine: bool) -> Option<Action>;
    /// Whether it can be moved.
    fn can_turn(&self) -> bool {
        true
    }
}

/// A dot in the top right corner of a linked control.
pub(crate) fn mark(scene: &mut Scene, theme: Theme, area: Rect) {
    let dot = Rect::new(area.x + area.w - MARK, area.y, MARK, MARK);
    scene.fill(dot, MARK / 2.0, theme.accent());
}

#[cfg(test)]
mod tests {
    use fq_gfx::Primitive;

    use crate::{
        dial::{Dial, DialRange},
        fader::Fader,
        slider::Slider,
        testing::Fixture,
        tree::{Action, Widget},
    };

    const CUTOFF: DialRange = DialRange {
        min: 20.0,
        max: 20_000.0,
        default: 2_000.0,
        exponential: true,
        whole: false,
    };

    /// Turns a control to both ends and the middle, and checks what it reports.
    fn turns(control: impl Widget, [low, middle, high]: [f64; 3]) {
        let (mut f, id) = Fixture::with(control);
        let turn = f.tree.turn(id).expect("it can be turned");
        assert_eq!(turn.turn_to(0.0), Some(Action::ValueChanged(low)));
        assert_eq!(turn.place(), 0.0);
        assert_eq!(turn.turn_to(0.0), None, "it is there already");
        let Some(Action::ValueChanged(value)) = turn.turn_to(0.5) else {
            panic!("it moves");
        };
        assert!((value - middle).abs() < 0.5, "{value} is not {middle}");
        assert!((turn.place() - 0.5).abs() < 0.01);
        assert_eq!(turn.turn_to(1.0), Some(Action::ValueChanged(high)));
        assert_eq!(turn.place(), 1.0);
    }

    #[test]
    fn dials_sliders_and_faders_turn() {
        let show = |value: f64| value.to_string();
        turns(
            Dial::new("Cutoff", CUTOFF, show, 100.0),
            [20.0, 632.5, 20_000.0],
        );
        turns(
            Slider::new("Pan", "", -100.0..=100.0, 1.0, 20.0),
            [-100.0, 0.0, 100.0],
        );
        // A fader has more room near the top.
        turns(Fader::new("Volume", 0.0), [-60.0, -13.3, 6.0]);
    }

    #[test]
    fn a_disabled_slider_does_not_turn() {
        let mut slider = Slider::new("Pan", "", -100.0..=100.0, 1.0, 20.0);
        slider.set_disabled(true);
        let (mut f, id) = Fixture::with(slider);
        assert_eq!(f.tree.turn(id).unwrap().turn_to(0.0), None);
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), 20.0);
    }

    #[test]
    fn a_linked_control_has_a_dot() {
        let dots = |f: &mut Fixture| {
            let painted = f.painted();
            let dot = |item: &&Primitive| matches!(item, Primitive::Quad { rect, .. } if rect.w == 5.0 && rect.h == 5.0);
            painted.iter().filter(dot).count()
        };
        let show = |value: f64| value.to_string();
        let controls = [
            |f: &mut Fixture| f.add(Fader::new("Volume", 0.0)),
            |f: &mut Fixture| f.add(Slider::new("Mix", "", 0.0..=1.0, 0.1, 0.0)),
        ];
        let mut f = Fixture::new();
        let dial = f.add(Dial::new("Cutoff", CUTOFF, show, 100.0));
        let mut ids = vec![dial];
        ids.extend(controls.map(|add| add(&mut f)));
        assert_eq!(dots(&mut f), 0);
        for (linked, id) in ids.into_iter().enumerate() {
            assert!(f.tree.turn(id).unwrap().set_linked(true));
            assert!(!f.tree.turn(id).unwrap().set_linked(true));
            assert_eq!(dots(&mut f), linked + 1);
        }
    }
}
