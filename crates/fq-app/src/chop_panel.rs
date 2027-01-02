//! Chop's card: a row of things that a step can do, the pattern's steps below it, and its
//! length and Mix.
//!
//! The row and the steps are one widget. A press on the row chooses what to draw with, and a
//! press or a drag on the steps draws it. The arrow keys move over both, Enter does what a
//! press does, and Backspace sets a step back to Play.

use fq_devices::chop::{BARS, ID, STEPS, STEPS_IN_BAR, Step, bars, step_id};
use fq_engine::device::{DeviceDescriptor, ParameterId};
use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_model::{Command, DeviceId, Sound};
use fq_ui::{
    accesskit, look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Tree, Widget, WidgetId,
    },
};

use crate::{
    control::{CELL, Cell, drop_in},
    sound_panel::Shown,
};

const SIDE: f32 = 16.0;
const GAP: f32 = 12.0;
/// The row of things to draw with.
const BRUSH_HEIGHT: f32 = 24.0;
const BRUSH_WIDTH: f32 = 76.0;
const BELOW_BRUSHES: f32 = 8.0;
const CELL_WIDTH: f32 = 26.0;
const CELL_GAP: f32 = 2.0;
/// Between each four steps, which are a beat.
const BEAT_GAP: f32 = 6.0;
const MOST_ROW: f32 = 28.0;
/// The grid is as wide as 16 cells, and the row of brushes as six.
const GRID_WIDTH: f32 = 6.0 * BRUSH_WIDTH;

/// What is on a step, in a word short enough to fit.
const MARKS: [&str; 6] = ["", "Re", "Bk", "½", "St", "–"];

pub struct StepGrid {
    /// What each step of the longest pattern does.
    steps: [Step; STEPS],
    bars: usize,
    brush: Step,
    /// Where the keyboard is: `None` is the row of brushes, on the chosen one.
    cursor: Option<usize>,
    /// The last step that the drag drew on.
    drawing: Option<usize>,
    track: u8,
    brushes: Vec<TextLayout>,
    marks: Vec<TextLayout>,
}

impl Default for StepGrid {
    fn default() -> Self {
        Self {
            steps: [Step::Play; STEPS],
            bars: 1,
            brush: Step::Repeat,
            cursor: None,
            drawing: None,
            track: 0,
            brushes: Vec::new(),
            marks: Vec::new(),
        }
    }
}

impl StepGrid {
    /// Returns whether anything changed.
    fn show(&mut self, steps: [Step; STEPS], bars: usize, track: u8) -> bool {
        let changed = self.steps != steps || self.bars != bars || self.track != track;
        (self.steps, self.bars, self.track) = (steps, bars, track);
        if self.cursor.is_some_and(|at| at >= self.used()) {
            self.cursor = Some(0);
        }
        changed
    }

    fn used(&self) -> usize {
        self.bars * STEPS_IN_BAR
    }

    fn brush_area(&self, area: Rect, place: usize) -> Rect {
        let x = area.x + place as f32 * BRUSH_WIDTH;
        Rect::new(x, area.y, BRUSH_WIDTH - CELL_GAP, BRUSH_HEIGHT)
    }

    fn row_height(&self, area: Rect) -> f32 {
        let below = area.h - BRUSH_HEIGHT - BELOW_BRUSHES;
        (below / self.bars as f32).min(MOST_ROW)
    }

    fn step_area(&self, area: Rect, place: usize) -> Rect {
        let (row, column) = (place / STEPS_IN_BAR, place % STEPS_IN_BAR);
        let beats = (column / 4) as f32;
        let x = area.x + column as f32 * (CELL_WIDTH + CELL_GAP) + beats * BEAT_GAP;
        let high = self.row_height(area);
        let y = area.y + BRUSH_HEIGHT + BELOW_BRUSHES + row as f32 * high;
        Rect::new(x, y, CELL_WIDTH, (high - CELL_GAP).max(1.0))
    }

    /// What is at this point of the widget: a brush, or a step.
    fn at(&self, area: Rect, [x, y]: [f32; 2]) -> Option<Result<usize, usize>> {
        let holds = |r: Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        let brush = (0..Step::ALL.len()).find(|i| holds(self.brush_area(area, *i)));
        let step = (0..self.used()).find(|i| holds(self.step_area(area, *i)));
        brush.map(Err).or_else(|| step.map(Ok))
    }

    fn draw(&mut self, ctx: &mut EventCtx, place: usize, with: Step) {
        ctx.emit(Action::PointMoved(place, [f32::from(with as u8), 0.0]));
    }

    fn pick(&mut self, place: usize) {
        self.brush = Step::ALL.get(place).copied().unwrap_or_default();
    }

    /// Where an arrow key takes the keyboard.
    fn moved(&self, key: Key) -> Option<usize> {
        let Some(at) = self.cursor else {
            return (key == Key::Down).then_some(0);
        };
        match key {
            Key::Left => Some(at.saturating_sub(1)),
            Key::Right => Some((at + 1).min(self.used() - 1)),
            Key::Up => at.checked_sub(STEPS_IN_BAR),
            Key::Down if at + STEPS_IN_BAR < self.used() => Some(at + STEPS_IN_BAR),
            _ => Some(at),
        }
    }
}

impl Widget for StepGrid {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.brushes.is_empty() {
            let mut shape = |words: &str| ctx.text.layout(words, look::SMALL_TEXT, None);
            self.brushes = Step::ALL.map(|step| shape(step.name())).into();
            self.marks = MARKS.map(&mut shape).into();
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let size = ctx.size();
        let area = Rect::new(0.0, 0.0, size.w, size.h);
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                match self.at(area, point) {
                    Some(Err(brush)) => self.pick(brush),
                    Some(Ok(place)) => {
                        // A press on a step that has the brush already takes it away.
                        if self.steps[place] == self.brush {
                            self.brush = Step::Play;
                        }
                        self.drawing = Some(place);
                        self.draw(ctx, place, self.brush);
                    }
                    None => {}
                }
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                let Some(last) = self.drawing else {
                    return Handled::No;
                };
                if let Some(Ok(place)) = self.at(area, point)
                    && place != last
                {
                    self.drawing = Some(place);
                    self.draw(ctx, place, self.brush);
                    ctx.redraw();
                }
            }
            Event::PointerUp { .. } | Event::PointerCancel if self.drawing.is_some() => {
                self.drawing = None;
                ctx.redraw();
            }
            // Otherwise the panel would move under the pointer.
            Event::Scroll { .. } if self.drawing.is_some() => {}
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let place = Step::ALL.iter().position(|step| *step == self.brush);
                let place = place.unwrap_or_default();
                match key {
                    Key::Left if self.cursor.is_none() => self.pick(place.saturating_sub(1)),
                    Key::Right if self.cursor.is_none() => {
                        self.pick((place + 1).min(Step::ALL.len() - 1));
                    }
                    Key::Left | Key::Right | Key::Up | Key::Down => self.cursor = self.moved(key),
                    Key::Enter => {
                        if let Some(at) = self.cursor {
                            self.draw(ctx, at, self.brush);
                        }
                    }
                    Key::Backspace | Key::Delete => {
                        let Some(at) = self.cursor else {
                            return Handled::No;
                        };
                        self.draw(ctx, at, Step::Play);
                    }
                    _ => return Handled::No,
                }
                ctx.redraw();
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let ring = ctx.shows_ring();
        let words = |scene: &mut Scene, layout: Option<&TextLayout>, area: Rect, color| {
            let Some(layout) = layout else { return };
            scene.push_clip(area);
            let x = area.x + (area.w - layout.width()) / 2.0;
            let y = area.y + (area.h - layout.height()) / 2.0;
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [x, y],
                color,
            });
            scene.pop_clip();
        };
        for (place, step) in Step::ALL.iter().enumerate() {
            let rect = self.brush_area(area, place);
            let chosen = *step == self.brush;
            let (back, front) = if chosen {
                (theme.accent(), theme.on_accent())
            } else {
                (theme.control(), theme.text())
            };
            scene.fill(rect, look::RADIUS, back);
            words(scene, self.brushes.get(place), rect, front);
            if ring && chosen && self.cursor.is_none() {
                look::ring(scene, theme, rect, look::RADIUS);
            }
        }
        for place in 0..self.used() {
            let rect = self.step_area(area, place);
            let step = self.steps[place];
            let back = if step == Step::Play {
                theme.slider_track()
            } else {
                theme.track(self.track)
            };
            scene.fill(rect, 3.0, back);
            let mark = self.marks.get(step as usize);
            words(scene, mark, rect, theme.window());
            if ring && self.cursor == Some(place) {
                look::ring(scene, theme, rect, 3.0);
            }
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Hand
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Grid);
        node.set_label("Steps");
    }
}

/// The widgets of the card, in the order that Tab follows.
#[derive(Clone)]
pub struct Parts {
    pub grid: WidgetId,
    /// Length, then Mix.
    pub cells: Vec<Cell>,
}

impl Parts {
    /// Adds the widgets below `card`, and their controls to `shown`.
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        shown: &mut Shown,
    ) -> Self {
        let grid = tree.add(card, StepGrid::default());
        // The steps are drawn, and have no controls of their own.
        let parameters = device.parameters.iter().filter(|p| p.main);
        let cells = parameters.map(|parameter| {
            let (cell, control) = Cell::new(tree, card, ID, parameter);
            shown.controls.push(control);
            cell
        });
        Self {
            grid,
            cells: cells.collect(),
        }
    }

    /// Makes the steps agree with the sound. Returns whether anything changed.
    pub fn show(&self, tree: &mut Tree, shown: &Shown, sound: &Sound, color: u8) -> bool {
        let steps = std::array::from_fn(|place| Step::of(value(sound, step_id(place))));
        let bars = bars(shown.value(sound, BARS));
        let grid = tree.get_mut::<StepGrid>(self.grid);
        grid.expect("this widget is the steps")
            .show(steps, bars, color)
    }

    /// The edit that drawing on a step asks for.
    pub fn respond(&self, id: WidgetId, action: &Action, device: DeviceId) -> Option<Command> {
        let Action::PointMoved(place, [step, _]) = *action else {
            return None;
        };
        if id != self.grid || place >= STEPS {
            return None;
        }
        // One form for the default, or an undo step could seem to do nothing.
        let value = (step != 0.0).then_some(step);
        let control = fq_model::ControlId(step_id(place).0);
        Some(Command::SetControl(device, control, value))
    }

    /// Puts everything in place, in a card with this much room below its top line. Returns
    /// the width of the card.
    pub fn lay_out(&self, ctx: &mut LayoutCtx, top: f32, inside: f32) -> f32 {
        // The last cell of a row ends here, with three beats between the four.
        let steps = STEPS_IN_BAR as f32 * (CELL_WIDTH + CELL_GAP) - CELL_GAP + 3.0 * BEAT_GAP;
        let width = steps.max(GRID_WIDTH);
        drop_in(ctx, self.grid, Size::new(width, inside), SIDE, top);
        let x = SIDE + width + GAP;
        let across = self.cells.iter().map(Cell::width).fold(0.0, f32::max);
        for (i, cell) in self.cells.iter().enumerate() {
            cell.lay_out(ctx, across, x, top + i as f32 * CELL);
        }
        x + across + SIDE
    }
}

/// The value of a control that the card has no widget for.
fn value(sound: &Sound, id: ParameterId) -> f32 {
    sound.control(fq_model::ControlId(id.0)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0.0, 0.0, 456.0, 152.0);

    #[test]
    fn every_step_of_four_bars_can_be_pressed() {
        let mut grid = StepGrid::default();
        grid.show([Step::Play; STEPS], 4, 0);
        for place in 0..STEPS {
            let rect = grid.step_area(AREA, place);
            let middle = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
            assert_eq!(grid.at(AREA, middle), Some(Ok(place)));
            assert!(rect.x + rect.w <= AREA.w && rect.y + rect.h <= AREA.h);
            assert!(rect.h >= 20.0);
        }
        let brush = grid.brush_area(AREA, 5);
        assert_eq!(grid.at(AREA, [brush.x + 1.0, 1.0]), Some(Err(5)));
    }

    #[test]
    fn the_arrows_go_over_the_brushes_and_the_steps() {
        let mut grid = StepGrid::default();
        grid.show([Step::Play; STEPS], 2, 0);
        assert_eq!(grid.moved(Key::Down), Some(0));
        grid.cursor = Some(0);
        assert_eq!(grid.moved(Key::Down), Some(16));
        assert_eq!(grid.moved(Key::Up), None);
        grid.cursor = Some(31);
        assert_eq!(grid.moved(Key::Right), Some(31));
        assert_eq!(grid.moved(Key::Down), Some(31));
    }
}
