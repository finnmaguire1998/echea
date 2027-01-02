//! The controls of Spread, Vary and Fill.

use fq_ui::{
    menu::{MenuButton, MenuItem},
    tree::{Action, Tree, WidgetId},
};

use super::{INSIDE, choice, choose_one, number, percent, slider, turn};
use crate::{
    label::Label,
    reshape::{
        Tool,
        rhythms::{DrumFill, Length, MOST_STEPS, Spread, Vary},
    },
};

pub struct Controls {
    drum_name: WidgetId,
    pub drum: WidgetId,
    pub hits: WidgetId,
    pub steps: WidgetId,
    pub turn: WidgetId,
    pub amount: WidgetId,
    pub length: WidgetId,
    /// The pitches that the drum menu lists, from the top row down.
    pitches: Vec<u8>,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let Spread {
            hits, steps, turn, ..
        } = Spread::default();
        let count = |name, from: u32, to: u32, value: u32| {
            slider(name, "", from.into()..=to.into(), value.into())
        };
        Self {
            drum_name: tree.add(parent, Label::heading("Drum")),
            drum: tree.add(parent, choice("Drum", [""; 0])),
            hits: tree.add(parent, count("Hits", 1, MOST_STEPS, hits)),
            steps: tree.add(parent, count("Steps", 2, MOST_STEPS, steps)),
            turn: tree.add(parent, count("Turn", 0, MOST_STEPS - 1, turn)),
            amount: tree.add(
                parent,
                percent("How much", 1.0, Vary::default().amount.into()),
            ),
            length: tree.add(parent, choice("Length", Length::ALL.map(Length::name))),
            pitches: Vec::new(),
        }
    }

    /// Lists these drums, given as pitch and name. Returns whether that changed the list.
    pub fn list(&mut self, tree: &mut Tree, drums: &[(u8, String)]) -> bool {
        let pitches = drums.iter().map(|(pitch, _)| *pitch);
        let menu = tree.get_mut::<MenuButton>(self.drum);
        let menu = menu.expect("this widget is a menu");
        let names = drums.iter().map(|(_, name)| name.as_str());
        let listed = menu.items().iter().map(|item| item.label());
        if pitches.clone().eq(self.pitches.iter().copied()) && listed.eq(names.clone()) {
            return false;
        }
        self.pitches = pitches.collect();
        let items = names.map(MenuItem::new).collect();
        *menu = MenuButton::choice("Drum", items, None).width(INSIDE);
        true
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [self.hits, self.steps, self.turn, self.amount].contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, tool: Tool) -> Vec<WidgetId> {
        match tool {
            Tool::Spread(spread) => {
                if let Some(row) = spread.row {
                    choose_one(tree, self.drum, &self.pitches, row);
                }
                turn(tree, self.hits, spread.hits.into());
                turn(tree, self.steps, spread.steps.into());
                turn(tree, self.turn, spread.turn.into());
                vec![self.drum_name, self.drum, self.hits, self.steps, self.turn]
            }
            Tool::Vary(vary) => {
                turn(tree, self.amount, vary.amount.into());
                vec![self.amount]
            }
            Tool::DrumFill(DrumFill { length }) => {
                choose_one(tree, self.length, &Length::ALL, length);
                vec![self.length]
            }
            _ => Vec::new(),
        }
    }

    /// The tool with one control changed. Hits and Steps take each other along, and Turn
    /// stays inside the steps.
    pub fn set(&self, id: WidgetId, action: &Action, mut tool: Tool) -> Option<Tool> {
        let whole = number(action)?.round() as u32;
        match &mut tool {
            Tool::Spread(spread) if id == self.drum => {
                spread.row = Some(*self.pitches.get(whole as usize)?);
            }
            Tool::Spread(spread) if id == self.hits => {
                spread.hits = whole;
                spread.steps = spread.steps.max(whole);
            }
            Tool::Spread(spread) if id == self.steps => {
                spread.steps = whole;
                spread.hits = spread.hits.min(whole);
                spread.turn = spread.turn.min(whole.saturating_sub(1));
            }
            Tool::Spread(spread) if id == self.turn => {
                spread.turn = whole.min(spread.steps.saturating_sub(1));
            }
            Tool::Vary(vary) if id == self.amount => vary.amount = whole,
            Tool::DrumFill(fill) if id == self.length => {
                fill.length = *Length::ALL.get(whole as usize)?;
            }
            _ => return None,
        }
        Some(tool)
    }
}
