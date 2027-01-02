//! How much earlier or later a track sounds, at the bottom of its strip in the Mixer.
//!
//! [`NumberField`](fq_ui::number::NumberField) is for whole numbers that are never negative.
//! This one is in tenths of a millisecond, on both sides of 0.

use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_model::TrackInfo;
use fq_ui::{
    accesskit,
    help::Help,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

/// The furthest to either side, in tenths of a millisecond.
const MOST: i16 = TrackInfo::MOST_LATE;
/// Moving less than this is still a click.
const DRAG_START: f32 = 3.0;
/// For this many points a drag goes one step, a tenth of a millisecond, for each.
const SLOW: f32 = 100.0;
/// Further out it goes this many, so that either end is within reach.
const FAST: f32 = 5.0;
/// Page Up and Page Down move this many steps, which is one millisecond.
const PAGE: i16 = 10;
/// The longest to type, such as "-100.0".
const LONGEST: usize = 6;

/// A number to drag sideways, step with the keys, or type. A double click puts it back to 0.
/// Sends [`Action::ValueChanged`] with tenths of a millisecond.
#[derive(Default)]
pub struct LateField {
    /// In tenths of a millisecond, below 0 if the track is early.
    value: i16,
    /// What was typed and not yet applied.
    typing: Option<String>,
    /// Nothing has been typed yet, so the old number still shows.
    highlighted: bool,
    press: Option<Press>,
    shaped: Option<(String, TextLayout)>,
    shaped_unit: Option<TextLayout>,
    /// As at the last layout.
    width: f32,
}

/// The mouse button is down.
#[derive(Clone, Copy)]
struct Press {
    x: f32,
    /// The value when it went down.
    value: i16,
    dragging: bool,
}

impl LateField {
    /// Changes the number without reporting it.
    pub fn set_value(&mut self, value: i16) {
        if self.value != value {
            self.value = value;
            self.typing = None;
        }
    }

    /// The number that shows, without its unit.
    fn number(&self) -> String {
        match &self.typing {
            Some(typed) if !self.highlighted => typed.replace('-', "−"),
            _ => number(self.value),
        }
    }

    /// The unit, unless the number leaves no room for it, as in the strip of a low window.
    fn unit(&self) -> Option<&TextLayout> {
        let (_, number) = self.shaped.as_ref()?;
        let unit = self.shaped_unit.as_ref()?;
        (number.width() + unit.width() <= self.width).then_some(unit)
    }

    fn start_typing(&mut self, ctx: &mut EventCtx) {
        self.typing = Some(String::new());
        self.highlighted = true;
        ctx.redraw();
    }

    /// Adds what can be part of a number. Starts typing if there is any.
    fn insert(&mut self, text: &str, ctx: &mut EventCtx) {
        for letter in text.chars() {
            let letter = match letter {
                '−' => '-',
                ',' => '.',
                other => other,
            };
            let typed = self.typing.as_deref().unwrap_or_default();
            let fits = match letter {
                '0'..='9' => true,
                '-' | '+' => typed.is_empty(),
                '.' => !typed.contains('.'),
                _ => false,
            };
            if !fits {
                continue;
            }
            let typed = self.typing.get_or_insert_default();
            if typed.len() < LONGEST {
                typed.push(letter);
            }
            self.highlighted = false;
            ctx.redraw();
        }
    }

    /// Stops typing. Returns the number typed, if it is one.
    fn stop_typing(&mut self, ctx: &mut EventCtx) -> Option<i16> {
        let typed = self.typing.take()?;
        ctx.redraw();
        let ms: f32 = typed.parse().ok()?;
        Some((ms * 10.0).round().clamp(-f32::from(MOST), MOST.into()) as i16)
    }

    fn apply_typed(&mut self, ctx: &mut EventCtx) {
        if let Some(value) = self.stop_typing(ctx) {
            self.change(value, ctx);
        }
    }

    fn change(&mut self, value: i16, ctx: &mut EventCtx) {
        let value = value.clamp(-MOST, MOST);
        if value != self.value {
            self.set_value(value);
            ctx.emit(Action::ValueChanged(value.into()));
            ctx.redraw();
        }
    }

    fn drag_to(&mut self, x: f32, ctx: &mut EventCtx) {
        let Some(press) = &mut self.press else { return };
        let distance = x - press.x;
        press.dragging |= distance.abs() >= DRAG_START;
        if press.dragging {
            let far = distance.abs();
            let steps = far.min(SLOW) + (far - SLOW).max(0.0) * FAST;
            let value = f32::from(press.value) + steps.copysign(distance);
            // Beyond what fits, this stops at the end.
            self.change(value.round() as i16, ctx);
        }
    }

    fn key(&mut self, key: Key, repeat: bool, ctx: &mut EventCtx) -> Handled {
        let steps = match key {
            Key::Up | Key::Right => 1,
            Key::Down | Key::Left => -1,
            Key::PageUp => PAGE,
            Key::PageDown => -PAGE,
            Key::Home => -2 * MOST,
            Key::End => 2 * MOST,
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
                self.typing = None;
                ctx.redraw();
                return Handled::Yes;
            }
            Key::Backspace if self.typing.is_some() => {
                self.typing.as_mut().map(String::pop);
                self.highlighted = false;
                ctx.redraw();
                return Handled::Yes;
            }
            _ => return Handled::No,
        };
        // Reported as one change, whatever was typed before.
        let from = self.stop_typing(ctx).unwrap_or(self.value);
        self.change(from + steps, ctx);
        Handled::Yes
    }
}

impl Widget for LateField {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let number = self.number();
        if self.shaped.as_ref().is_none_or(|(old, _)| *old != number) {
            let layout = ctx.text.layout(&number, look::SMALL_TEXT, None);
            self.shaped = Some((number, layout));
        }
        self.shaped_unit
            .get_or_insert_with(|| ctx.text.layout(" ms", look::SMALL_TEXT, None));
        self.width = max.w;
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { clicks: 2, .. } => {
                ctx.request_focus();
                self.press = None;
                self.typing = None;
                self.change(0, ctx);
                ctx.redraw();
            }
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
        if self.typing.is_some() {
            look::field(scene, theme, rect, ctx.focused());
        } else {
            if ctx.hovered() || self.press.is_some() {
                scene.fill(rect, look::NOTE_RADIUS, theme.control_hovered());
            }
            if ctx.shows_ring() {
                look::ring(scene, theme, rect, look::NOTE_RADIUS);
            }
        }
        let Some((_, number)) = &self.shaped else {
            return;
        };
        let unit = self.unit();
        scene.push_clip(rect);
        let width = number.width() + unit.map_or(0.0, TextLayout::width);
        let x = rect.x + (rect.w - width) / 2.0;
        let y = rect.y + (rect.h - number.height()) / 2.0;
        match self.typing {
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
        // A track that is on time has nothing to say, so that the others stand out.
        let color = if self.value == 0 && self.typing.is_none() {
            theme.faint_text()
        } else {
            theme.text()
        };
        let unit = unit.map(|unit| (unit, x + number.width()));
        for (layout, x) in [(number, x)].into_iter().chain(unit) {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [x, y],
                color,
            });
        }
        scene.pop_clip();
    }

    fn help(&self) -> Option<Help> {
        Some(Help {
            name: "Early or late".into(),
            about: "Moves the whole track by a few thousandths of a second. Below 0 it \
                    sounds earlier. Drag sideways, click to type, or double-click for 0."
                .into(),
            ..Help::default()
        })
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
        node.set_label("Early or late");
    }
}

/// Such as "−12.3" for a track that is early.
fn number(tenths: i16) -> String {
    let sign = match tenths {
        0 => return "0".into(),
        1.. => '+',
        _ => '−',
    };
    format!("{sign}{}", size(tenths))
}

/// Such as "12.3", to either side.
fn size(tenths: i16) -> String {
    let tenths = tenths.unsigned_abs();
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// In words, such as "12.3 ms early".
pub fn said(tenths: i16) -> String {
    match tenths {
        0 => "On time".into(),
        1.. => format!("{} ms late", size(tenths)),
        _ => format!("{} ms early", size(tenths)),
    }
}

#[cfg(test)]
impl LateField {
    /// What shows, and how wide it is.
    pub fn shown(&self) -> (String, f32) {
        let Some((_, number)) = &self.shaped else {
            return Default::default();
        };
        let (unit, more) = self.unit().map_or(("", 0.0), |unit| (" ms", unit.width()));
        (format!("{}{unit}", self.number()), number.width() + more)
    }

    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }
}
