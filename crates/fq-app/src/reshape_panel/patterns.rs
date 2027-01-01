//! The controls of Pattern and Split.

use fq_time::grid::GridSize;
use fq_ui::{
    button::Button,
    tree::{Action, Tree, WidgetId},
};

use super::{EACH, INSIDE, boxes::Boxes, choice, choose_one, number, percent, slider, turn};
use crate::{
    label::Label,
    reshape::{
        Tool,
        patterns::{BOXES, Cuts, Order, Split},
    },
};

pub struct Controls {
    order_name: WidgetId,
    each_name: WidgetId,
    cuts_name: WidgetId,
    pub order: WidgetId,
    pub each: WidgetId,
    pub length: WidgetId,
    pub climb: WidgetId,
    pub climbs: WidgetId,
    pub cuts: WidgetId,
    pub parts: WidgetId,
    pub boxes: WidgetId,
    pub all: WidgetId,
    pub every_other: WidgetId,
    pub not_fourth: WidgetId,
    pub long_lasts: WidgetId,
    pub vary: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let button = |name| Button::new(name).width(INSIDE);
        let order = choice("Order", Order::ALL.map(Order::name));
        let each = choice("Each note", EACH.map(GridSize::name));
        let cuts = choice("Into", Cuts::ALL.map(Cuts::name));
        let heading = |tree: &mut Tree, name| tree.add(parent, Label::heading(name));
        Self {
            order_name: heading(tree, "Order"),
            order: tree.add(parent, order),
            each_name: heading(tree, "Each note"),
            each: tree.add(parent, each),
            length: tree.add(parent, slider("Length", "%", 10.0..=200.0, 100.0)),
            climb: tree.add(parent, slider("Climb", " steps", -24.0..=24.0, 12.0)),
            climbs: tree.add(parent, slider("Climbs", "", 0.0..=8.0, 0.0)),
            cuts_name: heading(tree, "Into"),
            cuts: tree.add(parent, cuts),
            parts: tree.add(parent, slider("Parts", "", 2.0..=64.0, 4.0)),
            boxes: tree.add(parent, Boxes::default()),
            all: tree.add(parent, button("All")),
            every_other: tree.add(parent, button("Every other")),
            not_fourth: tree.add(parent, button("Leave out every fourth")),
            long_lasts: tree.add(parent, slider("Long parts last", " times", 2.0..=8.0, 2.0)),
            vary: tree.add(parent, percent("Vary", 0.0, 0.0)),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.length,
            self.climb,
            self.climbs,
            self.parts,
            self.long_lasts,
            self.vary,
        ]
        .contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, tool: Tool) -> Vec<WidgetId> {
        match tool {
            Tool::Pattern(pattern) => {
                choose_one(tree, self.order, &Order::ALL, pattern.order);
                choose_one(tree, self.each, &EACH, pattern.each);
                turn(tree, self.length, pattern.length.into());
                turn(tree, self.climb, pattern.climb.into());
                turn(tree, self.climbs, pattern.climbs.into());
                let menus = [self.order_name, self.order, self.each_name, self.each];
                [&menus[..], &[self.length, self.climb, self.climbs]].concat()
            }
            Tool::Split(split) => {
                choose_one(tree, self.cuts, &Cuts::ALL, split.cuts);
                turn(tree, self.parts, split.parts.into());
                turn(tree, self.long_lasts, split.long_lasts.into());
                turn(tree, self.vary, split.vary.into());
                let boxes = tree.get_mut::<Boxes>(self.boxes);
                let boxes = boxes.expect("this widget is a row of boxes");
                boxes.show(split.boxes(), split.on, split.long);
                let mut shown = vec![self.cuts_name, self.cuts];
                shown.extend((split.cuts == Cuts::Parts).then_some(self.parts));
                shown.extend([self.boxes, self.all, self.every_other, self.not_fourth]);
                shown.extend([self.long_lasts, self.vary]);
                shown
            }
            _ => Vec::new(),
        }
    }

    /// The tool with one control changed.
    pub fn set(&self, id: WidgetId, action: &Action, mut tool: Tool) -> Option<Tool> {
        let whole = number(action)?.round() as i64;
        match &mut tool {
            Tool::Pattern(pattern) if id == self.order => {
                pattern.order = *Order::ALL.get(whole as usize)?;
            }
            Tool::Pattern(pattern) if id == self.each => {
                pattern.each = *EACH.get(whole as usize)?;
            }
            Tool::Pattern(pattern) if id == self.length => pattern.length = whole as u32,
            Tool::Pattern(pattern) if id == self.climb => pattern.climb = whole as i32,
            Tool::Pattern(pattern) if id == self.climbs => pattern.climbs = whole as u32,
            Tool::Split(split) if id == self.cuts => split.cuts = *Cuts::ALL.get(whole as usize)?,
            Tool::Split(split) if id == self.parts => split.parts = whole as u32,
            // The boxes count those that make a part long after those that switch one off.
            Tool::Split(Split { on, long, .. }) if id == self.boxes => {
                let item = whole as u32;
                let bits = if item < BOXES { on } else { long };
                *bits ^= 1 << (item % BOXES);
            }
            Tool::Split(split) if id == self.all => split.on = u16::MAX,
            Tool::Split(split) if id == self.every_other => split.on = 0x5555,
            Tool::Split(split) if id == self.not_fourth => split.on = 0x7777,
            Tool::Split(split) if id == self.long_lasts => split.long_lasts = whole as u32,
            Tool::Split(split) if id == self.vary => split.vary = whole as u32,
            _ => return None,
        }
        Some(tool)
    }
}
