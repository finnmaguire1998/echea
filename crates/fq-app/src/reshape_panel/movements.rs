//! The controls of Slide and Wobble.

use fq_ui::{
    menu::{MenuButton, MenuItem},
    slider::Slider,
    tree::{Action, Tree, WidgetId},
};

use super::{Fits, INSIDE, choice, choose, number, percent, show_switch, switch, turn};
use crate::{
    label::Label,
    reshape::{
        Tool,
        movements::{Moving, Slide, Waveform, Wobble},
    },
};

const WHAT: [(Moving, &str); 3] = [
    (Moving::Pitch, "Pitch"),
    (Moving::Brightness, "Brightness"),
    (Moving::Loudness, "Loudness"),
];
const SHAPES: [(Waveform, &str); 4] = [
    (Waveform::Sine, "Sine"),
    (Waveform::Triangle, "Triangle"),
    (Waveform::Square, "Square"),
    (Waveform::Random, "Random"),
];
/// From one wobble in a bar, each twice as fast as the one before.
const SPEEDS: [&str; 7] = ["1/1", "1/2", "1/4", "1/8", "1/16", "1/32", "1/64"];

pub struct Controls {
    pub begins: WidgetId,
    pub curve: WidgetId,
    what_name: WidgetId,
    pub what: WidgetId,
    shape_name: WidgetId,
    pub shape: WidgetId,
    speed_name: WidgetId,
    pub speed: WidgetId,
    pub triplet: WidgetId,
    /// In semitones, for pitch.
    pub semitones: WidgetId,
    /// In percent, for the others.
    pub amount: WidgetId,
    pub centre_semitones: WidgetId,
    pub centre: WidgetId,
    pub fade_in: WidgetId,
    pub fade_out: WidgetId,
    pub shift: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let semitones = |name: &str, from: f64, value: f64| {
            Slider::new(name, " semitones", from..=12.0, 0.1, value)
        };
        let wobble = Wobble::default();
        Self {
            begins: tree.add(
                parent,
                percent("Begins", 0.0, Slide::default().begins.into()),
            ),
            curve: tree.add(parent, percent("Curve", -100.0, 0.0)),
            what_name: tree.add(parent, Label::heading("What")),
            what: tree.add(parent, what_menu(true)),
            shape_name: tree.add(parent, Label::heading("Shape")),
            shape: tree.add(parent, choice("Shape", SHAPES.map(|(_, name)| name))),
            speed_name: tree.add(parent, Label::heading("Speed")),
            speed: tree.add(parent, choice("Speed", SPEEDS)),
            triplet: tree.add(parent, switch("Triplet", false)),
            semitones: tree.add(parent, semitones("Amount", 0.0, 0.3)),
            amount: tree.add(parent, percent("Amount", 0.0, wobble.amount.into())),
            centre_semitones: tree.add(parent, semitones("Centre", -12.0, 0.0)),
            centre: tree.add(parent, percent("Centre", -100.0, 0.0)),
            fade_in: tree.add(parent, percent("Fade in", 0.0, wobble.fade_in.into())),
            fade_out: tree.add(parent, percent("Fade out", 0.0, 0.0)),
            shift: tree.add(parent, percent("Shift", -100.0, 0.0)),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.begins,
            self.curve,
            self.semitones,
            self.amount,
            self.centre_semitones,
            self.centre,
            self.fade_in,
            self.fade_out,
            self.shift,
        ]
        .contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, tool: Tool, fits: Fits) -> Vec<WidgetId> {
        match tool {
            Tool::Slide(Slide { begins, curve }) => {
                turn(tree, self.begins, begins.into());
                turn(tree, self.curve, curve.into());
                vec![self.begins, self.curve]
            }
            Tool::Wobble(wobble) => {
                *tree.get_mut(self.what).expect("this widget is a menu") =
                    what_menu(fits.brightens);
                choose(
                    tree,
                    self.what,
                    WHAT.iter().position(|w| w.0 == wobble.what),
                );
                let shape = SHAPES.iter().position(|s| s.0 == wobble.shape);
                choose(tree, self.shape, shape);
                choose(tree, self.speed, Some(wobble.speed as usize));
                show_switch(tree, self.triplet, "Triplet", wobble.triplet);
                let (amount, centre) = if wobble.what == Moving::Pitch {
                    turn(tree, self.semitones, f64::from(wobble.amount) / 100.0);
                    turn(
                        tree,
                        self.centre_semitones,
                        f64::from(wobble.centre) / 100.0,
                    );
                    (self.semitones, self.centre_semitones)
                } else {
                    turn(tree, self.amount, wobble.amount.into());
                    turn(tree, self.centre, wobble.centre.into());
                    (self.amount, self.centre)
                };
                turn(tree, self.fade_in, wobble.fade_in.into());
                turn(tree, self.fade_out, wobble.fade_out.into());
                turn(tree, self.shift, wobble.shift.into());
                vec![
                    self.what_name,
                    self.what,
                    self.shape_name,
                    self.shape,
                    self.speed_name,
                    self.speed,
                    self.triplet,
                    amount,
                    centre,
                    self.fade_in,
                    self.fade_out,
                    self.shift,
                ]
            }
            _ => Vec::new(),
        }
    }

    /// The tool as one of these controls has changed it.
    pub fn set(&self, id: WidgetId, action: &Action, mut tool: Tool) -> Option<Tool> {
        let value = number(action)?;
        let whole = value.round() as i64;
        let cents = (value * 100.0).round() as i64;
        match &mut tool {
            Tool::Slide(slide) if id == self.begins => slide.begins = whole as u32,
            Tool::Slide(slide) if id == self.curve => slide.curve = whole as i32,
            Tool::Wobble(wobble) if id == self.what => {
                let what = WHAT.get(whole as usize)?.0;
                // Semitones and percent are not the same, so the sizes start again.
                if (what == Moving::Pitch) != (wobble.what == Moving::Pitch) {
                    (wobble.amount, wobble.centre) = (Wobble::default().amount, 0);
                }
                wobble.what = what;
            }
            Tool::Wobble(wobble) if id == self.shape => {
                wobble.shape = SHAPES.get(whole as usize)?.0;
            }
            Tool::Wobble(wobble) if id == self.speed => wobble.speed = whole as u32,
            Tool::Wobble(wobble) if id == self.triplet => wobble.triplet = !wobble.triplet,
            Tool::Wobble(wobble) if id == self.semitones => wobble.amount = cents as u32,
            Tool::Wobble(wobble) if id == self.amount => wobble.amount = whole as u32,
            Tool::Wobble(wobble) if id == self.centre_semitones => wobble.centre = cents as i32,
            Tool::Wobble(wobble) if id == self.centre => wobble.centre = whole as i32,
            // Together they are never more than the whole note.
            Tool::Wobble(wobble) if id == self.fade_in => {
                wobble.fade_in = whole as u32;
                wobble.fade_out = wobble.fade_out.min(100 - wobble.fade_in);
            }
            Tool::Wobble(wobble) if id == self.fade_out => {
                wobble.fade_out = whole as u32;
                wobble.fade_in = wobble.fade_in.min(100 - wobble.fade_out);
            }
            Tool::Wobble(wobble) if id == self.shift => wobble.shift = whole as i32,
            _ => return None,
        }
        Some(tool)
    }
}

/// Without a filter, there is no brightness to move.
fn what_menu(brightens: bool) -> MenuButton {
    let items = WHAT.map(|(what, name)| {
        let item = MenuItem::new(name);
        if what == Moving::Brightness && !brightens {
            item.disabled()
        } else {
            item
        }
    });
    let menu = MenuButton::choice("What", items.into(), Some(0)).width(INSIDE);
    if brightens {
        menu
    } else {
        menu.about("This instrument has no filter, so it cannot change brightness.")
    }
}
