//! Punch's card: its dials in three named groups, then the meter of the thump and Mix.

use fq_devices::punch::{ID, MIX};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor};
use fq_ui::tree::{LayoutCtx, Size, Tree, WidgetId};

use crate::{
    control::{CELL, Cell, HEADING, ROW_GAP, drop_in},
    label::Label,
    level::{self, Level},
    sound_panel::Shown,
};

const SIDE: f32 = 12.0;
const BETWEEN_GROUPS: f32 = 12.0;
/// The name of the thump's meter, and the room around it.
const METER_COLUMN: f32 = 40.0;
/// The columns of each group, from left to right. They are narrower than usual, so that the
/// whole card fits the smallest window.
const COLUMNS: [&[f32]; 4] = [&[96.0], &[76.0, 76.0], &[74.0, 118.0], &[74.0]];
/// How far into the room above it a low card goes, to hold two lines of controls.
const INTO_ABOVE: f32 = 6.0;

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
            let mut cells: Vec<_> = cells.collect();
            // The two lists of Body share the room of one.
            Cell::pair(&mut cells, 1);
            (name, cells)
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
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        let spare = inside - (HEADING + 2.0 * CELL);
        let (top, gap) = if spare < ROW_GAP {
            (top - INTO_ABOVE, 0.0)
        } else {
            (top, ROW_GAP)
        };
        let mut x = SIDE;
        for (place, ((name, cells), widths)) in self.groups.iter().zip(COLUMNS).enumerate() {
            if place + 1 == self.groups.len() {
                let all = Size::new(f32::INFINITY, HEADING);
                let words = ctx.layout_child(self.thump_name, all);
                ctx.place_child(self.thump_name, x + (METER_COLUMN - words.w) / 2.0, top);
                let meter = Size::new(level::WIDTH, 2.0 * CELL);
                let across = x + (METER_COLUMN - level::WIDTH) / 2.0;
                drop_in(ctx, self.thump, meter, across, top + HEADING);
                x += METER_COLUMN + BETWEEN_GROUPS;
            }
            let width: f32 = widths.iter().sum();
            drop_in(ctx, *name, Size::new(width, HEADING), x, top);
            let mut y = top + HEADING;
            for line in cells.chunks(widths.len()) {
                let mut left = x;
                for (cell, each) in line.iter().zip(widths) {
                    cell.lay_out(ctx, *each, left, y);
                    left += each;
                }
                y += CELL + gap;
            }
            x += width + BETWEEN_GROUPS;
        }
        x - BETWEEN_GROUPS + SIDE
    }
}
