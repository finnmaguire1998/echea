//! The small window that lists the marks, to go to each, say what was wrong and tick it off.

use fq_gfx::{Color, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Services, Size, Tree, Widget,
        WidgetId,
    },
};

use crate::{card::Switch, song_area::draw_text, track_list::shorten};

/// The most marks that show at once.
pub const ROWS: usize = 5;
const WIDTH: f32 = 520.0;
const HEAD: f32 = 44.0;
const ROW: f32 = 30.0;
const NOTE: f32 = 24.0;
const FOOT: f32 = 48.0;
const INSET: f32 = 20.0;
const GAP: f32 = 8.0;
const DOT: f32 = 22.0;
const PAGE_WIDTH: f32 = 84.0;
const REMOVE_WIDTH: f32 = 96.0;
const CLOSE_WIDTH: f32 = 84.0;

/// What someone asked for. Lines are counted from the top of those that show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Go to this mark, and show what there is to know of it.
    Line(usize),
    /// Tick it off, or stop.
    Tick(usize),
    /// Words were typed about the chosen one.
    Words,
    /// Enter was pressed in the words.
    Said,
    Earlier,
    Later,
    Remove,
    Close,
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// The marks on this page: what to call each, and whether it is ticked off.
    pub lines: Vec<(String, bool)>,
    /// The chosen one, if it is on this page.
    pub chosen: usize,
    /// What was sounding at the chosen one.
    pub sounding: String,
    pub words: String,
    /// There are marks before this page, and after it.
    pub earlier: bool,
    pub later: bool,
    /// What to say when there are none.
    pub nothing: String,
}

#[derive(Clone, Copy)]
pub struct MarksWindow {
    id: WidgetId,
    ticks: [WidgetId; ROWS],
    lines: [WidgetId; ROWS],
    words: WidgetId,
    earlier: WidgetId,
    later: WidgetId,
    remove: WidgetId,
    close: WidgetId,
}

impl MarksWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, Window::default());
        // In the order that Tab follows.
        let mut ticks = [id; ROWS];
        let mut lines = [id; ROWS];
        for place in 0..ROWS {
            ticks[place] = tree.add(id, Switch::new(false));
            lines[place] = tree.add(id, Button::new("").quiet());
        }
        let field = TextField::new("What is wrong", "A few words").bare();
        Self {
            id,
            ticks,
            lines,
            words: tree.add(id, field),
            earlier: tree.add(id, Button::new("Earlier")),
            later: tree.add(id, Button::new("Later")),
            remove: tree.add(id, Button::new("Remove")),
            close: tree.add(id, Button::new("Close")),
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Where the keyboard goes when it opens.
    pub fn first(&self, view: &View) -> WidgetId {
        if view.lines.is_empty() {
            self.close
        } else {
            self.lines[view.chosen]
        }
    }

    #[cfg(test)]
    pub fn words(&self) -> WidgetId {
        self.words
    }

    /// What is typed about the chosen mark.
    pub fn typed(&self, tree: &Tree) -> String {
        let field = tree.get::<TextField>(self.words);
        field.expect("this widget is a field").text().to_owned()
    }

    pub fn show(&self, tree: &mut Tree, view: View, services: &mut Services) {
        let width = WIDTH - 2.0 * INSET - DOT - 2.0 * look::BUTTON_PADDING;
        for (place, (line, done)) in view.lines.iter().enumerate() {
            let (short, _) = shorten(line, look::TEXT, width, services.text);
            let mut button = Button::new(short).quiet();
            if place == view.chosen {
                button = button.primary();
            }
            set(tree, self.lines[place], button);
            let tick = tree.get_mut::<Switch>(self.ticks[place]);
            tick.expect("this widget is a dot").on = *done;
        }
        if self.typed(tree) != view.words {
            tree.change::<TextField>(self.words, services, |field, ctx| {
                field.set_text(&view.words, ctx);
            });
        }
        let faint = |there: bool, button: Button| if there { button } else { button.disabled() };
        set(
            tree,
            self.earlier,
            faint(view.earlier, Button::new("Earlier")),
        );
        set(tree, self.later, faint(view.later, Button::new("Later")));
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        (window.view, window.shaped) = (view, None);
    }

    #[cfg(test)]
    pub fn view<'a>(&self, tree: &'a Tree) -> &'a View {
        &tree.get::<Window>(self.id).unwrap().view
    }

    /// The line at this place.
    pub fn line(&self, place: usize) -> WidgetId {
        self.lines[place]
    }

    /// The tick and the line at this place.
    #[cfg(test)]
    pub fn row(&self, place: usize) -> [WidgetId; 2] {
        [self.ticks[place], self.lines[place]]
    }

    /// "Earlier", "Later", "Remove" and "Close".
    #[cfg(test)]
    pub fn buttons(&self) -> [WidgetId; 4] {
        [self.earlier, self.later, self.remove, self.close]
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id {
            return (*action == Action::Closed).then_some(Asked::Close);
        }
        if id == self.words {
            return match action {
                Action::TextChanged => Some(Asked::Words),
                Action::Submitted => Some(Asked::Said),
                _ => None,
            };
        }
        let asked = if id == self.earlier {
            Asked::Earlier
        } else if id == self.later {
            Asked::Later
        } else if id == self.remove {
            Asked::Remove
        } else if id == self.close {
            Asked::Close
        } else if let Some(place) = self.ticks.iter().position(|tick| *tick == id) {
            Asked::Tick(place)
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

struct Said {
    title: TextLayout,
    nothing: TextLayout,
    sounding: TextLayout,
}

struct Window {
    view: View,
    card: Rect,
    shaped: Option<Said>,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            view: View::default(),
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            shaped: None,
        }
    }
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let shown = self.view.lines.len();
        let chosen = if shown > 0 { NOTE + ROW } else { 0.0 };
        let height = HEAD + shown.max(1) as f32 * ROW + chosen + FOOT;
        let height = height.min(max.h);
        let [x, y] = [(max.w - width) / 2.0, ((max.h - height) / 2.0).max(0.0)];
        self.card = Rect::new(x, y, width, height);
        let inside = width - 2.0 * INSET;
        if self.shaped.is_none() {
            let sounding = shorten(&self.view.sounding, look::SMALL_TEXT, inside, ctx.text).1;
            self.shaped = Some(Said {
                title: ctx.text.layout("Marks", look::STRONG_TEXT, None),
                nothing: ctx.text.layout(&self.view.nothing, look::TEXT, None),
                sounding,
            });
        }
        let children = ctx.children().to_vec();
        let height_of = look::CONTROL_HEIGHT;
        for (place, pair) in children.chunks(2).take(shown.min(ROWS)).enumerate() {
            let top = y + HEAD + place as f32 * ROW;
            ctx.layout_child(pair[0], Size::new(DOT, height_of));
            ctx.place_child(pair[0], x + INSET, top);
            ctx.layout_child(pair[1], Size::new(inside - DOT, height_of));
            ctx.place_child(pair[1], x + INSET + DOT, top);
        }
        let [words, earlier, later, remove, close] = children[2 * ROWS..] else {
            return max;
        };
        let foot = y + height - height_of - 12.0;
        if shown > 0 {
            let top = y + HEAD + shown as f32 * ROW + NOTE;
            ctx.layout_child(words, Size::new(inside, height_of));
            ctx.place_child(words, x + INSET, top);
        }
        let mut put = |id, left: f32, wide: f32| {
            ctx.layout_child(id, Size::new(wide, height_of));
            ctx.place_child(id, left, foot);
        };
        if self.view.earlier || self.view.later {
            put(earlier, x + INSET, PAGE_WIDTH);
            put(later, x + INSET + PAGE_WIDTH + GAP, PAGE_WIDTH);
        }
        let right = x + width - INSET;
        put(close, right - CLOSE_WIDTH, CLOSE_WIDTH);
        if shown > 0 {
            put(
                remove,
                right - CLOSE_WIDTH - GAP - REMOVE_WIDTH,
                REMOVE_WIDTH,
            );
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
                if !self.card.contains([x, y]) {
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
        scene.fill(all, 0.0, Color([0.0, 0.0, 0.0, 0.45]));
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
        let Some(said) = &self.shaped else { return };
        let mut say = |layout: &TextLayout, y: f32, color| {
            let area = Rect::new(card.x + INSET, y, layout.width(), layout.height());
            draw_text(scene, layout, area, color);
        };
        let top = card.y + (HEAD - said.title.height()) / 2.0;
        say(&said.title, top, theme.text());
        if self.view.lines.is_empty() {
            say(&said.nothing, card.y + HEAD, theme.faint_text());
        } else {
            let top = card.y + HEAD + self.view.lines.len() as f32 * ROW + 4.0;
            say(&said.sounding, top, theme.faint_text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Marks");
    }
}
