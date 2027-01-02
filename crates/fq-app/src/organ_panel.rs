//! The organ's card: nine upright sliders from deep to high, a picture of the tones added
//! together, and the dials for the start of a note, the speaker and the level.

use fq_devices::organ;
use fq_engine::device::{DeviceDescriptor, ParameterKind};
use fq_gfx::Rect;
use fq_ui::{
    dial::Dial,
    graph,
    tree::{LayoutCtx, Size, Tree, WidgetId},
    upright::{self, Upright},
};

use crate::{
    card::{HEADER, SIDE},
    control::{CONTROL_GAP, Cell, Control, MAIN_HEIGHT, ROW_GAP, dial_range, drop_in},
    pictures::Picture,
    sound_panel::Shown,
};

const ABOVE: f32 = 10.0;
/// Between two sliders.
const SLIDER_GAP: f32 = 2.0;
/// Around the line after the sliders.
const BESIDE_LINE: f32 = 12.0;
/// Between the picture and the dials.
const BETWEEN: f32 = 10.0;
const LEAST_PICTURE: f32 = 56.0 + graph::WORDS;
/// Of a picture beside the dials, where there is no room above them.
const NARROW_PICTURE: f32 = 150.0;

fn shown_number(value: f64) -> f64 {
    // Adding zero turns -0.0 into 0.0, which has no minus sign.
    value.round() + 0.0
}

/// The widgets of the card, in the order that Tab follows.
pub struct Parts {
    pub sliders: Vec<WidgetId>,
    pub picture: WidgetId,
    /// Click, Knock, Speaker and Level.
    pub cells: Vec<Cell>,
}

impl Parts {
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        shown: &mut Shown,
    ) -> Self {
        let (tones, others): (Vec<_>, Vec<_>) =
            (device.parameters.iter()).partition(|p| organ::SLIDERS.contains(&p.id));
        let mut sliders = Vec::new();
        for parameter in tones {
            let mut slider = Upright::new(&*parameter.name, parameter.default_value().into());
            if let Some(help) = &parameter.help {
                slider = slider.about(help.clone());
            }
            let id = tree.add(card, slider);
            shown.controls.push(Control::new(id, parameter));
            sliders.push(id);
        }
        let picture = shown.add_picture(tree, card, Picture::Organ);
        let mut cells = Vec::new();
        for parameter in others {
            let (cell, control) = match (&parameter.kind, dial_range(parameter)) {
                // Click and Knock go from nothing upwards, so they need no plus sign.
                (ParameterKind::Number { unit, .. }, Some(range)) if unit == "%" => {
                    let percent = |value| format!("{} %", shown_number(value));
                    let mut dial = Dial::new(&*parameter.name, range, percent, range.default);
                    if let Some(help) = &parameter.help {
                        dial = dial.about(help.clone());
                    }
                    let id = tree.add(card, dial);
                    (Cell::Main(id), Control::new(id, parameter))
                }
                _ => Cell::main(tree, card, &device.id, parameter, &parameter.name),
            };
            shown.controls.push(control);
            cells.push(cell);
        }
        Self {
            sliders,
            picture,
            cells,
        }
    }

    /// Puts everything in place, with `inside` of height below the top line. Returns the
    /// width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, inside: f32, lines: &mut Vec<Rect>) -> f32 {
        let top = HEADER + ABOVE;
        let mut x = SIDE;
        for slider in &self.sliders {
            drop_in(ctx, *slider, Size::new(upright::WIDTH, inside), x, top);
            x += upright::WIDTH + SLIDER_GAP;
        }
        x += BESIDE_LINE - SLIDER_GAP;
        lines.push(Rect::new(x, top, 1.0, inside));
        x += 1.0 + BESIDE_LINE;

        let two = 2.0 * MAIN_HEIGHT + ROW_GAP;
        let (across, dials) = if inside >= two {
            (2, two)
        } else {
            (self.cells.len(), MAIN_HEIGHT)
        };
        let column = self.cells.iter().map(Cell::width).fold(0.0, f32::max);
        let width = across as f32 * (column + CONTROL_GAP);
        let above = inside - dials - BETWEEN;
        let y = if above >= LEAST_PICTURE {
            drop_in(ctx, self.picture, Size::new(width, above), x, top);
            top + above + BETWEEN
        } else {
            drop_in(ctx, self.picture, Size::new(NARROW_PICTURE, inside), x, top);
            x += NARROW_PICTURE + CONTROL_GAP;
            top
        };
        for (i, cell) in self.cells.iter().enumerate() {
            let column_x = x + (i % across) as f32 * (column + CONTROL_GAP);
            let row_y = y + (i / across) as f32 * (MAIN_HEIGHT + ROW_GAP);
            cell.lay_out(ctx, column, column_x, row_y);
        }
        x + width + SIDE
    }
}
