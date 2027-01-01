//! The rows of kept searches, above the list of the panel.
//!
//! It never keeps anything itself. It shows what the studio tells it to, and keeps what was
//! asked of it until [`KeptList::take_asked`].

use fq_gfx::{Color, Rect, Scene, TextLayout};
use fq_ui::{
    accesskit, look,
    menu::MenuItem,
    scroll::STRIP,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
};

use crate::{
    instruments::{BUTTON, INSET, ROW, ROW_INSET, TAB_NAMES},
    kept_file::Kept,
    song_area::draw_text,
    track_list::shorten,
};

/// The space to the right of ⋯.
const RIGHT: f32 = 8.0;
/// Between a name and the tab that it opens.
const GAP: f32 = 10.0;

/// What someone asked of a row, counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A click, or Enter.
    Open(usize),
    /// ⋯, the other button, or Shift and Enter.
    Menu(usize),
}

/// What of a row is pressed or under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Name,
    /// ⋯.
    More,
}

/// What a row's menu does, in the order of its items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Rename,
    Up,
    Down,
    Remove,
}

pub const CHOICES: [Choice; 4] = [Choice::Rename, Choice::Up, Choice::Down, Choice::Remove];

/// The menu of the row at this place, among so many.
pub fn menu_items(place: usize, count: usize) -> Vec<MenuItem> {
    let items = CHOICES.map(|choice| match choice {
        Choice::Rename => MenuItem::new("Rename"),
        Choice::Up if place == 0 => MenuItem::new("Move up").disabled(),
        Choice::Up => MenuItem::new("Move up"),
        Choice::Down if place + 1 >= count => MenuItem::new("Move down").disabled(),
        Choice::Down => MenuItem::new("Move down"),
        Choice::Remove => MenuItem::new("Remove").line_above(),
    });
    items.to_vec()
}

/// Every name, as measured for this width and tab.
struct Shaped {
    width: f32,
    names: Vec<TextLayout>,
    /// The tab that each row opens, if it is not the open one.
    tabs: Vec<Option<TextLayout>>,
}

/// Its children are the field for a row's new name, and the menu of a row.
///
/// It sends [`Action::Pressed`] when something was asked.
#[derive(Default)]
pub struct KeptList {
    searches: Vec<Kept>,
    /// The open tab.
    tab: usize,
    /// The row that the keyboard is at.
    cursor: usize,
    /// The row whose name is being typed.
    renaming: Option<usize>,
    pointer: Option<[f32; 2]>,
    press: Option<(usize, Part)>,
    /// Where the menu of a row was asked for.
    menu_at: [f32; 2],
    asked: Vec<Asked>,
    shaped: Option<Shaped>,
}

impl KeptList {
    pub fn searches(&self) -> &[Kept] {
        &self.searches
    }

    /// The tab that was open when the rows were last shown.
    pub fn tab(&self) -> usize {
        self.tab
    }

    pub fn show(&mut self, searches: &[Kept], tab: usize) {
        if self.searches != searches || self.tab != tab {
            self.searches = searches.to_vec();
            self.tab = tab;
            self.cursor = self.cursor.min(searches.len().saturating_sub(1));
            self.press = None;
            self.shaped = None;
        }
    }

    /// The keyboard goes to this row next.
    pub fn go_to(&mut self, place: usize) {
        self.cursor = place.min(self.searches.len().saturating_sub(1));
    }

    /// Puts a field over the row at this place, or takes it away.
    pub fn rename(&mut self, place: Option<usize>) {
        self.renaming = place;
    }

    pub fn take_asked(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.asked)
    }

    fn ask(&mut self, asked: Asked, ctx: &mut EventCtx) {
        self.asked.push(asked);
        ctx.emit(Action::Pressed);
    }

    /// The width of a row, in a list this wide.
    fn full(width: f32) -> f32 {
        width + look::RING_REACH + STRIP
    }

    /// The row at a point, and what of it is there. `x` is from the left of the panel.
    fn at(&self, [x, y]: [f32; 2], width: f32) -> Option<(usize, Part)> {
        let place = (y >= 0.0).then_some((y / ROW) as usize)?;
        if place >= self.searches.len() {
            return None;
        }
        let more = width - RIGHT - BUTTON;
        let part = if (more..more + BUTTON).contains(&x) {
            Part::More
        } else {
            Part::Name
        };
        Some((place, part))
    }

    /// Asks for the menu of a row, below its ⋯.
    fn open_menu(&mut self, place: usize, at: Option<[f32; 2]>, ctx: &mut EventCtx) {
        self.cursor = place;
        let below = || {
            let x = Self::full(ctx.size().w) - RIGHT - BUTTON - look::RING_REACH;
            [x, (place + 1) as f32 * ROW]
        };
        self.menu_at = at.unwrap_or_else(below);
        self.ask(Asked::Menu(place), ctx);
    }

    fn key(&mut self, key: Key, shift: bool, ctx: &mut EventCtx) -> Handled {
        let Some(last) = self.searches.len().checked_sub(1) else {
            return Handled::No;
        };
        match key {
            Key::Up if !shift => self.cursor = self.cursor.saturating_sub(1),
            Key::Down if !shift => self.cursor = (self.cursor + 1).min(last),
            Key::Enter if shift => self.open_menu(self.cursor, None, ctx),
            Key::Enter => self.ask(Asked::Open(self.cursor), ctx),
            _ => return Handled::No,
        }
        let top = self.cursor as f32 * ROW;
        ctx.show_area(Rect::new(0.0, top, ctx.size().w, ROW));
        ctx.redraw();
        Handled::Yes
    }
}

impl Widget for KeptList {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = Self::full(max.w);
        let stale = |shaped: &Shaped| shaped.width != width;
        if self.shaped.as_ref().is_none_or(stale) {
            let tabs: Vec<_> = self
                .searches
                .iter()
                .map(|kept| {
                    let name = TAB_NAMES.get(kept.tab).filter(|_| kept.tab != self.tab)?;
                    Some(ctx.text.layout(name, look::SMALL_TEXT, None))
                })
                .collect();
            let names = self.searches.iter().zip(&tabs).map(|(kept, tab)| {
                let tab = tab.as_ref().map_or(0.0, |tab| tab.width() + GAP);
                let room = width - INSET - tab - GAP - BUTTON - RIGHT;
                shorten(&kept.name, look::TEXT, room, ctx.text).1
            });
            let names = names.collect();
            self.shaped = Some(Shaped { width, names, tabs });
        }
        let [name, menu] = ctx.children()[..] else {
            return Size::new(max.w, 0.0);
        };
        ctx.layout_child(menu, Size::new(0.0, 0.0));
        ctx.place_child(menu, self.menu_at[0], self.menu_at[1]);
        if let Some(place) = self.renaming {
            let x = ROW_INSET - look::RING_REACH;
            ctx.layout_child(name, Size::new(width - 2.0 * ROW_INSET, ROW));
            ctx.place_child(name, x, place as f32 * ROW);
        }
        Size::new(max.w, self.searches.len() as f32 * ROW)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let width = Self::full(ctx.size().w);
        let inside = |[x, y]: [f32; 2]| [x + look::RING_REACH, y];
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.press = self.at(inside(point), width);
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                if self.pointer.replace(point) != Some(point) {
                    ctx.redraw();
                }
            }
            Event::PointerUp { point } => {
                let Some((place, part)) = self.press.take() else {
                    return Handled::No;
                };
                ctx.redraw();
                if self.at(inside(point), width) != Some((place, part)) {
                    return Handled::Yes;
                }
                match part {
                    Part::More => self.open_menu(place, None, ctx),
                    Part::Name => {
                        self.cursor = place;
                        self.ask(Asked::Open(place), ctx);
                    }
                }
            }
            Event::SecondaryDown { point, .. } => {
                let Some((place, _)) = self.at(inside(point), width) else {
                    return Handled::No;
                };
                self.open_menu(place, Some(point), ctx);
            }
            Event::PointerCancel => {
                self.press = None;
                ctx.redraw();
            }
            Event::KeyDown { key, modifiers, .. } => {
                let shift = modifiers.shift;
                let plain = Modifiers {
                    shift: false,
                    ..modifiers
                };
                if plain != Modifiers::default() {
                    return Handled::No;
                }
                return self.key(key, shift, ctx);
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let width = Self::full(rect.w);
        let left = rect.x - look::RING_REACH;
        let Some(shaped) = &self.shaped else {
            return;
        };
        let hovered = self.pointer.filter(|_| ctx.hovered());
        let hovered = hovered.and_then(|[x, y]| self.at([x + look::RING_REACH, y], width));
        for (place, name) in shaped.names.iter().enumerate() {
            let top = rect.y + place as f32 * ROW;
            let under = hovered.is_some_and(|(under, _)| under == place);
            if under {
                let row = Rect::new(left + ROW_INSET, top, width - 2.0 * ROW_INSET, ROW);
                scene.fill(row, look::RADIUS, theme.chosen_row());
            }
            if self.renaming == Some(place) {
                continue;
            }
            let line = |x: f32, layout: &TextLayout| {
                let y = top + (ROW - layout.height()) / 2.0;
                Rect::new(x, y, layout.width(), layout.height())
            };
            draw_text(scene, name, line(left + INSET, name), theme.text());
            let more = left + width - RIGHT - BUTTON;
            if let Some(tab) = &shaped.tabs[place] {
                let x = more - GAP - tab.width();
                draw_text(scene, tab, line(x, tab), theme.faint_text());
            }
            let on_more = hovered == Some((place, Part::More));
            let color = if on_more {
                theme.text()
            } else {
                theme.faint_text()
            };
            dots(scene, [more + BUTTON / 2.0, top + ROW / 2.0], color);
        }
        if ctx.shows_ring() && !self.searches.is_empty() {
            let reach = look::RING_REACH;
            let row = Rect::new(
                left + reach,
                rect.y + self.cursor as f32 * ROW + reach,
                width - 2.0 * reach,
                ROW - 2.0 * reach,
            );
            look::ring(scene, theme, row, look::NOTE_RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let [x, y] = at.point;
        let under = self.at([x + look::RING_REACH, y], Self::full(at.size.w));
        if under.is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Kept searches");
    }
}

/// ⋯.
fn dots(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    for across in [-5.0, 0.0, 5.0] {
        let dot = Rect::new(x + across - 1.25, y - 1.25, 2.5, 2.5);
        scene.fill(dot, 1.25, color);
    }
}

/// Holds the field for a search's name, and hides the field's own label.
///
/// Tab sends [`Action::Submitted`] like Enter in the field, and Escape sends
/// [`Action::Pressed`].
pub struct NameBox;

impl Widget for NameBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.clip_children();
        if let [field] = ctx.children()[..] {
            let width = max.w - 2.0 * look::RING_REACH;
            let size = ctx.layout_child(field, Size::new(width, f32::INFINITY));
            // The label is above the part to type in, so it is cut off.
            ctx.place_child(field, look::RING_REACH, max.h - size.h);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Pressed),
            Event::KeyDown {
                key: Key::Tab,
                modifiers,
                ..
            } if !modifiers.command => ctx.emit(Action::Submitted),
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

#[cfg(test)]
impl KeptList {
    /// Where a part of a row is, from the top left of the list.
    pub fn point_of(place: usize, part: Part, width: f32) -> [f32; 2] {
        let x = match part {
            Part::Name => INSET,
            Part::More => Self::full(width) - RIGHT - BUTTON / 2.0,
        };
        [x - look::RING_REACH, (place as f32 + 0.5) * ROW]
    }
}
