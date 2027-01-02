//! "Clear solo" and "Clear mutes", which show above the strips of the Mixer and above the
//! tracks. Each lights up while there is something to clear, and keeps its place when not.

use fq_ui::{
    button::Button,
    tree::{Tree, WidgetId},
};

pub const SOLO_WIDTH: f32 = 84.0;
pub const MUTES_WIDTH: f32 = 98.0;
/// Between the two.
pub const BETWEEN: f32 = 4.0;

#[derive(Clone, Copy)]
pub struct Clears {
    pub solo: WidgetId,
    pub mutes: WidgetId,
    /// Whether each can be pressed.
    lit: [bool; 2],
}

fn button(solo: bool, on: bool) -> Button {
    let (label, width, about) = if solo {
        (
            "Clear solo",
            SOLO_WIDTH,
            "Stop soloing every track and pad.",
        )
    } else {
        ("Clear mutes", MUTES_WIDTH, "Unmute every track and pad.")
    };
    let button = Button::new(label).width(width).quiet().about(about);
    if on {
        button.primary()
    } else {
        button.disabled()
    }
}

impl Clears {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        Self {
            solo: tree.add(parent, button(true, false)),
            mutes: tree.add(parent, button(false, false)),
            lit: [false; 2],
        }
    }

    /// Lights the ones that have something to clear.
    pub fn show(&mut self, tree: &mut Tree, lit: [bool; 2]) {
        for (place, id) in [self.solo, self.mutes].into_iter().enumerate() {
            // Only a change, so that a press that is under way is not lost.
            if self.lit[place] != lit[place] {
                let widget = tree.get_mut::<Button>(id);
                *widget.expect("this widget is a button") = button(place == 0, lit[place]);
            }
        }
        self.lit = lit;
    }

    #[cfg(test)]
    pub fn lit(&self) -> [bool; 2] {
        self.lit
    }
}
