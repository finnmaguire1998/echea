//! The short list of a track's effects on its strip in the Mixer.
//!
//! In a window that is tall enough, each effect has a dot that turns it off or on, and its
//! name. In a low one, the whole list is one line with a menu.

use fq_gfx::{Rect, Scene, TextLayout};
use fq_model::DeviceId;
use fq_ui::{
    accesskit,
    button::Button,
    look,
    menu::{MenuButton, MenuItem},
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

use crate::{
    card::Switch, effect_row::EFFECTS, song_area::draw_text, sound_panel::add_items,
    track_list::shorten,
};

/// The height of one line of the list.
pub const ROW: f32 = 18.0;
/// The most effects that have a line of their own.
pub const SHOWN: usize = 4;
/// The lines of the whole list: the effects, "+2 more" and "+".
pub const HEIGHT: f32 = (SHOWN + 2) as f32 * ROW;
/// The dot's part of a line.
pub const DOT: f32 = 18.0;
/// How far the pointer moves before a press on a name is a drag.
const LIFT: f32 = 4.0;

/// One effect of a track, as its strip shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fx {
    pub id: DeviceId,
    /// Ids start again in each song, so the kind is what tells two songs' effects apart.
    pub kind: String,
    pub name: String,
    pub on: bool,
}

/// What an item of one of a strip's menus asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chosen {
    /// Show the card of the effect at this place.
    Open(usize),
    /// Turn the effect at this place off or on.
    Switch(usize),
    Add(&'static str),
    Paste,
}

/// The widgets of one strip's list.
#[derive(Clone, Copy)]
pub struct FxIds {
    pub dots: [WidgetId; SHOWN],
    pub names: [WidgetId; SHOWN],
    /// "+2 more".
    pub more: WidgetId,
    /// "+".
    pub add: WidgetId,
    /// The whole list on one line, such as "3 effects".
    pub fold: WidgetId,
}

/// How many widgets [`FxIds`] has.
pub const WIDGETS: usize = 2 * SHOWN + 3;

impl FxIds {
    /// Adds the widgets below `parent`, in the order that Tab follows.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let mut dots = [None; SHOWN];
        let mut names = [None; SHOWN];
        for place in 0..SHOWN {
            dots[place] = Some(tree.add(parent, Switch::new(true)));
            names[place] = Some(tree.add(parent, Name::default()));
        }
        let narrow = |label, items| MenuButton::new(label, items).without_arrow();
        let more = tree.add(parent, narrow("More effects", Vec::new()));
        let add = tree.add(parent, narrow("+", add_items(false)));
        let fold = tree.add(parent, narrow("Effects", Vec::new()));
        let added = |id: Option<WidgetId>| id.expect("each line was just added");
        Self {
            dots: dots.map(added),
            names: names.map(added),
            more,
            add,
            fold,
        }
    }

    pub fn all(&self) -> impl Iterator<Item = WidgetId> {
        let lines = self.dots.into_iter().zip(self.names);
        let lines = lines.flat_map(|(dot, name)| [dot, name]);
        lines.chain([self.more, self.add, self.fold])
    }

    /// Makes the widgets agree with the effects of a track.
    pub fn show(&self, tree: &mut Tree, effects: &[Fx], can_paste: bool) {
        for (place, effect) in effects.iter().take(SHOWN).enumerate() {
            let dot = tree.get_mut::<Switch>(self.dots[place]);
            dot.expect("this widget is a dot").on = effect.on;
            let name = tree.get_mut::<Name>(self.names[place]);
            name.expect("this widget is a name").show(effect, place);
        }
        if effects.len() > SHOWN {
            let more = menu(tree, self.more);
            more.set_label(format!("+{} more", effects.len() - SHOWN));
            set_items(more, opening(effects, SHOWN));
        }
        set_items(menu(tree, self.add), add_items(can_paste));
        let fold = menu(tree, self.fold);
        fold.set_label(match effects.len() {
            0 => "+ Effect".to_owned(),
            1 => "1 effect".to_owned(),
            count => format!("{count} effects"),
        });
        let mut items = opening(effects, 0);
        let mut added = add_items(can_paste);
        if !items.is_empty() {
            added[0] = added[0].clone().line_above();
        }
        for (item, (name, _)) in added.iter_mut().zip(EFFECTS) {
            let line = item.has_line_above();
            *item = MenuItem::new(format!("Add {name}"));
            if line {
                *item = item.clone().line_above();
            }
        }
        items.extend(added);
        set_items(fold, items);
    }

    /// What a chosen item of one of the menus asks for. `count` is how many effects the
    /// track has.
    pub fn chosen(&self, id: WidgetId, item: usize, count: usize) -> Option<Chosen> {
        let added = |item: usize| match EFFECTS.get(item) {
            Some((_, kind)) => Chosen::Add(kind),
            None => Chosen::Paste,
        };
        let listed = |item: usize, from: usize| {
            let shown = count.saturating_sub(from);
            if item < shown {
                Some(Chosen::Open(from + item))
            } else if item < 2 * shown {
                Some(Chosen::Switch(from + item - shown))
            } else {
                None
            }
        };
        if id == self.add {
            Some(added(item))
        } else if id == self.more {
            listed(item, SHOWN)
        } else if id == self.fold {
            Some(listed(item, 0).unwrap_or_else(|| added(item - 2 * count)))
        } else {
            None
        }
    }
}

fn menu(tree: &mut Tree, id: WidgetId) -> &mut MenuButton {
    let menu = tree.get_mut::<MenuButton>(id);
    menu.expect("this widget is a menu")
}

fn set_items(menu: &mut MenuButton, items: Vec<MenuItem>) {
    if menu.items() != items {
        menu.set_items(items);
    }
}

/// A menu's items for the effects from `from`: one to show each card, then one to turn each
/// off or on.
fn opening(effects: &[Fx], from: usize) -> Vec<MenuItem> {
    let rest = &effects[from.min(effects.len())..];
    let names = rest.iter().map(|effect| MenuItem::new(&*effect.name));
    let switches = rest.iter().enumerate().map(|(place, effect)| {
        let to = if effect.on { "off" } else { "on" };
        let item = MenuItem::new(format!("Turn {to} {}", effect.name));
        if place == 0 { item.line_above() } else { item }
    });
    names.chain(switches).collect()
}

/// An effect's name. A press sends [`Action::Pressed`]. A drag sends [`Action::Lifted`] and
/// then [`Action::Dropped`]. Command with an arrow sends [`Action::PointStepped`], to move
/// the effect.
pub struct Name {
    on: bool,
    /// Its line in the list.
    place: usize,
    text: String,
    /// Knows when it is pressed.
    button: Button,
    /// Where a press began, and whether it lifted the effect.
    pressed: Option<([f32; 2], bool)>,
    shaped: Option<(TextLayout, f32)>,
}

impl Default for Name {
    fn default() -> Self {
        Self {
            on: true,
            place: 0,
            text: String::new(),
            button: Button::new(""),
            pressed: None,
            shaped: None,
        }
    }
}

impl Name {
    fn show(&mut self, effect: &Fx, place: usize) {
        if self.text != effect.name {
            self.text.clone_from(&effect.name);
            self.button = Button::new(effect.name.clone());
            self.shaped = None;
        }
        (self.on, self.place) = (effect.on, place);
    }

    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl Widget for Name {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = (max.w - 4.0).max(0.0);
        if self.shaped.as_ref().is_none_or(|(_, old)| *old != width) {
            let (_, layout) = shorten(&self.text, look::SMALL_TEXT, width, ctx.text);
            self.shaped = Some((layout, width));
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match (event, self.pressed) {
            (Event::KeyDown { key, modifiers, .. }, _) if modifiers.command => {
                let step = match key {
                    Key::Up => [0, -1],
                    Key::Down => [0, 1],
                    Key::Left => [-1, 0],
                    Key::Right => [1, 0],
                    _ => return Handled::No,
                };
                ctx.emit(Action::PointStepped(self.place, step));
                return Handled::Yes;
            }
            (Event::PointerDown { point, .. }, _) => self.pressed = Some((*point, false)),
            (Event::PointerMove { point }, Some((from, lifted))) => {
                let far = (point[0] - from[0]).abs() > LIFT || (point[1] - from[1]).abs() > LIFT;
                if lifted || far {
                    self.pressed = Some((from, true));
                    let _ = self.button.event(ctx, &Event::PointerCancel);
                    ctx.emit(Action::Lifted(point[0]));
                    return Handled::Yes;
                }
            }
            (Event::PointerUp { .. } | Event::PointerCancel, Some((_, lifted))) => {
                self.pressed = None;
                if lifted {
                    let done = matches!(event, Event::PointerUp { .. });
                    ctx.emit(Action::Dropped(done));
                    return Handled::Yes;
                }
            }
            _ => {}
        }
        self.button.event(ctx, event)
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        if ctx.hovered() {
            scene.fill(area, look::RADIUS, theme.control_hovered());
        }
        if let Some((text, _)) = &self.shaped {
            let color = if self.on {
                theme.text()
            } else {
                theme.faint_text()
            };
            let area = Rect {
                x: area.x + 2.0,
                ..area
            };
            draw_text(scene, text, area, color);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, area, look::RADIUS);
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.pressed.is_some_and(|(_, lifted)| lifted) {
            PointerShape::Grabbing
        } else {
            self.button.pointer_shape(at)
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        self.button.access(node);
    }
}
