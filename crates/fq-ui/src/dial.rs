//! A round control with its name above and its value below.

use std::{borrow::Cow, f32::consts::PI};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout};

use crate::{
    entry,
    help::Help,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
    turn::{self, Turn},
};

/// How far the pointer moves to cross the whole range, in points.
const TRAVEL: f64 = 200.0;
/// How much finer a drag is with Shift.
const FINE: f64 = 10.0;
/// How much of the range an arrow key, or Page Up or Down, moves.
const STEP: f64 = 0.01;
const PAGE: f64 = 0.1;
/// The pointer moves less than this and a press on the value is still a click.
const DRAG_START: f32 = 3.0;
/// The height at the bottom of a dial that a click on its value lands in.
const VALUE_LINE: f32 = 18.0;
/// The most that can be typed.
const LONGEST: usize = 12;
/// Closer to the default than this, as a part of the range, is the default.
/// Songs store fewer digits than a dial works with, so steps away and back
/// would otherwise end just beside it.
const NEAR: f64 = 1e-6;

/// The arc starts at the bottom left and runs clockwise to the bottom right.
/// Angles are in radians, clockwise from the right.
const ARC_START: f32 = 0.75 * PI;
const ARC: f32 = 1.5 * PI;
/// The thickness of the arc and of the hand.
const LINE: f32 = 1.5;

/// The sizes of a dial and what surrounds it.
struct Shape {
    size: Size,
    across: f32,
    text: fq_gfx::TextStyle,
}

const LARGE: Shape = Shape {
    size: Size::new(120.0, 92.0),
    across: 56.0,
    text: look::TEXT,
};
const SMALL: Shape = Shape {
    size: Size::new(88.0, 84.0),
    across: 40.0,
    text: look::SMALL_TEXT,
};

/// How much of a range one press of an arrow key moves, as a part of it.
pub const ARROW: f64 = STEP;

/// What a dial can be set to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DialRange {
    pub min: f64,
    pub max: f64,
    /// Where a double click returns to.
    pub default: f64,
    /// Equal turns multiply the value instead of adding to it. Needs `min`
    /// above 0.
    pub exponential: bool,
    /// Only whole numbers.
    pub whole: bool,
}

impl DialRange {
    /// How far along the range a value is, from 0 to 1.
    fn along(&self, value: f64) -> f64 {
        // A range of a single value has no length to divide by.
        if self.max <= self.min {
            return 0.0;
        }
        let along = if self.exponential {
            (value / self.min).ln() / (self.max / self.min).ln()
        } else {
            (value - self.min) / (self.max - self.min)
        };
        along.clamp(0.0, 1.0)
    }

    /// The value this far along. Both ends and the default are exact.
    fn at(&self, along: f64) -> f64 {
        if along <= 0.0 {
            self.min
        } else if along >= 1.0 {
            self.max
        } else if (along - self.along(self.default)).abs() < NEAR {
            self.default
        } else if self.exponential {
            self.min * (self.max / self.min).powf(along)
        } else {
            self.min + along * (self.max - self.min)
        }
    }

    /// The value this much of the range away from `value`, and at least 1 away if there are
    /// only whole numbers.
    pub fn stepped(&self, value: f64, part: f64) -> f64 {
        let next = self.at(self.along(value) + part);
        if self.whole && (next - value).abs() < 1.0 {
            self.nearest(value + part.signum())
        } else {
            self.nearest(next)
        }
    }

    /// The nearest value that is allowed.
    fn nearest(&self, value: f64) -> f64 {
        let value = if self.whole { value.round() } else { value };
        // Adding zero turns -0.0 into 0.0, which has no minus sign.
        value.clamp(self.min, self.max) + 0.0
    }
}

/// The value that is being typed.
struct Typing {
    text: String,
    /// The old value still shows, and typing takes its place.
    highlighted: bool,
    /// Why what was typed cannot be used.
    error: Option<String>,
}

/// Where a drag began. Every move is measured from there, so that slow
/// movements are not lost to rounding.
struct Drag {
    point: [f32; 2],
    value: f64,
    fine: bool,
}

/// A round control with its name above and its value below. Sends
/// [`Action::ValueChanged`].
///
/// Dragging up or right turns it up. A drag never makes it jump to the pointer.
pub struct Dial {
    label: String,
    /// What it does to the sound. Empty if nothing says.
    about: Cow<'static, str>,
    /// The usual name for it. Can be empty.
    also: Cow<'static, str>,
    range: DialRange,
    show: Box<dyn Fn(f64) -> String>,
    value: f64,
    shape: &'static Shape,
    faint: bool,
    /// A knob is linked to it.
    linked: bool,
    drag: Option<Drag>,
    typing: Option<Typing>,
    /// The button went down on the value, and has not moved.
    on_value: bool,
    shaped_label: Option<TextLayout>,
    shaped_value: Option<TextLayout>,
}

impl Dial {
    /// `show` writes a value for people to read, such as "2.5 kHz".
    ///
    /// # Panics
    ///
    /// If the range runs backwards, is not finite or does not contain its
    /// default, or if it is exponential and does not start above 0.
    pub fn new(
        label: impl Into<String>,
        range: DialRange,
        show: impl Fn(f64) -> String + 'static,
        value: f64,
    ) -> Self {
        let DialRange { min, max, .. } = range;
        assert!(
            min.is_finite() && max.is_finite() && min <= max,
            "a dial's range must be finite and run forwards, not {min} to {max}"
        );
        assert!(
            (min..=max).contains(&range.default),
            "a dial's default must be in its range, not {}",
            range.default
        );
        assert!(
            !range.exponential || min > 0.0,
            "an exponential range must start above 0, not at {min}"
        );
        let mut dial = Self {
            label: label.into(),
            about: Cow::Borrowed(""),
            also: Cow::Borrowed(""),
            range,
            show: Box::new(show),
            value: range.nearest(range.default),
            shape: &LARGE,
            faint: false,
            linked: false,
            drag: None,
            typing: None,
            on_value: false,
            shaped_label: None,
            shaped_value: None,
        };
        dial.set_value(value);
        dial
    }

    /// For the detailed controls.
    pub fn small(mut self) -> Self {
        self.shape = &SMALL;
        self
    }

    /// Explains what it does, while the pointer rests on it.
    pub fn about(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        self.about = text.into();
        self
    }

    /// Says what others usually call it, in a line of its own in the box.
    pub fn also(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        self.also = text.into();
        self
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    /// Changes the value without reporting it. Returns whether it changed.
    ///
    /// Moves to the nearest value in range, and ignores one that is not a
    /// number. A drag in progress carries on from where it began.
    pub fn set_value(&mut self, value: f64) -> bool {
        if value.is_nan() {
            return false;
        }
        let value = self.range.nearest(value);
        let changed = value != self.value;
        if changed {
            self.value = value;
            self.shaped_value = None;
        }
        changed
    }

    /// Looks faint because it does nothing at the moment. It still turns. Returns whether that
    /// is a change.
    pub fn set_faint(&mut self, faint: bool) -> bool {
        std::mem::replace(&mut self.faint, faint) != faint
    }

    /// What has been typed, and why it cannot be used, if typing.
    pub fn typing(&self) -> Option<(&str, Option<&str>)> {
        let typing = self.typing.as_ref()?;
        Some((&typing.text, typing.error.as_deref()))
    }

    fn open_typing(&mut self) {
        self.typing = Some(Typing {
            text: (self.show)(self.value),
            highlighted: true,
            error: None,
        });
        (self.shaped_label, self.shaped_value) = (None, None);
    }

    fn type_now(&mut self, ctx: &mut EventCtx) {
        self.open_typing();
        ctx.redraw();
    }

    fn relabel(&mut self, ctx: &mut EventCtx) {
        (self.shaped_label, self.shaped_value) = (None, None);
        ctx.redraw();
    }

    fn stop_typing(&mut self, ctx: &mut EventCtx) {
        if self.typing.take().is_some() {
            self.relabel(ctx);
        }
    }

    /// Uses what was typed. If it cannot be used, says why and carries on typing.
    fn apply_typed(&mut self, ctx: &mut EventCtx) {
        let Some(typing) = &mut self.typing else {
            return;
        };
        if typing.highlighted {
            return self.stop_typing(ctx);
        }
        match entry::parse(&typing.text, self.range, &*self.show) {
            Ok(value) => {
                self.stop_typing(ctx);
                self.change(value, ctx);
            }
            Err(why) => {
                typing.error = Some(why);
                self.relabel(ctx);
            }
        }
    }

    fn insert(&mut self, text: &str, ctx: &mut EventCtx) {
        let Some(typing) = &mut self.typing else {
            return;
        };
        if std::mem::take(&mut typing.highlighted) {
            typing.text.clear();
        }
        let room = LONGEST.saturating_sub(typing.text.chars().count());
        let letters = text.chars().filter(|c| !c.is_control()).take(room);
        typing.text.extend(letters);
        typing.error = None;
        self.relabel(ctx);
    }

    /// A key while typing.
    fn typing_key(&mut self, key: Key, ctx: &mut EventCtx) {
        match key {
            Key::Enter => self.apply_typed(ctx),
            Key::Escape => self.stop_typing(ctx),
            Key::Backspace => {
                if let Some(typing) = &mut self.typing {
                    if std::mem::take(&mut typing.highlighted) {
                        typing.text.clear();
                    }
                    typing.text.pop();
                    typing.error = None;
                    self.relabel(ctx);
                }
            }
            // The other keys are letters, which arrive as text.
            _ => {}
        }
    }

    /// Whether a point is on the value, below the round part.
    fn is_on_value(size: Size, point: [f32; 2]) -> bool {
        size.area().contains(point) && point[1] >= size.h - VALUE_LINE
    }

    fn change(&mut self, value: f64, ctx: &mut EventCtx) {
        if self.set_value(value) {
            ctx.emit(Action::ValueChanged(self.value));
        }
    }

    fn steps_away(&self, part: f64) -> f64 {
        self.range.stepped(self.value, part)
    }

    fn drag_to(&mut self, [x, y]: [f32; 2], ctx: &mut EventCtx) {
        let Some(drag) = &self.drag else { return };
        let distance = f64::from(x - drag.point[0]) - f64::from(y - drag.point[1]);
        let value = if distance == 0.0 {
            // Working it out again could be off by a rounding error.
            drag.value
        } else {
            let travel = if drag.fine { TRAVEL * FINE } else { TRAVEL };
            let from = self.range.along(drag.value);
            self.range.at(from + distance / travel)
        };
        self.change(value, ctx);
    }

    /// The square around the round part.
    fn circle(&self, area: Rect) -> Rect {
        let across = self.shape.across;
        Rect::new(
            area.x + (area.w - across) / 2.0,
            area.y + (self.shape.size.h - across) / 2.0,
            across,
            across,
        )
    }

    /// Draws the arc between two places along the range.
    fn arc(scene: &mut Scene, circle: Rect, [from, to]: [f32; 2], color: Color) {
        scene.push(Primitive::Arc {
            center: [circle.x + circle.w / 2.0, circle.y + circle.h / 2.0],
            radius: (circle.w - LINE) / 2.0,
            width: LINE,
            start: ARC_START + ARC * from,
            sweep: ARC * (to - from),
            color,
        });
    }
}

/// The point this far along the range, and this far from the middle.
fn on_circle(circle: Rect, radius: f32, along: f32) -> [f32; 2] {
    let (sin, cos) = (ARC_START + ARC * along).sin_cos();
    let (x, y) = (circle.x + circle.w / 2.0, circle.y + circle.h / 2.0);
    [x + radius * cos, y + radius * sin]
}

impl Turn for Dial {
    fn place(&self) -> f64 {
        self.range.along(self.value)
    }

    fn turn_to(&mut self, place: f64) -> Option<Action> {
        let value = self.range.at(place);
        self.set_value(value)
            .then_some(Action::ValueChanged(self.value))
    }

    fn set_linked(&mut self, linked: bool) -> bool {
        std::mem::replace(&mut self.linked, linked) != linked
    }

    fn start_typing(&mut self) {
        self.open_typing();
    }
}

impl Widget for Dial {
    fn turn(&mut self) -> Option<&mut dyn Turn> {
        Some(self)
    }

    fn takes_text(&self) -> bool {
        self.typing.is_some()
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let style = self.shape.text;
        if self.shaped_label.is_none() {
            let error = self
                .typing
                .as_ref()
                .and_then(|typing| typing.error.as_deref());
            let words = error.unwrap_or(&self.label);
            self.shaped_label = Some(ctx.text.layout(words, style, None));
        }
        if self.shaped_value.is_none() {
            let value = match &self.typing {
                Some(typing) if !typing.highlighted => format!("{}|", typing.text),
                _ => (self.show)(self.value),
            };
            self.shaped_value = Some(ctx.text.layout(&value, style, None));
        }
        let size = self.shape.size;
        // A long name has more room where there is any.
        let name = self.shaped_label.as_ref().map_or(0.0, TextLayout::width);
        Size::new(size.w.max(name.ceil()).min(max.w), size.h.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                // A click on the value while typing carries on.
                if clicks == 1 && self.typing.is_some() && Self::is_on_value(ctx.size(), point) {
                    return Handled::Yes;
                }
                self.stop_typing(ctx);
                self.on_value = clicks == 1 && Self::is_on_value(ctx.size(), point);
                if clicks == 2 {
                    self.drag = None;
                    self.change(self.range.default, ctx);
                } else {
                    self.drag = Some(Drag {
                        point,
                        value: self.value,
                        fine: modifiers.shift,
                    });
                }
            }
            Event::PointerMove { point } if self.drag.is_some() => {
                let from = self.drag.as_ref().map_or(point, |drag| drag.point);
                let far = (point[0] - from[0]).hypot(point[1] - from[1]);
                self.on_value &= far < DRAG_START;
                // A press on the value waits to see whether it is a click.
                if !self.on_value {
                    self.drag_to(point, ctx);
                }
            }
            Event::PointerUp { .. } if self.drag.is_some() => {
                self.drag = None;
                if std::mem::take(&mut self.on_value) {
                    self.type_now(ctx);
                }
            }
            Event::PointerCancel if self.drag.is_some() => {
                (self.drag, self.on_value) = (None, false);
            }
            // Otherwise the panel would move under the pointer.
            Event::Scroll { .. } if self.drag.is_some() => {}
            Event::Text(ref text) if self.typing.is_some() => self.insert(text, ctx),
            Event::FocusLost if self.typing.is_some() => {
                self.apply_typed(ctx);
                self.stop_typing(ctx);
            }
            Event::KeyDown { key, modifiers, .. }
                if !modifiers.command && self.typing.is_some() =>
            {
                self.typing_key(key, ctx);
            }
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat: false,
            } if modifiers == Modifiers::default() => self.type_now(ctx),
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let value = match key {
                    Key::Up | Key::Right => self.steps_away(STEP),
                    Key::Down | Key::Left => self.steps_away(-STEP),
                    Key::PageUp => self.steps_away(PAGE),
                    Key::PageDown => self.steps_away(-PAGE),
                    Key::Home => self.range.min,
                    Key::End => self.range.max,
                    _ => return Handled::No,
                };
                self.change(value, ctx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let (ink, accent) = if self.faint {
            (theme.faint_text(), theme.faint_text())
        } else {
            (theme.text(), theme.accent())
        };
        let mut text = |layout: &Option<TextLayout>, bottom: bool, color| {
            if let Some(layout) = layout {
                let spare = [rect.w - layout.width(), rect.h - layout.height()];
                let y = if bottom { spare[1] } else { 0.0 };
                scene.push(Primitive::Text {
                    layout: layout.clone(),
                    origin: [rect.x + spare[0] / 2.0, rect.y + y],
                    color,
                });
            }
        };
        text(&self.shaped_label, false, theme.faint_text());
        text(&self.shaped_value, true, ink);

        let circle = self.circle(rect);
        let along = self.range.along(self.value) as f32;
        // What is used is counted from 0 if it is possible to go either way.
        let zero = if self.range.min < 0.0 && self.range.max > 0.0 {
            self.range.along(0.0) as f32
        } else {
            0.0
        };
        Self::arc(scene, circle, [0.0, 1.0], theme.slider_track());
        if along != zero {
            let used = [along.min(zero), along.max(zero)];
            Self::arc(scene, circle, used, accent);
        }
        scene.push(Primitive::Line {
            from: on_circle(circle, circle.w * 0.15, along),
            to: on_circle(circle, circle.w * 0.33, along),
            width: LINE,
            color: ink,
        });
        if self.linked {
            turn::mark(scene, theme, rect);
        }
        if ctx.shows_ring() {
            // Close in, to stay clear of the text.
            let inner = Rect::new(
                circle.x + 2.0,
                circle.y + 2.0,
                circle.w - 4.0,
                circle.h - 4.0,
            );
            look::ring(scene, theme, inner, inner.w / 2.0);
        }
    }

    fn help(&self) -> Option<Help> {
        // Without a sentence there is nothing to add to the name on screen.
        (!self.about.is_empty() || !self.also.is_empty()).then(|| Help {
            name: self.label.clone(),
            shortcut: String::new(),
            about: self.about.clone(),
            also: self.also.clone(),
        })
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.drag.is_some() {
            PointerShape::Grabbing
        } else {
            PointerShape::Grab
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        look::Theme,
        scroll::ScrollArea,
        testing::{COMMAND, Fixture, NONE, Panel, SHIFT, actions},
        tree::{Tree, WidgetId},
    };

    const PERCENT: DialRange = DialRange {
        min: -100.0,
        max: 100.0,
        default: 0.0,
        exponential: false,
        whole: true,
    };
    const LEVEL: DialRange = DialRange {
        min: -60.0,
        max: 0.0,
        default: -6.0,
        exponential: false,
        whole: false,
    };
    const CUTOFF: DialRange = DialRange {
        min: 20.0,
        max: 20_000.0,
        default: 2_000.0,
        exponential: true,
        whole: false,
    };

    fn dial(range: DialRange) -> Dial {
        Dial::new("Dial", range, |value| value.to_string(), range.default)
    }

    #[test]
    fn a_value_can_be_typed_after_enter_or_a_click_on_it() {
        let (mut f, id) = Fixture::with(dial(PERCENT));
        f.key(Key::Tab, NONE);
        f.key(Key::Enter, NONE);
        f.send(Event::Text("-20".into()));
        let done = f.key(Key::Enter, NONE);
        assert_eq!(actions(done), [Action::ValueChanged(-20.0)]);
        assert_near(value(&f, id), -20.0);
        // Nonsense keeps it open and says why, and the value stays.
        let rect = f.tree.rect(id);
        let on_value = [rect.x + rect.w / 2.0, rect.y + rect.h - 4.0];
        f.down(on_value, 1, NONE);
        f.up(on_value);
        f.send(Event::Text("loud".into()));
        assert_eq!(actions(f.key(Key::Enter, NONE)), []);
        let dial = f.tree.get::<Dial>(id).unwrap();
        let (text, error) = dial.typing().expect("still typing");
        assert_eq!(text, "loud");
        assert!(error.is_some_and(|why| why.starts_with("Type a value")));
        f.key(Key::Escape, NONE);
        assert!(f.tree.get::<Dial>(id).unwrap().typing().is_none());
        assert_near(value(&f, id), -20.0);
    }

    #[test]
    fn a_double_click_on_the_value_puts_the_dial_back() {
        let (mut f, id) = Fixture::with(dial(LEVEL));
        let rect = f.tree.rect(id);
        let on_value = [rect.x + rect.w / 2.0, rect.y + rect.h - 4.0];
        f.tree.get_mut::<Dial>(id).unwrap().set_value(-20.0);
        f.down(on_value, 1, NONE);
        f.up(on_value);
        f.down(on_value, 2, NONE);
        f.up(on_value);
        assert_near(value(&f, id), -6.0);
        assert!(f.tree.get::<Dial>(id).unwrap().typing().is_none());
    }

    #[test]
    fn a_drag_from_the_value_turns_it_and_types_nothing() {
        let (mut f, id) = Fixture::with(dial(LEVEL));
        let rect = f.tree.rect(id);
        let from = [rect.x + rect.w / 2.0, rect.y + rect.h - 4.0];
        f.down(from, 1, NONE);
        move_to(&mut f, [from[0], from[1] - 40.0]);
        f.up([from[0], from[1] - 40.0]);
        assert!(value(&f, id) > -6.0);
        assert!(f.tree.get::<Dial>(id).unwrap().typing().is_none());
    }

    #[test]
    fn a_faint_dial_still_turns() {
        let mut f = Fixture::new();
        let id = f.add(dial(PERCENT));
        f.key(Key::Tab, NONE);
        f.key(Key::Up, NONE);
        let theme = Theme::Charcoal;
        let is_bright = |item: &Primitive| match item {
            Primitive::Arc { color, .. } | Primitive::Line { color, .. } => {
                [theme.accent(), theme.text()].contains(color)
            }
            Primitive::Text { color, .. } => *color == theme.text(),
            _ => false,
        };
        assert_eq!(f.painted().iter().filter(|item| is_bright(item)).count(), 3);
        let set = |f: &mut Fixture, faint| f.tree.get_mut::<Dial>(id).unwrap().set_faint(faint);
        assert!(set(&mut f, true));
        assert!(!set(&mut f, true));
        assert!(!f.painted().iter().any(is_bright));
        let before = value(&f, id);
        f.key(Key::Up, NONE);
        assert!(value(&f, id) > before);
    }

    fn value(f: &Fixture, id: WidgetId) -> f64 {
        f.tree.get::<Dial>(id).unwrap().value()
    }

    fn move_to(f: &mut Fixture, point: [f32; 2]) -> Vec<Action> {
        actions(f.send(Event::PointerMove { point }))
    }

    #[track_caller]
    fn assert_near(value: f64, expected: f64) {
        let off = (value - expected).abs();
        assert!(off < 1e-3, "{value} is not {expected}");
    }

    #[test]
    fn dragging_up_or_right_turns_it_up() {
        for (by, expected) in [
            ([0.0, -50.0], 50.0),
            ([50.0, 0.0], 50.0),
            ([25.0, -25.0], 50.0),
            ([0.0, 50.0], -50.0),
            ([-50.0, 0.0], -50.0),
            ([50.0, 50.0], 0.0),
            // Past either end.
            ([0.0, -500.0], 100.0),
            ([0.0, 500.0], -100.0),
        ] {
            let (mut f, id) = Fixture::with(dial(PERCENT));
            // Where the press lands makes no difference.
            for [x, y] in [[0.5, 0.5], [0.1, 0.9]] {
                let start = f.at(id, x, y);
                assert_eq!(actions(f.down(start, 1, NONE)), [], "it never jumps");
                let end = [start[0] + by[0], start[1] + by[1]];
                let moved = move_to(&mut f, end);
                if expected != 0.0 {
                    assert_eq!(moved, [Action::ValueChanged(expected)], "{by:?}");
                }
                assert_eq!(value(&f, id), expected);
                f.up(end);
                assert_eq!(move_to(&mut f, start), [], "the drag is over");
                f.change::<Dial>(id, |dial, _| {
                    dial.set_value(0.0);
                });
            }
        }
    }

    #[test]
    fn shift_makes_a_drag_ten_times_finer() {
        let (mut f, id) = Fixture::with(dial(LEVEL));
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, SHIFT);
        move_to(&mut f, [x, y + 100.0]);
        assert_near(value(&f, id), -9.0);
        f.up([x, y]);
        f.down([x, y], 1, NONE);
        move_to(&mut f, [x, y + 100.0]);
        assert_near(value(&f, id), -39.0);
    }

    #[test]
    fn a_double_click_goes_back_to_the_default() {
        let (mut f, id) = Fixture::with(dial(CUTOFF));
        f.key(Key::End, NONE);
        let point = f.at(id, 0.5, 0.5);
        assert_eq!(actions(f.down(point, 1, NONE)), []);
        f.up(point);
        let outcome = f.down(point, 2, NONE);
        assert_eq!(actions(outcome), [Action::ValueChanged(2_000.0)]);
        // A hand that shakes does not turn it again.
        assert_eq!(move_to(&mut f, [point[0] + 3.0, point[1]]), []);
        f.up(point);
        assert_eq!(value(&f, id), 2_000.0);
    }

    #[test]
    fn keys_turn_it_by_steps_pages_and_to_the_ends() {
        let (mut f, id) = Fixture::with(dial(PERCENT));
        for (key, expected) in [
            (Key::Up, 2.0),
            (Key::Right, 4.0),
            (Key::Down, 2.0),
            (Key::Left, 0.0),
            (Key::PageUp, 20.0),
            (Key::PageDown, 0.0),
            (Key::End, 100.0),
            (Key::Home, -100.0),
        ] {
            let outcome = f.key(key, NONE);
            assert_eq!(
                actions(outcome),
                [Action::ValueChanged(expected)],
                "{key:?}"
            );
        }
        assert_eq!(actions(f.key(Key::Down, NONE)), [], "already at the end");
        assert_eq!(value(&f, id), -100.0);
    }

    #[test]
    fn keys_move_whole_numbers_by_at_least_one() {
        let semitones = DialRange {
            min: -24.0,
            max: 24.0,
            ..PERCENT
        };
        let (mut f, id) = Fixture::with(dial(semitones));
        for (key, expected) in [
            (Key::Up, 1.0),
            (Key::Up, 2.0),
            (Key::Down, 1.0),
            (Key::Down, 0.0),
            (Key::Down, -1.0),
            (Key::PageUp, 4.0),
        ] {
            f.key(key, NONE);
            assert_eq!(value(&f, id), expected, "{key:?}");
        }
    }

    #[test]
    fn other_keys_are_left_for_the_rest_of_the_window() {
        let (mut f, id) = Fixture::with(dial(PERCENT));
        for key in [
            Key::Space,
            Key::Escape,
            Key::Character('a'),
            Key::Character('5'),
        ] {
            let outcome = f.key(key, NONE);
            assert!(!outcome.used, "{key:?}");
        }
        assert!(!f.key(Key::Up, COMMAND).used);
        assert_eq!(value(&f, id), 0.0);
    }

    #[test]
    fn equal_turns_of_an_exponential_dial_multiply() {
        let (mut f, id) = Fixture::with(dial(CUTOFF));
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, NONE);
        // The range is three times a factor of ten.
        let third = 200.0 / 3.0;
        for (by, expected) in [
            (third, 200.0),
            (2.0 * third, 20.0),
            (-third, 20_000.0),
            (900.0, 20.0),
            (0.0, 2_000.0),
        ] {
            move_to(&mut f, [x, y + by]);
            let ratio = value(&f, id) / expected;
            assert!((ratio - 1.0).abs() < 1e-4, "{by}: {ratio}");
        }
        assert_eq!(value(&f, id), 2_000.0, "back to exactly where it was");
        f.up([x, y]);
        f.key(Key::Home, NONE);
        assert_eq!(value(&f, id), 20.0);
        f.key(Key::End, NONE);
        assert_eq!(value(&f, id), 20_000.0);
    }

    #[test]
    fn a_very_slow_drag_is_not_lost_to_rounding() {
        let (mut f, id) = Fixture::with(dial(PERCENT));
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, SHIFT);
        for i in 1..=1_000 {
            move_to(&mut f, [x + i as f32 * 0.1, y]);
        }
        // 100 points is a twentieth of the range.
        assert_eq!(value(&f, id), 10.0);
    }

    /// The song stores what a drag asks for, and hands it back rounded.
    #[test]
    fn a_value_set_during_a_drag_does_not_move_the_drag() {
        for range in [LEVEL, CUTOFF] {
            let (mut f, id) = Fixture::with(dial(range));
            let [x, y] = f.at(id, 0.5, 0.5);
            f.down([x, y], 1, NONE);
            for i in 1..=400 {
                move_to(&mut f, [x - i as f32 * 0.25, y]);
                f.change::<Dial>(id, |dial, _| {
                    let rough = dial.value() * 1.01;
                    dial.set_value(rough);
                });
            }
            move_to(&mut f, [x, y]);
            assert_eq!(value(&f, id), range.default);
        }
    }

    #[test]
    fn ten_steps_away_and_a_page_back_end_at_the_default() {
        let time = DialRange {
            min: 1.0,
            max: 5_000.0,
            default: 150.0,
            ..CUTOFF
        };
        for range in [LEVEL, CUTOFF, time] {
            let (mut f, id) = Fixture::with(dial(range));
            for (step, page) in [(Key::Up, Key::PageDown), (Key::Down, Key::PageUp)] {
                for key in [step; 10].into_iter().chain([page]) {
                    f.key(key, NONE);
                    // As the song does.
                    f.change::<Dial>(id, |dial, _| {
                        let stored = f64::from(dial.value() as f32);
                        dial.set_value(stored);
                    });
                }
                assert_eq!(value(&f, id), range.default, "{step:?}");
            }
        }
    }

    #[test]
    fn a_cancelled_drag_leaves_the_value() {
        let (mut f, id) = Fixture::with(dial(PERCENT));
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, NONE);
        move_to(&mut f, [x + 20.0, y]);
        assert_eq!(actions(f.send(Event::PointerCancel)), []);
        assert_eq!(move_to(&mut f, [x + 60.0, y]), []);
        assert_eq!(value(&f, id), 20.0);
    }

    /// A dial at the top of a panel that is much taller than its window.
    fn scrolling() -> (Fixture, WidgetId, WidgetId) {
        let mut f = Fixture::new();
        f.size = Size::new(300.0, 200.0);
        f.tree = Tree::new(ScrollArea::new("Sound"));
        let panel = f.tree.root();
        let id = f.tree.add(panel, dial(PERCENT));
        let tall = Panel {
            height: Some(1_000.0),
            width: Some(100.0),
            disabled: true,
            ..Panel::default()
        };
        f.add_to(panel, tall);
        (f, panel, id)
    }

    #[test]
    fn scrolling_over_it_scrolls_the_panel() {
        let (mut f, panel, id) = scrolling();
        f.wheel(f.at(id, 0.5, 0.5), [0.0, 30.0]);
        assert_eq!(f.tree.get::<ScrollArea>(panel).unwrap().scroll(), 30.0);
        assert_eq!(value(&f, id), 0.0);
    }

    #[test]
    fn nothing_scrolls_during_a_drag() {
        let (mut f, panel, id) = scrolling();
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, NONE);
        // Still over the dial, and then far outside it.
        for by in [10.0, 90.0] {
            let point = [x, y + by];
            move_to(&mut f, point);
            assert_eq!(actions(f.wheel(point, [0.0, 30.0])), []);
            assert_eq!(f.tree.get::<ScrollArea>(panel).unwrap().scroll(), 0.0);
            assert_eq!(move_to(&mut f, point), []);
            assert_eq!(value(&f, id), f64::from(-by));
        }
        f.up([x, y + 90.0]);
        f.wheel([x, y + 90.0], [0.0, 30.0]);
        assert_eq!(f.tree.get::<ScrollArea>(panel).unwrap().scroll(), 30.0);
    }

    #[test]
    fn a_program_can_set_only_what_is_allowed() {
        let mut dial = dial(PERCENT);
        assert!(!dial.set_value(f64::NAN));
        assert!(!dial.set_value(0.4));
        assert!(!dial.set_value(-0.4));
        assert!(dial.value().is_sign_positive(), "no minus sign on a zero");
        assert!(dial.set_value(12.6));
        assert_eq!(dial.value(), 13.0);
        assert!(dial.set_value(f64::INFINITY));
        assert_eq!(dial.value(), 100.0);
        assert!(!dial.set_value(100.0));
        let odd = Dial::new("Dial", CUTOFF, |v| v.to_string(), f64::NAN);
        assert_eq!(odd.value(), 2_000.0);
    }

    #[test]
    #[should_panic(expected = "start above 0")]
    fn an_exponential_range_cannot_include_zero() {
        dial(DialRange { min: 0.0, ..CUTOFF });
    }

    #[test]
    #[should_panic(expected = "run forwards")]
    fn a_backwards_range_is_refused() {
        dial(DialRange {
            min: 101.0,
            ..PERCENT
        });
    }

    #[test]
    fn each_size_has_its_place() {
        let mut f = Fixture::new();
        let large = f.add(dial(PERCENT));
        let small = f.add(dial(PERCENT).small());
        let size = |id| {
            let rect = f.tree.rect(id);
            [rect.w, rect.h]
        };
        assert_eq!(size(large), [120.0, 92.0]);
        assert_eq!(size(small), [88.0, 84.0]);
        // The window keeps 24 points clear on each side.
        f.size.w = 148.0;
        f.layout();
        assert_eq!(
            f.tree.rect(large).w,
            100.0,
            "it gives way to its neighbours"
        );
    }

    /// Where every arc of one colour starts, and how far round it goes.
    fn arcs(f: &Fixture, wanted: Color) -> Vec<[f32; 2]> {
        let arcs = f.painted().into_iter().filter_map(|item| match item {
            Primitive::Arc {
                start,
                sweep,
                color,
                ..
            } if color == wanted => Some([start, sweep]),
            _ => None,
        });
        arcs.collect()
    }

    #[test]
    fn the_used_part_starts_at_zero_or_at_the_lowest_value() {
        for theme in Theme::ALL {
            let near = |arcs: Vec<[f32; 2]>, expected: [f32; 2]| {
                assert_eq!(arcs.len(), 1);
                let off = [0, 1].map(|i| (arcs[0][i] - expected[i]).abs());
                assert!(off.iter().all(|off| *off < 1e-4), "{arcs:?}");
            };
            let accent = theme.accent();
            let (mut f, _) = Fixture::with(dial(PERCENT));
            f.tree.set_theme(theme);
            assert!(arcs(&f, accent).is_empty(), "nothing is used at 0");
            // Zero is at the top.
            f.key(Key::End, NONE);
            near(arcs(&f, accent), [1.5 * PI, 0.75 * PI]);
            f.key(Key::Home, NONE);
            near(arcs(&f, accent), [0.75 * PI, 0.75 * PI]);

            let (mut f, _) = Fixture::with(dial(LEVEL));
            f.tree.set_theme(theme);
            f.key(Key::End, NONE);
            let all = arcs(&f, theme.slider_track());
            assert_eq!(all, [[ARC_START, ARC]]);
            assert_eq!(arcs(&f, accent), all, "all of it is used");
            f.key(Key::Home, NONE);
            assert!(arcs(&f, accent).is_empty());
        }
    }

    #[test]
    fn everything_is_drawn_inside_it_with_thin_lines() {
        for theme in Theme::ALL {
            for (shape, across) in [(dial(CUTOFF), 56.0), (dial(CUTOFF).small(), 40.0)] {
                let (mut f, id) = Fixture::with(shape);
                f.tree.set_theme(theme);
                let area = f.tree.rect(id);
                let inside = |x: f32, y: f32, reach: f32| {
                    assert!(x - reach >= area.x && x + reach <= area.x + area.w, "{x}");
                    assert!(y - reach >= area.y && y + reach <= area.y + area.h, "{y}");
                };
                for key in [Key::Home, Key::PageUp, Key::End] {
                    f.key(key, NONE);
                    let (mut hands, mut rings) = (0, 0);
                    for item in f.painted() {
                        match item {
                            Primitive::Arc {
                                center: [x, y],
                                radius,
                                width,
                                ..
                            } => {
                                assert_eq!(width, 1.5);
                                assert_eq!(2.0 * radius + width, across, "it keeps its size");
                                inside(x, y, radius + width / 2.0);
                            }
                            Primitive::Line {
                                from,
                                to,
                                width,
                                color,
                            } => {
                                assert_eq!((width, color), (1.5, theme.text()));
                                for [x, y] in [from, to] {
                                    inside(x, y, width / 2.0);
                                }
                                hands += 1;
                            }
                            // The only rectangle is the focus ring.
                            Primitive::Quad { rect, .. } => {
                                assert_eq!(rect, rect.intersect(area));
                                rings += 1;
                            }
                            Primitive::Text { .. } => {}
                            _ => panic!("{item:?}"),
                        }
                    }
                    assert_eq!((hands, rings), (1, 1));
                }
            }
        }
    }

    #[test]
    fn a_range_of_one_value_can_be_drawn() {
        let fixed = DialRange {
            min: 0.0,
            max: 0.0,
            ..PERCENT
        };
        let (mut f, id) = Fixture::with(dial(fixed));
        f.key(Key::Up, NONE);
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, NONE);
        assert_eq!(move_to(&mut f, [x + 50.0, y]), []);
        assert!(!arcs(&f, Theme::Charcoal.slider_track()).is_empty());
        assert_eq!(value(&f, id), 0.0);
    }

    #[test]
    fn it_has_a_role_and_a_label() {
        let (f, id) = Fixture::with(dial(PERCENT));
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::Slider);
        assert_eq!(node.label(), Some("Dial"));
    }

    fn width() -> Dial {
        let range = DialRange {
            min: 0.0,
            max: 1.0,
            default: 0.0,
            exponential: false,
            whole: false,
        };
        Dial::new("Width", range, |v| v.to_string(), 0.0)
    }

    #[test]
    fn it_explains_itself_while_the_pointer_rests() {
        // Written in the code, or made by a device.
        let made = String::from("In the middle, to spread out.");
        for dial in [
            width().about("In the middle, to spread out."),
            width().about(made),
        ] {
            let mut f = Fixture::new();
            let id = f.add(dial);
            f.move_to(f.at(id, 0.5, 0.5));
            assert_eq!(f.help(), None, "not at once");
            f.rest();
            assert_eq!(
                f.help().as_deref(),
                Some("Width In the middle, to spread out.")
            );
        }
    }

    #[test]
    fn one_without_a_sentence_has_no_box() {
        let mut f = Fixture::new();
        let id = f.add(width());
        f.move_to(f.at(id, 0.5, 0.5));
        f.rest();
        assert_eq!(f.help(), None);
    }

    #[test]
    fn no_box_shows_while_it_is_dragged_or_turned_with_keys() {
        let mut f = Fixture::new();
        let id = f.add(width().about("In the middle, to spread out."));
        let [x, y] = f.at(id, 0.5, 0.5);
        f.move_to([x, y]);
        f.rest();
        f.down([x, y], 1, NONE);
        assert_eq!(f.help(), None, "the value is in view");
        f.move_to([x, y - 3.0]);
        f.rest();
        assert_eq!(f.help(), None);
        f.up([x, y - 3.0]);
        f.move_to([x, y + 1.0]);
        f.rest();
        assert_eq!(f.help(), None, "until the pointer has been elsewhere");
    }
}
