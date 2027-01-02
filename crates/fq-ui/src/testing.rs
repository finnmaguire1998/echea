//! A window's worth of widgets without a window, for tests.

use std::time::{Duration, Instant};

use fq_gfx::{Color, Primitive, Rect, Scene, TextSystem};

use crate::{
    column::Column,
    tree::{
        Action, Clipboard, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, Outcome, PaintCtx,
        Services, Size, Tree, Widget, WidgetId,
    },
};

pub const NONE: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: false,
    control: false,
};
pub const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
pub const COMMAND: Modifiers = Modifiers {
    command: true,
    ..NONE
};
pub const CONTROL: Modifiers = Modifiers {
    control: true,
    ..NONE
};
pub const WORD: Modifiers = Modifiers { word: true, ..NONE };

#[derive(Default)]
pub struct TestClipboard {
    pub text: Option<String>,
    pub broken: bool,
}

impl Clipboard for TestClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        if self.broken {
            return Err("broken".into());
        }
        Ok(self.text.clone())
    }

    fn write(&mut self, text: &str) -> Result<(), String> {
        if self.broken {
            return Err("broken".into());
        }
        self.text = Some(text.into());
        Ok(())
    }
}

/// A control and a container in one, with its children in a row. Each is as
/// tall as the panel. It uses every press and key except Tab.
#[derive(Default)]
pub struct Panel {
    /// Children to leave out of the layout.
    pub hidden: Vec<WidgetId>,
    /// Refuses the keyboard.
    pub disabled: bool,
    /// Cuts off whatever its children draw outside it.
    pub clips: bool,
    /// Instead of making room for every child.
    pub width: Option<f32>,
    /// Instead of the usual height.
    pub height: Option<f32>,
    /// Every event that arrived.
    pub events: Vec<Event>,
}

impl Panel {
    pub const SIZE: Size = Size::new(20.0, 10.0);

    /// Whether an event arrived since this was last asked.
    pub fn took(&mut self, event: &Event) -> bool {
        std::mem::take(&mut self.events).contains(event)
    }
}

impl Widget for Panel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.disabled {
            ctx.accept_focus();
        }
        if self.clips {
            ctx.clip_children();
        }
        // Children start further right, so that part of the panel is its own.
        let mut x = Self::SIZE.w;
        for child in ctx.children() {
            if !self.hidden.contains(&child) {
                let size = ctx.layout_child(child, max);
                ctx.place_child(child, x, 0.0);
                x += size.w;
            }
        }
        Size::new(self.width.unwrap_or(x), self.height.unwrap_or(Self::SIZE.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        self.events.push(event.clone());
        match event {
            Event::PointerDown { .. } => ctx.request_focus(),
            Event::KeyDown { key: Key::Tab, .. } => return Handled::No,
            Event::KeyDown { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        scene.fill(ctx.rect(), 0.0, Color::TRANSPARENT);
        if ctx.focused() {
            ctx.set_caret_area(ctx.rect());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
    }
}

/// Widgets in a column, in a window 300 points wide.
pub struct Fixture {
    pub tree: Tree,
    pub text: TextSystem,
    pub clipboard: TestClipboard,
    /// The window's size, as of the next layout.
    pub size: Size,
}

impl Fixture {
    pub fn new() -> Self {
        Self {
            tree: Tree::new(Column),
            text: TextSystem::default(),
            clipboard: TestClipboard::default(),
            size: Size::new(300.0, 600.0),
        }
    }

    /// One widget with the keyboard.
    pub fn with(widget: impl Widget) -> (Self, WidgetId) {
        let mut fixture = Self::new();
        let id = fixture.add(widget);
        fixture.focus(id);
        (fixture, id)
    }

    pub fn add(&mut self, widget: impl Widget) -> WidgetId {
        let id = self.tree.add(self.tree.root(), widget);
        self.layout();
        id
    }

    /// Adds a widget inside another one.
    pub fn add_to(&mut self, parent: WidgetId, widget: impl Widget) -> WidgetId {
        let id = self.tree.add(parent, widget);
        self.layout();
        id
    }

    pub fn remove(&mut self, id: WidgetId) -> Outcome {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        let outcome = self.tree.remove(id, &mut services);
        self.layout();
        outcome
    }

    pub fn panel(&mut self, id: WidgetId) -> &mut Panel {
        self.tree.get_mut(id).expect("this is a panel")
    }

    /// The area of everything drawn as a rectangle, with its clip.
    pub fn drawn(&self) -> Vec<(Rect, Rect)> {
        let mut scene = Scene::default();
        self.tree.paint(&mut scene);
        let quads = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Quad { rect, .. } => Some((*rect, clip)),
            _ => None,
        });
        quads.collect()
    }

    /// Everything drawn, in order.
    pub fn painted(&self) -> Vec<Primitive> {
        let mut scene = Scene::default();
        self.tree.paint(&mut scene);
        assert_finite(&scene);
        scene.items().map(|(item, _)| item.clone()).collect()
    }

    /// The colour of the box that fills a widget, if it has one.
    pub fn box_of(&self, id: WidgetId) -> Option<Color> {
        let area = self.tree.rect(id);
        self.painted().into_iter().find_map(|item| match item {
            Primitive::Quad { rect, fill, .. } if rect == area && fill != Color::TRANSPARENT => {
                Some(fill)
            }
            _ => None,
        })
    }

    /// The colours of all text, in order.
    pub fn inks(&self) -> Vec<Color> {
        let texts = self.painted().into_iter().filter_map(|item| match item {
            Primitive::Text { color, .. } => Some(color),
            _ => None,
        });
        texts.collect()
    }

    pub fn move_to(&mut self, point: [f32; 2]) -> Outcome {
        self.send(Event::PointerMove { point })
    }

    /// Lets enough time go by for help to show, and any result to go.
    pub fn rest(&mut self) {
        self.tree
            .update_help(Instant::now() + Duration::from_secs(4));
        self.layout();
    }

    pub fn help(&self) -> Option<String> {
        self.tree.help_text()
    }

    /// The widgets with a focus ring around them, or around a part of them.
    pub fn rings(&self) -> Vec<WidgetId> {
        let mut scene = Scene::default();
        self.tree.paint(&mut scene);
        let rings = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad {
                rect,
                border,
                border_color,
                ..
            } if *border > 0.0 && *border_color == self.tree.theme().focus_ring() => {
                let middle = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
                self.tree.hit_test(middle)
            }
            _ => None,
        });
        rings.collect()
    }

    pub fn layout(&mut self) {
        self.tree.layout(self.size, &mut self.text);
    }

    pub fn send(&mut self, event: Event) -> Outcome {
        let outcome = self.send_early(&event);
        self.layout();
        outcome
    }

    /// Sends an event without a layout after it, as if another follows at once.
    pub fn send_early(&mut self, event: &Event) -> Outcome {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        self.tree.event(event, &mut services)
    }

    pub fn focus(&mut self, id: WidgetId) -> Outcome {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        self.tree.focus(id, &mut services)
    }

    pub fn clear_focus(&mut self) -> Outcome {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        self.tree.clear_focus(&mut services)
    }

    pub fn key(&mut self, key: Key, modifiers: Modifiers) -> Outcome {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        })
    }

    pub fn down(&mut self, point: [f32; 2], clicks: u32, modifiers: Modifiers) -> Outcome {
        self.send(Event::PointerDown {
            point,
            clicks,
            modifiers,
        })
    }

    pub fn up(&mut self, point: [f32; 2]) -> Outcome {
        self.send(Event::PointerUp { point })
    }

    /// Turns a mouse wheel, or moves two fingers on a trackpad.
    pub fn wheel(&mut self, point: [f32; 2], delta: [f32; 2]) -> Outcome {
        self.send(Event::Scroll { point, delta })
    }

    /// Changes a widget as a program would.
    pub fn change<W: Widget>(
        &mut self,
        id: WidgetId,
        change: impl FnOnce(&mut W, &mut EventCtx),
    ) -> Outcome {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        let outcome = self.tree.change(id, &mut services, change);
        self.layout();
        outcome
    }

    /// Makes a request as a screen reader would.
    pub fn request(
        &mut self,
        node: accesskit::NodeId,
        action: accesskit::Action,
        data: Option<accesskit::ActionData>,
    ) -> Outcome {
        let mut services = Services {
            text: &mut self.text,
            clipboard: &mut self.clipboard,
        };
        let request = accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: node,
            data,
        };
        let outcome = self.tree.access_request(request, &mut services);
        self.layout();
        outcome
    }

    /// A point inside a widget, as fractions of its size.
    pub fn at(&self, id: WidgetId, x: f32, y: f32) -> [f32; 2] {
        let rect = self.tree.rect(id);
        [rect.x + rect.w * x, rect.y + rect.h * y]
    }

    /// The caret, after drawing everything.
    pub fn caret(&self) -> Option<Rect> {
        self.tree.paint(&mut Scene::default())
    }

    pub fn access(&self, id: WidgetId) -> accesskit::Node {
        let mut node = accesskit::Node::default();
        self.tree.widget(id).access(&mut node);
        node
    }
}

/// The actions alone, for shorter tests.
pub fn actions(outcome: Outcome) -> Vec<Action> {
    let actions = outcome.actions.into_iter();
    actions.map(|(_, action)| action).collect()
}

/// Fails if any position, size, colour or clip in the scene is infinite or not a number.
pub fn assert_finite(scene: &Scene) {
    for (primitive, clip) in scene.items() {
        assert_item_finite(primitive, clip);
    }
}

/// One shape and its clip, for [`assert_finite`].
fn assert_item_finite(primitive: &Primitive, clip: Rect) {
    let rect = |r: &Rect| [r.x, r.y, r.w, r.h];
    let mut numbers = rect(&clip).to_vec();
    // Every kind is named, so a new one does not compile until it is added here.
    match primitive {
        Primitive::Quad {
            rect: area,
            radius,
            fill,
            border,
            border_color,
        } => {
            numbers.extend(rect(area));
            numbers.extend([*radius, *border]);
            numbers.extend(fill.0);
            numbers.extend(border_color.0);
        }
        Primitive::Line {
            from,
            to,
            width,
            color,
        } => {
            numbers.extend(from);
            numbers.extend(to);
            numbers.push(*width);
            numbers.extend(color.0);
        }
        Primitive::Triangle {
            corners,
            rounding,
            color,
        } => {
            numbers.extend(corners.as_flattened());
            numbers.push(*rounding);
            numbers.extend(color.0);
        }
        Primitive::Arc {
            center,
            radius,
            width,
            start,
            sweep,
            color,
        } => {
            numbers.extend(center);
            numbers.extend([*radius, *width, *start, *sweep]);
            numbers.extend(color.0);
        }
        Primitive::Shadow {
            rect: area,
            radius,
            blur,
            color,
        } => {
            numbers.extend(rect(area));
            numbers.extend([*radius, *blur]);
            numbers.extend(color.0);
        }
        Primitive::Text {
            layout,
            origin,
            color,
        } => {
            numbers.extend(origin);
            numbers.extend([layout.width(), layout.height()]);
            numbers.extend(color.0);
        }
        Primitive::Image {
            rect: area,
            image: _,
            source,
            opacity,
        } => {
            numbers.extend(rect(area));
            numbers.extend(rect(source));
            numbers.push(*opacity);
        }
    }
    assert!(
        numbers.iter().all(|n| n.is_finite()),
        "a number is infinite or not a number in {primitive:?}, clipped to {clip:?}"
    );
}

#[cfg(test)]
mod tests {
    use fq_gfx::{Color, Primitive, Rect, Scene, TextSystem};

    use super::{assert_finite, assert_item_finite};
    use crate::look;

    const RED: Color = Color([1.0, 0.0, 0.0, 1.0]);

    fn quad(rect: Rect, fill: Color) -> Primitive {
        Primitive::Quad {
            rect,
            radius: 2.0,
            fill,
            border: 1.0,
            border_color: RED,
        }
    }

    fn line(to: [f32; 2]) -> Primitive {
        Primitive::Line {
            from: [0.0, 0.0],
            to,
            width: 1.0,
            color: RED,
        }
    }

    fn triangle(corner: [f32; 2]) -> Primitive {
        Primitive::Triangle {
            corners: [[0.0, 0.0], corner, [0.0, 5.0]],
            rounding: 1.0,
            color: RED,
        }
    }

    fn arc(sweep: f32) -> Primitive {
        Primitive::Arc {
            center: [5.0, 5.0],
            radius: 4.0,
            width: 1.0,
            start: 0.0,
            sweep,
            color: RED,
        }
    }

    fn shadow(blur: f32) -> Primitive {
        Primitive::Shadow {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            radius: 2.0,
            blur,
            color: RED,
        }
    }

    fn text(origin: [f32; 2]) -> Primitive {
        let layout = TextSystem::default().layout("Play", look::TEXT, None);
        Primitive::Text {
            layout,
            origin,
            color: RED,
        }
    }

    fn scene_of(primitive: Primitive) -> Scene {
        let mut scene = Scene::default();
        scene.push(primitive);
        scene
    }

    #[test]
    fn an_ordinary_scene_passes() {
        let mut scene = Scene::default();
        scene.push(quad(Rect::new(0.0, 0.0, 10.0, 10.0), RED));
        scene.push(line([4.0, 4.0]));
        scene.push(triangle([5.0, 2.5]));
        scene.push(arc(2.0));
        scene.push(shadow(4.0));
        scene.push(text([1.0, 2.0]));
        scene.push_clip(Rect::new(0.0, 0.0, 5.0, 5.0));
        scene.push(quad(Rect::new(1.0, 1.0, 2.0, 2.0), RED));
        scene.pop_clip();
        assert_eq!(scene.items().count(), 7);
        assert_finite(&scene);
    }

    /// Each kind of shape with one bad number in it.
    fn spoiled(bad: f32) -> Vec<Primitive> {
        vec![
            quad(Rect::new(0.0, bad, 10.0, 10.0), RED),
            quad(Rect::new(0.0, 0.0, bad, 10.0), RED),
            line([4.0, bad]),
            triangle([bad, 2.5]),
            arc(bad),
            shadow(bad),
            text([bad, 2.0]),
            quad(Rect::new(0.0, 0.0, 10.0, 10.0), Color([0.0, bad, 0.0, 1.0])),
        ]
    }

    fn fails(scene: &Scene) -> bool {
        let check = std::panic::AssertUnwindSafe(|| assert_finite(scene));
        std::panic::catch_unwind(check).is_err()
    }

    #[test]
    fn a_number_that_is_not_a_number_fails() {
        for primitive in spoiled(f32::NAN) {
            let shown = format!("{primitive:?}");
            assert!(fails(&scene_of(primitive)), "{shown}");
        }
    }

    #[test]
    fn infinity_fails() {
        for bad in [f32::INFINITY, f32::NEG_INFINITY] {
            for primitive in spoiled(bad) {
                let shown = format!("{primitive:?}");
                assert!(fails(&scene_of(primitive)), "{shown}");
            }
        }
    }

    /// A scene keeps its clips finite, so this checks one shape directly.
    #[test]
    fn a_clip_that_is_not_finite_fails() {
        let shape = quad(Rect::new(0.0, 0.0, 1.0, 1.0), RED);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for clip in [Rect::new(bad, 0.0, 5.0, 5.0), Rect::new(0.0, 0.0, 5.0, bad)] {
                let check = std::panic::AssertUnwindSafe(|| assert_item_finite(&shape, clip));
                assert!(std::panic::catch_unwind(check).is_err(), "{clip:?}");
            }
        }
    }
}
