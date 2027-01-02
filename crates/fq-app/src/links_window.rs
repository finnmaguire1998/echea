//! The small window that lists every knob and button that is connected.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    slider::Slider,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    knobs::{Button as Pressed, Target},
    song_area::draw_text,
};

/// The most links on one page.
pub const PAGE: usize = 4;
const WIDTH: f32 = 600.0;
const HEAD: f32 = 44.0;
const ROW: f32 = 62.0;
const FOOT: f32 = 48.0;
const INSET: f32 = 20.0;
const BUTTON_WIDTH: f32 = 100.0;
const SLIDER_WIDTH: f32 = 170.0;
const GAP: f32 = 8.0;

/// What a row is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Knob(Target),
    Button(Pressed),
}

/// One link.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub item: Item,
    /// What is connected to what.
    pub title: String,
    /// What else there is to know.
    pub detail: String,
    /// Where the control is at the knob's two ends, from 0 to 1.
    pub range: Option<[f64; 2]>,
}

/// What someone asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Range(Target, [f64; 2]),
    Disconnect(Item),
    Page(bool),
    Close,
}

#[derive(Clone, Copy)]
pub struct LinksWindow {
    id: WidgetId,
    /// The lowest, the highest and the button that disconnects.
    rows: [[WidgetId; 3]; PAGE],
    back: WidgetId,
    on: WidgetId,
    close: WidgetId,
}

impl LinksWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let window = Window {
            rows: Vec::new(),
            page: 0,
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            shaped: None,
        };
        let id = tree.add(parent, window);
        let slider = |tree: &mut Tree, name: &str| {
            let slider = Slider::new(name, " %", 0.0..=100.0, 1.0, 0.0);
            tree.add(id, slider)
        };
        let rows = [(); PAGE].map(|()| {
            let low = slider(tree, "Lowest");
            let high = slider(tree, "Highest");
            [low, high, tree.add(id, Button::new("Disconnect"))]
        });
        let back = tree.add(id, Button::new("Previous"));
        let on = tree.add(id, Button::new("Next"));
        let close = tree.add(id, Button::new("Close"));
        Self {
            id,
            rows,
            back,
            on,
            close,
        }
    }

    pub fn id(&self) -> WidgetId {
        self.id
    }

    /// Where the keyboard goes when it opens.
    pub fn first(&self) -> WidgetId {
        self.close
    }

    /// Shows these links, from the page it is on. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, rows: Vec<Row>) -> bool {
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        let last = rows.len().saturating_sub(1) / PAGE;
        let page = window.page.min(last);
        if window.rows == rows && window.page == page {
            return false;
        }
        (window.rows, window.page, window.shaped) = (rows, page, None);
        let shown: Vec<_> = window.shown().cloned().collect();
        for (row, [low, high, _]) in shown.iter().zip(self.rows) {
            if let Some(range) = row.range {
                for (id, value) in [low, high].into_iter().zip(range) {
                    let slider = tree.get_mut::<Slider>(id);
                    let slider = slider.expect("this widget is a slider");
                    slider.set_value(value * 100.0);
                }
            }
        }
        true
    }

    /// The next or previous page.
    pub fn turn_page(&self, tree: &mut Tree, on: bool) {
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        let last = window.rows.len().saturating_sub(1) / PAGE;
        window.page = if on {
            (window.page + 1).min(last)
        } else {
            window.page.saturating_sub(1)
        };
        window.shaped = None;
        let rows = std::mem::take(&mut window.rows);
        // The sliders take the values of the page that shows now.
        self.show(tree, rows);
    }

    /// Goes back to the first page.
    pub fn start(&self, tree: &mut Tree) {
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        (window.page, window.shaped) = (0, None);
        window.rows.clear();
    }

    #[cfg(test)]
    pub fn rows<'a>(&self, tree: &'a Tree) -> &'a [Row] {
        &tree.get::<Window>(self.id).unwrap().rows
    }

    #[cfg(test)]
    pub fn all(&self) -> impl Iterator<Item = WidgetId> {
        let rows = self.rows.into_iter().flatten();
        rows.chain([self.back, self.on, self.close])
    }

    /// The lowest, the highest and the button of a row that shows.
    #[cfg(test)]
    pub fn controls(&self, place: usize) -> [WidgetId; 3] {
        self.rows[place]
    }

    #[cfg(test)]
    pub fn pages(&self) -> [WidgetId; 2] {
        [self.back, self.on]
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id || id == self.close {
            let closes = *action == Action::Closed || *action == Action::Pressed;
            return closes.then_some(Asked::Close);
        }
        let pressed = *action == Action::Pressed;
        if id == self.back || id == self.on {
            return pressed.then_some(Asked::Page(id == self.on));
        }
        let (place, which) = self.rows.iter().enumerate().find_map(|(place, ids)| {
            let which = ids.iter().position(|one| *one == id)?;
            Some((place, which))
        })?;
        let window = tree.get::<Window>(self.id)?;
        let row = window.shown().nth(place)?;
        if which == 2 {
            return pressed.then(|| Asked::Disconnect(row.item.clone()));
        }
        let (Action::ValueChanged(value), Item::Knob(target)) = (action, &row.item) else {
            return None;
        };
        let mut range = row.range?;
        range[which] = value / 100.0;
        Some(Asked::Range(target.clone(), range))
    }
}

struct Words {
    width: f32,
    title: TextLayout,
    rows: Vec<[TextLayout; 2]>,
}

struct Window {
    rows: Vec<Row>,
    page: usize,
    card: Rect,
    shaped: Option<Words>,
}

impl Window {
    fn shown(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().skip(self.page * PAGE).take(PAGE)
    }
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let count = self.shown().count().max(1);
        let height = (HEAD + count as f32 * ROW + FOOT).min(max.h);
        let [x, y] = [(max.w - width) / 2.0, ((max.h - height) / 2.0).max(0.0)];
        self.card = Rect::new(x, y, width, height);
        if self
            .shaped
            .as_ref()
            .is_none_or(|words| words.width != width)
        {
            let room = width - 2.0 * INSET - BUTTON_WIDTH - GAP;
            let rows = self.shown().map(|row| {
                // A dial's ends stand below its name.
                [
                    (&row.title, look::STRONG_TEXT),
                    (&row.detail, look::SMALL_TEXT),
                ]
                .map(|(text, style)| crate::track_list::shorten(text, style, room, ctx.text).1)
            });
            let rows = rows.collect();
            let mut title = "Connected knobs and buttons".to_owned();
            if self.rows.is_empty() {
                title.push_str(": none yet");
            } else if self.rows.len() > PAGE {
                let pages = self.rows.len().div_ceil(PAGE);
                title.push_str(&format!(", page {} of {pages}", self.page + 1));
            }
            let title = ctx.text.layout(&title, look::STRONG_TEXT, None);
            self.shaped = Some(Words { width, title, rows });
        }
        let children = ctx.children().to_vec();
        let button = Size::new(BUTTON_WIDTH, look::CONTROL_HEIGHT);
        let has_range: Vec<bool> = self.shown().map(|row| row.range.is_some()).collect();
        for (place, three) in children.chunks(3).take(PAGE).enumerate() {
            let Some(&dial) = has_range.get(place) else {
                continue;
            };
            let top = y + HEAD + place as f32 * ROW;
            if dial {
                for (i, slider) in three.iter().take(2).enumerate() {
                    let size = Size::new(SLIDER_WIDTH, look::CONTROL_HEIGHT);
                    ctx.layout_child(*slider, size);
                    let left = x + INSET + i as f32 * (SLIDER_WIDTH + 2.0 * GAP);
                    ctx.place_child(*slider, left, top + ROW - look::CONTROL_HEIGHT - 2.0);
                }
            }
            if let Some(disconnect) = three.get(2) {
                let size = ctx.layout_child(*disconnect, button);
                let left = x + width - INSET - size.w;
                ctx.place_child(*disconnect, left, top + 8.0);
            }
        }
        let foot = y + height - look::CONTROL_HEIGHT - 10.0;
        if let [back, on, close] = children[3 * PAGE..] {
            if self.rows.len() > PAGE {
                for (i, id) in [back, on].into_iter().enumerate() {
                    ctx.layout_child(id, button);
                    ctx.place_child(id, x + INSET + i as f32 * (BUTTON_WIDTH + GAP), foot);
                }
            }
            ctx.layout_child(close, button);
            ctx.place_child(close, x + width - INSET - BUTTON_WIDTH, foot);
        }
        max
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
        let at =
            |x: f32, y: f32, layout: &TextLayout| Rect::new(x, y, layout.width(), layout.height());
        let x = card.x + INSET;
        let top = card.y + (HEAD - words.title.height()) / 2.0;
        draw_text(scene, &words.title, at(x, top, &words.title), theme.text());
        for (place, [title, detail]) in words.rows.iter().enumerate() {
            let top = card.y + HEAD + place as f32 * ROW;
            let across = card.w - 2.0 * INSET;
            scene.fill(Rect::new(x, top, across, 1.0), 0.0, theme.field_edge());
            draw_text(scene, title, at(x, top + 4.0, title), theme.text());
            let y = top + 4.0 + title.height();
            draw_text(scene, detail, at(x, y, detail), theme.faint_text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Connected knobs and buttons");
    }
}
