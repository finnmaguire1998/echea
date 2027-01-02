//! Dims the window apart from one part of it, outlines that part, and shows a card with a few
//! words and buttons. It knows nothing about what it is used for.

use std::{cell::Cell, time::Duration};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_ui::{
    accesskit,
    button::Button,
    icon::Icon,
    look::{self, CONTROL_HEIGHT, ICON_BUTTON_WIDTH},
    menu::{MenuButton, MenuItem},
    tree::{Action, Event, EventCtx, Handled, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

/// How long the outline takes to reach the next part.
const MOVE: Duration = Duration::from_millis(200);
/// How long a card takes to appear.
const FADE: Duration = Duration::from_millis(180);

const WIDTH: f32 = 312.0;
/// A card with no heading row is the first one, which has more to say.
const WIDE: f32 = 360.0;
const EDGE: f32 = 16.0;
const WIDE_EDGE: f32 = 22.0;
/// Between the card and the part, and the sides of the window.
const CLEAR: f32 = 12.0;
const OUTLINE: f32 = 1.5;
const OUTLINE_RADIUS: f32 = 6.0;
const CARD_RADIUS: f32 = 10.0;
/// Further than any window is wide.
const FAR: f32 = 10_000.0;

const TITLE: TextStyle = TextStyle {
    size: 15.0,
    weight: 600.0,
};
const WIDE_TITLE: TextStyle = TextStyle {
    size: 18.0,
    weight: 600.0,
};
const WORDS: TextStyle = TextStyle {
    size: 13.0,
    weight: 400.0,
};

/// What a card says and offers.
#[derive(Clone, Default, PartialEq)]
pub struct Card {
    /// The name above the title, which opens a menu of all of them. Without one, this is a
    /// welcome: a wider card with no heading row.
    pub chapter: Option<String>,
    /// Every name in that menu, and whether it is the one shown.
    pub chapters: Vec<(String, bool)>,
    pub title: String,
    pub words: String,
    /// Such as "1 of 4".
    pub count: String,
    pub back: bool,
    /// The main button.
    pub next: String,
    /// A second button beside it.
    pub other: Option<String>,
}

/// What someone asked of the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Next,
    Back,
    /// The cross, or the second button.
    Leave,
    /// This place in [`Card::chapters`].
    Chapter(usize),
}

/// The card's widgets.
#[derive(Clone, Copy)]
pub struct Guide {
    pub card: WidgetId,
    pub chapter: WidgetId,
    pub close: WidgetId,
    pub back: WidgetId,
    pub next: WidgetId,
    pub other: WidgetId,
}

impl Guide {
    pub fn add(tree: &mut Tree, parent: WidgetId, close_label: &str) -> Self {
        let card = tree.add(parent, GuideCard::default());
        Self {
            card,
            chapter: tree.add(card, MenuButton::new("", Vec::new())),
            close: {
                let close = Button::new(close_label).icon_only(Icon::Cancel);
                tree.add(card, close.quiet())
            },
            back: tree.add(card, Button::new("Back").quiet()),
            next: tree.add(card, Button::new("Next").primary()),
            other: tree.add(card, Button::new("")),
        }
    }

    /// Whether this is the card or something on it.
    pub fn has(&self, id: WidgetId) -> bool {
        [
            self.card,
            self.chapter,
            self.close,
            self.back,
            self.next,
            self.other,
        ]
        .contains(&id)
    }

    pub fn show(&self, tree: &mut Tree, content: Card) {
        // New buttons would forget a press that is under way.
        if *self.content(tree) == content {
            return;
        }
        let items = content.chapters.iter();
        let items = items.map(|(name, on)| MenuItem::new(name.clone()).ticked(*on));
        let chapter = content.chapter.clone().unwrap_or_default();
        let menu = MenuButton::new(chapter, items.collect());
        *tree.get_mut(self.chapter).expect("this is a menu button") = menu;
        let next = Button::new(content.next.clone()).primary();
        *tree.get_mut(self.next).expect("this is a button") = next;
        let other = Button::new(content.other.clone().unwrap_or_default());
        *tree.get_mut(self.other).expect("this is a button") = other;
        let card = tree.get_mut::<GuideCard>(self.card);
        card.expect("this is the card").show(content);
    }

    pub fn content<'a>(&self, tree: &'a Tree) -> &'a Card {
        &tree
            .get::<GuideCard>(self.card)
            .expect("this is the card")
            .content
    }

    /// The part to outline, in the window. Without one, everything is dimmed.
    pub fn set_spot(&self, tree: &mut Tree, spot: Option<Rect>) {
        let card = tree.get_mut::<GuideCard>(self.card);
        card.expect("this is the card").spot = spot;
    }

    pub fn spot(&self, tree: &Tree) -> Option<Rect> {
        tree.get::<GuideCard>(self.card)
            .expect("this is the card")
            .spot
    }

    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<Asked> {
        match *action {
            Action::Pressed if id == self.next => Some(Asked::Next),
            Action::Pressed if id == self.back => Some(Asked::Back),
            Action::Pressed if id == self.close || id == self.other => Some(Asked::Leave),
            Action::Chosen(place) if id == self.chapter => Some(Asked::Chapter(place)),
            _ => None,
        }
    }
}

/// Where a card of `size` goes: below the part, or above it, or to its right, or else in the
/// part's bottom right corner. It keeps off everything in `clear` if one of those can.
pub fn place(size: Size, part: Option<Rect>, clear: &[Rect], window: Size) -> [f32; 2] {
    let within = |at: f32, most: f32| at.min(most - CLEAR).max(CLEAR);
    let Some(part) = part else {
        return [(window.w - size.w) / 2.0, (window.h - size.h) / 2.0].map(|at| at.max(0.0));
    };
    let middle = within(part.x + part.w / 2.0 - size.w / 2.0, window.w - size.w);
    let mut places = Vec::new();
    let below = part.y + part.h + CLEAR;
    if below + size.h <= window.h - CLEAR {
        places.push([middle, below]);
    }
    let above = part.y - CLEAR - size.h;
    if above >= CLEAR {
        places.push([middle, above]);
    }
    let right = part.x + part.w + CLEAR;
    if right + size.w <= window.w - CLEAR {
        places.push([right, within(part.y + 90.0, window.h - size.h)]);
    }
    let corner = |x: f32, y: f32| [within(x, window.w - size.w), within(y, window.h - size.h)];
    let (right, bottom) = (part.x + part.w - size.w, part.y + part.h - size.h);
    places.push(corner(right - CLEAR, bottom - CLEAR));
    places.push(corner(part.x + CLEAR, bottom - CLEAR));
    places.push(corner(right - CLEAR, part.y + CLEAR));
    let covers = |[x, y]: [f32; 2]| {
        let card = Rect::new(x, y, size.w, size.h);
        clear.iter().any(|other| !card.intersect(*other).is_empty())
    };
    let free = places.iter().copied().find(|at| !covers(*at));
    free.unwrap_or(places[0])
}

struct Shaped {
    title: TextLayout,
    words: TextLayout,
    count: TextLayout,
}

#[derive(Default)]
struct GuideCard {
    content: Card,
    spot: Option<Rect>,
    shaped: Option<Shaped>,
    /// Where the words go, measured from the card's top left corner.
    title_at: f32,
    words_at: f32,
    count_at: [f32; 2],
    /// The content changed since the card was last drawn.
    fresh: Cell<bool>,
}

impl GuideCard {
    fn show(&mut self, content: Card) {
        if content != self.content {
            self.content = content;
            self.shaped = None;
            self.fresh.set(true);
        }
    }

    fn shape(&mut self, width: f32, text: &mut TextSystem) -> &Shaped {
        let content = &self.content;
        self.shaped.get_or_insert_with(|| {
            let title = match content.chapter {
                Some(_) => TITLE,
                None => WIDE_TITLE,
            };
            Shaped {
                title: text.layout(&content.title, title, Some(width)),
                words: text.layout(&content.words, WORDS, Some(width)),
                count: text.layout(&content.count, look::SMALL_TEXT, None),
            }
        })
    }
}

impl Widget for GuideCard {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [chapter, close, back, next, other] = ctx.children()[..] else {
            return max;
        };
        let stop = self.content.chapter.is_some();
        let (wanted, edge) = if stop {
            (WIDTH, EDGE)
        } else {
            (WIDE, WIDE_EDGE)
        };
        let width = wanted.min(max.w - 2.0 * CLEAR).max(0.0);
        let inside = (width - 2.0 * edge).max(0.0);
        let heights = {
            let shaped = self.shape(inside, ctx.text);
            [shaped.title.height(), shaped.words.height()]
        };
        let mut y = edge;
        let any = Size::new(inside, CONTROL_HEIGHT);
        if stop {
            // Nearer the corners than the words, as its buttons have room of their own.
            y = edge / 2.0;
            let size = ctx.layout_child(chapter, any);
            ctx.place_child(chapter, edge - look::PADDING, y);
            let size_of_close = ctx.layout_child(close, Size::new(ICON_BUTTON_WIDTH, size.h));
            ctx.place_child(close, width - edge / 2.0 - size_of_close.w, y);
            y += size.h + 4.0;
        }
        self.title_at = y;
        y += heights[0] + 5.0;
        self.words_at = y;
        y += heights[1] + if stop { 14.0 } else { 18.0 };
        if stop {
            let size = ctx.layout_child(next, any);
            let mut x = width - edge - size.w;
            ctx.place_child(next, x, y);
            if self.content.back {
                let size = ctx.layout_child(back, any);
                x -= 4.0 + size.w;
                ctx.place_child(back, x, y);
            }
            let count = self.shaped.as_ref().map_or(0.0, |s| s.count.height());
            self.count_at = [edge, y + (size.h - count) / 2.0];
            y += size.h;
        } else {
            let size = ctx.layout_child(next, any);
            ctx.place_child(next, edge, y);
            if self.content.other.is_some() {
                ctx.layout_child(other, any);
                ctx.place_child(other, edge + size.w + 8.0, y);
            }
            y += size.h;
        }
        Size::new(width, (y + edge - 2.0).min(max.h))
    }

    fn event(&mut self, _: &mut EventCtx, event: &Event) -> Handled {
        // A press between the buttons goes to nothing below.
        match event {
            Event::PointerDown { .. } | Event::SecondaryDown { .. } | Event::Scroll { .. } => {
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        match self.spot {
            Some(spot) => {
                let [x, y, w, h] = [(1, spot.x), (2, spot.y), (3, spot.w), (4, spot.h)]
                    .map(|(part, at)| ctx.slide(part, at, MOVE));
                // One rectangle with a very thick edge dims everything around its middle.
                scene.push(Primitive::Quad {
                    rect: Rect::new(x - FAR, y - FAR, w + 2.0 * FAR, h + 2.0 * FAR),
                    radius: OUTLINE_RADIUS + FAR,
                    fill: Color::TRANSPARENT,
                    border: FAR,
                    border_color: theme.shadow(),
                });
                scene.push(Primitive::Quad {
                    rect: Rect::new(
                        x - OUTLINE,
                        y - OUTLINE,
                        w + 2.0 * OUTLINE,
                        h + 2.0 * OUTLINE,
                    ),
                    radius: OUTLINE_RADIUS + OUTLINE,
                    fill: Color::TRANSPARENT,
                    border: OUTLINE,
                    border_color: theme.accent_hovered(),
                });
            }
            None => scene.fill(Rect::new(0.0, 0.0, FAR, FAR), 0.0, theme.shadow()),
        }
        if self.fresh.take() {
            ctx.slide(0, 0.0, Duration::ZERO);
        }
        scene.push_opacity(ctx.slide(0, 1.0, FADE));
        let area = ctx.rect();
        scene.push(Primitive::Shadow {
            rect: Rect {
                y: area.y + 10.0,
                ..area
            },
            radius: CARD_RADIUS,
            blur: 30.0,
            color: theme.shadow(),
        });
        scene.push(Primitive::Quad {
            rect: area,
            radius: CARD_RADIUS,
            fill: theme.card(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        let Some(shaped) = &self.shaped else { return };
        let edge = match self.content.chapter {
            Some(_) => EDGE,
            None => WIDE_EDGE,
        };
        let words = [
            (&shaped.title, [edge, self.title_at], theme.text()),
            (&shaped.words, [edge, self.words_at], theme.text()),
            (&shaped.count, self.count_at, theme.faint_text()),
        ];
        for (layout, [x, y], color) in words {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [area.x + x, area.y + y],
                color,
            });
        }
    }

    fn paint_over(&self, _: &mut PaintCtx, scene: &mut Scene) {
        scene.pop_opacity();
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label(self.content.title.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = Size {
        w: 1280.0,
        h: 800.0,
    };
    const CARD: Size = Size { w: 300.0, h: 150.0 };

    fn covers(at: [f32; 2], other: Rect) -> bool {
        let card = Rect::new(at[0], at[1], CARD.w, CARD.h);
        !card.intersect(other).is_empty()
    }

    #[test]
    fn the_card_goes_below_above_or_beside_its_part() {
        let top = Rect::new(500.0, 10.0, 100.0, 40.0);
        assert_eq!(place(CARD, Some(top), &[], WINDOW), [400.0, 62.0]);
        let bottom = Rect::new(500.0, 700.0, 100.0, 90.0);
        assert_eq!(place(CARD, Some(bottom), &[], WINDOW), [400.0, 538.0]);
        let side = Rect::new(2.0, 52.0, 280.0, 720.0);
        assert_eq!(place(CARD, Some(side), &[], WINDOW), [294.0, 142.0]);
        assert_eq!(place(CARD, None, &[], WINDOW), [490.0, 325.0]);
    }

    #[test]
    fn a_card_in_a_corner_keeps_off_what_it_must() {
        let small = Size { w: 640.0, h: 420.0 };
        let part = Rect::new(2.0, 86.0, 636.0, 305.0);
        let button = Rect::new(320.0, 200.0, 40.0, 40.0);
        let at = place(CARD, Some(part), &[button], small);
        assert!(!covers(at, button), "{at:?}");
    }
}
