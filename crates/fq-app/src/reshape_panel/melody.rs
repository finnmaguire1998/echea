//! The controls of New melody.

use fq_time::grid::GridSize;
use fq_ui::{
    slider::Slider,
    tree::{Action, Tree, WidgetId},
};

use super::{Fits, choice, choose_one, dice_button, number, percent, turn};
use crate::{
    label::Label,
    piano_roll,
    reshape::{
        Tool,
        melody::{LENGTHS, Melody},
    },
};

pub struct Controls {
    pub no_key: WidgetId,
    /// Its own, above the controls, where it is in sight without scrolling.
    pub dice: WidgetId,
    pub lowest: WidgetId,
    pub highest: WidgetId,
    shortest_name: WidgetId,
    pub shortest: WidgetId,
    longest_name: WidgetId,
    pub longest: WidgetId,
    pub softest: WidgetId,
    pub loudest: WidgetId,
    pub full: WidgetId,
}

impl Controls {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let Melody {
            lowest,
            highest,
            softest,
            loudest,
            full,
            ..
        } = Melody::default();
        let sizes = || LENGTHS.map(GridSize::name);
        let pitch = |name, value: u8| {
            Slider::new(name, "", 0.0..=127.0, 1.0, value.into()).shown_as(pitch_name)
        };
        let loudness = |name, value: u8| Slider::new(name, "", 1.0..=127.0, 1.0, value.into());
        Self {
            no_key: tree.add(parent, Label::heading("Choose a key first.")),
            dice: tree.add(parent, dice_button()),
            lowest: tree.add(parent, pitch("Lowest note", lowest)),
            highest: tree.add(parent, pitch("Highest note", highest)),
            shortest_name: tree.add(parent, Label::heading("Shortest note")),
            shortest: tree.add(parent, choice("Shortest note", sizes())),
            longest_name: tree.add(parent, Label::heading("Longest note")),
            longest: tree.add(parent, choice("Longest note", sizes())),
            softest: tree.add(parent, loudness("Softest", softest)),
            loudest: tree.add(parent, loudness("Loudest", loudest)),
            full: tree.add(parent, percent("How full", 0.0, full.into())),
        }
    }

    /// Whether Enter may keep the result from this one.
    pub fn is_control(&self, id: WidgetId) -> bool {
        [
            self.lowest,
            self.highest,
            self.softest,
            self.loudest,
            self.full,
        ]
        .contains(&id)
    }

    /// Makes them agree with the tool, and returns those that show.
    pub fn show(&self, tree: &mut Tree, melody: Melody, fits: Fits) -> Vec<WidgetId> {
        if !fits.keyed {
            return vec![self.no_key];
        }
        turn(tree, self.lowest, melody.lowest.into());
        turn(tree, self.highest, melody.highest.into());
        choose_one(tree, self.shortest, &LENGTHS, melody.shortest);
        choose_one(tree, self.longest, &LENGTHS, melody.longest);
        turn(tree, self.softest, melody.softest.into());
        turn(tree, self.loudest, melody.loudest.into());
        turn(tree, self.full, melody.full.into());
        vec![
            self.dice,
            self.lowest,
            self.highest,
            self.shortest_name,
            self.shortest,
            self.longest_name,
            self.longest,
            self.softest,
            self.loudest,
            self.full,
        ]
    }

    /// The tool with one control changed. Of two ends, the one that is turned past the
    /// other takes it along.
    pub fn set(&self, id: WidgetId, action: &Action, tool: Tool) -> Option<Tool> {
        let Tool::Melody(mut melody) = tool else {
            return None;
        };
        let whole = number(action)?.round() as usize;
        let byte = u8::try_from(whole).ok();
        if id == self.lowest {
            melody.lowest = byte?;
            melody.highest = melody.highest.max(melody.lowest);
        } else if id == self.highest {
            melody.highest = byte?;
            melody.lowest = melody.lowest.min(melody.highest);
        } else if id == self.softest {
            melody.softest = byte?;
            melody.loudest = melody.loudest.max(melody.softest);
        } else if id == self.loudest {
            melody.loudest = byte?;
            melody.softest = melody.softest.min(melody.loudest);
        } else if id == self.shortest {
            melody.shortest = *LENGTHS.get(whole)?;
            if melody.longest.ticks() < melody.shortest.ticks() {
                melody.longest = melody.shortest;
            }
        } else if id == self.longest {
            melody.longest = *LENGTHS.get(whole)?;
            if melody.shortest.ticks() > melody.longest.ticks() {
                melody.shortest = melody.longest;
            }
        } else if id == self.full {
            melody.full = whole as u32;
        } else {
            return None;
        }
        Some(Tool::Melody(melody))
    }
}

fn pitch_name(pitch: f64) -> String {
    piano_roll::name(pitch as u8)
}
