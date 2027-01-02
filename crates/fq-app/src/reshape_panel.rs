//! The panel beside the grid, where a tool is chosen and its controls are turned.

use std::ops::RangeInclusive;

use fq_gfx::{Rect, Scene};
use fq_time::grid::GridSize;
use fq_ui::{
    accesskit,
    button::Button,
    menu::{MenuButton, MenuItem},
    scroll::ScrollArea,
    slider::Slider,
    tree::{Action, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use crate::{
    label::Label,
    reshape::{Kind, Speed, Tool, ToolKind, What},
};

mod boxes;
pub mod curves;
pub mod follow;
pub mod intervals;
pub mod melody;
pub mod movements;
pub mod ornaments;
pub mod patterns;
mod picture;
pub mod rhythms;

pub const WIDTH: f32 = 200.0;
const SIDE: f32 = 12.0;
const ABOVE: f32 = 8.0;
/// Between controls.
const GAP: f32 = 8.0;
const BUTTON_WIDTH: f32 = 56.0;
const BUTTON_GAP: f32 = 4.0;
const INSIDE: f32 = WIDTH - 2.0 * SIDE;
const CHOOSE: &str = "Choose a tool";
/// The lengths to choose from for each new note.
const EACH: [GridSize; 7] = [
    GridSize::Quarter,
    GridSize::Eighth,
    GridSize::Sixteenth,
    GridSize::ThirtySecond,
    GridSize::QuarterTriplet,
    GridSize::EighthTriplet,
    GridSize::SixteenthTriplet,
];

/// What the panel asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Tool(ToolKind),
    /// A control was turned, so the tool is now this.
    Set(Tool),
    Dice,
    Reset,
    Cancel,
    Keep,
}

/// The panel's widgets.
pub struct Widgets {
    #[cfg(test)]
    pub panel: WidgetId,
    pub tools: WidgetId,
    what_name: WidgetId,
    pub what: WidgetId,
    pub how_far: WidgetId,
    kind_name: WidgetId,
    pub kind: WidgetId,
    pub adjust: WidgetId,
    pub vary: WidgetId,
    pub time: WidgetId,
    pub loudness: WidgetId,
    pub speed: WidgetId,
    pub curves: curves::Controls,
    pub patterns: patterns::Controls,
    pub ornaments: ornaments::Controls,
    pub movements: movements::Controls,
    pub melody: melody::Controls,
    pub rhythms: rhythms::Controls,
    pub intervals: intervals::Controls,
    pub follow: follow::Controls,
    pub dice: WidgetId,
    pub reset: WidgetId,
    pub cancel: WidgetId,
    pub keep: WidgetId,
    controls: WidgetId,
    /// What the controls last showed.
    shown: Option<(Option<Tool>, Fits, bool)>,
}

/// Which tools can do anything with the notes there are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fits {
    pub drums: bool,
    /// Whether any notes make a chord.
    pub chords: bool,
    /// How many notes there are.
    pub notes: usize,
    /// Whether some of them start after others.
    pub apart: bool,
    /// Whether the instrument can change the brightness of one note.
    pub brightens: bool,
    /// Whether the part has a key.
    pub keyed: bool,
    /// How many steps of Add notes make an octave.
    pub octave: i32,
}

impl Fits {
    fn takes(self, kind: ToolKind) -> bool {
        match kind {
            ToolKind::NewMelody | ToolKind::FollowShape => !self.drums,
            ToolKind::Spread => self.drums,
            // The others change the notes there are.
            _ if self.notes == 0 => false,
            ToolKind::Strum => !self.drums && self.chords,
            ToolKind::Slide => !self.drums && self.apart,
            ToolKind::Vary | ToolKind::DrumFill => self.drums,
            _ => !self.drums || kind.works_on_drums(),
        }
    }
}

impl Widgets {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let panel = tree.add(parent, ReshapePanel);
        let tools = tree.add(
            panel,
            tool_menu(Fits {
                drums: false,
                chords: true,
                notes: 0,
                apart: true,
                brightens: true,
                keyed: true,
                octave: 12,
            }),
        );
        let scroll = tree.add(panel, ScrollArea::new("Tool settings"));
        let controls = tree.add(scroll, Controls::default());
        Self {
            #[cfg(test)]
            panel,
            tools,
            what_name: tree.add(controls, Label::heading("What")),
            what: tree.add(controls, what_menu(false)),
            how_far: tree.add(controls, percent("How far", 0.0, 50.0)),
            kind_name: tree.add(controls, Label::heading("Kind")),
            kind: tree.add(controls, choice("Kind", Kind::ALL.map(Kind::name))),
            adjust: tree.add(controls, percent("Adjust", -100.0, 0.0)),
            vary: tree.add(controls, percent("Vary", 0.0, 0.0)),
            time: tree.add(controls, percent("Time", 0.0, 25.0)),
            loudness: tree.add(controls, percent("Loudness", 0.0, 25.0)),
            speed: tree.add(controls, choice("Speed", Speed::ALL.map(Speed::name))),
            curves: curves::Controls::new(tree, controls),
            patterns: patterns::Controls::new(tree, controls),
            ornaments: ornaments::Controls::new(tree, controls),
            movements: movements::Controls::new(tree, controls),
            melody: melody::Controls::new(tree, controls),
            rhythms: rhythms::Controls::new(tree, controls),
            intervals: intervals::Controls::new(tree, controls),
            follow: follow::Controls::new(tree, controls),
            dice: tree.add(controls, dice_button()),
            reset: tree.add(panel, button("Reset", false)),
            cancel: tree.add(panel, button("Cancel", true)),
            keep: tree.add(panel, button("Keep", false)),
            controls,
            shown: None,
        }
    }

    /// Whether it is one of the controls that Enter may keep the result from.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.how_far,
            self.adjust,
            self.vary,
            self.time,
            self.loudness,
        ]
        .contains(&id)
            || self.curves.is_control(id)
            || self.patterns.is_control(id)
            || self.ornaments.is_control(id)
            || self.movements.is_control(id)
            || self.melody.is_control(id)
            || self.rhythms.is_control(id)
            || self.intervals.is_control(id)
            || self.follow.is_control(id)
    }

    /// The drums that Spread can be given, as pitch and name.
    pub fn list_drums(&mut self, tree: &mut Tree, drums: &[(u8, String)]) {
        if self.rhythms.list(tree, drums) {
            // The menu is new, so it has yet to be set.
            self.shown = None;
        }
    }

    /// Makes them agree with the tool. `pending` is whether there is a result to keep.
    pub fn show(&mut self, tree: &mut Tree, tool: Option<Tool>, fits: Fits, pending: bool) {
        if self.shown == Some((tool, fits, pending)) {
            return;
        }
        let old = self.shown.replace((tool, fits, pending));
        let drums = fits.drums;
        if old.is_none_or(|(_, was, _)| was != fits) {
            *tree.get_mut(self.tools).expect("this widget is a menu") = tool_menu(fits);
            *tree.get_mut(self.what).expect("this widget is a menu") = what_menu(drums);
        }
        let place = tool.and_then(|tool| ToolKind::ALL.iter().position(|k| *k == tool.kind()));
        choose(tree, self.tools, place);
        let mut ids = Vec::new();
        match tool {
            Some(Tool::LineUp { what, percent }) => {
                let what = if drums { What::Starts } else { what };
                choose_one(tree, self.what, &What::ALL, what);
                turn(tree, self.how_far, percent.into());
                ids.extend([self.what_name, self.what, self.how_far]);
            }
            Some(Tool::Lengths { kind, adjust, vary }) => {
                choose_one(tree, self.kind, &Kind::ALL, kind);
                turn(tree, self.adjust, adjust.into());
                turn(tree, self.vary, vary.into());
                ids.extend([self.kind_name, self.kind, self.adjust, self.vary]);
            }
            Some(Tool::Loosen { time, loudness }) => {
                turn(tree, self.time, time.into());
                turn(tree, self.loudness, loudness.into());
                ids.extend([self.time, self.loudness]);
            }
            Some(Tool::Speed(speed)) => {
                choose_one(tree, self.speed, &Speed::ALL, speed);
                ids.push(self.speed);
            }
            Some(tool @ (Tool::Strum(_) | Tool::Bend(_) | Tool::Shape(_))) => {
                ids.extend(self.curves.show(tree, tool));
            }
            Some(tool @ (Tool::Pattern(_) | Tool::Split(_))) => {
                ids.extend(self.patterns.show(tree, tool));
            }
            Some(tool @ (Tool::Grace(_) | Tool::Fill(_) | Tool::Swap(_))) => {
                ids.extend(self.ornaments.show(tree, tool, fits));
            }
            Some(tool @ (Tool::Slide(_) | Tool::Wobble(_))) => {
                ids.extend(self.movements.show(tree, tool, fits));
            }
            Some(Tool::Melody(melody)) => {
                ids.extend(self.melody.show(tree, melody, fits));
            }
            Some(tool @ (Tool::Spread(_) | Tool::Vary(_) | Tool::DrumFill(_))) => {
                ids.extend(self.rhythms.show(tree, tool));
            }
            Some(tool @ Tool::AddNotes(_)) => {
                ids.extend(self.intervals.show(tree, tool, fits));
            }
            Some(Tool::Follow(follow)) => {
                ids.extend(self.follow.show(tree, follow, fits));
            }
            Some(Tool::Backwards | Tool::UpsideDown) | None => {}
        }
        // New melody has its own, at the top.
        let throws = |tool: &Tool| tool.has_chance() && tool.kind() != ToolKind::NewMelody;
        ids.extend(tool.filter(throws).map(|_| self.dice));
        let controls = tree.get_mut::<Controls>(self.controls);
        controls.expect("this widget holds the controls").shown = ids;
        for (id, name, usable) in [
            (self.reset, "Reset", tool.is_some()),
            (self.keep, "Keep", pending),
        ] {
            *tree.get_mut(id).expect("this widget is a button") = button(name, usable);
        }
    }

    /// What an action of one of them asks for. `tool` is what is shown.
    pub fn asked(&self, id: WidgetId, action: &Action, tool: Option<Tool>) -> Option<Asked> {
        let set = |tool| {
            let curves = self.curves.set(id, action, tool);
            let patterns = curves.or_else(|| self.patterns.set(id, action, tool));
            let ornaments = patterns.or_else(|| self.ornaments.set(id, action, tool));
            let movements = ornaments.or_else(|| self.movements.set(id, action, tool));
            let melody = movements.or_else(|| self.melody.set(id, action, tool));
            let rhythms = melody.or_else(|| self.rhythms.set(id, action, tool));
            let intervals = rhythms.or_else(|| self.intervals.set(id, action, tool));
            intervals.or_else(|| self.follow.set(id, action, tool))
        };
        if let Some(tool) = tool.and_then(set) {
            return Some(Asked::Set(tool));
        }
        match *action {
            Action::Pressed => [
                (self.dice, Asked::Dice),
                (self.melody.dice, Asked::Dice),
                (self.reset, Asked::Reset),
                (self.cancel, Asked::Cancel),
                (self.keep, Asked::Keep),
            ]
            .into_iter()
            .find(|(button, _)| *button == id)
            .map(|(_, asked)| asked),
            Action::Chosen(item) if id == self.tools => {
                ToolKind::ALL.get(item).copied().map(Asked::Tool)
            }
            _ => self.set(id, number(action)?, tool?).map(Asked::Set),
        }
    }

    /// The tool with one control changed.
    fn set(&self, id: WidgetId, value: f64, mut tool: Tool) -> Option<Tool> {
        let whole = value.round() as i64;
        match &mut tool {
            Tool::LineUp { what, .. } if id == self.what => {
                *what = *What::ALL.get(whole as usize)?;
            }
            Tool::LineUp { percent, .. } if id == self.how_far => *percent = whole as u32,
            Tool::Lengths { kind, .. } if id == self.kind => {
                *kind = *Kind::ALL.get(whole as usize)?;
            }
            Tool::Lengths { adjust, .. } if id == self.adjust => *adjust = whole as i32,
            Tool::Lengths { vary, .. } if id == self.vary => *vary = whole as u32,
            Tool::Loosen { time, .. } if id == self.time => *time = whole as u32,
            Tool::Loosen { loudness, .. } if id == self.loudness => *loudness = whole as u32,
            Tool::Speed(speed) if id == self.speed => *speed = *Speed::ALL.get(whole as usize)?,
            _ => return None,
        }
        Some(tool)
    }
}

fn choose(tree: &mut Tree, id: WidgetId, item: Option<usize>) {
    let menu = tree.get_mut::<MenuButton>(id);
    menu.expect("this widget is a menu").set_chosen(item);
}

/// Chooses this one in a menu that shows all of these.
fn choose_one<T: PartialEq>(tree: &mut Tree, id: WidgetId, all: &[T], one: T) {
    choose(tree, id, all.iter().position(|other| *other == one));
}

fn turn(tree: &mut Tree, id: WidgetId, value: f64) {
    let slider = tree.get_mut::<Slider>(id);
    slider.expect("this widget is a slider").set_value(value);
}

fn tool_menu(fits: Fits) -> MenuButton {
    let items = ToolKind::ALL.map(|kind| {
        let item = MenuItem::new(kind.name());
        if !fits.takes(kind) {
            item.disabled()
        } else {
            item
        }
    });
    MenuButton::choice(CHOOSE, items.into(), None).width(INSIDE)
}

fn what_menu(drums: bool) -> MenuButton {
    let items = What::ALL.map(|what| {
        let item = MenuItem::new(what.name());
        // A hit has no end to hear.
        if drums && what != What::Starts {
            item.disabled()
        } else {
            item
        }
    });
    MenuButton::choice("What", items.into(), Some(0)).width(INSIDE)
}

/// The number that an action gives: the value of a slider, or the place in a menu. 0 for
/// the press of a button.
fn number(action: &Action) -> Option<f64> {
    match *action {
        Action::Pressed => Some(0.0),
        Action::Chosen(item) => Some(item as f64),
        Action::ValueChanged(value) => Some(value),
        _ => None,
    }
}

/// A slider that moves in whole numbers.
fn slider(name: &str, unit: &str, range: RangeInclusive<f64>, value: f64) -> Slider {
    Slider::new(name, unit, range, 1.0, value)
}

/// A slider up to 100%.
fn percent(name: &str, from: f64, value: f64) -> Slider {
    slider(name, "%", from..=100.0, value)
}

/// A button that says whether something is on.
fn switch(name: &str, on: bool) -> Button {
    let state = if on { "on" } else { "off" };
    let button = Button::new(format!("{name}: {state}")).width(INSIDE);
    if on { button.primary() } else { button }
}

fn show_switch(tree: &mut Tree, id: WidgetId, name: &str, on: bool) {
    *tree.get_mut(id).expect("this widget is a button") = switch(name, on);
}

fn choice<const N: usize>(name: &str, items: [&str; N]) -> MenuButton {
    let items = items.map(MenuItem::new);
    MenuButton::choice(name, items.into(), Some(0)).width(INSIDE)
}

fn button(name: &str, usable: bool) -> Button {
    let button = Button::new(name).width(BUTTON_WIDTH);
    if usable { button } else { button.disabled() }
}

fn dice_button() -> Button {
    Button::new("Dice")
        .width(BUTTON_WIDTH)
        .about("Another random version.")
}

/// The tool menu at the top, the controls below it, and the three buttons at the bottom,
/// which stay in sight.
struct ReshapePanel;

impl Widget for ReshapePanel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [tools, scroll, reset, cancel, keep] = ctx.children()[..] else {
            return max;
        };
        let width = (max.w - 2.0 * SIDE).max(0.0);
        let top = ctx.layout_child(tools, Size::new(width, max.h));
        ctx.place_child(tools, SIDE, ABOVE);
        let mut bottom = max.h - ABOVE;
        let mut x = SIDE;
        let mut height = 0.0_f32;
        for id in [reset, cancel, keep] {
            let size = ctx.layout_child(id, Size::new(BUTTON_WIDTH, max.h));
            height = height.max(size.h);
            ctx.place_child(id, x, bottom - size.h);
            x += size.w + BUTTON_GAP;
        }
        bottom -= height + GAP;
        let below = ABOVE + top.h + GAP;
        // The scroll area leaves its own room around the controls.
        ctx.layout_child(
            scroll,
            Size::new(max.w - SIDE / 2.0, (bottom - below).max(0.0)),
        );
        ctx.place_child(scroll, SIDE - 4.0, below);
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let area = ctx.rect();
        let theme = ctx.theme();
        scene.fill(area, 0.0, theme.panel());
        let line = Rect::new(area.x, area.y, 1.0, area.h);
        scene.fill(line, 0.0, theme.field_edge());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_label("Reshape");
    }
}

/// The controls of the chosen tool.
#[derive(Default)]
struct Controls {
    shown: Vec<WidgetId>,
}

impl Widget for Controls {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let mut y = 0.0;
        for &id in &self.shown {
            let size = ctx.layout_child(id, Size::new(max.w.min(INSIDE), f32::INFINITY));
            ctx.place_child(id, 0.0, y);
            y += size.h + GAP;
        }
        Size::new(max.w, (y - GAP).max(0.0))
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}
