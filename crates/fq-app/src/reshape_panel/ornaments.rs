//! The controls of Grace notes, Fill gaps and Swap round.

use std::ops::RangeInclusive;

use fq_time::grid::GridSize;
use fq_ui::{
    menu::{MenuButton, MenuItem},
    slider::Slider,
    tree::{Action, Tree, WidgetId},
};

use super::{
    EACH, Fits, INSIDE, choice, choose_one, number, percent, show_switch, slider, switch, turn,
};
use crate::{
    label::Label,
    reshape::{
        Tool,
        ornaments::{Beside, Swapped},
    },
};

pub struct Controls {
    pub count: WidgetId,
    pitch_name: WidgetId,
    pub pitch: WidgetId,
    pub place: WidgetId,
    pub loudness: WidgetId,
    each_name: WidgetId,
    pub each: WidgetId,
    pub full: WidgetId,
    pub wander: WidgetId,
    pub hold: WidgetId,
    what_name: WidgetId,
    pub what: WidgetId,
    pub shuffle: WidgetId,
    pub mirror: WidgetId,
    pub turn: WidgetId,
    pub chords: WidgetId,
    pub by_grid: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let heading = |tree: &mut Tree, name| tree.add(parent, Label::heading(name));
        Self {
            count: tree.add(parent, slider("How many", "", 1.0..=8.0, 1.0)),
            pitch_name: heading(tree, "Pitch"),
            pitch: tree.add(parent, choice("Pitch", Beside::ALL.map(Beside::name))),
            place: tree.add(parent, percent("Where", -100.0, -25.0)),
            loudness: tree.add(parent, slider("Loudness", "%", 10.0..=150.0, 60.0)),
            each_name: heading(tree, "Each note"),
            each: tree.add(parent, choice("Each note", EACH.map(GridSize::name))),
            full: tree.add(parent, percent("How full", 0.0, 50.0)),
            wander: tree.add(parent, slider("Wander", " steps", 0.0..=24.0, 2.0)),
            hold: tree.add(parent, percent("Hold", 0.0, 0.0)),
            what_name: heading(tree, "What"),
            what: tree.add(parent, what_menu(false)),
            shuffle: tree.add(parent, switch("Shuffle", true)),
            mirror: tree.add(parent, switch("Mirror", false)),
            turn: tree.add(parent, slider("Turn", "", turn_range(0), 0.0)),
            chords: tree.add(parent, switch("Keep chords together", true)),
            by_grid: tree.add(parent, switch("Turn by grid steps", false)),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.count,
            self.place,
            self.loudness,
            self.full,
            self.wander,
            self.hold,
            self.turn,
        ]
        .contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, tool: Tool, fits: Fits) -> Vec<WidgetId> {
        match tool {
            Tool::Grace(grace) => {
                turn(tree, self.count, grace.count.into());
                choose_one(tree, self.pitch, &Beside::ALL, grace.pitch);
                turn(tree, self.place, grace.place.into());
                turn(tree, self.loudness, grace.loudness.into());
                let mut shown = vec![self.count];
                // A drum has no step above or below.
                if !fits.drums {
                    shown.extend([self.pitch_name, self.pitch]);
                }
                shown.extend([self.place, self.loudness]);
                shown
            }
            Tool::Fill(fill) => {
                choose_one(tree, self.each, &EACH, fill.each);
                turn(tree, self.full, fill.full.into());
                turn(tree, self.wander, fill.wander.into());
                turn(tree, self.hold, fill.hold.into());
                let mut shown = vec![self.each_name, self.each, self.full];
                let wander = tree.get_mut::<Slider>(self.wander);
                wander
                    .expect("this widget is a slider")
                    .set_disabled(fits.drums);
                shown.push(self.wander);
                shown.push(self.hold);
                shown
            }
            Tool::Swap(swap) => {
                let what = tree.get_mut(self.what).expect("this widget is a menu");
                *what = what_menu(fits.drums);
                choose_one(tree, self.what, &Swapped::ALL, swap.what);
                for (id, name, on) in [
                    (self.shuffle, "Shuffle", swap.shuffle),
                    (self.mirror, "Mirror", swap.mirror),
                    (self.chords, "Keep chords together", swap.chords),
                    (self.by_grid, "Turn by grid steps", swap.by_grid),
                ] {
                    show_switch(tree, id, name, on);
                }
                let turns = tree
                    .get_mut::<Slider>(self.turn)
                    .expect("this widget is a slider");
                // Not a new slider, which would let go of a drag.
                turns.set_range(turn_range(fits.notes));
                turns.set_value(swap.turn.into());
                let mut shown = vec![self.what_name, self.what, self.shuffle, self.mirror];
                shown.push(self.turn);
                if swap.what == Swapped::Places {
                    shown.extend([self.chords, self.by_grid]);
                }
                shown
            }
            _ => Vec::new(),
        }
    }

    /// The tool with one control changed.
    pub fn set(&self, id: WidgetId, action: &Action, mut tool: Tool) -> Option<Tool> {
        let whole = number(action)?.round() as i64;
        match &mut tool {
            Tool::Grace(grace) if id == self.count => grace.count = whole as u32,
            Tool::Grace(grace) if id == self.pitch => {
                grace.pitch = *Beside::ALL.get(whole as usize)?;
            }
            Tool::Grace(grace) if id == self.place => grace.place = whole as i32,
            Tool::Grace(grace) if id == self.loudness => grace.loudness = whole as u32,
            Tool::Fill(fill) if id == self.each => fill.each = *EACH.get(whole as usize)?,
            Tool::Fill(fill) if id == self.full => fill.full = whole as u32,
            Tool::Fill(fill) if id == self.wander => fill.wander = whole as u32,
            Tool::Fill(fill) if id == self.hold => fill.hold = whole as u32,
            Tool::Swap(swap) if id == self.what => {
                swap.what = *Swapped::ALL.get(whole as usize)?;
            }
            Tool::Swap(swap) if id == self.shuffle => swap.shuffle = !swap.shuffle,
            Tool::Swap(swap) if id == self.mirror => swap.mirror = !swap.mirror,
            Tool::Swap(swap) if id == self.turn => swap.turn = whole as i32,
            Tool::Swap(swap) if id == self.chords => swap.chords = !swap.chords,
            Tool::Swap(swap) if id == self.by_grid => swap.by_grid = !swap.by_grid,
            _ => return None,
        }
        Some(tool)
    }
}

/// As many places either way as there are notes, less one.
fn turn_range(notes: usize) -> RangeInclusive<f64> {
    let most = notes.saturating_sub(1).max(1) as f64;
    -most..=most
}

fn what_menu(drums: bool) -> MenuButton {
    let items = Swapped::ALL.map(|what| {
        let item = MenuItem::new(what.name());
        // A hit has no length to hear.
        if drums && what == Swapped::Lengths {
            item.disabled()
        } else {
            item
        }
    });
    MenuButton::choice("What", items.into(), Some(0)).width(INSIDE)
}
