//! A horizontal slider with a label and its value.

use std::ops::RangeInclusive;

use fq_gfx::{Primitive, Rect, Scene, TextLayout};

use crate::{
    access::Request,
    dial::DialRange,
    entry,
    help::Help,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
    turn::{self, Turn},
    value_box::{Typed, ValueBox},
};

const TEXT_HEIGHT: f32 = 22.0;
const TRACK_HEIGHT: f32 = 22.0;
const TRACK: f32 = 2.0;
const KNOB: f32 = 10.0;
/// How far past the ends of a track that shares its line a press still counts.
const REACH: f32 = 7.0;
/// Space on either side of a track that shares its line with text.
const GAP: f32 = 12.0;
/// Page Up and Page Down move this many steps.
const PAGE: f64 = 10.0;

pub struct Slider {
    label: String,
    unit: String,
    range: RangeInclusive<f64>,
    step: f64,
    value: f64,
    shaped_label: Option<TextLayout>,
    shaped_value: Option<TextLayout>,
    dragging: bool,
    one_line: bool,
    /// Only the track shows.
    bare: bool,
    disabled: bool,
    /// A knob is linked to it.
    linked: bool,
    /// Its name and value show while the pointer rests on it.
    tells: bool,
    /// Filled from the middle instead of from the left.
    centered: bool,
    /// Room for the widest value, when it shares a line with the track.
    value_width: Option<f32>,
    /// Writes a value in place of the number and unit.
    shown_as: Option<fn(f64) -> String>,
    /// Reads typed values as these words would write them, if they differ.
    read_as: Option<fn(f64) -> String>,
    typing: Option<ValueBox>,
}

impl Slider {
    /// `unit` follows the value, such as `" dB"`. The value moves in steps from
    /// the start of the range, and can always reach its end.
    ///
    /// # Panics
    ///
    /// If the range runs backwards or is not finite, or `step` is not a
    /// positive, finite number.
    pub fn new(
        label: impl Into<String>,
        unit: impl Into<String>,
        range: RangeInclusive<f64>,
        step: f64,
        value: f64,
    ) -> Self {
        let (min, max) = (*range.start(), *range.end());
        assert!(
            min.is_finite() && max.is_finite() && min <= max,
            "a slider's range must be finite and run forwards, not {min} to {max}"
        );
        assert!(
            step.is_finite() && step > 0.0,
            "a slider's step must be positive, not {step}"
        );
        let mut slider = Self {
            label: label.into(),
            unit: unit.into(),
            range,
            step,
            value: min,
            shaped_label: None,
            shaped_value: None,
            dragging: false,
            one_line: false,
            bare: false,
            disabled: false,
            linked: false,
            tells: false,
            centered: false,
            value_width: None,
            shown_as: None,
            read_as: None,
            typing: None,
        };
        slider.set_value(value);
        slider
    }

    /// Puts the label, track and value side by side.
    pub fn one_line(mut self) -> Self {
        self.one_line = true;
        self
    }

    /// Shows only the track, for where there is no room for the label and value.
    pub fn bare(mut self) -> Self {
        (self.one_line, self.bare) = (true, true);
        self
    }

    /// Says its name and value while the pointer rests on it, for one that shows neither.
    pub fn tells(mut self) -> Self {
        self.tells = true;
        self
    }

    /// Fills the track from its middle to the knob, for what goes both ways.
    pub fn centered(mut self) -> Self {
        self.centered = true;
        self
    }

    /// Writes values in its own way, such as a note's name for its number.
    pub fn shown_as(mut self, write: fn(f64) -> String) -> Self {
        self.shown_as = Some(write);
        self
    }

    /// Takes typed values in words that it does not show, such as "L 30" for a pan.
    pub fn read_as(mut self, write: fn(f64) -> String) -> Self {
        self.read_as = Some(write);
        self
    }

    /// What has been typed, and why it cannot be used, if typing.
    pub fn typing(&self) -> Option<(&str, Option<&str>)> {
        let typing = self.typing.as_ref()?;
        Some((typing.text(), typing.error()))
    }

    /// Where the value is written, if it is. A click there types one.
    fn value_area(&self, size: Size) -> Option<Rect> {
        let text = self.shaped_value.as_ref().filter(|_| !self.bare)?;
        let width = if self.one_line {
            self.value_width?
        } else {
            text.width()
        };
        let height = if self.one_line { size.h } else { TEXT_HEIGHT };
        Some(Rect::new(size.w - width, 0.0, width, height))
    }

    /// An event while typing.
    fn typed(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let Some(typing) = &mut self.typing else {
            return Handled::No;
        };
        let leaving = matches!(event, Event::FocusLost);
        match typing.event(ctx, event) {
            Typed::Carry(handled) => return handled,
            Typed::Close => self.typing = None,
            Typed::Apply(_) if typing.is_untouched() => self.typing = None,
            Typed::Apply(words) => {
                let (min, max) = (*self.range.start(), *self.range.end());
                let whole = self.step == 1.0 && min.fract() == 0.0 && max.fract() == 0.0;
                let range = DialRange {
                    min,
                    max,
                    default: self.value,
                    exponential: false,
                    whole,
                };
                let show = |value| match self.read_as {
                    Some(write) => write(value),
                    None => self.text_for(value),
                };
                match entry::parse(&words, range, &show) {
                    Ok(value) => {
                        self.typing = None;
                        self.change(value, ctx);
                    }
                    Err(why) if !leaving => {
                        if let Some(typing) = &mut self.typing {
                            typing.refuse(why);
                        }
                    }
                    Err(_) => self.typing = None,
                }
            }
        }
        ctx.redraw();
        Handled::Yes
    }

    /// Its name.
    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    /// Changes the ends, and keeps hold of a drag that is under way. The value
    /// moves inside them if it has to.
    ///
    /// # Panics
    ///
    /// As `new` does, if the range runs backwards or is not finite.
    pub fn set_range(&mut self, range: RangeInclusive<f64>) {
        if range == self.range {
            return;
        }
        let (min, max) = (*range.start(), *range.end());
        assert!(
            min.is_finite() && max.is_finite() && min <= max,
            "a slider's range must be finite and run forwards, not {min} to {max}"
        );
        self.range = range;
        self.value = self.value.clamp(min, max);
        (self.shaped_value, self.value_width) = (None, None);
    }

    /// While disabled it shows faintly, cannot be moved and does not take the
    /// keyboard.
    pub fn set_disabled(&mut self, disabled: bool) {
        self.disabled = disabled;
        self.dragging &= !disabled;
    }

    /// Moves to the nearest step in range, or to either end. Ignores a value
    /// that is not a number. Returns whether the value changed.
    pub fn set_value(&mut self, value: f64) -> bool {
        if value.is_nan() {
            return false;
        }
        let (min, max) = (*self.range.start(), *self.range.end());
        let value = value.clamp(min, max);
        let steps = ((value - min) / self.step).round();
        let nearest = (min + steps * self.step).clamp(min, max);
        // The last step can fall short of the end.
        let value = if max - value < (value - nearest).abs() {
            max
        } else {
            nearest
        };
        let changed = value != self.value;
        if changed {
            self.value = value;
            self.shaped_value = None;
        }
        changed
    }

    /// The value some steps away. From an end that is not a whole number of
    /// steps along, the first step goes to the nearest one that is.
    fn steps_away(&self, steps: f64) -> f64 {
        let min = *self.range.start();
        let along = (self.value - min) / self.step;
        // Allows for rounding, such as three steps of 0.3 making 0.8999….
        let from = if steps > 0.0 {
            (along + 1e-6).floor()
        } else {
            (along - 1e-6).ceil()
        };
        min + (from + steps) * self.step
    }

    /// The value with as many decimals as its step and range need.
    fn value_text(&self) -> String {
        self.text_for(self.value)
    }

    fn text_for(&self, value: f64) -> String {
        if let Some(write) = self.shown_as {
            return write(value);
        }
        let numbers = [self.step, *self.range.start(), *self.range.end()];
        let decimals = (0..6)
            .find(|d| {
                numbers.iter().all(|number| {
                    let number = number * 10f64.powi(*d);
                    (number - number.round()).abs() < 1e-6
                })
            })
            .unwrap_or(6) as usize;
        // Adding zero turns -0.0 into 0.0, which has no minus sign.
        let value = value + 0.0;
        format!("{value:.decimals$}{}", self.unit)
    }

    fn change(&mut self, value: f64, ctx: &mut EventCtx) {
        if self.set_value(value) {
            ctx.emit(Action::ValueChanged(self.value));
        }
    }

    /// Where the track is in a slider that covers `area`.
    fn track(&self, area: Rect) -> Rect {
        let width = |text: &Option<TextLayout>| text.as_ref().map_or(0.0, TextLayout::width);
        let (left, right, middle) = if self.bare {
            (0.0, 0.0, area.h / 2.0)
        } else if self.one_line {
            (
                width(&self.shaped_label) + GAP,
                self.value_width.unwrap_or(0.0) + GAP,
                area.h / 2.0,
            )
        } else {
            (0.0, 0.0, TEXT_HEIGHT + TRACK_HEIGHT / 2.0)
        };
        Rect::new(
            area.x + left,
            area.y + middle - TRACK / 2.0,
            (area.w - left - right).max(0.0),
            TRACK,
        )
    }

    /// Whether a press here takes hold of the knob. On one line, the label and value are not
    /// part of the track.
    fn is_on_track(&self, size: Size, x: f32) -> bool {
        let track = self.track(size.area());
        !self.one_line || (track.x - REACH..=track.x + track.w + REACH).contains(&x)
    }

    fn drag_to(&mut self, x: f32, ctx: &mut EventCtx) {
        let track = self.track(Rect::new(0.0, 0.0, ctx.size().w, ctx.size().h));
        let travel = (track.w - KNOB).max(1.0);
        let along = f64::from(((x - track.x - KNOB / 2.0) / travel).clamp(0.0, 1.0));
        let (min, max) = (*self.range.start(), *self.range.end());
        self.change(min + along * (max - min), ctx);
    }
}

impl Turn for Slider {
    fn place(&self) -> f64 {
        let (min, max) = (*self.range.start(), *self.range.end());
        // A range of a single value has no length to divide by.
        if max <= min {
            return 0.0;
        }
        (self.value - min) / (max - min)
    }

    fn turn_to(&mut self, place: f64) -> Option<Action> {
        if self.disabled {
            return None;
        }
        let (min, max) = (*self.range.start(), *self.range.end());
        self.set_value(min + place * (max - min))
            .then_some(Action::ValueChanged(self.value))
    }

    fn set_linked(&mut self, linked: bool) -> bool {
        std::mem::replace(&mut self.linked, linked) != linked
    }

    fn start_typing(&mut self) {
        if !self.disabled {
            let shown = match self.read_as {
                Some(write) => write(self.value),
                None => self.value_text(),
            };
            self.typing = Some(ValueBox::new(shown));
        }
    }
}

impl Widget for Slider {
    fn turn(&mut self) -> Option<&mut dyn Turn> {
        Some(self)
    }

    fn takes_text(&self) -> bool {
        self.typing.is_some()
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if let Some(typing) = &self.typing {
            typing.paint(ctx, scene);
        }
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.disabled {
            ctx.accept_focus();
        }
        if let Some(typing) = &mut self.typing {
            typing.layout(ctx);
        }
        if self.bare {
            return Size::new(max.w, look::CONTROL_HEIGHT.min(max.h));
        }
        if self.shaped_label.is_none() {
            self.shaped_label = Some(ctx.text.layout(&self.label, look::TEXT, None));
        }
        if self.shaped_value.is_none() {
            self.shaped_value = Some(ctx.text.layout(&self.value_text(), look::TEXT, None));
        }
        if self.one_line {
            if self.value_width.is_none() {
                let ends = [*self.range.start(), *self.range.end()];
                let widths = ends.map(|end| {
                    let text = self.text_for(end);
                    ctx.text.layout(&text, look::TEXT, None).width()
                });
                self.value_width = Some(widths[0].max(widths[1]));
            }
            return Size::new(max.w, look::CONTROL_HEIGHT.min(max.h));
        }
        Size::new(max.w, (TEXT_HEIGHT + TRACK_HEIGHT).min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.disabled {
            return Handled::No;
        }
        if self.typing.is_some() {
            return self.typed(ctx, event);
        }
        let starts = match *event {
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat: false,
            } => !(modifiers.command || modifiers.word || modifiers.control),
            Event::PointerDown {
                point: [x, y],
                clicks: 1,
                ..
            } => self
                .value_area(ctx.size())
                .is_some_and(|area| area.contains([x, y])),
            _ => false,
        };
        if starts {
            ctx.request_focus();
            self.start_typing();
            ctx.redraw();
            return Handled::Yes;
        }
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                if self.is_on_track(ctx.size(), point[0]) {
                    self.dragging = true;
                    self.drag_to(point[0], ctx);
                }
            }
            Event::PointerMove { point } if self.dragging => self.drag_to(point[0], ctx),
            Event::PointerUp { .. } if self.dragging => self.dragging = false,
            Event::PointerCancel => self.dragging = false,
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let value = match key {
                    Key::Right | Key::Up => self.steps_away(1.0),
                    Key::Left | Key::Down => self.steps_away(-1.0),
                    Key::PageUp => self.steps_away(PAGE),
                    Key::PageDown => self.steps_away(-PAGE),
                    Key::Home => *self.range.start(),
                    Key::End => *self.range.end(),
                    _ => return Handled::No,
                };
                self.change(value, ctx);
            }
            Event::Access(Request::Increment) => self.change(self.steps_away(1.0), ctx),
            Event::Access(Request::Decrement) => self.change(self.steps_away(-1.0), ctx),
            Event::Access(Request::SetNumber(value)) => self.change(value, ctx),
            Event::Access(Request::SetText(ref text)) => {
                let text = text.trim();
                let number = text.strip_suffix(self.unit.trim()).unwrap_or(text);
                let Ok(value) = number.trim().parse() else {
                    return Handled::No;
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
        if let (Some(label), Some(value)) = (&self.shaped_label, &self.shaped_value) {
            let y = |text: &TextLayout| {
                let spare = if self.one_line {
                    rect.h - text.height()
                } else {
                    0.0
                };
                rect.y + spare / 2.0
            };
            scene.push(Primitive::Text {
                layout: label.clone(),
                origin: [rect.x, y(label)],
                color: theme.faint_text(),
            });
            scene.push(Primitive::Text {
                layout: value.clone(),
                origin: [rect.x + rect.w - value.width(), y(value)],
                color: if self.disabled {
                    theme.faint_text()
                } else {
                    theme.text()
                },
            });
        }
        let (min, max) = (*self.range.start(), *self.range.end());
        // A range of a single value has no length to divide by.
        let along = if max > min {
            ((self.value - min) / (max - min)) as f32
        } else {
            0.0
        };
        if self.linked {
            turn::mark(scene, theme, rect);
        }
        let track = self.track(rect);
        let x = track.x + along * (track.w - KNOB).max(0.0);
        scene.fill(track, TRACK / 2.0, theme.slider_track());
        let knob_middle = x + KNOB / 2.0;
        let from = if self.centered {
            track.x + track.w / 2.0
        } else {
            track.x
        };
        let (left, right) = (from.min(knob_middle), from.max(knob_middle));
        let used = Rect::new(left, track.y, right - left, TRACK);
        let (accent, front) = if self.disabled {
            (theme.faint_text(), theme.faint_text())
        } else {
            (theme.accent(), theme.text())
        };
        scene.fill(used, TRACK / 2.0, accent);
        let middle = track.y + TRACK / 2.0;
        let knob = Rect::new(x, middle - KNOB / 2.0, KNOB, KNOB);
        scene.fill(knob, KNOB / 2.0, front);
        if ctx.shows_ring() {
            look::ring(scene, theme, knob, KNOB / 2.0);
        }
    }

    fn help(&self) -> Option<Help> {
        self.tells.then(|| Help {
            name: format!("{}: {}", self.label, self.value_text()),
            ..Help::default()
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let on_track = self.is_on_track(at.size, at.point[0]);
        if !self.disabled && (self.dragging || on_track) {
            PointerShape::Sideways
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label(self.label.as_str());
        node.set_value(self.value_text());
        node.set_numeric_value(self.value);
        node.set_min_numeric_value(*self.range.start());
        node.set_max_numeric_value(*self.range.end());
        node.set_numeric_value_step(self.step);
        node.set_orientation(accesskit::Orientation::Horizontal);
        if self.disabled {
            node.set_disabled();
            return;
        }
        node.add_action(accesskit::Action::Focus);
        node.add_action(accesskit::Action::Increment);
        node.add_action(accesskit::Action::Decrement);
        node.add_action(accesskit::Action::SetValue);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        look::Theme,
        testing::{Fixture, NONE, actions, assert_finite},
    };

    #[test]
    fn it_has_a_thin_track_and_a_small_knob() {
        for theme in Theme::ALL {
            for slider in [volume(), volume().one_line(), volume().bare()] {
                let (mut f, id) = Fixture::with(slider);
                f.tree.set_theme(theme);
                f.clear_focus();
                let quads = |f: &Fixture| -> Vec<_> {
                    let quads = f.painted().into_iter().filter_map(|item| match item {
                        Primitive::Quad { rect, fill, .. } => Some((rect, fill)),
                        _ => None,
                    });
                    quads.collect()
                };
                let before = quads(&f);
                let [(track, back), (used, accent), (knob, front)] = before[..] else {
                    panic!("a track, its used part and a knob");
                };
                let colors = [theme.slider_track(), theme.accent(), theme.text()];
                assert_eq!([back, accent, front], colors);
                assert_eq!([track.h, used.h, knob.w, knob.h], [2.0, 2.0, 10.0, 10.0]);
                assert_eq!(track.y + 1.0, knob.y + 5.0, "in the middle");
                // It looks the same under the pointer and in use.
                let middle = [knob.x + 5.0, knob.y + 5.0];
                f.move_to(middle);
                assert_eq!(quads(&f), before);
                f.down(middle, 1, NONE);
                assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), 0.0);
                let sizes = |quads: Vec<(Rect, _)>| quads.into_iter().map(|(r, _)| [r.y, r.h]);
                assert!(sizes(quads(&f)).take(3).eq(sizes(before)));
            }
        }
    }

    #[test]
    fn a_centred_one_is_filled_from_the_middle_to_the_knob() {
        for (value, left, right) in [(-27.0, 0.5, 0.5), (-60.0, 0.0, 0.5), (6.0, 0.5, 1.0)] {
            let slider = Slider::new("Pan", "", -60.0..=6.0, 0.5, value).bare();
            let (mut f, id) = Fixture::with(slider.centered());
            f.clear_focus();
            let track = f.tree.rect(id);
            let accent = f.tree.theme().accent();
            let used = f.painted().into_iter().find_map(|item| match item {
                Primitive::Quad { rect, fill, .. } if fill == accent => Some(rect),
                _ => None,
            });
            let used = used.expect("its used part");
            let along = |x: f32| (x - track.x) / track.w;
            assert!((along(used.x) - left).abs() < 0.02, "{value} {used:?}");
            assert!(
                (along(used.x + used.w) - right).abs() < 0.02,
                "{value} {used:?}"
            );
        }
    }

    #[test]
    fn a_press_beside_the_thin_track_still_moves_it() {
        for slider in [volume(), volume().one_line(), volume().bare()] {
            let (mut f, id) = Fixture::with(slider);
            let track = f.tree.get::<Slider>(id).unwrap().track(f.tree.rect(id));
            let middle = track.y + track.h / 2.0;
            for away in [-7.0, 7.0] {
                f.down([track.x + track.w / 2.0, middle + away], 1, NONE);
                assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), -27.0);
                f.up([0.0, 0.0]);
                f.key(Key::End, NONE);
            }
        }
        // And just past both ends, beside the label and the value.
        let (mut f, id) = Fixture::with(volume().one_line());
        let track = f.tree.get::<Slider>(id).unwrap().track(f.tree.rect(id));
        for (x, value) in [(track.x - 6.5, -60.0), (track.x + track.w + 6.5, 6.0)] {
            f.down([x, track.y], 1, NONE);
            assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), value);
            f.up([x, track.y]);
        }
    }

    #[test]
    fn a_value_is_typed_after_enter_or_a_click_on_the_one_it_shows() {
        let (mut f, id) = Fixture::with(volume());
        f.key(Key::Tab, NONE);
        f.key(Key::Enter, NONE);
        f.send(Event::Text("-6".into()));
        let done = f.key(Key::Enter, NONE);
        assert_eq!(actions(done), [Action::ValueChanged(-6.0)]);
        // The value is at the top right.
        let rect = f.tree.rect(id);
        let value = [rect.x + rect.w - 4.0, rect.y + 4.0];
        f.down(value, 1, NONE);
        f.up(value);
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), -6.0);
        f.send(Event::Text("3 dB".into()));
        f.key(Key::Enter, NONE);
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), 3.0);
        f.key(Key::Enter, NONE);
        f.send(Event::Text("40".into()));
        f.key(Key::Enter, NONE);
        let typing = f.tree.get::<Slider>(id).unwrap().typing();
        let why = typing.and_then(|(_, why)| why).expect("it says why");
        assert!(why.contains(" to "), "{why}");
        f.key(Key::Escape, NONE);
        assert!(f.tree.get::<Slider>(id).unwrap().typing().is_none());
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), 3.0);
    }

    fn volume() -> Slider {
        Slider::new("Volume", " dB", -60.0..=6.0, 0.5, 0.0)
    }

    #[test]
    fn keys_move_it_by_steps_pages_and_to_the_ends() {
        let (mut f, id) = Fixture::with(volume());
        for (key, value) in [
            (Key::Right, 0.5),
            (Key::Up, 1.0),
            (Key::Left, 0.5),
            (Key::Down, 0.0),
            (Key::PageDown, -5.0),
            (Key::PageUp, 0.0),
            (Key::End, 6.0),
            (Key::Home, -60.0),
        ] {
            let outcome = f.key(key, NONE);
            assert_eq!(actions(outcome), [Action::ValueChanged(value)], "{key:?}");
        }
        assert_eq!(actions(f.key(Key::Left, NONE)), [], "already at the end");
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), -60.0);
    }

    #[test]
    fn the_end_is_reachable_when_steps_do_not_divide_the_range() {
        let (mut f, id) = Fixture::with(Slider::new("Mix", "", 0.0..=1.0, 0.3, 0.0));
        for (key, text) in [
            (Key::End, "1.0"),
            (Key::Left, "0.9"),
            (Key::Left, "0.6"),
            (Key::Right, "0.9"),
            (Key::Right, "1.0"),
            (Key::PageDown, "0.0"),
            (Key::PageUp, "1.0"),
        ] {
            f.key(key, NONE);
            let slider = f.tree.get::<Slider>(id).unwrap();
            assert_eq!(slider.value_text(), text, "{key:?}");
        }
    }

    #[test]
    fn a_value_that_is_not_a_number_is_ignored() {
        let mut slider = volume();
        assert!(!slider.set_value(f64::NAN));
        assert_eq!(slider.value(), 0.0);
        assert!(slider.set_value(f64::INFINITY));
        assert_eq!(slider.value(), 6.0);
        let slider = Slider::new("Volume", "", 1.0..=2.0, 0.5, f64::NAN);
        assert_eq!(slider.value(), 1.0);
    }

    #[test]
    fn a_range_of_one_value_can_be_drawn() {
        let (mut f, id) = Fixture::with(Slider::new("Fixed", "", 0.0..=0.0, 1.0, 0.0));
        f.down(f.at(id, 0.9, 0.75), 1, NONE);
        f.key(Key::Right, NONE);
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), 0.0);
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        assert!(scene.items().next().is_some());
        assert_finite(&scene);
    }

    #[test]
    #[should_panic(expected = "run forwards")]
    fn a_backwards_range_is_refused() {
        Slider::new("Volume", "", 1.0..=0.0, 0.1, 0.0);
    }

    #[test]
    fn a_cancelled_drag_stops_following_the_pointer() {
        let (mut f, id) = Fixture::with(volume());
        f.down(f.at(id, 0.5, 0.75), 1, NONE);
        f.send(Event::PointerCancel);
        let point = f.at(id, 0.9, 0.75);
        assert_eq!(actions(f.send(Event::PointerMove { point })), []);
    }

    #[test]
    fn dragging_follows_the_pointer_even_outside() {
        let (mut f, id) = Fixture::with(volume());
        f.down(f.at(id, 0.5, 0.75), 1, NONE);
        assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), -27.0);
        let far = f.at(id, 3.0, 9.0);
        let moved = f.send(Event::PointerMove { point: far });
        assert_eq!(actions(moved), [Action::ValueChanged(6.0)]);
        f.up(far);
        let back = f.at(id, 0.0, 0.75);
        assert_eq!(actions(f.send(Event::PointerMove { point: back })), []);
    }

    #[test]
    fn it_describes_itself() {
        let (f, id) = Fixture::with(volume());
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::Slider);
        assert_eq!(node.label(), Some("Volume"));
        assert_eq!(node.value(), Some("0.0 dB"));
        assert_eq!(node.numeric_value(), Some(0.0));
        assert_eq!(node.min_numeric_value(), Some(-60.0));
        assert_eq!(node.max_numeric_value(), Some(6.0));
        assert_eq!(node.numeric_value_step(), Some(0.5));
    }

    #[test]
    fn on_one_line_the_pointer_follows_the_track() {
        let (mut f, id) = Fixture::with(volume().one_line());
        assert_eq!(f.tree.rect(id).h, look::CONTROL_HEIGHT);
        let track = f.tree.get::<Slider>(id).unwrap().track(f.tree.rect(id));
        let y = track.y + track.h / 2.0;
        // The label and value on either side leave less room for the track.
        assert!(track.x > f.tree.rect(id).x && track.w < f.tree.rect(id).w);
        for (along, value) in [(0.5, -27.0), (1.0, 6.0), (0.0, -60.0)] {
            f.down([track.x + track.w * along, y], 1, NONE);
            assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), value);
            f.up([track.x, y]);
        }
    }

    #[test]
    fn on_one_line_the_track_stays_put_as_the_value_changes() {
        let (mut f, id) = Fixture::with(volume().one_line());
        let track = |f: &Fixture| f.tree.get::<Slider>(id).unwrap().track(f.tree.rect(id));
        let before = track(&f);
        for key in [Key::Home, Key::End] {
            f.key(key, NONE);
            assert_eq!(track(&f), before);
        }
    }

    #[test]
    fn a_disabled_one_cannot_be_moved() {
        let (mut f, id) = Fixture::with(volume());
        let value = |f: &Fixture| f.tree.get::<Slider>(id).unwrap().value();
        let before = value(&f);
        f.tree.get_mut::<Slider>(id).unwrap().set_disabled(true);
        assert_eq!(actions(f.down(f.at(id, 0.9, 0.75), 1, NONE)), []);
        f.up(f.at(id, 0.9, 0.75));
        assert_eq!(actions(f.key(Key::Home, NONE)), []);
        assert_eq!(value(&f), before);
    }

    #[test]
    fn a_bare_one_is_all_track() {
        let (mut f, id) = Fixture::with(volume().bare());
        let rect = f.tree.rect(id);
        assert_eq!(rect.h, look::CONTROL_HEIGHT);
        let track = f.tree.get::<Slider>(id).unwrap().track(rect);
        assert_eq!((track.x, track.w), (rect.x, rect.w));
        for (along, value) in [(0.5, -27.0), (0.999, 6.0), (0.001, -60.0)] {
            f.down(f.at(id, along, 0.5), 1, NONE);
            assert_eq!(f.tree.get::<Slider>(id).unwrap().value(), value);
            f.up(f.at(id, along, 0.5));
        }
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        let is_text = |item: &Primitive| matches!(item, Primitive::Text { .. });
        assert!(!scene.items().any(|(item, _)| is_text(item)));
    }

    #[test]
    fn on_one_line_pressing_the_label_or_value_changes_nothing() {
        let (mut f, id) = Fixture::with(volume().one_line());
        for x in [0.02, 0.98] {
            assert_eq!(actions(f.down(f.at(id, x, 0.5), 1, NONE)), []);
            let point = f.at(id, 0.5, 0.5);
            assert_eq!(actions(f.send(Event::PointerMove { point })), []);
            f.up(point);
        }
        assert_eq!(f.tree.focused(), Some(id));
    }

    #[test]
    fn a_value_can_be_written_in_its_own_way() {
        let slider = volume().shown_as(|value| format!("number {value}"));
        assert_eq!(slider.value_text(), "number 0");
    }
}
