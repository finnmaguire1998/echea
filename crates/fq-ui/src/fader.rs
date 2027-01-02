//! A tall volume control: a slider turned upright.

use fq_gfx::{Rect, Scene};

use crate::{
    access::Request,
    dial::DialRange,
    entry, look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
    turn::{self, Turn},
    value_box::{Typed, ValueBox},
};

/// The quietest, which is off, and the loudest, in decibels.
const LOWEST: f64 = -60.0;
const HIGHEST: f64 = 6.0;
/// How far an arrow key, or Page Up or Down, moves it, in decibels.
const STEP: f64 = 0.5;
const PAGE: f64 = 3.0;
/// How much finer a drag is with Shift.
const FINE: f64 = 10.0;
/// The width it takes.
pub const WIDTH: f32 = 28.0;
/// The height where nothing says how tall to be.
const HEIGHT: f32 = 144.0;
const TRACK: f32 = 2.0;
const KNOB: f32 = 10.0;

/// How far up a fader or a meter a volume is, from 0 to 1. There is more room near 0 dB,
/// where it matters.
pub fn along(db: f32) -> f32 {
    let part =
        (db.clamp(LOWEST as f32, HIGHEST as f32) - LOWEST as f32) / (HIGHEST - LOWEST) as f32;
    part * part
}

/// The volume this far up.
fn at(along: f64) -> f64 {
    LOWEST + (HIGHEST - LOWEST) * along.clamp(0.0, 1.0).sqrt()
}

/// Where the knob's middle can be in a fader or a meter that covers `area`: the bottom,
/// and how far up it goes.
pub fn travel(area: Rect) -> (f32, f32) {
    let height = (area.h - KNOB).max(0.0);
    (area.y + area.h - KNOB / 2.0, height)
}

/// Where a drag began. Every move is measured from there.
struct Drag {
    y: f32,
    value: f64,
    fine: bool,
}

/// Sends [`Action::ValueChanged`] with decibels. Dragging up turns it up, and never makes
/// it jump to the pointer. A double click puts it back to 0.
pub struct Fader {
    label: String,
    value: f64,
    /// A knob is linked to it.
    linked: bool,
    drag: Option<Drag>,
    typing: Option<ValueBox>,
}

impl Fader {
    pub fn new(label: impl Into<String>, value: f64) -> Self {
        let mut fader = Self {
            label: label.into(),
            value: 0.0,
            linked: false,
            drag: None,
            typing: None,
        };
        fader.set_value(value);
        fader
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    /// What has been typed, and why it cannot be used, if typing.
    pub fn typing(&self) -> Option<(&str, Option<&str>)> {
        let typing = self.typing.as_ref()?;
        Some((typing.text(), typing.error()))
    }

    /// Changes the value without reporting it. It keeps tenths of a decibel, and ignores
    /// what is not a number. A drag in progress carries on. Returns whether it changed.
    pub fn set_value(&mut self, value: f64) -> bool {
        if value.is_nan() {
            return false;
        }
        // Adding zero turns -0.0 into 0.0, which has no minus sign.
        let value = (value.clamp(LOWEST, HIGHEST) * 10.0).round() / 10.0 + 0.0;
        let changed = value != self.value;
        self.value = value;
        changed
    }

    /// A volume as it is typed, such as "−6.5 dB", or "Off" at the bottom.
    pub fn words(value: f64) -> String {
        if value <= LOWEST {
            "Off".into()
        } else if value < 0.0 {
            format!("−{:.1} dB", -value)
        } else {
            format!("{value:.1} dB")
        }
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
                let range = DialRange {
                    min: LOWEST,
                    max: HIGHEST,
                    default: 0.0,
                    exponential: false,
                    whole: false,
                };
                match entry::parse(&words, range, &Self::words) {
                    Ok(value) => {
                        self.typing = None;
                        self.change(value, ctx);
                    }
                    Err(why) if !leaving => typing.refuse(why),
                    Err(_) => self.typing = None,
                }
            }
        }
        ctx.redraw();
        Handled::Yes
    }

    fn change(&mut self, value: f64, ctx: &mut EventCtx) {
        if self.set_value(value) {
            ctx.emit(Action::ValueChanged(self.value));
        }
    }

    fn drag_to(&mut self, y: f32, ctx: &mut EventCtx) {
        let Some(drag) = &self.drag else { return };
        let (_, height) = travel(Rect::new(0.0, 0.0, ctx.size().w, ctx.size().h));
        let mut moved = f64::from(drag.y - y) / f64::from(height.max(1.0));
        if drag.fine {
            moved /= FINE;
        }
        let value = if moved == 0.0 {
            drag.value
        } else {
            at(f64::from(along(drag.value as f32)) + moved)
        };
        self.change(value, ctx);
    }
}

impl Turn for Fader {
    fn place(&self) -> f64 {
        f64::from(along(self.value as f32))
    }

    fn turn_to(&mut self, place: f64) -> Option<Action> {
        self.set_value(at(place))
            .then_some(Action::ValueChanged(self.value))
    }

    fn set_linked(&mut self, linked: bool) -> bool {
        std::mem::replace(&mut self.linked, linked) != linked
    }

    fn start_typing(&mut self) {
        self.typing = Some(ValueBox::new(Self::words(self.value)));
    }
}

impl Widget for Fader {
    fn turn(&mut self) -> Option<&mut dyn Turn> {
        Some(self)
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if let Some(typing) = &mut self.typing {
            typing.layout(ctx);
        }
        let height = if max.h.is_finite() { max.h } else { HEIGHT };
        Size::new(WIDTH.min(max.w), height)
    }

    fn takes_text(&self) -> bool {
        self.typing.is_some()
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        if let Some(typing) = &self.typing {
            typing.paint(ctx, scene);
        }
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.typing.is_some() {
            return self.typed(ctx, event);
        }
        match *event {
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                repeat: false,
            } if !(modifiers.command || modifiers.word || modifiers.control) => {
                self.start_typing();
                ctx.redraw();
            }
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => {
                ctx.request_focus();
                if clicks == 2 {
                    self.drag = None;
                    self.change(0.0, ctx);
                } else {
                    self.drag = Some(Drag {
                        y: point[1],
                        value: self.value,
                        fine: modifiers.shift,
                    });
                }
            }
            Event::PointerMove { point } if self.drag.is_some() => self.drag_to(point[1], ctx),
            Event::PointerUp { .. } | Event::PointerCancel if self.drag.is_some() => {
                self.drag = None;
            }
            // Otherwise the panel would move under the pointer.
            Event::Scroll { .. } if self.drag.is_some() => {}
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let value = match key {
                    Key::Up => self.value + STEP,
                    Key::Down => self.value - STEP,
                    Key::PageUp => self.value + PAGE,
                    Key::PageDown => self.value - PAGE,
                    Key::Home => LOWEST,
                    Key::End => HIGHEST,
                    _ => return Handled::No,
                };
                self.change(value, ctx);
            }
            Event::Access(Request::Increment) => self.change(self.value + STEP, ctx),
            Event::Access(Request::Decrement) => self.change(self.value - STEP, ctx),
            Event::Access(Request::SetNumber(value)) => self.change(value, ctx),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let (bottom, height) = travel(area);
        let middle = area.x + area.w / 2.0;
        let y = bottom - height * along(self.value as f32);
        let track = |top: f32| {
            Rect::new(
                middle - TRACK / 2.0,
                top,
                TRACK,
                (bottom + KNOB / 2.0 - top).max(0.0),
            )
        };
        scene.fill(track(area.y), TRACK / 2.0, theme.slider_track());
        scene.fill(track(y), TRACK / 2.0, theme.accent());
        let knob = Rect::new(middle - KNOB / 2.0, y - KNOB / 2.0, KNOB, KNOB);
        scene.fill(knob, KNOB / 2.0, theme.text());
        if self.linked {
            turn::mark(scene, theme, area);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, knob, KNOB / 2.0);
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::UpDown
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{COMMAND, Fixture, NONE, SHIFT, actions};
    use crate::tree::WidgetId;

    fn fader(value: f64) -> (Fixture, WidgetId) {
        Fixture::with(Fader::new("Volume", value))
    }

    fn value(f: &Fixture, id: WidgetId) -> f64 {
        f.tree.get::<Fader>(id).unwrap().value()
    }

    fn move_to(f: &mut Fixture, point: [f32; 2]) -> Vec<Action> {
        actions(f.send(Event::PointerMove { point }))
    }

    #[test]
    fn a_volume_never_jumps_to_the_pointer() {
        let (mut f, id) = fader(-12.0);
        let (low, higher) = (f.at(id, 0.5, 0.9), f.at(id, 0.5, 0.8));
        assert_eq!(actions(f.down(low, 1, NONE)), []);
        let moved = actions(f.send(Event::PointerMove { point: higher }));
        assert!(
            matches!(moved[..], [Action::ValueChanged(value)] if value > -12.0 && value < -6.0),
            "{moved:?}"
        );
        f.up(higher);
        assert_eq!(move_to(&mut f, low), [], "the drag is over");
    }

    #[test]
    fn a_drag_ends_at_off_and_at_the_loudest_and_comes_back() {
        let (mut f, id) = fader(-6.0);
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, NONE);
        move_to(&mut f, [x, y - 5_000.0]);
        assert_eq!(value(&f, id), 6.0);
        move_to(&mut f, [x, y + 5_000.0]);
        assert_eq!(value(&f, id), -60.0);
        move_to(&mut f, [x, y]);
        assert_eq!(value(&f, id), -6.0, "back to exactly where it was");
    }

    #[test]
    fn shift_makes_a_drag_ten_times_finer() {
        let (mut f, id) = fader(-12.0);
        let [x, y] = f.at(id, 0.5, 0.5);
        f.down([x, y], 1, NONE);
        move_to(&mut f, [x, y - 20.0]);
        let coarse = value(&f, id) + 12.0;
        move_to(&mut f, [x, y]);
        f.up([x, y]);
        f.down([x, y], 1, SHIFT);
        move_to(&mut f, [x, y - 200.0]);
        assert!((value(&f, id) + 12.0 - coarse).abs() < 0.11, "{coarse}");
    }

    #[test]
    fn a_double_click_goes_back_to_0() {
        let (mut f, id) = fader(-20.0);
        let point = f.at(id, 0.5, 0.2);
        assert_eq!(actions(f.down(point, 1, NONE)), []);
        f.up(point);
        assert_eq!(actions(f.down(point, 2, NONE)), [Action::ValueChanged(0.0)]);
        assert_eq!(move_to(&mut f, [point[0], point[1] + 3.0]), []);
    }

    #[test]
    fn keys_move_it_by_steps_pages_and_to_the_ends() {
        let (mut f, id) = fader(-12.0);
        for (key, expected) in [
            (Key::Up, -11.5),
            (Key::Down, -12.0),
            (Key::PageUp, -9.0),
            (Key::PageDown, -12.0),
            (Key::End, 6.0),
            (Key::Home, -60.0),
        ] {
            assert_eq!(actions(f.key(key, NONE)), [Action::ValueChanged(expected)]);
        }
        assert_eq!(actions(f.key(Key::Down, NONE)), [], "already at the end");
        for key in [Key::Left, Key::Space] {
            assert!(!f.key(key, NONE).used, "{key:?}");
        }
        assert!(!f.key(Key::Up, COMMAND).used);
        assert_eq!(value(&f, id), -60.0);
    }

    #[test]
    fn a_volume_can_be_typed() {
        let (mut f, id) = fader(-12.0);
        f.key(Key::Tab, NONE);
        f.key(Key::Enter, NONE);
        f.send(Event::Text("-6".into()));
        let done = f.key(Key::Enter, NONE);
        assert_eq!(actions(done), [Action::ValueChanged(-6.0)]);
        f.key(Key::Enter, NONE);
        f.send(Event::Text("loud".into()));
        assert_eq!(actions(f.key(Key::Enter, NONE)), []);
        let typing = f.tree.get::<Fader>(id).unwrap().typing();
        let why = typing.and_then(|(_, why)| why).expect("it says why");
        assert!(why.starts_with("Type a value"), "{why}");
        f.key(Key::Escape, NONE);
        assert!(f.tree.get::<Fader>(id).unwrap().typing().is_none());
        assert_eq!(value(&f, id), -6.0);
        // A press elsewhere uses what was typed.
        f.key(Key::Enter, NONE);
        f.send(Event::Text("off".into()));
        f.down([2_000.0, 2_000.0], 1, NONE);
        assert_eq!(value(&f, id), -60.0);
    }

    #[test]
    fn there_is_more_room_near_0() {
        assert_eq!(along(-60.0), 0.0);
        assert_eq!(along(6.0), 1.0);
        assert!((along(0.0) - (60.0f32 / 66.0).powi(2)).abs() < 1e-6);
    }
}
