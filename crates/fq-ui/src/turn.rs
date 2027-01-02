//! Controls that something other than the pointer and the keys can turn, such as a knob on a
//! music keyboard. [`Dial`](crate::dial::Dial), [`Slider`](crate::slider::Slider) and
//! [`Fader`](crate::fader::Fader) are the ones that can.

use fq_gfx::{Primitive, Rect, Scene};

use crate::{look::Theme, tree::Action};

/// How wide the mark of a linked control is.
const MARK: f32 = 5.0;

/// Whether a line of automation moves a control during the song.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Moves {
    /// It has no line.
    #[default]
    No,
    /// Its line moves it.
    Line,
    /// It was moved by hand, so its line waits.
    Paused,
}

pub trait Turn {
    /// Shows this value without reporting it. Returns whether that is a change.
    fn show(&mut self, value: f64) -> bool;
    /// Shows whether a line moves it. Returns whether that is a change.
    fn set_moves(&mut self, moves: Moves) -> bool;
    /// How far along its range the value is, from 0 to 1.
    fn place(&self) -> f64;
    /// Moves to this far along the range. Returns what the control would have reported if
    /// someone had done this to it, or `None` if nothing changed or it cannot be moved.
    fn turn_to(&mut self, place: f64) -> Option<Action>;
    /// Shows or hides the mark that a knob is linked. Returns whether that is a change.
    fn set_linked(&mut self, linked: bool) -> bool;
}

/// A dot in the top right corner of a linked control.
pub(crate) fn mark(scene: &mut Scene, theme: Theme, area: Rect) {
    let dot = Rect::new(area.x + area.w - MARK, area.y, MARK, MARK);
    scene.fill(dot, MARK / 2.0, theme.accent());
}

/// A mark in the top left corner of a control that has a line: a small rising line, or two
/// bars while the line waits. The shapes differ, so that nobody has to tell colours apart.
pub(crate) fn line_mark(scene: &mut Scene, theme: Theme, area: Rect, moves: Moves) {
    let (x, y) = (area.x, area.y);
    match moves {
        Moves::No => {}
        Moves::Line => {
            let points = [
                [x, y + 6.0],
                [x + 3.0, y + 2.0],
                [x + 5.0, y + 4.5],
                [x + 8.0, y],
            ];
            for ends in points.windows(2) {
                scene.push(Primitive::Line {
                    from: ends[0],
                    to: ends[1],
                    width: 1.5,
                    color: theme.accent(),
                });
            }
        }
        Moves::Paused => {
            for left in [0.0, 4.0] {
                scene.fill(Rect::new(x + left, y, 2.0, 7.0), 0.0, theme.text());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use fq_gfx::Primitive;

    use crate::{
        dial::{Dial, DialRange},
        fader::Fader,
        menu::{MenuButton, MenuItem},
        slider::Slider,
        testing::Fixture,
        tree::{Action, Widget},
        turn::Moves,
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

    /// How many rising strokes and upright bars are painted in the marks of lines.
    fn line_marks(f: &mut Fixture) -> (usize, usize) {
        let painted = f.painted();
        let stroke = |item: &&Primitive| {
            matches!(item, Primitive::Line { from, to, width: 1.5, .. }
                if (to[0] - from[0]).abs() <= 3.0 && (to[1] - from[1]).abs() <= 4.5)
        };
        let bar = |item: &&Primitive| matches!(item, Primitive::Quad { rect, .. } if rect.w == 2.0 && rect.h == 7.0);
        let count = |test: &dyn Fn(&&Primitive) -> bool| painted.iter().filter(test).count();
        (count(&stroke), count(&bar))
    }

    #[test]
    fn a_control_with_a_line_has_a_mark_and_another_while_it_waits() {
        let mut f = Fixture::new();
        let ids = [
            f.add(Fader::new("Volume", 0.0)),
            f.add(Slider::new("Mix", "", 0.0..=1.0, 0.1, 0.0)),
        ];
        let (none, bars) = line_marks(&mut f);
        assert_eq!((none, bars), (0, 0));
        for (place, id) in ids.into_iter().enumerate() {
            let turn = f.tree.turn(id).unwrap();
            assert!(turn.set_moves(Moves::Line));
            assert!(!turn.set_moves(Moves::Line));
            assert_eq!(line_marks(&mut f), (3, 2 * place));
            assert!(f.tree.turn(id).unwrap().set_moves(Moves::Paused));
            assert_eq!(line_marks(&mut f), (0, 2 * (place + 1)));
        }
    }

    #[test]
    fn dials_and_menus_have_the_same_marks() {
        let show = |value: f64| value.to_string();
        let (mut f, dial) = Fixture::with(Dial::new("Cutoff", CUTOFF, show, 100.0));
        let before = line_marks(&mut f);
        f.tree.turn(dial).unwrap().set_moves(Moves::Paused);
        assert_eq!(line_marks(&mut f), (before.0, 2));
        let menu = MenuButton::choice("Type", vec![MenuItem::new("Low")], Some(0));
        let (mut f, menu) = Fixture::with(menu);
        let before = line_marks(&mut f);
        let menu = f.tree.get_mut::<MenuButton>(menu).unwrap();
        assert!(menu.set_moves(Moves::Paused) && !menu.set_moves(Moves::Paused));
        assert_eq!(line_marks(&mut f), (before.0, 2));
    }

    #[test]
    fn a_shown_value_is_not_reported() {
        let (mut f, id) = Fixture::with(Fader::new("Volume", 0.0));
        assert!(f.tree.turn(id).unwrap().show(-6.0));
        assert!(!f.tree.turn(id).unwrap().show(-6.0));
        assert_eq!(f.tree.get::<Fader>(id).unwrap().value(), -6.0);
    }
}
