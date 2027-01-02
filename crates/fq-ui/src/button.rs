//! A button with a text label or an icon.

use std::{
    borrow::Cow,
    cell::Cell,
    time::{Duration, Instant},
};

use fq_gfx::{Color, Primitive, Scene, TextLayout};

use crate::{
    access::Request,
    help::Help,
    icon::Icon,
    look, motion,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Motion, PaintCtx, PointerShape, Pointing,
        Size, Widget,
    },
};

// What moves by itself. Some widgets are a menu at times and a button at others, so only
// what means the same in both has the same number as in `menu.rs`.
const OVER: u8 = 0;
const PRESSED: u8 = 1;
const ON: u8 = 4;

/// How much of its colour an icon keeps while its button cannot be used.
const DISABLED: f32 = 0.45;

/// How long a swelling light takes to ebb and return.
const SWELL: Duration = Duration::from_secs(2);
/// The most of its light that the swell takes away.
const EBB: f32 = 0.4;

pub struct Button {
    label: String,
    /// Drawn instead of the label.
    icon: Option<Icon>,
    /// The keys that do the same.
    shortcut: String,
    /// Said in place of the label, if that is only a letter.
    name: Option<&'static str>,
    /// Explains it. Can be empty.
    about: Cow<'static, str>,
    primary: bool,
    quiet: bool,
    disabled: bool,
    width: Option<f32>,
    shaped: Option<TextLayout>,
    /// The mouse button went down here and has not been released.
    held: bool,
    /// While held, whether releasing now would press the button.
    armed: bool,
    /// Set if the light swells, with when it began.
    swells: Option<Cell<Option<Instant>>>,
}

impl Button {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: String::new(),
            name: None,
            about: Cow::Borrowed(""),
            primary: false,
            quiet: false,
            disabled: false,
            width: None,
            shaped: None,
            held: false,
            armed: false,
            swells: None,
        }
    }

    /// Changes the word on it. Returns whether that was a change.
    pub fn set_label(&mut self, label: &str) -> bool {
        if self.label == label {
            return false;
        }
        label.clone_into(&mut self.label);
        self.shaped = None;
        true
    }

    /// Shows that something is on. A word gets the accent behind it, and an icon a quiet box.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// Has no box until the pointer is over it, unless it is primary.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Shows only the icon. The label still says what it does.
    pub fn icon_only(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Said after the name in its help, such as "⌘Z".
    pub fn shortcut(mut self, keys: impl Into<String>) -> Self {
        self.set_shortcut(keys);
        self
    }

    pub fn set_shortcut(&mut self, keys: impl Into<String>) {
        self.shortcut = keys.into();
    }

    /// How much of a press to show now, from 0 to 1. Ask in every frame.
    pub fn pressed(&self, ctx: &PaintCtx) -> f32 {
        ctx.ease(PRESSED, self.armed.into(), motion::press(self.armed))
    }

    /// Explains what it is for, while the pointer rests on it.
    pub fn about(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        self.about = text.into();
        self
    }

    /// Its name in that explanation, if the label is only a letter.
    pub fn named(mut self, name: &'static str) -> Self {
        self.name = Some(name);
        self
    }

    /// While it is lit, its colour swells slowly, once every two seconds, and never goes
    /// out. It holds still unless all movement may show.
    pub fn swelling(mut self) -> Self {
        self.swells = Some(Cell::new(None));
        self
    }

    /// How much of its light the swell takes away now.
    fn ebb(&self, ctx: &PaintCtx) -> f32 {
        let Some(since) = &self.swells else {
            return 0.0;
        };
        if ctx.motion() != Motion::Full {
            return 0.0;
        }
        let start = since.get().unwrap_or(ctx.now());
        since.set(Some(start));
        let gone = ctx.now().saturating_duration_since(start);
        let turn = gone.as_secs_f32() / SWELL.as_secs_f32();
        EBB * (1.0 - (turn * std::f32::consts::TAU).cos()) / 2.0
    }

    /// Shows it faintly. It cannot be pressed, and does not take the keyboard.
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }

    /// Fixes the width, so that nothing moves when the label changes.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Shows it faintly while it cannot be pressed. Returns whether that is a change.
    pub fn set_disabled(&mut self, disabled: bool) -> bool {
        if disabled {
            (self.held, self.armed) = (false, false);
        }
        std::mem::replace(&mut self.disabled, disabled) != disabled
    }

    /// As [`primary`](Self::primary), on or off. Returns whether that is a change.
    pub fn set_primary(&mut self, primary: bool) -> bool {
        std::mem::replace(&mut self.primary, primary) != primary
    }

    /// The colours of the box, which can be see-through, and of what is on it.
    fn colors(&self, ctx: &PaintCtx) -> (Color, Color) {
        let theme = ctx.theme();
        let hovered = ctx.hovered() && !self.disabled;
        let over = ctx.ease(OVER, hovered.into(), motion::hover(hovered));
        let pressed = self.pressed(ctx);
        let on = ctx.ease(ON, self.primary.into(), motion::SWITCH);
        let quiet = [
            theme.control(),
            theme.control_hovered(),
            theme.control_pressed(),
        ];
        let choose = |[rest, hover, press]: [Color; 3]| rest.mix(hover, over).mix(press, pressed);
        let Some(icon) = self.icon else {
            let accent = [
                theme.accent(),
                theme.accent_hovered(),
                theme.accent_pressed(),
            ];
            let [mut rest, hover, press] = quiet;
            let mut ink = theme.text();
            if self.quiet {
                rest = Color::TRANSPARENT;
                ink = theme.faint_text().mix(ink, over.max(pressed));
            }
            let fill = choose([rest, hover, press]).mix(choose(accent), on);
            let ink = if self.disabled {
                theme.faint_text()
            } else {
                ink.mix(theme.on_accent(), on)
            };
            return (fill, ink);
        };
        if self.disabled {
            let ink = theme.faint_text().with_opacity(DISABLED);
            return (Color::TRANSPARENT, ink);
        }
        let [_, hover, press] = quiet;
        let lit = theme.control_on();
        let press = match icon {
            // Red is hard to see on the colour of a press.
            Icon::Record => press.mix(lit, on),
            _ => press,
        };
        let fill = choose([lit.with_opacity(on), hover.mix(lit, on), press]);
        let ink = match icon {
            Icon::Record => {
                let light = theme.text().mix(theme.recording(), on);
                light.with_opacity(1.0 - self.ebb(ctx))
            }
            Icon::Play | Icon::Stop => theme.text(),
            _ => {
                let bright = on.max(over).max(pressed);
                theme.faint_text().mix(theme.text(), bright)
            }
        };
        (fill, ink)
    }
}

impl Widget for Button {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.disabled {
            ctx.accept_focus();
        }
        let usual = if self.icon.is_some() {
            look::ICON_BUTTON_WIDTH
        } else {
            let label = self
                .shaped
                .get_or_insert_with(|| ctx.text.layout(&self.label, look::STRONG_TEXT, None));
            label.width() + 2.0 * look::BUTTON_PADDING
        };
        let width = self.width.unwrap_or(usual);
        Size::new(width.min(max.w), look::CONTROL_HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if self.disabled {
            return Handled::No;
        }
        match *event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                (self.held, self.armed) = (true, true);
                ctx.redraw();
            }
            Event::PointerMove { point } if self.held => {
                self.armed = ctx.contains(point);
                ctx.redraw();
            }
            Event::PointerUp { point } if self.held => {
                (self.held, self.armed) = (false, false);
                ctx.redraw();
                if ctx.contains(point) {
                    ctx.flash(PRESSED);
                    ctx.emit(Action::Pressed);
                }
            }
            Event::PointerCancel => {
                (self.held, self.armed) = (false, false);
                ctx.redraw();
            }
            Event::KeyDown {
                key: Key::Enter | Key::Space,
                modifiers,
                repeat,
            } if !modifiers.command => {
                // Holding the key down must not press the button repeatedly.
                if !repeat {
                    ctx.flash(PRESSED);
                    ctx.emit(Action::Pressed);
                }
            }
            Event::Access(Request::Press) => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let (fill, color) = self.colors(ctx);
        if fill != Color::TRANSPARENT {
            scene.fill(rect, look::RADIUS, fill);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, rect, look::RADIUS);
        }
        scene.push_clip(rect);
        let middle = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
        if let Some(icon) = self.icon {
            icon.paint(scene, middle, color);
        } else if let Some(layout) = &self.shaped {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [
                    middle[0] - layout.width() / 2.0,
                    middle[1] - layout.height() / 2.0,
                ],
                color,
            });
        }
        scene.pop_clip();
    }

    fn help(&self) -> Option<Help> {
        let says_more = self.icon.is_some() || !self.about.is_empty();
        says_more.then(|| Help {
            name: self.name.unwrap_or(&self.label).into(),
            shortcut: self.shortcut.clone(),
            about: self.about.clone(),
            ..Help::default()
        })
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        if self.disabled {
            PointerShape::Usual
        } else {
            PointerShape::Hand
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.label.as_str());
        node.add_action(accesskit::Action::Click);
        node.add_action(accesskit::Action::Focus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        look::Theme,
        testing::{COMMAND, Fixture, NONE, actions},
        tree::{Motion, WidgetId},
    };
    use std::time::{Duration, Instant};

    #[test]
    fn what_is_disabled_or_primary_can_change_later() {
        let mut button = Button::new("Add");
        assert!(button.set_disabled(true) && !button.set_disabled(true));
        assert!(button.set_disabled(false));
        assert!(button.set_primary(true) && !button.set_primary(true));
    }

    #[test]
    fn a_click_presses_it_on_release() {
        let (mut f, id) = Fixture::with(Button::new("Play"));
        let middle = f.at(id, 0.5, 0.5);
        assert_eq!(actions(f.down(middle, 1, NONE)), []);
        assert_eq!(actions(f.up(middle)), [Action::Pressed]);
        assert_eq!(actions(f.up(middle)), []);
    }

    #[test]
    fn releasing_elsewhere_does_not_press_it() {
        let (mut f, id) = Fixture::with(Button::new("Play"));
        f.down(f.at(id, 0.5, 0.5), 1, NONE);
        assert_eq!(actions(f.up(f.at(id, 0.5, 4.0))), []);
    }

    #[test]
    fn enter_and_space_press_it_once() {
        let (mut f, _) = Fixture::with(Button::new("Play"));
        assert_eq!(actions(f.key(Key::Enter, NONE)), [Action::Pressed]);
        assert_eq!(actions(f.key(Key::Space, NONE)), [Action::Pressed]);
        assert_eq!(actions(f.key(Key::Space, COMMAND)), []);
        let held = f.send(Event::KeyDown {
            key: Key::Space,
            modifiers: NONE,
            repeat: true,
        });
        assert_eq!(actions(held), []);
    }

    #[test]
    fn a_disabled_button_does_nothing() {
        let (mut f, id) = Fixture::with(Button::new("Play").disabled());
        assert_eq!(f.tree.focused(), None);
        let middle = f.at(id, 0.5, 0.5);
        assert_eq!(actions(f.down(middle, 1, NONE)), []);
        assert_eq!(actions(f.up(middle)), []);
        assert_eq!(actions(f.key(Key::Enter, NONE)), []);
        let (usual, _) = Fixture::with(Button::new("Play"));
        assert_ne!(f.inks(), usual.inks());
    }

    #[test]
    fn it_describes_itself() {
        let (f, id) = Fixture::with(Button::new("Play"));
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::Button);
        assert_eq!(node.label(), Some("Play"));
    }

    /// The colour of the box behind an icon, and of the icon.
    fn seen(f: &Fixture, id: WidgetId) -> (Option<Color>, Color) {
        let mut inks: Vec<_> = drawing(f, id).iter().map(ink).collect();
        inks.dedup();
        assert_eq!(inks.len(), 1, "an icon has one colour");
        (f.box_of(id), inks[0])
    }

    fn ink(item: &Primitive) -> Color {
        match item {
            Primitive::Line { color, .. }
            | Primitive::Arc { color, .. }
            | Primitive::Triangle { color, .. } => *color,
            Primitive::Quad { fill, .. } => *fill,
            _ => panic!("{item:?} is not part of an icon"),
        }
    }

    /// Everything drawn on the button, without its box and focus ring.
    fn drawing(f: &Fixture, id: WidgetId) -> Vec<Primitive> {
        let area = f.tree.rect(id);
        let items = f.painted().into_iter().filter(|item| match item {
            Primitive::Quad { rect, border, .. } => *rect != area && *border == 0.0,
            _ => true,
        });
        items.collect()
    }

    fn icon_button(icon: Icon) -> Button {
        Button::new("Its name").icon_only(icon)
    }

    /// Without the keyboard, and with the pointer elsewhere.
    fn resting(button: Button, theme: Theme) -> (Fixture, WidgetId) {
        let (mut f, id) = Fixture::with(button);
        f.tree.set_theme(theme);
        f.clear_focus();
        (f, id)
    }

    #[test]
    fn an_icon_has_no_box_at_rest() {
        for theme in Theme::ALL {
            for icon in Icon::ALL {
                let (f, id) = resting(icon_button(icon), theme);
                let color = match icon {
                    Icon::Play | Icon::Stop | Icon::Record => theme.text(),
                    _ => theme.faint_text(),
                };
                assert_eq!(seen(&f, id), (None, color), "{icon:?}");
            }
        }
    }

    #[test]
    fn an_icon_gets_a_box_under_the_pointer() {
        for theme in Theme::ALL {
            for icon in Icon::ALL {
                for button in [icon_button(icon), icon_button(icon).primary()] {
                    let is_recording = button.primary && icon == Icon::Record;
                    let expected = if button.primary {
                        theme.control_on()
                    } else {
                        theme.control_hovered()
                    };
                    let (mut f, id) = resting(button, theme);
                    f.move_to(f.at(id, 0.5, 0.5));
                    let (fill, color) = seen(&f, id);
                    assert_eq!(fill, Some(expected), "{icon:?}");
                    if !is_recording {
                        assert_eq!(color, theme.text(), "{icon:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_icon_stands_out_while_pressed() {
        for theme in Theme::ALL {
            for icon in Icon::ALL {
                let (mut f, id) = resting(icon_button(icon), theme);
                f.down(f.at(id, 0.5, 0.5), 1, NONE);
                let expected = (Some(theme.control_pressed()), theme.text());
                assert_eq!(seen(&f, id), expected, "{icon:?}");
            }
        }
    }

    #[test]
    fn an_icon_that_is_on_keeps_a_quiet_box() {
        for theme in Theme::ALL {
            for icon in [Icon::Snap, Icon::Click] {
                let (f, id) = resting(icon_button(icon).primary(), theme);
                assert_eq!(seen(&f, id), (Some(theme.control_on()), theme.text()));
            }
        }
    }

    #[test]
    fn recording_is_red_in_every_state() {
        for theme in Theme::ALL {
            let (mut f, id) = resting(icon_button(Icon::Record).primary(), theme);
            let red = theme.recording();
            assert_eq!(seen(&f, id), (Some(theme.control_on()), red));
            let point = f.at(id, 0.5, 0.5);
            f.move_to(point);
            assert_eq!(seen(&f, id), (Some(theme.control_on()), red));
            f.down(point, 1, NONE);
            assert_eq!(seen(&f, id), (Some(theme.control_on()), red));
        }
    }

    #[test]
    fn an_icon_that_cannot_be_used_is_faint_even_under_the_pointer() {
        for theme in Theme::ALL {
            for button in [icon_button(Icon::Undo), icon_button(Icon::Play)] {
                let (mut f, id) = resting(button.disabled(), theme);
                let expected = (None, theme.faint_text().with_opacity(0.45));
                assert_eq!(seen(&f, id), expected);
                f.move_to(f.at(id, 0.5, 0.5));
                assert_eq!(seen(&f, id), expected);
            }
        }
    }

    #[test]
    fn a_word_keeps_its_box_and_is_filled_when_lit() {
        for theme in Theme::ALL {
            for (button, boxes, ink) in [
                (
                    Button::new("Save"),
                    [
                        theme.control(),
                        theme.control_hovered(),
                        theme.control_pressed(),
                    ],
                    theme.text(),
                ),
                (
                    Button::new("M").primary(),
                    [
                        theme.accent(),
                        theme.accent_hovered(),
                        theme.accent_pressed(),
                    ],
                    theme.on_accent(),
                ),
            ] {
                let (mut f, id) = resting(button, theme);
                let point = f.at(id, 0.5, 0.5);
                let look = |f: &Fixture| (f.box_of(id).unwrap(), f.inks());
                assert_eq!(look(&f), (boxes[0], vec![ink]));
                f.move_to(point);
                assert_eq!(look(&f), (boxes[1], vec![ink]));
                f.down(point, 1, NONE);
                assert_eq!(look(&f), (boxes[2], vec![ink]));
            }
        }
    }

    #[test]
    fn a_quiet_word_has_a_box_only_under_the_pointer() {
        for theme in Theme::ALL {
            let (mut f, id) = resting(Button::new("M").quiet(), theme);
            let look = |f: &Fixture| (f.box_of(id), f.inks());
            assert_eq!(look(&f), (None, vec![theme.faint_text()]));
            let point = f.at(id, 0.5, 0.5);
            f.move_to(point);
            let hovered = Some(theme.control_hovered());
            assert_eq!(look(&f), (hovered, vec![theme.text()]));
            f.down(point, 1, NONE);
            let pressed = Some(theme.control_pressed());
            assert_eq!(look(&f), (pressed, vec![theme.text()]));
            assert_eq!(actions(f.up(point)), [Action::Pressed]);
        }
    }

    #[test]
    fn a_quiet_word_that_is_on_looks_like_any_other() {
        for theme in Theme::ALL {
            let (mut f, id) = resting(Button::new("M").quiet().primary(), theme);
            let point = f.at(id, 0.5, 0.5);
            let look = |f: &Fixture| (f.box_of(id).unwrap(), f.inks());
            assert_eq!(look(&f), (theme.accent(), vec![theme.on_accent()]));
            f.move_to(point);
            assert_eq!(look(&f), (theme.accent_hovered(), vec![theme.on_accent()]));
            f.down(point, 1, NONE);
            assert_eq!(look(&f), (theme.accent_pressed(), vec![theme.on_accent()]));
        }
    }

    #[test]
    fn a_quiet_word_that_cannot_be_used_never_gets_a_box() {
        let (mut f, id) = resting(Button::new("M").quiet().disabled(), Theme::Charcoal);
        f.move_to(f.at(id, 0.5, 0.5));
        assert_eq!(f.box_of(id), None);
        assert_eq!(f.inks(), [Theme::Charcoal.faint_text()]);
    }

    #[test]
    fn an_icon_or_an_explanation_gives_help_and_only_under_the_pointer() {
        let mut f = Fixture::new();
        let undo = f.add(icon_button(Icon::Undo).shortcut("⌘Z"));
        let snap = f.add(icon_button(Icon::Snap).shortcut("").about("Lines up."));
        let word = f.add(Button::new("Save").shortcut("⌘S"));
        let tidy = f.add(Button::new("Tidy").shortcut("⌘U").about("Tidies."));
        let letter = f.add(Button::new("M").named("Mute").about("Silences."));
        assert_eq!(f.help(), None);
        for (id, help) in [
            (undo, Some("Its name ⌘Z")),
            (snap, Some("Its name Lines up.")),
            (word, None),
            (tidy, Some("Tidy ⌘U Tidies.")),
            (letter, Some("Mute Silences.")),
        ] {
            f.move_to(f.at(id, 0.5, 0.5));
            f.rest();
            assert_eq!(f.help().as_deref(), help);
        }
        f.move_to(f.at(undo, 0.5, 0.5));
        f.send(Event::PointerLeave);
        f.rest();
        assert_eq!(f.help(), None);
    }

    #[test]
    fn a_fixed_width_does_not_depend_on_the_label() {
        for label in ["Go", "A very long label that has to be cut off"] {
            let (f, id) = Fixture::with(Button::new(label).width(88.0));
            assert_eq!(f.tree.rect(id).w, 88.0);
        }
    }

    #[test]
    fn the_keyboard_focus_shows_on_every_style() {
        let on = icon_button(Icon::Snap).primary();
        for button in [
            Button::new("Play"),
            Button::new("Play").primary(),
            Button::new("Play").quiet(),
            icon_button(Icon::Undo),
            on,
        ] {
            let (mut f, id) = Fixture::with(button);
            assert_eq!(f.rings(), [id]);
            f.clear_focus();
            assert_eq!(f.rings(), []);
        }
    }

    #[test]
    fn a_word_has_the_same_space_at_each_side() {
        let mut text = fq_gfx::TextSystem::default();
        let word = text.layout("Play", look::STRONG_TEXT, None).width();
        let (f, id) = Fixture::with(Button::new("Play"));
        let rect = f.tree.rect(id);
        assert_eq!((rect.w, rect.h), (word + 16.0, 24.0));
    }

    #[test]
    fn an_icon_alone_has_no_word_but_keeps_its_label() {
        for icon in Icon::ALL {
            let (f, id) = Fixture::with(icon_button(icon));
            let rect = f.tree.rect(id);
            assert_eq!((rect.w, rect.h), (28.0, 24.0), "{icon:?}");
            assert_eq!(f.access(id).label(), Some("Its name"));
            assert_eq!(f.access(id).role(), accesskit::Role::Button);
            // This also refuses text.
            seen(&f, id);
            let mut alone = Scene::default();
            icon.paint(&mut alone, f.at(id, 0.5, 0.5), Color::TRANSPARENT);
            assert_eq!(drawing(&f, id).len(), alone.items().count(), "{icon:?}");
        }
        let (f, id) = Fixture::with(Button::new("Undo").icon_only(Icon::Undo).width(24.0));
        assert_eq!(f.tree.rect(id).w, 24.0);
    }

    #[test]
    fn an_icon_alone_works_by_mouse_and_keyboard() {
        for icon in Icon::ALL {
            let (mut f, id) = Fixture::with(Button::new("Its name").icon_only(icon));
            let middle = f.at(id, 0.5, 0.5);
            f.down(middle, 1, NONE);
            assert_eq!(actions(f.up(middle)), [Action::Pressed]);
            for key in [Key::Enter, Key::Space] {
                assert_eq!(actions(f.key(key, NONE)), [Action::Pressed]);
            }
        }
    }

    /// Without the pointer or the keyboard, at the start of a clock.
    fn moving(button: Button) -> (Fixture, WidgetId, Instant) {
        let (mut f, id) = resting(button, Theme::Charcoal);
        let start = Instant::now();
        f.tree.set_motion(Motion::Full);
        f.tree.set_time(start);
        f.painted();
        (f, id, start)
    }

    /// The colour of the box at each of these times, in milliseconds.
    fn boxes<const N: usize>(
        f: &mut Fixture,
        id: WidgetId,
        start: Instant,
        times: [u64; N],
    ) -> [Color; N] {
        times.map(|ms| {
            f.tree.set_time(start + Duration::from_millis(ms));
            f.box_of(id).unwrap_or(Color::TRANSPARENT)
        })
    }

    /// How far a movement is after half its time.
    const HALF: f32 = 0.875;

    fn assert_close(one: Color, other: Color) {
        let mut parts = one.0.iter().zip(other.0);
        assert!(
            parts.all(|(one, other)| (one - other).abs() < 1e-5),
            "{one:?} is not {other:?}"
        );
    }

    #[test]
    fn the_box_fades_in_under_the_pointer_and_out_after_it() {
        let theme = Theme::Charcoal;
        let icon = icon_button(Icon::Undo);
        for (button, rest) in [
            (Button::new("Save"), theme.control()),
            (icon, Color::TRANSPARENT),
        ] {
            let (mut f, id, start) = moving(button);
            let over = theme.control_hovered();
            f.move_to(f.at(id, 0.5, 0.5));
            let [first, half, last] = boxes(&mut f, id, start, [0, 60, 120]);
            assert_eq!((first, last), (rest, over));
            assert_close(half, rest.mix(over, HALF));
            f.send(Event::PointerLeave);
            let [first, half, last] = boxes(&mut f, id, start, [500, 580, 660]);
            assert_eq!((first, last), (over, rest));
            assert_close(half, over.mix(rest, HALF));
        }
    }

    #[test]
    fn a_pointer_that_leaves_halfway_turns_the_colour_back_from_there() {
        let (mut f, id, start) = moving(Button::new("Save"));
        f.move_to(f.at(id, 0.5, 0.5));
        let [_, there] = boxes(&mut f, id, start, [0, 30]);
        f.send(Event::PointerLeave);
        let [turning, back] = boxes(&mut f, id, start, [30, 190]);
        assert_close(turning, there);
        assert_eq!(back, Theme::Charcoal.control());
    }

    #[test]
    fn a_press_shows_at_once_and_a_release_fades() {
        let theme = Theme::Charcoal;
        let (over, pressed) = (theme.control_hovered(), theme.control_pressed());
        for button in [Button::new("Save"), icon_button(Icon::Undo)] {
            let (mut f, id, start) = moving(button);
            let point = f.at(id, 0.5, 0.5);
            f.move_to(point);
            boxes(&mut f, id, start, [0]);
            // Even while the pointer's arrival still shows.
            f.down(point, 1, NONE);
            assert_eq!(boxes(&mut f, id, start, [10]), [pressed]);
            f.up(point);
            let [first, half, last] = boxes(&mut f, id, start, [500, 620, 740]);
            assert_eq!((first, last), (pressed, over));
            assert_close(half, pressed.mix(over, HALF));
        }
    }

    #[test]
    fn a_press_between_two_frames_shows_too() {
        let theme = Theme::Charcoal;
        for by_key in [false, true] {
            let (mut f, id, start) = moving(Button::new("Save"));
            let point = f.at(id, 0.5, 0.5);
            f.move_to(point);
            f.focus(id);
            boxes(&mut f, id, start, [0, 200]);
            if by_key {
                f.key(Key::Enter, NONE);
            } else {
                f.down(point, 1, NONE);
                f.up(point);
            }
            let [first, last] = boxes(&mut f, id, start, [500, 740]);
            assert_eq!(first, theme.control_pressed());
            assert_eq!(last, theme.control_hovered());
        }
        // Not if it was let go elsewhere, which does nothing.
        let (mut f, id, start) = moving(Button::new("Save"));
        boxes(&mut f, id, start, [0]);
        f.down(f.at(id, 0.5, 0.5), 1, NONE);
        f.up([390.0, 290.0]);
        let [first] = boxes(&mut f, id, start, [500]);
        assert_ne!(first, theme.control_pressed());
    }

    #[test]
    fn turning_on_and_off_fades_even_with_a_new_button() {
        let theme = Theme::Charcoal;
        let (mut f, id, start) = moving(Button::new("M"));
        let (off, on) = (theme.control(), theme.accent());
        *f.tree.get_mut::<Button>(id).unwrap() = Button::new("M").primary();
        f.layout();
        let [first, half, last] = boxes(&mut f, id, start, [0, 80, 160]);
        assert_eq!((first, last), (off, on));
        assert_close(half, off.mix(on, HALF));
        assert_eq!(f.inks(), [theme.on_accent()]);
        *f.tree.get_mut::<Button>(id).unwrap() = Button::new("M");
        f.layout();
        let [first, last] = boxes(&mut f, id, start, [500, 660]);
        assert_eq!((first, last), (on, off));
        assert_eq!(f.inks(), [theme.text()]);
    }

    #[test]
    fn a_quiet_word_fades_from_nothing() {
        let theme = Theme::Charcoal;
        let (mut f, id, start) = moving(Button::new("M").quiet());
        f.move_to(f.at(id, 0.5, 0.5));
        let [first, half] = boxes(&mut f, id, start, [0, 60]);
        assert_eq!(first, Color::TRANSPARENT);
        assert_close(half, theme.control_hovered().with_opacity(HALF));
        assert_close(f.inks()[0], theme.faint_text().mix(theme.text(), HALF));
    }

    #[test]
    fn an_icon_brightens_with_its_box() {
        let theme = Theme::Charcoal;
        let (mut f, id, start) = moving(icon_button(Icon::Undo));
        f.move_to(f.at(id, 0.5, 0.5));
        boxes(&mut f, id, start, [0, 60]);
        let (_, half) = seen(&f, id);
        assert_close(half, theme.faint_text().mix(theme.text(), HALF));
        boxes(&mut f, id, start, [120]);
        assert_eq!(seen(&f, id).1, theme.text());
    }

    #[test]
    fn a_new_theme_shows_at_once() {
        let (mut f, id, start) = moving(Button::new("Save"));
        boxes(&mut f, id, start, [0]);
        f.tree.set_theme(Theme::Light);
        assert_eq!(boxes(&mut f, id, start, [1]), [Theme::Light.control()]);
        assert!(!f.tree.is_moving(start));
    }
}
