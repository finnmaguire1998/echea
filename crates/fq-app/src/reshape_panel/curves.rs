//! The controls of Strum, Bend time and Shape loudness.

use fq_ui::tree::{Action, Tree, WidgetId};

use super::{
    choice, choose_one, number, percent, picture::Picture, show_switch, slider, switch, turn,
};
use crate::{
    label::Label,
    reshape::{
        Tool,
        curves::{MOST_POINTS, Place, Points, Repeats, Shape, Strum},
    },
};

pub struct Controls {
    pub low: WidgetId,
    pub high: WidgetId,
    pub curve: WidgetId,
    pub speeds: WidgetId,
    pub fit: WidgetId,
    pub to_grid: WidgetId,
    pub lengths: WidgetId,
    pub loudnesses: WidgetId,
    pub softest: WidgetId,
    pub loudest: WidgetId,
    repeats_name: WidgetId,
    pub repeats: WidgetId,
    pub shift: WidgetId,
    pub amount: WidgetId,
    pub vary: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let starting = Shape::default();
        let repeats = choice("Repeats every", Repeats::ALL.map(Repeats::name));
        Self {
            low: tree.add(parent, percent("Low notes", -100.0, 0.0)),
            high: tree.add(parent, percent("High notes", -100.0, 25.0)),
            curve: tree.add(parent, percent("Curve", -100.0, 0.0)),
            speeds: tree.add(parent, Picture::speeds()),
            fit: tree.add(parent, switch("Fit", true)),
            to_grid: tree.add(parent, switch("Keep to the grid", false)),
            lengths: tree.add(parent, switch("Lengths too", true)),
            loudnesses: tree.add(parent, Picture::loudnesses()),
            softest: tree.add(
                parent,
                slider("Softest", "", 1.0..=127.0, starting.softest.into()),
            ),
            loudest: tree.add(
                parent,
                slider("Loudest", "", 1.0..=127.0, starting.loudest.into()),
            ),
            repeats_name: tree.add(parent, Label::heading("Repeats every")),
            repeats: tree.add(parent, repeats),
            shift: tree.add(parent, slider("Move along", " steps", -16.0..=16.0, 0.0)),
            amount: tree.add(parent, percent("How far", 0.0, 100.0)),
            vary: tree.add(parent, percent("Vary", 0.0, 0.0)),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.low,
            self.high,
            self.curve,
            self.speeds,
            self.softest,
            self.loudest,
            self.loudnesses,
            self.shift,
            self.amount,
            self.vary,
        ]
        .contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, tool: Tool) -> Vec<WidgetId> {
        match tool {
            Tool::Strum(Strum { low, high, curve }) => {
                turn(tree, self.low, low.into());
                turn(tree, self.high, high.into());
                turn(tree, self.curve, curve.into());
                vec![self.low, self.high, self.curve]
            }
            Tool::Bend(bend) => {
                point(tree, self.speeds, bend.points);
                for (id, name, on) in [
                    (self.fit, "Fit", bend.fit),
                    (self.to_grid, "Keep to the grid", bend.to_grid),
                    (self.lengths, "Lengths too", bend.lengths),
                ] {
                    show_switch(tree, id, name, on);
                }
                vec![self.speeds, self.fit, self.to_grid, self.lengths]
            }
            Tool::Shape(shape) => {
                point(tree, self.loudnesses, shape.points);
                turn(tree, self.softest, shape.softest.into());
                turn(tree, self.loudest, shape.loudest.into());
                choose_one(tree, self.repeats, &Repeats::ALL, shape.repeats);
                turn(tree, self.shift, shape.shift.into());
                turn(tree, self.amount, shape.amount.into());
                turn(tree, self.vary, shape.vary.into());
                vec![
                    self.loudnesses,
                    self.softest,
                    self.loudest,
                    self.repeats_name,
                    self.repeats,
                    self.shift,
                    self.amount,
                    self.vary,
                ]
            }
            _ => Vec::new(),
        }
    }

    /// The tool with one control changed.
    pub fn set(&self, id: WidgetId, action: &Action, mut tool: Tool) -> Option<Tool> {
        match &mut tool {
            Tool::Bend(bend) if id == self.speeds => {
                bend.points = changed(bend.points, action, 1, 3)?;
                return Some(tool);
            }
            Tool::Shape(shape) if id == self.loudnesses => {
                shape.points = changed(shape.points, action, 2, MOST_POINTS)?;
                return Some(tool);
            }
            _ => {}
        }
        let whole = number(action)?.round() as i64;
        match &mut tool {
            Tool::Strum(strum) if id == self.low => strum.low = whole as i32,
            Tool::Strum(strum) if id == self.high => strum.high = whole as i32,
            Tool::Strum(strum) if id == self.curve => strum.curve = whole as i32,
            Tool::Bend(bend) if id == self.fit => bend.fit = !bend.fit,
            Tool::Bend(bend) if id == self.to_grid => bend.to_grid = !bend.to_grid,
            Tool::Bend(bend) if id == self.lengths => bend.lengths = !bend.lengths,
            Tool::Shape(shape) if id == self.softest => shape.softest = whole as u8,
            Tool::Shape(shape) if id == self.loudest => shape.loudest = whole as u8,
            Tool::Shape(shape) if id == self.repeats => {
                shape.repeats = *Repeats::ALL.get(whole as usize)?;
            }
            Tool::Shape(shape) if id == self.shift => shape.shift = whole as i32,
            Tool::Shape(shape) if id == self.amount => shape.amount = whole as u32,
            Tool::Shape(shape) if id == self.vary => shape.vary = whole as u32,
            _ => return None,
        }
        Some(tool)
    }
}

/// The points after what a picture asks, which keeps at least `fewest` and at most `most`.
pub(super) fn changed(
    points: Points,
    action: &Action,
    fewest: usize,
    most: usize,
) -> Option<Points> {
    let mut places = points.places().to_vec();
    let place = |[x, y]: [f32; 2]| -> Place {
        let part = |v: f32| (v.clamp(0.0, 1.0) * 1000.0).round() as u16;
        [part(x), part(y)]
    };
    match *action {
        Action::PointMoved(i, to) => *places.get_mut(i)? = place(to),
        Action::PointAdded(at) if places.len() < most => {
            let new = place(at);
            let after = places.partition_point(|other| other[0] <= new[0]);
            places.insert(after, new);
        }
        Action::PointReset(i) if places.len() > fewest && i < places.len() => {
            places.remove(i);
        }
        _ => return None,
    }
    Some(Points::new(&places))
}

fn point(tree: &mut Tree, id: WidgetId, points: Points) {
    let picture = tree.get_mut::<Picture>(id);
    picture.expect("this widget is a picture").show(points);
}
