//! Punch's card: its dials in three named groups, then the meter of the thump and Mix.

use fq_devices::punch::{ID, MIX};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor};
use fq_ui::tree::{LayoutCtx, Size, Tree, WidgetId};

use crate::{
    control::{CELL, CONTROL_GAP, Cell, HEADING, ROW_GAP, drop_in},
    label::Label,
    level::{self, Level},
    sound_panel::Shown,
};

const SIDE: f32 = 16.0;
const BETWEEN_GROUPS: f32 = 20.0;
/// The name of the thump's meter, and the room around it.
const METER_COLUMN: f32 = 44.0;

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    /// Each group's name and its controls.
    pub groups: Vec<(WidgetId, Vec<Cell>)>,
    /// How loud the added low tone is.
    pub thump_name: WidgetId,
    pub thump: WidgetId,
}

impl Parts {
    /// Adds the widgets below `card`, and their controls to `shown`.
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        shown: &mut Shown,
    ) -> Self {
        let mut group = |tree: &mut Tree, name: &str, parameters: &[&ParameterDescriptor]| {
            let name = tree.add(card, Label::heading(name));
            let cells = parameters.iter().map(|parameter| {
                let (cell, control) = Cell::new(tree, card, ID, parameter);
                shown.controls.push(control);
                cell
            });
            (name, cells.collect::<Vec<_>>())
        };
        let mut groups = Vec::new();
        for name in ["Body", "Top", "Low"] {
            let own = device.parameters.iter().filter(|p| p.group == name);
            groups.push(group(tree, name, &own.collect::<Vec<_>>()));
        }
        let thump_name = tree.add(card, Label::new("Thump"));
        let thump = tree.add(card, Level::default());
        let mix = device.parameters.iter().filter(|p| p.id == MIX);
        groups.push(group(tree, "Out", &mix.collect::<Vec<_>>()));
        Self {
            groups,
            thump_name,
            thump,
        }
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card. A low card has each group in one line.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        let rows = if inside >= HEADING + 2.0 * CELL + ROW_GAP {
            2
        } else {
            1
        };
        let mut x = SIDE;
        for (place, (name, cells)) in self.groups.iter().enumerate() {
            if place + 1 == self.groups.len() {
                let all = Size::new(f32::INFINITY, HEADING);
                let words = ctx.layout_child(self.thump_name, all);
                ctx.place_child(self.thump_name, x + (METER_COLUMN - words.w) / 2.0, top);
                let high = (inside - HEADING).min(2.0 * CELL);
                let meter = Size::new(level::WIDTH, high);
                let across = x + (METER_COLUMN - level::WIDTH) / 2.0;
                drop_in(ctx, self.thump, meter, across, top + HEADING);
                x += METER_COLUMN + BETWEEN_GROUPS;
            }
            let across = cells.len().div_ceil(rows).max(1);
            let widths: Vec<f32> = (0..across)
                .map(|column| {
                    let cells = cells.iter().skip(column).step_by(across);
                    cells.map(Cell::width).fold(0.0, f32::max)
                })
                .collect();
            let width: f32 =
                widths.iter().sum::<f32>() + CONTROL_GAP * across.saturating_sub(1) as f32;
            drop_in(ctx, *name, Size::new(width, HEADING), x, top);
            let mut y = top + HEADING;
            for line in cells.chunks(across) {
                let mut left = x;
                for (cell, each) in line.iter().zip(&widths) {
                    cell.lay_out(ctx, *each, left, y);
                    left += each + CONTROL_GAP;
                }
                y += CELL + ROW_GAP;
            }
            x += width + BETWEEN_GROUPS;
        }
        x - BETWEEN_GROUPS + SIDE
    }
}
