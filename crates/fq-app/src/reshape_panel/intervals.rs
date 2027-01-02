//! The controls of Add notes.

use fq_ui::{
    slider::Slider,
    tree::{Action, Tree, WidgetId},
};

use super::{Fits, number, slider, turn};
use crate::{
    label::Label,
    reshape::{
        Tool,
        intervals::{AddNotes, furthest, name},
    },
};

pub struct Controls {
    /// The distance, for a part without a key.
    pub semitones: WidgetId,
    /// The distance, for a part with one.
    pub steps: WidgetId,
    pub name: WidgetId,
    pub loudness: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let distance = |tree: &mut Tree, unit| {
            let most = f64::from(furthest(12));
            let range = -most..=most;
            tree.add(parent, slider("Distance", unit, range, 12.0).centered())
        };
        let loudness = AddNotes::default().loudness.into();
        Self {
            semitones: distance(tree, " semitones"),
            steps: distance(tree, " steps"),
            name: tree.add(parent, Label::new("")),
            loudness: tree.add(parent, slider("Loudness", "%", 10.0..=100.0, loudness)),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [self.semitones, self.steps, self.loudness].contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, tool: Tool, fits: Fits) -> Vec<WidgetId> {
        let Tool::AddNotes(add) = tool else {
            return Vec::new();
        };
        let most = furthest(fits.octave);
        let distance = add.distance.unwrap_or(fits.octave).clamp(-most, most);
        let shown = if fits.keyed {
            self.steps
        } else {
            self.semitones
        };
        let slider = tree.get_mut::<Slider>(shown);
        // Not a new slider, which would let go of a drag.
        slider
            .expect("this widget is a slider")
            .set_range(f64::from(-most)..=f64::from(most));
        turn(tree, shown, distance.into());
        turn(tree, self.loudness, add.loudness.into());
        let label = tree.get_mut::<Label>(self.name);
        label
            .expect("this widget is a label")
            .set(&name(distance, fits.octave));
        vec![shown, self.name, self.loudness]
    }

    /// The tool with one control changed.
    pub fn set(&self, id: WidgetId, action: &Action, mut tool: Tool) -> Option<Tool> {
        let whole = number(action)?.round() as i32;
        match &mut tool {
            Tool::AddNotes(add) if id == self.semitones || id == self.steps => {
                add.distance = Some(whole);
            }
            Tool::AddNotes(add) if id == self.loudness => add.loudness = whole as u32,
            _ => return None,
        }
        Some(tool)
    }
}
