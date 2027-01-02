//! A tall slider from 0 to 100 that stands beside others like it, with its name above, one
//! word to a line, and its value below.

use std::borrow::Cow;

use fq_gfx::{Primitive, Rect, Scene, TextLayout};

use crate::{
    help::Help,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
    turn::{self, Turn},
};

/// As wide as it wants to be.
pub const WIDTH: f32 = 56.0;
const HIGHEST: f64 = 100.0;
/// How far an arrow key, and Page Up or Down, moves it.
const STEP: f64 = 1.0;
const PAGE: f64 = 12.5;
/// How much finer a drag is with Shift.
const FINE: f64 = 10.0;
/// The height of a line of a name, and of the value.
const LINE_HEIGHT: f32 = 14.0;
/// For the two words of a name.
const ABOVE: f32 = 2.0 * LINE_HEIGHT + 4.0;
const BELOW: f32 = LINE_HEIGHT + 2.0;
const TRACK: f32 = 2.0;
const KNOB_WIDTH: f32 = 22.0;
const KNOB_HEIGHT: f32 = 8.0;

/// Where a drag began. Every move is measured from there.
struct Drag {
    y: f32,
    value: f64,
    fine: bool,
}

/// Sends [`Action::ValueChanged`] with a number from 0 to 100. Dragging up turns it up, and
/// never makes it jump to the pointer. A double click puts it back where it started.
pub struct Upright {
    label: String,
    about: Cow<'static, str>,
    value: f64,
    default: f64,
    /// A knob is linked to it.
    linked: bool,
    drag: Option<Drag>,
    /// How far the knob goes, for a drag.
    travel: f32,
    words: Vec<TextLayout>,
    shaped_value: Option<TextLayout>,
}

impl Upright {
    pub fn new(label: impl Into<String>, default: f64) -> Self {
        let mut upright = Self {
            label: label.into(),
            about: Cow::Borrowed(""),
            value: 0.0,
            default: default.clamp(0.0, HIGHEST),
            linked: false,
            drag: None,
            travel: 1.0,
            words: Vec::new(),
            shaped_value: None,
        };
        upright.set_value(default);
        upright
    }

    /// Explains what it does, while the pointer rests on it.
    pub fn about(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        self.about = text.into();
        self
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    /// Changes the value without reporting it. Returns whether it changed. Ignores one that
    /// is not a number.
    pub fn set_value(&mut self, value: f64) -> bool {
        if value.is_nan() {
            return false;
        }
        let value = value.clamp(0.0, HIGHEST) + 0.0;
        let changed = value != self.value;
        if changed {
            self.value = value;
            self.shaped_value = None;
        }
        changed
    }

    fn change(&mut self, value: f64, ctx: &mut EventCtx) {
        if self.set_value(value) {
            ctx.emit(Action::ValueChanged(self.value));
        }
    }
}

impl Turn for Upright {
    fn place(&self) -> f64 {
        self.value / HIGHEST
    }

    fn turn_to(&mut self, place: f64) -> Option<Action> {
        self.set_value(place * HIGHEST)
            .then_some(Action::ValueChanged(self.value))
    }

    fn set_linked(&mut self, linked: bool) -> bool {
        std::mem::replace(&mut self.linked, linked) != linked
    }
}

impl Widget for Upright {
    fn turn(&mut self) -> Option<&mut dyn Turn> {
        Some(self)
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.words.is_empty() {
            let words = self.label.split_whitespace();
            self.words = words
                .map(|word| ctx.text.layout(word, look::SMALL_TEXT, None))
                .collect();
        }
        if self.shaped_value.is_none() {
            let value = format!("{:.0}", self.value);
            self.shaped_value = Some(ctx.text.layout(&value, look::SMALL_TEXT, None));
        }
        let size = Size::new(WIDTH.min(max.w), max.h);
        self.travel = (size.h - ABOVE - BELOW - KNOB_HEIGHT).max(1.0);
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                if clicks == 2 {
                    self.drag = None;
                    self.change(self.default, ctx);
                } else {
                    self.drag = Some(Drag {
                        y: point[1],
                        value: self.value,
                        fine: modifiers.shift,
                    });
                }
            }
            Event::PointerMove { point } => {
                let Some(drag) = &self.drag else {
                    return Handled::No;
                };
                // The knob stays under the pointer.
                let fine = if drag.fine { FINE } else { 1.0 };
                let up = f64::from(drag.y - point[1]) / f64::from(self.travel);
                let value = drag.value + up * HIGHEST / fine;
                self.change(value, ctx);
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.drag.is_some() => {
                self.drag = None;
            }
            // Otherwise the panel would move under the pointer.
            Event::Scroll { .. } if self.drag.is_some() => {}
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let value = match key {
                    Key::Up | Key::Right => self.value + STEP,
                    Key::Down | Key::Left => self.value - STEP,
                    Key::PageUp => self.value + PAGE,
                    Key::PageDown => self.value - PAGE,
                    Key::Home => 0.0,
                    Key::End => HIGHEST,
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
        let mut text = |layout: &TextLayout, y: f32, color| {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [rect.x + (rect.w - layout.width()) / 2.0, y],
                color,
            });
        };
        for (line, word) in self.words.iter().enumerate() {
            text(word, rect.y + line as f32 * LINE_HEIGHT, theme.faint_text());
        }
        if let Some(value) = &self.shaped_value {
            text(value, rect.y + rect.h - LINE_HEIGHT, theme.text());
        }
        let travel = (rect.h - ABOVE - BELOW - KNOB_HEIGHT).max(1.0);
        let top = rect.y + ABOVE + KNOB_HEIGHT / 2.0;
        let middle = rect.x + rect.w / 2.0;
        let at = top + travel * (1.0 - (self.value / HIGHEST) as f32);
        let line = Rect::new(middle - TRACK / 2.0, top, TRACK, travel);
        scene.fill(line, TRACK / 2.0, theme.slider_track());
        let used = Rect::new(line.x, at, TRACK, top + travel - at);
        scene.fill(used, TRACK / 2.0, theme.accent());
        let knob = Rect::new(
            middle - KNOB_WIDTH / 2.0,
            at - KNOB_HEIGHT / 2.0,
            KNOB_WIDTH,
            KNOB_HEIGHT,
        );
        scene.fill(knob, 3.0, theme.text());
        if self.linked {
            turn::mark(scene, theme, rect);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, rect, look::RADIUS);
        }
    }

    fn help(&self) -> Option<Help> {
        (!self.about.is_empty()).then(|| Help {
            name: self.label.clone(),
            shortcut: String::new(),
            about: self.about.clone(),
            also: Cow::Borrowed(""),
        })
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.drag.is_some() {
            PointerShape::Grabbing
        } else {
            PointerShape::Grab
        }
    }

    fn access(&self, node: &mut crate::accesskit::Node) {
        node.set_role(crate::accesskit::Role::Slider);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Fixture, NONE, SHIFT, actions};

    fn value(f: &Fixture, id: crate::tree::WidgetId) -> f64 {
        f.tree.get::<Upright>(id).unwrap().value()
    }

    #[test]
    fn keys_move_it() {
        let (mut f, id) = Fixture::with(Upright::new("Main note", 50.0));
        f.key(Key::Tab, NONE);
        for (key, expected) in [
            (Key::Up, 51.0),
            (Key::Down, 50.0),
            (Key::PageUp, 62.5),
            (Key::End, 100.0),
            (Key::Up, 100.0),
            (Key::Home, 0.0),
        ] {
            f.key(key, NONE);
            assert_eq!(value(&f, id), expected, "{key:?}");
        }
    }

    #[test]
    fn a_drag_turns_it_from_where_it_is_and_a_double_click_puts_it_back() {
        let (mut f, id) = Fixture::with(Upright::new("Main note", 50.0));
        let start = f.at(id, 0.5, 0.5);
        assert_eq!(actions(f.down(start, 1, NONE)), [], "it never jumps");
        let up = [start[0], start[1] - 10_000.0];
        let moved = actions(f.send(Event::PointerMove { point: up }));
        assert_eq!(moved, [Action::ValueChanged(100.0)]);
        f.up(up);
        assert_eq!(
            actions(f.down(start, 2, NONE)),
            [Action::ValueChanged(50.0)]
        );
        f.up(start);
        f.down(start, 1, SHIFT);
        f.send(Event::PointerMove {
            point: [start[0], start[1] - 10.0],
        });
        let fine = value(&f, id) - 50.0;
        assert!(fine > 0.0 && fine < 5.0, "{fine}");
    }

    #[test]
    fn a_knob_can_turn_it() {
        let (mut f, id) = Fixture::with(Upright::new("Main note", 50.0));
        let turn = f.tree.turn(id).unwrap();
        assert_eq!(turn.turn_to(1.0), Some(Action::ValueChanged(100.0)));
        assert_eq!(turn.turn_to(1.0), None);
        assert_eq!(turn.place(), 1.0);
        assert!(turn.set_linked(true));
        assert!(!turn.set_linked(true));
    }
}
