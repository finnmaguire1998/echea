//! Every device of a track side by side, in the order that the sound travels. It scrolls
//! when they do not all fit.

use std::{cell::Cell, rc::Rc};

use fq_gfx::{Primitive, Rect, Scene};
use fq_ui::{
    accesskit, look,
    tree::{Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, Size, Widget, WidgetId},
};

use crate::{card::LEAST_HEIGHT, shell::MARGIN};

/// Between two cards.
pub const GAP: f32 = 12.0;
/// The place at the end that adds an effect.
const ADD_WIDTH: f32 = 108.0;
/// How far an arrow key scrolls.
const LINE: f32 = 40.0;
/// A card that is held this close to a side scrolls the others.
const NEAR: f32 = 48.0;
const BAR: f32 = 6.0;
const SHORTEST_BAR: f32 = 24.0;

/// Across and down.
const ACROSS: usize = 0;
const DOWN: usize = 1;

/// Where a part of a card starts and ends, for the height of the card.
pub type Part = Box<dyn Fn(f32) -> [f32; 2]>;

pub struct Chain {
    /// How many cards at the start always stay there.
    fixed: usize,
    /// Something else has what adds a card, so there is no place for it at the end.
    add_elsewhere: Rc<Cell<bool>>,
    /// The cards that show, from left to right.
    cards: Vec<WidgetId>,
    /// "+ Effect" or "+ Add panel", in a place of its own after the last card.
    add: Option<WidgetId>,
    scroll: [f32; 2],
    /// How far it was scrolled at the last layout, which placed the cards.
    laid_out: [f32; 2],
    content: [f32; 2],
    view: [f32; 2],
    /// Which scroll bar is dragged, and how far from its start it is held.
    held: Option<(usize, f32)>,
    /// The next layout brings this card into view, or only a part of it.
    reveal: Option<(usize, Option<Part>)>,
    /// Where each card is, measured from the start of everything.
    places: Vec<Rect>,
    add_place: Rect,
    /// A card that is being moved would go just before this one.
    drop: Option<usize>,
}

impl Chain {
    pub fn new(add_elsewhere: Rc<Cell<bool>>) -> Self {
        Self {
            fixed: 1,
            add_elsewhere,
            cards: Vec::new(),
            add: None,
            scroll: [0.0; 2],
            laid_out: [0.0; 2],
            content: [0.0; 2],
            view: [0.0; 2],
            held: None,
            reveal: None,
            places: Vec::new(),
            add_place: Rect::new(0.0, 0.0, 0.0, 0.0),
            drop: None,
        }
    }

    /// The first `fixed` cards stay where they are while another is moved. Returns whether that
    /// is a change.
    pub fn show(&mut self, cards: Vec<WidgetId>, add: WidgetId, fixed: usize) -> bool {
        self.fixed = fixed;
        let same = self.cards == cards && self.add == Some(add);
        (self.cards, self.add) = (cards, Some(add));
        !same
    }

    /// What adds a card, if the chain has a place for it.
    pub fn add_shown(&self) -> Option<WidgetId> {
        self.add.filter(|_| !self.add_elsewhere.get())
    }

    /// Brings a card into view.
    pub fn reveal(&mut self, card: usize) {
        self.reveal = Some((card, None));
    }

    /// Brings a part of a card into view, which may be wider than the panel.
    pub fn reveal_part(&mut self, card: usize, part: Part) {
        self.reveal = Some((card, Some(part)));
    }

    /// Goes back to the start.
    pub fn rewind(&mut self) {
        (self.scroll, self.reveal) = ([0.0; 2], None);
    }

    /// Shows where a card would go if it were dropped here, measured from the left of the
    /// panel.
    pub fn lift(&mut self, card: usize, x: f32) {
        let x = x + self.scroll[ACROSS];
        let is_before = |place: &Rect| place.x + place.w / 2.0 < x;
        let others = self.places.iter().enumerate().skip(self.fixed);
        let before = others.filter(|(i, place)| *i != card && is_before(place));
        let to = self.fixed + before.count();
        self.drop = (to != card).then_some(if to > card { to + 1 } else { to });
    }

    /// It is not lifted any more. Returns the card that it would go before.
    pub fn drop_it(&mut self) -> Option<usize> {
        self.drop.take()
    }

    /// Where the line is that shows the place of a drop.
    fn line_at(&self, before: usize) -> f32 {
        let next = self.places.get(before);
        next.map_or(self.add_place.x, |place| place.x) - GAP / 2.0
    }

    /// How far to scroll while a card is held here, so that every place can be reached and
    /// the line can be seen. At most this far.
    pub fn drift(&self, x: f32, most: f32) -> f32 {
        let (scroll, view) = (self.scroll[ACROSS], self.view[ACROSS]);
        // No card goes before the first effect.
        let first = self.places.get(self.fixed).map_or(0.0, |place| place.x);
        let least = (first - NEAR).clamp(0.0, self.furthest(ACROSS));
        let line = self.drop.map(|before| self.line_at(before) - scroll);
        let to = if x < NEAR || line.is_some_and(|line| line < MARGIN) {
            least.min(scroll)
        } else if x > view - NEAR || line.is_some_and(|line| line > view - MARGIN) {
            self.furthest(ACROSS)
        } else {
            scroll
        };
        (to - scroll).clamp(-most, most)
    }

    /// Scrolls sideways.
    pub fn move_by(&mut self, distance: f32) {
        self.scroll_to(ACROSS, self.scroll[ACROSS] + distance);
    }

    #[cfg(test)]
    pub fn has_drop(&self) -> bool {
        self.drop.is_some()
    }

    #[cfg(test)]
    pub fn scroll(&self) -> [f32; 2] {
        self.scroll
    }

    fn furthest(&self, way: usize) -> f32 {
        (self.content[way] - self.view[way]).max(0.0)
    }

    /// Returns whether it moved.
    fn scroll_to(&mut self, way: usize, to: f32) -> bool {
        let to = to.clamp(0.0, self.furthest(way));
        let moved = to != self.scroll[way];
        self.scroll[way] = to;
        moved
    }

    fn scroll_by(&mut self, way: usize, distance: f32, ctx: &mut EventCtx) -> Handled {
        if !self.scroll_to(way, self.scroll[way] + distance) {
            return Handled::No;
        }
        ctx.redraw();
        Handled::Yes
    }

    /// The least scrolling that shows everything between these two places.
    fn show_between(&mut self, way: usize, first: f32, last: f32) -> bool {
        let to = if last - first <= self.view[way] {
            self.scroll[way].min(first).max(last - self.view[way])
        } else {
            first
        };
        self.scroll_to(way, to)
    }

    /// The start and length of a scroll bar, or `None` if everything fits.
    fn bar(&self, way: usize) -> Option<(f32, f32)> {
        let (view, furthest) = (self.view[way], self.furthest(way));
        if furthest <= 0.0 || view <= 0.0 {
            return None;
        }
        let length = (view * view / self.content[way])
            .max(SHORTEST_BAR)
            .min(view);
        Some(((view - length) * self.laid_out[way] / furthest, length))
    }

    fn press(&mut self, point: [f32; 2], ctx: &mut EventCtx) -> Handled {
        for way in [ACROSS, DOWN] {
            let other = 1 - way;
            let on_strip = point[other] >= self.view[other] - MARGIN;
            let Some((start, length)) = self.bar(way).filter(|_| on_strip) else {
                continue;
            };
            let at = point[way];
            let page = self.view[way] * 0.9;
            if at < start {
                let _ = self.scroll_by(way, -page, ctx);
            } else if at >= start + length {
                let _ = self.scroll_by(way, page, ctx);
            } else {
                self.held = Some((way, at - start));
            }
            return Handled::Yes;
        }
        Handled::No
    }
}

impl Widget for Chain {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.clip_children();
        self.view = [max.w, max.h];
        let height = (max.h - 2.0 * MARGIN).max(LEAST_HEIGHT);
        self.places.clear();
        let mut x = MARGIN;
        // A card may be wider than this, and then the row scrolls.
        let room = Size::new(max.w - 2.0 * MARGIN, height);
        for card in &self.cards {
            let size = ctx.layout_child(*card, room);
            self.places.push(Rect::new(x, MARGIN, size.w, height));
            x += size.w + GAP;
        }
        let has_add = !self.add_elsewhere.get();
        let add_width = match self.add.filter(|_| has_add) {
            Some(add) => {
                let any = Size::new(f32::INFINITY, look::CONTROL_HEIGHT);
                (ctx.layout_child(add, any).w + GAP).max(ADD_WIDTH)
            }
            None => -GAP,
        };
        self.add_place = Rect::new(x, MARGIN, add_width.max(0.0), height);
        self.content = [x + add_width + MARGIN, height + 2.0 * MARGIN];
        for way in [ACROSS, DOWN] {
            self.scroll_to(way, self.scroll[way]);
        }
        let reveal = self.reveal.take();
        let place = reveal.and_then(|(card, part)| Some((*self.places.get(card)?, part)));
        if let Some((place, part)) = place {
            let [start, end] = part.map_or([0.0, place.w], |part| part(height));
            self.show_between(ACROSS, place.x + start - MARGIN, place.x + end + MARGIN);
        }
        self.laid_out = self.scroll;
        let [left, top] = self.scroll;
        for (card, place) in self.cards.iter().zip(&self.places) {
            ctx.place_child(*card, place.x - left, place.y - top);
        }
        if let Some(add) = self.add.filter(|_| has_add) {
            let place = self.add_place;
            let size = ctx.layout_child(add, Size::new(place.w, look::CONTROL_HEIGHT));
            let x = place.x + (place.w - size.w) / 2.0;
            let y = place.y + (place.h - size.h) / 2.0;
            ctx.place_child(add, x - left, y - top);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::Scroll { delta: [x, y], .. } => {
                // A wheel only goes up and down, so it moves along if nothing is below.
                if x.abs() >= y.abs() {
                    self.scroll_by(ACROSS, x, ctx)
                } else if self.furthest(DOWN) > 0.0 {
                    self.scroll_by(DOWN, y, ctx)
                } else {
                    self.scroll_by(ACROSS, y, ctx)
                }
            }
            Event::KeyDown { key, modifiers, .. } if modifiers == Modifiers::default() => {
                let page = self.view[ACROSS] * 0.9;
                let (way, distance) = match key {
                    Key::Left => (ACROSS, -LINE),
                    Key::Right => (ACROSS, LINE),
                    Key::Up => (DOWN, -LINE),
                    Key::Down => (DOWN, LINE),
                    Key::PageUp => (ACROSS, -page),
                    Key::PageDown => (ACROSS, page),
                    Key::Home => (ACROSS, f32::NEG_INFINITY),
                    Key::End => (ACROSS, f32::INFINITY),
                    _ => return Handled::No,
                };
                self.scroll_by(way, distance, ctx)
            }
            Event::PointerDown { point, .. } => self.press(point, ctx),
            Event::PointerMove { point } => {
                let Some((way, held)) = self.held else {
                    return Handled::No;
                };
                if let Some((_, length)) = self.bar(way) {
                    let travel = self.view[way] - length;
                    let to = (point[way] - held) / travel * self.furthest(way);
                    if travel > 0.0 && self.scroll_to(way, to) {
                        ctx.redraw();
                    }
                }
                Handled::Yes
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.held.is_some() => {
                self.held = None;
                Handled::Yes
            }
            Event::ShowArea { area } => {
                let ends = [(area.x, area.w), (area.y, area.h)];
                let mut moved = false;
                for (way, (start, length)) in ends.into_iter().enumerate() {
                    let first = start + self.laid_out[way];
                    let last = first + length + look::RING_REACH;
                    moved |= self.show_between(way, first - look::RING_REACH, last);
                }
                if moved {
                    ctx.redraw();
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let [left, top] = [area.x - self.laid_out[ACROSS], area.y - self.laid_out[DOWN]];
        scene.push_clip(area);
        let add = self.add_place;
        // The outline goes with the button in it, which may still be on its way.
        let [dx, dy] = self.add.map_or([0.0; 2], |add| ctx.offset_of(add));
        if add.w > 0.0 {
            scene.push(Primitive::Quad {
                rect: Rect::new(left + add.x + dx, top + add.y + dy, add.w, add.h),
                radius: crate::card::RADIUS,
                fill: fq_gfx::Color::TRANSPARENT,
                border: 1.0,
                border_color: theme.field_edge(),
            });
        }
        if let Some(before) = self.drop {
            let line = Rect::new(left + self.line_at(before) - 1.0, top + MARGIN, 2.0, add.h);
            scene.fill(line, 1.0, theme.accent());
        }
        let color = theme.scroll_bar();
        // In the space beside the cards, so that it never covers one.
        let inset = (MARGIN - BAR) / 2.0;
        if let Some((start, length)) = self.bar(ACROSS) {
            let y = area.y + area.h - inset - BAR;
            scene.fill(Rect::new(area.x + start, y, length, BAR), BAR / 2.0, color);
        }
        if let Some((start, length)) = self.bar(DOWN) {
            let x = area.x + area.w - inset - BAR;
            scene.fill(Rect::new(x, area.y + start, BAR, length), BAR / 2.0, color);
        }
        scene.pop_clip();
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ScrollView);
        node.set_label("Sound");
    }
}
