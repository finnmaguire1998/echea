//! The small window that lists what may be wrong before an export.

use fq_gfx::{Rect, Scene, TextLayout, TextSystem};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId,
    },
};

use crate::{card::Switch, song_area::draw_text, track_list::shorten};

/// The most lines that show at once.
pub const MOST: usize = 6;
const WIDTH: f32 = 520.0;
const HEAD: f32 = 44.0;
const ROW: f32 = 30.0;
const NOTE: f32 = 24.0;
const FOOT: f32 = 48.0;
const INSET: f32 = 20.0;
const GAP: f32 = 8.0;
const EXPORT_WIDTH: f32 = 120.0;
const CLOSE_WIDTH: f32 = 84.0;
const DOT: f32 = 22.0;
pub const NOTHING: &str = "Nothing looks wrong.";
pub const TICK: &str = "Don't mention muted tracks in this song";

/// What someone asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The line at this place.
    Line(usize),
    /// Mention muted tracks, or stop.
    Muted,
    Export,
    Close,
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// All of them. Only the first [`MOST`] show.
    pub lines: Vec<String>,
    /// Whether muted tracks are left out. `None` if the song has none to leave out.
    pub quiet_about_muted: Option<bool>,
    /// It was opened to export, and not by itself.
    pub exporting: bool,
}

#[derive(Clone, Copy)]
pub struct CheckWindow {
    id: WidgetId,
    lines: [WidgetId; MOST],
    tick: WidgetId,
    export: WidgetId,
    close: WidgetId,
}

impl CheckWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, Window::default());
        let lines = [(); MOST].map(|()| tree.add(id, Button::new("").quiet()));
        let tick = tree.add(id, Switch::new(false));
        let export = tree.add(id, Button::new("Export anyway").primary());
        let close = tree.add(id, Button::new("Cancel"));
        Self {
            id,
            lines,
            tick,
            export,
            close,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Where the keyboard goes when it opens.
    pub fn first(&self, view: &View) -> WidgetId {
        if view.exporting {
            self.export
        } else {
            self.close
        }
    }

    pub fn show(&self, tree: &mut Tree, view: View, text: &mut TextSystem) {
        let width = WIDTH - 2.0 * INSET - 2.0 * look::BUTTON_PADDING;
        for (id, line) in self.lines.iter().zip(&view.lines) {
            let (short, _) = shorten(line, look::TEXT, width, text);
            set(tree, *id, Button::new(short).quiet());
        }
        let tick = tree.get_mut::<Switch>(self.tick);
        tick.expect("this widget is a dot").on = view.quiet_about_muted == Some(true);
        let word = if view.exporting { "Cancel" } else { "Close" };
        set(tree, self.close, Button::new(word));
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        (window.view, window.shaped) = (view, None);
    }

    #[cfg(test)]
    pub fn view<'a>(&self, tree: &'a Tree) -> &'a View {
        &tree.get::<Window>(self.id).unwrap().view
    }

    /// The line at this place, "Export anyway", "Cancel" and the tick.
    #[cfg(test)]
    pub fn line(&self, place: usize) -> WidgetId {
        self.lines[place]
    }

    #[cfg(test)]
    pub fn buttons(&self) -> [WidgetId; 3] {
        [self.export, self.close, self.tick]
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id {
            return match action {
                Action::Closed => Some(Asked::Close),
                // A press on the words of the tick.
                Action::Pressed => Some(Asked::Muted),
                _ => None,
            };
        }
        let asked = if id == self.export {
            Asked::Export
        } else if id == self.close {
            Asked::Close
        } else if id == self.tick {
            Asked::Muted
        } else {
            Asked::Line(self.lines.iter().position(|line| *line == id)?)
        };
        (*action == Action::Pressed).then_some(asked)
    }
}

fn set(tree: &mut Tree, id: WidgetId, button: Button) {
    let old = tree.get_mut::<Button>(id);
    *old.expect("this widget is a button") = button;
}

struct Words {
    title: TextLayout,
    nothing: TextLayout,
    more: TextLayout,
    tick: TextLayout,
}

struct Window {
    view: View,
    card: Rect,
    tick_words: Rect,
    shaped: Option<Words>,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            view: View::default(),
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            tick_words: Rect::new(0.0, 0.0, 0.0, 0.0),
            shaped: None,
        }
    }
}

impl Window {
    fn shown(&self) -> usize {
        self.view.lines.len().min(MOST)
    }

    fn more(&self) -> usize {
        self.view.lines.len() - self.shown()
    }
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let shown = self.shown();
        let extra = |there: bool| if there { NOTE } else { 0.0 };
        let tick = self.view.quiet_about_muted.is_some();
        let height = HEAD
            + shown.max(1) as f32 * ROW
            + extra(self.more() > 0)
            + if tick { ROW } else { 0.0 }
            + FOOT;
        let height = height.min(max.h);
        let [x, y] = [(max.w - width) / 2.0, ((max.h - height) / 2.0).max(0.0)];
        self.card = Rect::new(x, y, width, height);
        if self.shaped.is_none() {
            let more = format!("and {} more", self.more());
            self.shaped = Some(Words {
                title: ctx.text.layout("Check the song", look::STRONG_TEXT, None),
                nothing: ctx.text.layout(NOTHING, look::TEXT, None),
                more: ctx.text.layout(&more, look::SMALL_TEXT, None),
                tick: ctx.text.layout(TICK, look::TEXT, None),
            });
        }
        let children = ctx.children().to_vec();
        let row = Size::new(width - 2.0 * INSET, look::CONTROL_HEIGHT);
        for (place, child) in children.iter().take(shown).enumerate() {
            ctx.layout_child(*child, row);
            let top = y + HEAD + place as f32 * ROW;
            ctx.place_child(*child, x + INSET, top);
        }
        if let [tick_id, export, close] = children[MOST..] {
            if tick {
                ctx.layout_child(tick_id, Size::new(DOT, look::CONTROL_HEIGHT));
                let top = y + height - FOOT - ROW;
                ctx.place_child(tick_id, x + INSET, top);
                let words = self.shaped.as_ref().map_or(0.0, |w| w.tick.width());
                self.tick_words = Rect::new(x + INSET + DOT, top, words, look::CONTROL_HEIGHT);
            }
            let foot = y + height - look::CONTROL_HEIGHT - 12.0;
            let mut right = x + width - INSET;
            let mut put = |id, wide: f32| {
                ctx.layout_child(id, Size::new(wide, look::CONTROL_HEIGHT));
                right -= wide;
                ctx.place_child(id, right, foot);
                right -= GAP;
            };
            if self.view.exporting {
                put(export, EXPORT_WIDTH);
            }
            put(close, CLOSE_WIDTH);
        }
        max
    }

    fn holds_focus(&self) -> bool {
        true
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Closed),
            // Nothing behind it is clicked. A click beside the card closes it.
            Event::PointerDown { point: [x, y], .. } => {
                // The words beside the dot do what the dot does.
                if self.view.quiet_about_muted.is_some() && self.tick_words.contains([x, y]) {
                    ctx.emit(Action::Pressed);
                } else if !self.card.contains([x, y]) {
                    ctx.emit(Action::Closed);
                }
            }
            Event::PointerUp { .. } | Event::PointerMove { .. } | Event::SecondaryDown { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let all = ctx.rect();
        scene.fill(all, 0.0, fq_gfx::Color([0.0, 0.0, 0.0, 0.45]));
        let card = Rect::new(
            all.x + self.card.x,
            all.y + self.card.y,
            self.card.w,
            self.card.h,
        );
        let radius = 8.0;
        let line = Rect::new(card.x - 1.0, card.y - 1.0, card.w + 2.0, card.h + 2.0);
        scene.fill(line, radius + 1.0, theme.field_edge());
        scene.fill(card, radius, theme.panel());
        let Some(words) = &self.shaped else { return };
        let mut say = |layout: &TextLayout, x: f32, y: f32, color| {
            let area = Rect::new(x, y, layout.width(), layout.height());
            draw_text(scene, layout, area, color);
        };
        let x = card.x + INSET;
        let top = card.y + (HEAD - words.title.height()) / 2.0;
        say(&words.title, x, top, theme.text());
        if self.view.lines.is_empty() {
            say(&words.nothing, x, card.y + HEAD, theme.faint_text());
        }
        if self.more() > 0 {
            let top = card.y + HEAD + self.shown() as f32 * ROW;
            say(&words.more, x, top, theme.faint_text());
        }
        if self.view.quiet_about_muted.is_some() {
            let top = all.y + self.tick_words.y;
            let top = top + (self.tick_words.h - words.tick.height()) / 2.0;
            say(&words.tick, all.x + self.tick_words.x, top, theme.text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Check the song");
    }
}
