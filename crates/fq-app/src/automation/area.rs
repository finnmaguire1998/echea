//! Everything below the tracks: a row of menus, and the lines.

use fq_gfx::{Rect, Scene};
use fq_ui::{
    accesskit,
    button::Button,
    look,
    menu::{MenuButton, MenuItem},
    scroll::ScrollArea,
    tree::{LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use super::{
    edits::{Cycle, Shape},
    lanes::{LANE, Lanes, Shown},
};
use crate::{
    shell::MARGIN,
    song_area::SongArea,
    timeline::Shared,
    track_list::{DIVIDE, LEFT, LINE},
};

/// The row of menus.
const TOOLS: f32 = 30.0;
const GAP: f32 = 8.0;
const VIEW_WIDTH: f32 = LEFT - 2.0 * MARGIN;
const SHAPE_WIDTH: f32 = 76.0;
const EDIT_WIDTH: f32 = 64.0;
/// How many lines show without scrolling, if there is room.
const MOST_SHOWN: usize = 3;

/// Which lines show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum View {
    /// That of the control that was touched last, and those that are pinned.
    #[default]
    Touched,
    /// Every line of the song.
    All,
    /// The same, without those that always have one value.
    Moving,
}

impl View {
    pub const ALL: [Self; 3] = [Self::Touched, Self::All, Self::Moving];

    pub fn name(self) -> &'static str {
        match self {
            Self::Touched => "Last touched and pinned",
            Self::All => "Every line",
            Self::Moving => "Lines that change something",
        }
    }
}

/// What "Edit" has, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edit {
    Copy,
    Paste,
    SelectAll,
    Hold,
    Longer,
    Shorter,
    Clear,
}

impl Edit {
    pub const ALL: [Self; 7] = [
        Self::Copy,
        Self::Paste,
        Self::SelectAll,
        Self::Hold,
        Self::Longer,
        Self::Shorter,
        Self::Clear,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Copy => "Copy line",
            Self::Paste => "Paste line",
            Self::SelectAll => "Select the whole line",
            Self::Hold => "Hold or slope",
            Self::Longer => "Stretch to twice the length",
            Self::Shorter => "Squeeze to half the length",
            Self::Clear => "Remove line",
        }
    }
}

/// What the menus ask for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chosen {
    View(View),
    Shape(Shape),
    Cycle(Cycle),
    Edit(Edit),
}

pub struct Area {
    song: WidgetId,
    show: WidgetId,
    area: WidgetId,
    view: WidgetId,
    shape: WidgetId,
    edit: WidgetId,
    pub lanes: WidgetId,
}

impl Area {
    /// Adds every widget below `song`, which must be a [`SongArea`].
    pub fn add(tree: &mut Tree, song: WidgetId, timeline: Shared) -> Self {
        let show = tree.add(song, show_button(false));
        let area = tree.add(song, Held::default());
        let view = MenuButton::choice("Which lines show", Vec::new(), None);
        let about = "Which lines show below the tracks.";
        let view = tree.add(area, view.width(VIEW_WIDTH).about(about));
        let shape = MenuButton::new("Shape", shape_items(Cycle::default()));
        let about = "Fills the chosen part of the line, or the bar at the cursor.";
        let shape = tree.add(area, shape.width(SHAPE_WIDTH).about(about));
        let edit = MenuButton::new("Edit", edit_items(false, false));
        let edit = tree.add(area, edit.width(EDIT_WIDTH));
        let scroll = tree.add(area, ScrollArea::new("Automation"));
        let lanes = tree.add(scroll, Lanes::new(timeline));
        let held = tree.get_mut::<Held>(area);
        held.expect("this widget was just added").parts = Some([view, shape, edit, scroll]);
        let added = Self {
            song,
            show,
            area,
            view,
            shape,
            edit,
            lanes,
        };
        added.show_view(tree, View::default());
        added
    }

    /// The button that shows all this, and what it shows.
    pub fn parts(&self) -> [WidgetId; 2] {
        [self.show, self.area]
    }

    pub fn lanes<'a>(&self, tree: &'a mut Tree) -> &'a mut Lanes {
        let lanes = tree.get_mut::<Lanes>(self.lanes);
        lanes.expect("this widget shows the lines")
    }

    pub fn is_show_button(&self, id: WidgetId) -> bool {
        id == self.show
    }

    /// Opens or closes it.
    pub fn set_open(&self, tree: &mut Tree, open: bool) {
        let button = tree.get_mut::<Button>(self.show);
        *button.expect("this widget is a button") = show_button(open);
        self.fit(tree, open.then_some(1));
    }

    /// Makes room for this many lines, or hides everything.
    pub fn fit(&self, tree: &mut Tree, lines: Option<usize>) {
        let height = lines.map_or(0.0, |lines| {
            TOOLS + LANE * lines.clamp(1, MOST_SHOWN) as f32
        });
        let song = tree.get_mut::<SongArea>(self.song);
        song.expect("this widget is the song area").lines = height;
    }

    pub fn show_view(&self, tree: &mut Tree, view: View) {
        let menu = tree.get_mut::<MenuButton>(self.view);
        let menu = menu.expect("this widget is a menu");
        menu.set_items(View::ALL.map(|view| MenuItem::new(view.name())).into());
        menu.set_chosen(View::ALL.iter().position(|other| *other == view));
    }

    pub fn show_cycle(&self, tree: &mut Tree, cycle: Cycle) {
        let menu = tree.get_mut::<MenuButton>(self.shape);
        let menu = menu.expect("this widget is a menu");
        menu.set_items(shape_items(cycle));
    }

    /// Whether there is a line to copy, and one to paste.
    pub fn show_edits(&self, tree: &mut Tree, line: bool, copied: bool) {
        let items = edit_items(line, copied);
        let menu = tree.get_mut::<MenuButton>(self.edit);
        let menu = menu.expect("this widget is a menu");
        if menu.items() != items {
            menu.set_items(items);
        }
    }

    /// Shows these lines. Returns whether that is a change.
    pub fn show(&self, tree: &mut Tree, lanes: Vec<Shown>) -> bool {
        self.fit(tree, Some(lanes.len()));
        self.lanes(tree).show(lanes)
    }

    /// What an item of a menu asks for.
    pub fn chosen(&self, id: WidgetId, item: usize) -> Option<Chosen> {
        if id == self.view {
            View::ALL.get(item).copied().map(Chosen::View)
        } else if id == self.shape {
            let shape = Shape::ALL.get(item).copied().map(Chosen::Shape);
            let cycle = item.checked_sub(Shape::ALL.len());
            let cycle = cycle.and_then(|item| Cycle::ALL.get(item));
            shape.or(cycle.copied().map(Chosen::Cycle))
        } else if id == self.edit {
            Edit::ALL.get(item).copied().map(Chosen::Edit)
        } else {
            None
        }
    }
}

/// Lit while the lines show.
fn show_button(open: bool) -> Button {
    let mut button = Button::new("Automation").about("Lines that move controls during the song.");
    button.set_primary(open);
    button
}

fn shape_items(cycle: Cycle) -> Vec<MenuItem> {
    let shapes = Shape::ALL.map(|shape| MenuItem::new(shape.name()));
    let cycles = Cycle::ALL.into_iter().enumerate().map(|(place, other)| {
        let item = MenuItem::new(other.name()).ticked(other == cycle);
        if place == 0 { item.line_above() } else { item }
    });
    shapes.into_iter().chain(cycles).collect()
}

fn edit_items(line: bool, copied: bool) -> Vec<MenuItem> {
    let items = Edit::ALL.into_iter().map(|edit| {
        let item = MenuItem::new(edit.name());
        let can = match edit {
            Edit::Paste => copied,
            _ => line,
        };
        let item = match edit {
            Edit::SelectAll | Edit::Clear => item.line_above(),
            _ => item,
        };
        if can { item } else { item.disabled() }
    });
    items.collect()
}

/// Arranges the menus above the lines.
#[derive(Default)]
struct Held {
    /// The three menus, and what scrolls.
    parts: Option<[WidgetId; 4]>,
}

impl Widget for Held {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let Some([view, shape, edit, scroll]) = self.parts else {
            return max;
        };
        let height = look::CONTROL_HEIGHT;
        let places = [
            (view, MARGIN, VIEW_WIDTH),
            (shape, LEFT, SHAPE_WIDTH),
            (edit, LEFT + SHAPE_WIDTH + GAP, EDIT_WIDTH),
        ];
        for (id, x, width) in places {
            let size = ctx.layout_child(id, Size::new(width, height));
            ctx.place_child(id, x, (TOOLS - size.h) / 2.0);
        }
        let rest = Size::new(max.w, (max.h - TOOLS).max(0.0));
        ctx.layout_child(scroll, rest);
        ctx.place_child(scroll, 0.0, TOOLS);
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (area, theme) = (ctx.rect(), ctx.theme());
        scene.fill(area, 0.0, theme.panel());
        for top in [0.0, TOOLS - LINE] {
            let line = Rect::new(area.x, area.y + top, area.w, LINE);
            scene.fill(line, 0.0, theme.field_edge());
        }
        let line = Rect::new(area.x + DIVIDE, area.y + TOOLS, LINE, area.h - TOOLS);
        scene.fill(line, 0.0, theme.field_edge());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Automation");
    }
}
