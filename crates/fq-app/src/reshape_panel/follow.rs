//! The controls of Follow a shape.

use fq_time::grid::GridSize;
use fq_ui::{
    slider::Slider,
    tree::{Action, Tree, WidgetId},
};

use super::{Fits, choice, choose_one, curves, number, percent, picture::Picture, turn};
use crate::{
    label::Label,
    piano_roll,
    reshape::{
        Tool,
        curves::MOST_POINTS,
        follow::{Follow, Outline},
        melody::LENGTHS,
    },
};

/// The lengths to choose from for each note. The first goes by the grid.
const EACH: [Option<GridSize>; 7] = [
    None,
    Some(LENGTHS[0]),
    Some(LENGTHS[1]),
    Some(LENGTHS[2]),
    Some(LENGTHS[3]),
    Some(LENGTHS[4]),
    Some(LENGTHS[5]),
];

pub struct Controls {
    pub no_key: WidgetId,
    shape_name: WidgetId,
    pub outline: WidgetId,
    draw_hint: WidgetId,
    pub drawn: WidgetId,
    pub lowest: WidgetId,
    pub highest: WidgetId,
    each_name: WidgetId,
    pub each: WidgetId,
    pub join: WidgetId,
    pub full: WidgetId,
    pub stray: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let start = Follow::default();
        let pitch = |name, value: u8| {
            Slider::new(name, "", 0.0..=127.0, 1.0, value.into())
                .shown_as(|pitch| piano_roll::name(pitch as u8))
        };
        let each = EACH.map(|size| size.map_or("The grid", GridSize::name));
        Self {
            no_key: tree.add(parent, Label::heading("Choose a key first.")),
            shape_name: tree.add(parent, Label::heading("Shape")),
            outline: tree.add(parent, choice("Shape", Outline::ALL.map(Outline::name))),
            draw_hint: tree.add(parent, Label::heading("Or drag on the grid.")),
            drawn: tree.add(parent, Picture::outline()),
            lowest: tree.add(parent, pitch("Lowest note", start.lowest)),
            highest: tree.add(parent, pitch("Highest note", start.highest)),
            each_name: tree.add(parent, Label::heading("Each note")),
            each: tree.add(parent, choice("Each note", each)),
            join: tree.add(parent, percent("Join neighbours", 0.0, start.join.into())),
            full: tree.add(parent, percent("How full", 0.0, start.full.into())),
            stray: tree.add(parent, percent("Stray", 0.0, start.stray.into())),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.drawn,
            self.lowest,
            self.highest,
            self.join,
            self.full,
            self.stray,
        ]
        .contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, follow: Follow, fits: Fits) -> Vec<WidgetId> {
        if !fits.keyed {
            return vec![self.no_key];
        }
        choose_one(tree, self.outline, &Outline::ALL, follow.outline);
        turn(tree, self.lowest, follow.lowest.into());
        turn(tree, self.highest, follow.highest.into());
        choose_one(tree, self.each, &EACH, follow.each);
        turn(tree, self.join, follow.join.into());
        turn(tree, self.full, follow.full.into());
        turn(tree, self.stray, follow.stray.into());
        let mut ids = vec![self.shape_name, self.outline];
        if follow.outline == Outline::Own {
            let picture = tree.get_mut::<Picture>(self.drawn);
            picture
                .expect("this widget is a picture")
                .show(follow.drawn);
            ids.extend([self.draw_hint, self.drawn]);
        }
        ids.extend([
            self.lowest,
            self.highest,
            self.each_name,
            self.each,
            self.join,
            self.full,
            self.stray,
        ]);
        ids
    }

    /// The tool with one control changed. Of two ends, the one that is turned past the
    /// other takes it along.
    pub fn set(&self, id: WidgetId, action: &Action, tool: Tool) -> Option<Tool> {
        let Tool::Follow(mut follow) = tool else {
            return None;
        };
        if id == self.drawn {
            follow.drawn = curves::changed(follow.drawn, action, 2, MOST_POINTS)?;
            return Some(Tool::Follow(follow));
        }
        let whole = number(action)?.round() as usize;
        let byte = u8::try_from(whole).ok();
        if id == self.outline {
            follow.outline = *Outline::ALL.get(whole)?;
        } else if id == self.lowest {
            follow.lowest = byte?;
            follow.highest = follow.highest.max(follow.lowest);
        } else if id == self.highest {
            follow.highest = byte?;
            follow.lowest = follow.lowest.min(follow.highest);
        } else if id == self.each {
            follow.each = *EACH.get(whole)?;
        } else if id == self.join {
            follow.join = whole as u32;
        } else if id == self.full {
            follow.full = whole as u32;
        } else if id == self.stray {
            follow.stray = whole as u32;
        } else {
            return None;
        }
        Some(Tool::Follow(follow))
    }
}
