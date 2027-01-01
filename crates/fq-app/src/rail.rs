//! The narrow strip at the left edge of the window, with a button for each thing that the
//! panel beside it can show. A click on the lit button puts the panel away.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    access::Request,
    accesskit,
    help::Help,
    icon::Icon,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

use crate::{
    instruments::{FILES_TAB, INSTRUMENTS_TAB, TAB_NAMES, short_count},
    song_area::draw_text,
};

/// How wide the strip is, with the line at its right edge.
pub const WIDTH: f32 = 48.0;
const BUTTON: f32 = 40.0;
const TOP: f32 = 8.0;
const GAP: f32 = 4.0;
/// The accent beside the lit button.
const MARK: [f32; 2] = [2.0, 20.0];
const LINE: f32 = 1.0;

/// The widgets of the strip.
pub struct Rail {
    id: WidgetId,
    buttons: [WidgetId; 2],
}

impl Rail {
    pub fn add(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, Strip);
        let buttons = [
            (
                INSTRUMENTS_TAB,
                Icon::Piano,
                "Every sound that comes with the app.",
            ),
            (
                FILES_TAB,
                Icon::Folder,
                "The sound files in your own folders.",
            ),
        ]
        .map(|(tab, icon, about)| tree.add(id, RailButton::new(TAB_NAMES[tab], icon, about)));
        Self { id, buttons }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// The button for this tab.
    #[cfg(test)]
    pub fn button(&self, tab: usize) -> WidgetId {
        self.buttons[tab]
    }

    /// The tab whose button was pressed.
    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<usize> {
        let tab = self.buttons.iter().position(|button| *button == id)?;
        (*action == Action::Pressed).then_some(tab)
    }

    /// Lights the button of the tab that shows, and writes how many each tab found.
    pub fn show(&self, tree: &mut Tree, open: Option<usize>, counts: [Option<usize>; 2]) {
        for (tab, id) in self.buttons.into_iter().enumerate() {
            let button = tree
                .get_mut::<RailButton>(id)
                .expect("this widget is a button");
            button.lit = open == Some(tab);
            let count = counts[tab].map(short_count);
            if button.count != count {
                (button.count, button.shaped) = (count, None);
            }
        }
    }

    /// The keys that show the instruments, for the help.
    pub fn set_shortcut(&self, tree: &mut Tree, keys: String) {
        let button = tree.get_mut::<RailButton>(self.buttons[INSTRUMENTS_TAB]);
        button.expect("this widget is a button").shortcut = keys;
    }
}

struct Strip;

impl Widget for Strip {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let mut top = TOP;
        for button in ctx.children() {
            ctx.layout_child(button, Size::new(max.w - LINE, BUTTON));
            ctx.place_child(button, 0.0, top);
            top += BUTTON + GAP;
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let Rect { x, y, w, h } = ctx.rect();
        scene.fill(Rect::new(x, y, w, h), 0.0, theme.black_keys());
        scene.fill(Rect::new(x + w - LINE, y, LINE, h), 0.0, theme.field_edge());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

struct RailButton {
    name: &'static str,
    icon: Icon,
    about: &'static str,
    shortcut: String,
    lit: bool,
    count: Option<String>,
    shaped: Option<TextLayout>,
    held: bool,
}

impl RailButton {
    fn new(name: &'static str, icon: Icon, about: &'static str) -> Self {
        Self {
            name,
            icon,
            about,
            shortcut: String::new(),
            lit: false,
            count: None,
            shaped: None,
            held: false,
        }
    }
}

impl Widget for RailButton {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.shaped.is_none() {
            let count = self.count.as_ref();
            self.shaped = count.map(|count| ctx.text.layout(count, look::SMALL_TEXT, None));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { .. } => {
                ctx.request_focus();
                self.held = true;
            }
            Event::PointerUp { point } if self.held => {
                self.held = false;
                if ctx.contains(point) {
                    ctx.emit(Action::Pressed);
                }
            }
            Event::PointerCancel => self.held = false,
            Event::KeyDown {
                key: Key::Enter | Key::Space,
                modifiers,
                repeat,
            } if !modifiers.command => {
                if !repeat {
                    ctx.emit(Action::Pressed);
                }
            }
            Event::Access(Request::Press) => ctx.emit(Action::Pressed),
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let ink = if self.lit || ctx.hovered() {
            theme.text()
        } else {
            theme.faint_text()
        };
        if self.lit {
            let [w, h] = MARK;
            let mark = Rect::new(rect.x, rect.y + (rect.h - h) / 2.0, w, h);
            scene.fill(mark, 1.0, theme.accent());
        }
        let middle = rect.x + rect.w / 2.0;
        let lift = if self.shaped.is_some() { 7.0 } else { 0.0 };
        self.icon
            .paint(scene, [middle, rect.y + rect.h / 2.0 - lift], ink);
        if let Some(count) = &self.shaped {
            let line = Rect::new(
                middle - count.width() / 2.0,
                rect.y + rect.h - count.height() - 2.0,
                count.width(),
                count.height(),
            );
            draw_text(scene, count, line, theme.faint_text());
        }
        if ctx.shows_ring() {
            let reach = look::RING_REACH;
            let inside = Rect::new(
                rect.x + reach + 1.0,
                rect.y + reach,
                rect.w - 2.0 * (reach + 1.0),
                rect.h - 2.0 * reach,
            );
            look::ring(scene, theme, inside, look::RADIUS);
        }
    }

    fn help(&self) -> Option<Help> {
        Some(Help {
            name: self.name.into(),
            shortcut: self.shortcut.clone(),
            about: self.about.into(),
            ..Help::default()
        })
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Button);
        node.set_label(self.name);
        node.add_action(accesskit::Action::Click);
        node.add_action(accesskit::Action::Focus);
    }
}
