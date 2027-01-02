//! A whole number to drag, step or type.

use std::ops::RangeInclusive;

use fq_gfx::{Primitive, Rect, Scene, TextLayout};

use crate::{
    look, motion,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
    turn::Turn,
};

/// Its box, which moves by itself.
const OVER: u8 = 0;
/// How far to drag for each step, in points.
const STEP: f32 = 2.0;
/// Moving less than this is still a click.
const DRAG_START: f32 = 3.0;
/// Page Up and Page Down move this many steps.
const PAGE: i64 = 10;

/// A whole number to drag sideways, step with the keys, or type. Never negative.
/// Sends [`Action::ValueChanged`].
pub struct NumberField {
    label: String,
    unit: String,
    range: RangeInclusive<u32>,
    value: u32,
    width: Option<f32>,
    /// Digits typed and not yet applied.
    typing: Option<String>,
    /// Nothing has been typed yet, so the old number still shows.
    highlighted: bool,
    press: Option<Press>,
    shaped_number: Option<TextLayout>,
    shaped_unit: Option<TextLayout>,
}

/// The mouse button is down.
#[derive(Clone, Copy)]
struct Press {
    x: f32,
    /// The number when it went down.
    value: u32,
    dragging: bool,
}

impl NumberField {
    /// `unit` follows the number, such as `" bpm"`.
    ///
    /// # Panics
    ///
    /// If the range runs backwards.
    pub fn new(
        label: impl Into<String>,
        unit: impl Into<String>,
        range: RangeInclusive<u32>,
        value: u32,
    ) -> Self {
        assert!(range.start() <= range.end(), "a range must run forwards");
        Self {
            label: label.into(),
            unit: unit.into(),
            value: value.clamp(*range.start(), *range.end()),
            range,
            width: None,
            typing: None,
            highlighted: false,
            press: None,
            shaped_number: None,
            shaped_unit: None,
        }
    }

    /// Fixes the width, so that nothing moves when the number changes.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn value(&self) -> u32 {
        self.value
    }

    /// Changes the number without reporting it, and forgets unfinished typing.
    /// Limits it to the range.
    pub fn set_value(&mut self, value: u32) {
        self.value = value.clamp(*self.range.start(), *self.range.end());
        self.typing = None;
        self.shaped_number = None;
    }

    /// What has been typed and not yet applied.
    pub fn typing(&self) -> Option<&str> {
        self.typing.as_deref()
    }

    fn start_typing(&mut self, ctx: &mut EventCtx) {
        self.typing = Some(String::new());
        self.highlighted = true;
        self.shaped_number = None;
        ctx.redraw();
    }

    /// Adds the digits in some text. Starts typing if there are any.
    fn insert(&mut self, text: &str, ctx: &mut EventCtx) {
        let longest = self.range.end().to_string().len();
        for digit in text.chars().filter(char::is_ascii_digit) {
            let typed = self.typing.get_or_insert_default();
            if typed.len() < longest {
                typed.push(digit);
            }
            self.highlighted = false;
            self.shaped_number = None;
            ctx.redraw();
        }
    }

    /// Stops typing. Returns the number typed, if any.
    fn stop_typing(&mut self, ctx: &mut EventCtx) -> Option<u32> {
        let typed = self.typing.take()?;
        self.shaped_number = None;
        ctx.redraw();
        typed.parse().ok()
    }

    fn change(&mut self, value: u32, ctx: &mut EventCtx) {
        let before = self.value;
        self.set_value(value);
        if self.value != before {
            ctx.emit(Action::ValueChanged(self.value.into()));
        }
    }

    fn apply_typed(&mut self, ctx: &mut EventCtx) {
        if let Some(value) = self.stop_typing(ctx) {
            self.change(value, ctx);
        }
    }

    /// The number some steps away, within the range.
    fn steps_from(&self, value: u32, steps: i64) -> u32 {
        let (min, max) = (*self.range.start(), *self.range.end());
        let value = i64::from(value).saturating_add(steps);
        value.clamp(min.into(), max.into()) as u32
    }

    fn drag_to(&mut self, x: f32, ctx: &mut EventCtx) {
        let Some(press) = &mut self.press else { return };
        let distance = x - press.x;
        press.dragging |= distance.abs() >= DRAG_START;
        let Press {
            value, dragging, ..
        } = *press;
        if dragging {
            let value = self.steps_from(value, (distance / STEP) as i64);
            self.change(value, ctx);
        }
    }

    fn key(&mut self, key: Key, repeat: bool, ctx: &mut EventCtx) -> Handled {
        let steps = match key {
            Key::Up | Key::Right => 1,
            Key::Down | Key::Left => -1,
            Key::PageUp => PAGE,
            Key::PageDown => -PAGE,
            Key::Home => i64::MIN,
            Key::End => i64::MAX,
            Key::Enter => {
                // The key may still be held from starting to type.
                if !repeat && self.typing.is_some() {
                    self.apply_typed(ctx);
                } else if !repeat {
                    self.start_typing(ctx);
                }
                return Handled::Yes;
            }
            Key::Tab => {
                self.apply_typed(ctx);
                return Handled::No;
            }
            Key::Escape if self.typing.is_some() => {
                self.stop_typing(ctx);
                return Handled::Yes;
            }
            Key::Backspace if self.typing.is_some() => {
                self.typing.as_mut().map(String::pop);
                self.highlighted = false;
                self.shaped_number = None;
                ctx.redraw();
                return Handled::Yes;
            }
            _ => return Handled::No,
        };
        // Reported as one change, whatever was typed before.
        let typed = self.stop_typing(ctx);
        let from = typed.map_or(self.value, |value| self.steps_from(value, 0));
        self.change(self.steps_from(from, steps), ctx);
        Handled::Yes
    }
}

impl Turn for NumberField {
    fn step(&mut self, steps: i32) -> Option<Action> {
        let before = self.value;
        self.set_value(self.steps_from(before, steps.into()));
        (self.value != before).then(|| Action::ValueChanged(self.value.into()))
    }

    fn place(&self) -> f64 {
        let (min, max) = self.ends();
        // A range of a single value has no length to divide by.
        if max <= min {
            return 0.0;
        }
        (self.number() - min) / (max - min)
    }

    fn turn_to(&mut self, place: f64) -> Option<Action> {
        let (min, max) = self.ends();
        self.put(min + place * (max - min))
    }

    /// No knob can be linked to one.
    fn set_linked(&mut self, _: bool) -> bool {
        false
    }

    fn number(&self) -> f64 {
        self.value.into()
    }

    fn words(&self) -> String {
        format!("{}{}", self.value, self.unit)
    }

    fn ends(&self) -> (f64, f64) {
        ((*self.range.start()).into(), (*self.range.end()).into())
    }

    fn usual(&self) -> Option<f64> {
        None
    }

    fn put(&mut self, value: f64) -> Option<Action> {
        let before = self.value;
        // The cast keeps what is outside at the ends.
        self.set_value(value.round() as u32);
        (self.value != before).then_some(Action::ValueChanged(self.value.into()))
    }

    fn notch(&mut self, up: bool, _: bool) -> Option<Action> {
        self.put(self.number() + if up { 1.0 } else { -1.0 })
    }
}

impl Widget for NumberField {
    fn turn(&mut self) -> Option<&mut dyn Turn> {
        Some(self)
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let number = match self.typing() {
            Some(typed) if !self.highlighted => typed.to_owned(),
            _ => self.value.to_string(),
        };
        let number = self
            .shaped_number
            .get_or_insert_with(|| ctx.text.layout(&number, look::STRONG_TEXT, None));
        let unit = self
            .shaped_unit
            .get_or_insert_with(|| ctx.text.layout(&self.unit, look::STRONG_TEXT, None));
        let width = self
            .width
            .unwrap_or(number.width() + unit.width() + 2.0 * look::PADDING);
        Size::new(width.min(max.w), look::CONTROL_HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                // A click on a half-typed number leaves it as it is.
                self.press = self.typing.is_none().then_some(Press {
                    x: point[0],
                    value: self.value,
                    dragging: false,
                });
                ctx.redraw();
            }
            Event::PointerMove { point } if self.press.is_some() => self.drag_to(point[0], ctx),
            Event::PointerUp { .. } => {
                if self.press.take().is_some_and(|press| !press.dragging) {
                    self.start_typing(ctx);
                }
                ctx.redraw();
            }
            Event::PointerCancel => {
                self.press = None;
                ctx.redraw();
            }
            Event::KeyDown { modifiers, .. } if modifiers.command => {
                self.apply_typed(ctx);
                return Handled::No;
            }
            Event::KeyDown { key, repeat, .. } => return self.key(key, repeat, ctx),
            Event::Text(ref text) => self.insert(text, ctx),
            Event::FocusLost => self.apply_typed(ctx),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let used = ctx.hovered() || self.press.is_some();
        let over = ctx.ease(OVER, used.into(), motion::hover(used));
        if self.typing.is_some() {
            look::field(scene, theme, rect, ctx.focused());
        } else {
            if over > 0.0 {
                let fill = theme.control_hovered().with_opacity(over);
                scene.fill(rect, look::RADIUS, fill);
            }
            if ctx.shows_ring() {
                look::ring(scene, theme, rect, look::RADIUS);
            }
        }
        let (Some(number), Some(unit)) = (&self.shaped_number, &self.shaped_unit) else {
            return;
        };
        scene.push_clip(rect);
        let x = rect.x + (rect.w - number.width() - unit.width()) / 2.0;
        let y = rect.y + (rect.h - number.height()) / 2.0;
        match self.typing() {
            Some(_) if self.highlighted => {
                let area = Rect::new(x - 1.0, y, number.width() + 2.0, number.height());
                scene.fill(area, 0.0, theme.selection());
            }
            Some(_) => {
                let caret = Rect::new(x + number.width() + 0.5, y, 1.5, number.height());
                scene.fill(caret, 0.0, theme.accent());
            }
            None => {}
        }
        for (layout, x) in [(number, x), (unit, x + number.width())] {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [x, y],
                color: theme.text(),
            });
        }
        scene.pop_clip();
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.typing.is_some() {
            PointerShape::Text
        } else {
            PointerShape::Sideways
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::SpinButton);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        look::Theme,
        testing::{COMMAND, Fixture, NONE, actions, assert_finite},
        tree::{Motion, Outcome, WidgetId},
    };
    use std::time::{Duration, Instant};

    #[test]
    fn it_has_a_box_only_while_it_is_used() {
        for theme in Theme::ALL {
            let (mut f, id) = tempo();
            f.tree.set_theme(theme);
            f.clear_focus();
            assert_eq!(f.box_of(id), None);
            let point = f.at(id, 0.5, 0.5);
            f.move_to(point);
            assert_eq!(f.box_of(id), Some(theme.control_hovered()));
            f.down(point, 1, NONE);
            moved(&mut f, point, 200.0);
            assert_eq!(f.box_of(id), Some(theme.control_hovered()), "dragged");
            f.up([point[0] + 200.0, point[1]]);
            assert_eq!(f.box_of(id), None);
            type_in(&mut f, "9");
            assert_eq!(f.box_of(id), Some(theme.panel()), "somewhere to type");
            assert!(f.inks().iter().all(|ink| *ink == theme.text()));
        }
    }

    fn tempo() -> (Fixture, WidgetId) {
        Fixture::with(NumberField::new("Tempo", " bpm", 20..=300, 120).width(84.0))
    }

    fn field(f: &Fixture, id: WidgetId) -> &NumberField {
        f.tree.get(id).unwrap()
    }

    fn type_in(f: &mut Fixture, text: &str) {
        for digit in text.chars() {
            assert_eq!(actions(f.send(Event::Text(digit.into()))), []);
        }
    }

    fn moved(f: &mut Fixture, [x, y]: [f32; 2], by: f32) -> Outcome {
        f.send(Event::PointerMove { point: [x + by, y] })
    }

    fn changed(value: u32) -> Vec<Action> {
        vec![Action::ValueChanged(value.into())]
    }

    #[test]
    fn keys_step_it_and_stop_at_both_ends() {
        let (mut f, _) = tempo();
        for (key, value) in [
            (Key::Up, 121),
            (Key::Right, 122),
            (Key::Down, 121),
            (Key::Left, 120),
            (Key::PageUp, 130),
            (Key::PageDown, 120),
            (Key::End, 300),
        ] {
            assert_eq!(actions(f.key(key, NONE)), changed(value), "{key:?}");
        }
        for key in [Key::Up, Key::PageUp, Key::End] {
            assert_eq!(actions(f.key(key, NONE)), []);
        }
        assert_eq!(actions(f.key(Key::Home, NONE)), changed(20));
        for key in [Key::Down, Key::PageDown, Key::Home] {
            assert_eq!(actions(f.key(key, NONE)), []);
        }
    }

    #[test]
    fn dragging_sideways_changes_it() {
        let (mut f, id) = tempo();
        let start = f.at(id, 0.5, 0.5);
        f.down(start, 1, NONE);
        assert_eq!(actions(moved(&mut f, start, 2.0)), [], "still a click");
        assert_eq!(actions(moved(&mut f, start, 4.0)), changed(122));
        assert_eq!(actions(moved(&mut f, start, -40.0)), changed(100));
        // Even back where it began, this is no longer a click.
        assert_eq!(actions(moved(&mut f, start, 0.0)), changed(120));
        assert_eq!(actions(moved(&mut f, start, 5000.0)), changed(300));
        assert_eq!(actions(moved(&mut f, start, -5000.0)), changed(20));
        f.up(start);
        assert_eq!(field(&f, id).typing(), None);
        assert_eq!(actions(moved(&mut f, start, 50.0)), []);
    }

    #[test]
    fn a_cancelled_drag_keeps_the_number() {
        let (mut f, id) = tempo();
        let start = f.at(id, 0.5, 0.5);
        f.down(start, 1, NONE);
        moved(&mut f, start, 20.0);
        f.send(Event::PointerCancel);
        assert_eq!(actions(moved(&mut f, start, 50.0)), []);
        assert_eq!(field(&f, id).value(), 130);
        assert_eq!(field(&f, id).typing(), None);
    }

    #[test]
    fn a_click_or_enter_starts_typing() {
        for click in [true, false] {
            let (mut f, id) = tempo();
            if click {
                let point = f.at(id, 0.5, 0.5);
                f.down(point, 1, NONE);
                f.up(point);
            } else {
                f.key(Key::Enter, NONE);
            }
            assert_eq!(field(&f, id).typing(), Some(""));
            // Nothing typed means no change.
            assert_eq!(actions(f.key(Key::Enter, NONE)), []);
            assert_eq!(field(&f, id).typing(), None);
            assert_eq!(field(&f, id).value(), 120);
        }
    }

    #[test]
    fn typing_replaces_the_number_and_enter_applies_it() {
        let (mut f, id) = tempo();
        type_in(&mut f, "9x -5");
        assert_eq!(field(&f, id).typing(), Some("95"));
        assert_eq!(field(&f, id).value(), 120, "not applied yet");
        assert_eq!(actions(f.key(Key::Enter, NONE)), changed(95));
        assert_eq!(field(&f, id).value(), 95);
        assert_eq!(field(&f, id).typing(), None);
    }

    #[test]
    fn letters_do_not_start_typing() {
        let (mut f, id) = tempo();
        type_in(&mut f, "x ");
        assert_eq!(field(&f, id).typing(), None);
    }

    #[test]
    fn a_typed_number_is_limited() {
        for (typed, value) in [("5", 20), ("999", 300), ("2505", 250)] {
            let (mut f, _) = tempo();
            type_in(&mut f, typed);
            assert_eq!(actions(f.key(Key::Enter, NONE)), changed(value), "{typed}");
        }
    }

    #[test]
    fn backspace_removes_a_digit_or_the_whole_old_number() {
        let (mut f, id) = tempo();
        type_in(&mut f, "95");
        f.key(Key::Backspace, NONE);
        assert_eq!(field(&f, id).typing(), Some("9"));
        f.key(Key::Backspace, NONE);
        f.key(Key::Backspace, NONE);
        type_in(&mut f, "80");
        assert_eq!(actions(f.key(Key::Enter, NONE)), changed(80));
    }

    #[test]
    fn escape_forgets_what_was_typed() {
        let (mut f, id) = tempo();
        assert!(!f.key(Key::Escape, NONE).used, "for whatever contains it");
        type_in(&mut f, "95");
        let outcome = f.key(Key::Escape, NONE);
        assert!(outcome.used && outcome.redraw);
        assert_eq!(actions(outcome), []);
        assert_eq!(field(&f, id).typing(), None);
        assert_eq!(field(&f, id).value(), 120);
    }

    #[test]
    fn keys_that_step_apply_the_typed_number_first() {
        for (key, value) in [(Key::Up, 96), (Key::Left, 94), (Key::PageUp, 105)] {
            let (mut f, id) = tempo();
            type_in(&mut f, "95");
            f.key(key, NONE);
            assert_eq!(field(&f, id).value(), value);
            assert_eq!(field(&f, id).typing(), None);
        }
    }

    #[test]
    fn leaving_applies_the_typed_number() {
        let (mut f, id) = tempo();
        type_in(&mut f, "95");
        assert_eq!(actions(f.clear_focus()), changed(95));
        f.focus(id);
        type_in(&mut f, "80");
        let outcome = f.key(Key::Tab, NONE);
        assert_eq!(actions(outcome), changed(80));
    }

    #[test]
    fn a_shortcut_applies_the_typed_number_and_still_runs() {
        let (mut f, _) = tempo();
        type_in(&mut f, "95");
        let outcome = f.key(Key::Character('s'), COMMAND);
        assert!(!outcome.used);
        assert_eq!(actions(outcome), changed(95));
        assert!(!f.key(Key::Up, COMMAND).used);
    }

    #[test]
    fn holding_enter_does_not_finish_typing() {
        let (mut f, id) = tempo();
        f.key(Key::Enter, NONE);
        f.send(Event::KeyDown {
            key: Key::Enter,
            modifiers: NONE,
            repeat: true,
        });
        assert_eq!(field(&f, id).typing(), Some(""));
    }

    #[test]
    fn space_is_left_for_playing() {
        let (mut f, id) = tempo();
        assert!(!f.key(Key::Space, NONE).used);
        type_in(&mut f, "9");
        assert!(!f.key(Key::Space, NONE).used);
        assert_eq!(field(&f, id).typing(), Some("9"));
    }

    #[test]
    fn a_new_value_from_outside_ends_typing() {
        let (mut f, id) = tempo();
        type_in(&mut f, "9");
        f.tree.get_mut::<NumberField>(id).unwrap().set_value(1000);
        assert_eq!(field(&f, id).typing(), None);
        assert_eq!(field(&f, id).value(), 300);
    }

    #[test]
    fn it_keeps_its_width_and_leaves_the_input_method_off() {
        let (mut f, id) = tempo();
        for _ in 0..3 {
            assert_eq!(f.tree.rect(id).w, 84.0);
            assert_eq!(f.caret(), None);
            let mut scene = Scene::default();
            f.tree.paint(&mut scene);
            assert_finite(&scene);
            type_in(&mut f, "9");
        }
    }

    #[test]
    fn its_box_fades_under_the_pointer() {
        let (mut f, id) = Fixture::with(NumberField::new("Tempo", " bpm", 20..=300, 120));
        f.clear_focus();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        f.tree.set_motion(Motion::Full);
        f.tree.set_time(start);
        assert_eq!(f.box_of(id), None);
        let over = Theme::default().control_hovered();
        f.send(Event::PointerMove {
            point: f.at(id, 0.5, 0.5),
        });
        assert_eq!(f.box_of(id), None);
        f.tree.set_time(at(60));
        let half = f.box_of(id).expect("it has a box");
        assert!((half.0[3] - 0.875).abs() < 1e-5);
        f.tree.set_time(at(120));
        assert_eq!(f.box_of(id), Some(over));
        f.send(Event::PointerLeave);
        assert_eq!(f.box_of(id), Some(over));
        f.tree.set_time(at(280));
        assert_eq!(f.box_of(id), None);
    }
}
