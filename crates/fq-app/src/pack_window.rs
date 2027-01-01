//! The small window that lists the packs of recorded instruments.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    packs::{Act, Row},
    song_area::draw_text,
};

/// The most packs that it shows.
const MOST: usize = 7;
const WIDTH: f32 = 520.0;
const HEAD: f32 = 44.0;
const ROW: f32 = 58.0;
const FOOT: f32 = 76.0;
const INSET: f32 = 20.0;
const BUTTON_WIDTH: f32 = 84.0;
const GAP: f32 = 8.0;

/// What someone asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Pack(String, Act),
    Open,
    Close,
}

#[derive(Clone, Copy)]
pub struct PackWindow {
    id: WidgetId,
    buttons: [[WidgetId; 2]; MOST],
    open: WidgetId,
    close: WidgetId,
}

impl PackWindow {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let window = Window {
            rows: Vec::new(),
            note: String::new(),
            card: Rect::new(0.0, 0.0, 0.0, 0.0),
            shaped: None,
        };
        let id = tree.add(parent, window);
        let buttons = [(); MOST].map(|()| [(); 2].map(|()| tree.add(id, Button::new("Get"))));
        let open = tree.add(id, Button::new("Open a pack…"));
        let close = tree.add(id, Button::new("Close"));
        Self {
            id,
            buttons,
            open,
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

    /// Shows these packs and this line below them. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, mut rows: Vec<Row>, note: String) -> bool {
        rows.truncate(MOST);
        let window = tree
            .get::<Window>(self.id)
            .expect("this widget is the window");
        if window.rows == rows && window.note == note {
            return false;
        }
        for (place, row) in rows.iter().enumerate() {
            for (button, (_, word)) in self.buttons[place].iter().zip(&row.buttons) {
                let old = window_word(tree, self.id, place, *button, &self.buttons);
                if old != Some(*word) {
                    let button = tree.get_mut::<Button>(*button);
                    *button.expect("this widget is a button") = Button::new(*word);
                }
            }
        }
        let window = tree.get_mut::<Window>(self.id);
        let window = window.expect("this widget is the window");
        (window.rows, window.note, window.shaped) = (rows, note, None);
        true
    }

    #[cfg(test)]
    pub fn rows<'a>(&self, tree: &'a Tree) -> &'a [Row] {
        &tree.get::<Window>(self.id).unwrap().rows
    }

    #[cfg(test)]
    pub fn note<'a>(&self, tree: &'a Tree) -> &'a str {
        &tree.get::<Window>(self.id).unwrap().note
    }

    /// The button that does this to a pack.
    #[cfg(test)]
    pub fn button(&self, tree: &Tree, pack: &str, act: Act) -> Option<WidgetId> {
        let place = self.rows(tree).iter().position(|row| row.id == pack)?;
        let button = self.rows(tree)[place]
            .buttons
            .iter()
            .position(|(one, _)| *one == act)?;
        Some(self.buttons[place][button])
    }

    #[cfg(test)]
    pub fn buttons(&self) -> impl Iterator<Item = WidgetId> {
        let all = self.buttons.into_iter().flatten();
        all.chain([self.open, self.close])
    }

    #[cfg(test)]
    pub fn open_button(&self) -> WidgetId {
        self.open
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Asked> {
        if id == self.id {
            return (*action == Action::Closed).then_some(Asked::Close);
        }
        let pressed = *action == Action::Pressed;
        if id == self.open {
            return pressed.then_some(Asked::Open);
        }
        if id == self.close {
            return pressed.then_some(Asked::Close);
        }
        let window = tree.get::<Window>(self.id)?;
        let (place, button) = self.buttons.iter().enumerate().find_map(|(place, two)| {
            let button = two.iter().position(|one| *one == id)?;
            Some((place, button))
        })?;
        let row = window.rows.get(place)?;
        let (act, _) = row.buttons.get(button)?;
        pressed.then(|| Asked::Pack(row.id.clone(), *act))
    }
}

/// The word that a button was last given, if any.
fn window_word(
    tree: &Tree,
    window: WidgetId,
    place: usize,
    button: WidgetId,
    buttons: &[[WidgetId; 2]; MOST],
) -> Option<&'static str> {
    let window = tree.get::<Window>(window)?;
    let which = buttons[place].iter().position(|one| *one == button)?;
    let row = window.rows.get(place)?;
    row.buttons.get(which).map(|(_, word)| *word)
}

struct Words {
    width: f32,
    title: TextLayout,
    rows: Vec<[TextLayout; 3]>,
    note: TextLayout,
}

struct Window {
    rows: Vec<Row>,
    note: String,
    card: Rect,
    shaped: Option<Words>,
}

impl Widget for Window {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = WIDTH.min(max.w - 2.0 * GAP);
        let height = HEAD + self.rows.len() as f32 * ROW + FOOT;
        let height = height.min(max.h);
        let [x, y] = [(max.w - width) / 2.0, ((max.h - height) / 2.0).max(0.0)];
        self.card = Rect::new(x, y, width, height);
        if self
            .shaped
            .as_ref()
            .is_none_or(|words| words.width != width)
        {
            let room = width - 2.0 * INSET - 2.0 * (BUTTON_WIDTH + GAP);
            let rows = self.rows.iter().map(|row| {
                [
                    (&row.name, look::STRONG_TEXT),
                    (&row.detail, look::SMALL_TEXT),
                    (&row.status, look::SMALL_TEXT),
                ]
                .map(|(text, style)| crate::track_list::shorten(text, style, room, ctx.text).1)
            });
            let rows = rows.collect();
            let title = ctx.text.layout("More instruments", look::STRONG_TEXT, None);
            let note = ctx
                .text
                .layout(&self.note, look::SMALL_TEXT, Some(width - 2.0 * INSET));
            self.shaped = Some(Words {
                width,
                title,
                rows,
                note,
            });
        }
        let children = ctx.children().to_vec();
        let size = Size::new(BUTTON_WIDTH, look::CONTROL_HEIGHT);
        for (i, child) in children.iter().take(2 * MOST).enumerate() {
            let (place, which) = (i / 2, i % 2);
            let Some(row) = self.rows.get(place) else {
                continue;
            };
            let count = row.buttons.len();
            if which >= count {
                continue;
            }
            let from_right = (count - which) as f32;
            let size = ctx.layout_child(*child, size);
            let left = x + width - INSET - from_right * (BUTTON_WIDTH + GAP) + GAP;
            let top = y + HEAD + place as f32 * ROW + (ROW - size.h) / 2.0;
            ctx.place_child(*child, left, top);
        }
        let foot = y + height - look::CONTROL_HEIGHT - 12.0;
        if let [open, close] = children[2 * MOST..] {
            ctx.layout_child(open, Size::new(150.0, look::CONTROL_HEIGHT));
            ctx.place_child(open, x + INSET, foot);
            ctx.layout_child(close, size);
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
        for (place, [name, detail, status]) in words.rows.iter().enumerate() {
            let top = card.y + HEAD + place as f32 * ROW;
            scene.fill(
                Rect::new(x, top, card.w - 2.0 * INSET, 1.0),
                0.0,
                theme.field_edge(),
            );
            let mut y = top + 6.0;
            for (layout, color) in [
                (name, theme.text()),
                (detail, theme.faint_text()),
                (status, theme.faint_text()),
            ] {
                draw_text(scene, layout, at(x, y, layout), color);
                y += layout.height();
            }
        }
        let bottom = card.y + card.h - look::CONTROL_HEIGHT - 18.0 - words.note.height();
        draw_text(
            scene,
            &words.note,
            at(x, bottom, &words.note),
            theme.faint_text(),
        );
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("More instruments");
    }
}
