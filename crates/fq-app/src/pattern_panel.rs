//! What the arpeggiator's card has for a pattern of your own: "Your own" in the list of
//! orders, and the boxes that take the place of the picture.
//!
//! The choice is kept in a switch of its own, so that an older version of the app plays the
//! order that is set, which is upwards.

use fq_devices::arpeggiator::{
    ORDER, OWN, PATTERN_LENGTH, PATTERN_STEPS, join_id, loudness_id, note_id,
};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor, ParameterId, ParameterKind};
use fq_model::{Command, DeviceId, Sound};
use fq_ui::{
    menu::MenuButton,
    tree::{Action, Tree, WidgetId},
};

use crate::{
    card::{Body, Card},
    control::Control,
    pattern_boxes::{LEAST_WIDTH, Pattern, PatternBoxes, Step},
};

/// The item of the list of orders that chooses the pattern.
const YOUR_OWN: &str = "Your own";

/// Whether the card has a control for this parameter. The others are in the boxes.
pub fn has_control(parameter: &ParameterDescriptor) -> bool {
    parameter.id.0 < OWN.0
}

/// A parameter as the card shows it: the list of orders has one more item.
pub fn shown_as(parameter: &ParameterDescriptor) -> ParameterDescriptor {
    let mut parameter = parameter.clone();
    if parameter.id == ORDER
        && let ParameterKind::Choice { names, .. } = &mut parameter.kind
    {
        names.push(YOUR_OWN.into());
    }
    parameter
}

pub struct Parts {
    card: WidgetId,
    /// The list of orders.
    order: WidgetId,
    picture: WidgetId,
    pub boxes: WidgetId,
    /// Every control that the boxes change, and the two behind the list.
    hidden: Vec<Control>,
}

impl Parts {
    pub fn new(
        tree: &mut Tree,
        card: WidgetId,
        device: &DeviceDescriptor,
        order: WidgetId,
        picture: WidgetId,
    ) -> Self {
        let boxes = tree.add(card, PatternBoxes::default());
        let hidden = device.parameters.iter().filter(|p| !has_control(p));
        let order_too = device.parameters.iter().filter(|p| p.id == ORDER);
        let hidden = (hidden.chain(order_too))
            .map(|parameter| Control::new(boxes, parameter))
            .collect();
        Self {
            card,
            order,
            picture,
            boxes,
            hidden,
        }
    }

    fn find(&self, id: ParameterId) -> Option<&Control> {
        let mut hidden = self.hidden.iter();
        hidden.find(|control| control.parameter.id == id)
    }

    fn value(&self, sound: &Sound, id: ParameterId) -> f32 {
        self.find(id).map_or(0.0, |control| control.value(sound))
    }

    fn pattern(&self, sound: &Sound) -> Pattern {
        let mut pattern = Pattern {
            length: (self.value(sound, PATTERN_LENGTH) as usize + 1).min(PATTERN_STEPS),
            ..Pattern::default()
        };
        for (place, step) in pattern.steps.iter_mut().enumerate() {
            *step = Step {
                note: self.value(sound, note_id(place)) as u8,
                loudness: self.value(sound, loudness_id(place)),
                joined: self.value(sound, join_id(place)) >= 0.5,
            };
        }
        pattern
    }

    /// Makes the card agree with the device, after its other controls. Returns whether
    /// anything changed.
    pub fn show(&self, tree: &mut Tree, sound: &Sound, color: u8) -> bool {
        let own = self.value(sound, OWN) >= 0.5;
        let mut changed = false;
        if own && let Some(list) = tree.get_mut::<MenuButton>(self.order) {
            let last = list.items().len().checked_sub(1);
            if list.chosen() != last {
                list.set_chosen(last);
                changed = true;
            }
        }
        let boxes = tree.get_mut::<PatternBoxes>(self.boxes);
        changed |= boxes.is_some_and(|boxes| boxes.show(self.pattern(sound), color));
        let shows = if own { self.boxes } else { self.picture };
        if let Some(card) = tree.get_mut::<Card>(self.card)
            && let Body::Controls { pictures, .. } = &mut card.body
            && pictures.first() != Some(&shows)
        {
            *pictures = vec![shows];
            card.least = if own { LEAST_WIDTH } else { 0.0 };
            changed = true;
        }
        changed
    }

    /// The edits that an action on the list of orders or on the boxes asks for. `None` if it
    /// is about something else.
    pub fn respond(
        &self,
        id: WidgetId,
        action: &Action,
        sound: &Sound,
        device: DeviceId,
    ) -> Option<Vec<Command>> {
        let set = |id, value| Some(self.find(id)?.set(value, device));
        match *action {
            Action::Chosen(item) if id == self.order => {
                // The list of the device does not have the last item.
                let order = self.find(ORDER)?;
                let last = match &order.parameter.kind {
                    ParameterKind::Choice { names, .. } => names.len(),
                    _ => return None,
                };
                let own = item == last;
                let order = if own {
                    order.parameter.default_value()
                } else {
                    item as f32
                };
                let mut edits = vec![set(ORDER, order)?];
                // Without the pattern, there is nothing to switch off.
                if own || self.value(sound, OWN) >= 0.5 {
                    edits.push(set(OWN, f32::from(own))?);
                }
                Some(edits)
            }
            Action::PointMoved(control, [value, _]) if id == self.boxes => {
                let control = ParameterId(u32::try_from(control).ok()?);
                Some(set(control, value).into_iter().collect())
            }
            _ => None,
        }
    }
}
