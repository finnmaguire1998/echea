//! The panel that chooses notes by what they are, beside the grid.

use fq_gfx::{Rect, Scene};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH};
use fq_ui::{
    accesskit,
    button::Button,
    menu::{MenuButton, MenuItem},
    number::NumberField,
    scroll::ScrollArea,
    tree::{Action, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use crate::{label::Label, note_rules::Rules, reshape_panel::WIDTH};

const SIDE: f32 = 12.0;
const ABOVE: f32 = 8.0;
const GAP: f32 = 6.0;
const INSIDE: f32 = WIDTH - 2.0 * SIDE;
const HALF: f32 = (INSIDE - GAP) / 2.0;
const NAMES_IN_A_ROW: usize = 6;
const NAME_GAP: f32 = 3.0;
const NAME_WIDTH: f32 = (INSIDE - 5.0 * NAME_GAP) / 6.0;
const NAMES: [&str; 12] = [
    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
];
/// The octaves that MIDI has, so that middle C is C4.
const LOWEST_OCTAVE: i8 = -1;
const OCTAVES: usize = 11;
const ANY: &str = "Any";
const LENGTHS: [(&str, i64); 7] = [
    ("1/32", TICKS_PER_SIXTEENTH / 2),
    ("1/16", TICKS_PER_SIXTEENTH),
    ("1/8", TICKS_PER_QUARTER / 2),
    ("1/4", TICKS_PER_QUARTER),
    ("1/2", 2 * TICKS_PER_QUARTER),
    ("1 bar", 4 * TICKS_PER_QUARTER),
    ("2 bars", 8 * TICKS_PER_QUARTER),
];
const EVERY: [(&str, usize); 5] = [
    ("Every note", 1),
    ("Every 2nd", 2),
    ("Every 3rd", 3),
    ("Every 4th", 4),
    ("Every 8th", 8),
];
const FIRSTS: [&str; 8] = [
    "From 1st", "From 2nd", "From 3rd", "From 4th", "From 5th", "From 6th", "From 7th", "From 8th",
];
const BEATS: usize = 4;

/// Where the controls are.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// A bit for each of the twelve note names.
    names: u16,
    every_octave: bool,
    /// Counted from the lowest that MIDI has.
    octave: usize,
    /// A bit for each drum that is chosen, by its pitch.
    drums: u128,
    loudness: (u8, u8),
    /// Places in [`LENGTHS`], or any.
    shortest: Option<usize>,
    longest: Option<usize>,
    /// A place in [`EVERY`].
    every: usize,
    first: usize,
    /// The first and last beat, counted from 0.
    beats: (usize, usize),
    turned: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            names: 0,
            every_octave: true,
            // Middle C's.
            octave: 5,
            drums: 0,
            loudness: (1, 127),
            shortest: None,
            longest: None,
            every: 0,
            first: 0,
            beats: (0, BEATS - 1),
            turned: false,
        }
    }
}

impl Settings {
    /// What notes must be like. `drums` is whether the rows are drums.
    pub fn rules(&self, drums: bool) -> Rules {
        let pitches = if drums {
            (self.drums != 0).then_some(self.drums)
        } else {
            let octaves = if self.every_octave {
                0..OCTAVES
            } else {
                self.octave..self.octave + 1
            };
            let pitches = octaves.flat_map(|octave| (0..12).map(move |name| (octave, name)));
            let chosen = pitches.filter(|(_, name)| self.names & (1 << name) != 0);
            let bits = chosen.filter_map(|(octave, name)| {
                let pitch = octave * 12 + name;
                (pitch < 128).then(|| 1_u128 << pitch)
            });
            (self.names != 0).then(|| bits.fold(0, |all, bit| all | bit))
        };
        let (from, to) = self.beats;
        let every = EVERY[self.every].1;
        Rules {
            pitches,
            loudness: self.loudness.0..=self.loudness.1,
            length: self.shortest.map_or(0, |place| LENGTHS[place].1)
                ..=self.longest.map_or(i64::MAX, |place| LENGTHS[place].1),
            every: (every > 1).then_some((every, self.first % every)),
            within: (self.beats != (0, BEATS - 1)).then_some((
                from as i64 * TICKS_PER_QUARTER,
                (to as i64 + 1) * TICKS_PER_QUARTER,
            )),
            turned: self.turned,
        }
    }
}

/// What the panel asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A control was used, so the choice is made again.
    Choose,
    Done,
}

/// The panel's widgets.
pub struct Widgets {
    #[cfg(test)]
    pub panel: WidgetId,
    pub names: [WidgetId; 12],
    pub octaves: WidgetId,
    pub octave: WidgetId,
    pub drums: WidgetId,
    pub loudness: [WidgetId; 2],
    pub length: [WidgetId; 2],
    pub every: WidgetId,
    pub first: WidgetId,
    pub beats: [WidgetId; 2],
    pub turn: WidgetId,
    pub count: WidgetId,
    pub reset: WidgetId,
    pub done: WidgetId,
    controls: WidgetId,
}

impl Widgets {
    /// Adds them, in the order for the Tab key.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let panel = tree.add(parent, ChoosePanel);
        tree.add(panel, Label::heading("Choose notes"));
        let scroll = tree.add(panel, ScrollArea::new("Rules for choosing notes"));
        let controls = tree.add(scroll, Controls::default());
        let settings = Settings::default();
        tree.add(controls, Label::new("Pitch"));
        let names = std::array::from_fn(|name| tree.add(controls, name_button(name, false)));
        let octaves = tree.add(controls, octaves_button(true));
        let octave = tree.add(controls, octave_menu(settings.octave, false));
        let drums = tree.add(controls, drum_menu(&[], 0));
        tree.add(controls, Label::new("Loudness"));
        let loudness = [("Quietest", 1), ("Loudest", 127)]
            .map(|(name, value)| tree.add(controls, loudness_field(name, value)));
        tree.add(controls, Label::new("Length"));
        let length =
            ["Shortest", "Longest"].map(|name| tree.add(controls, length_menu(name, None)));
        tree.add(controls, Label::new("Every"));
        let every = tree.add(controls, menu("Every", EVERY.map(|(name, _)| name), 0));
        let first = tree.add(controls, menu("Starting from", FIRSTS, 0));
        tree.add(controls, Label::new("Where in the bar"));
        let beats = [
            tree.add(controls, beat_menu("From beat", "Beat", 0)),
            tree.add(controls, beat_menu("To beat", "to beat", BEATS - 1)),
        ];
        let turn = tree.add(controls, turn_button(false));
        Self {
            #[cfg(test)]
            panel,
            names,
            octaves,
            octave,
            drums,
            loudness,
            length,
            every,
            first,
            beats,
            turn,
            count: tree.add(panel, Label::heading("")),
            reset: tree.add(panel, Button::new("Reset").width(56.0)),
            done: tree.add(panel, Button::new("Done").width(56.0)),
            controls,
        }
    }

    /// Makes them agree with the settings. `drums` names the drum rows, if the rows are drums.
    pub fn show(&self, tree: &mut Tree, settings: &Settings, drums: Option<&[(u8, String)]>) {
        let ids = match drums {
            Some(rows) => {
                put(tree, self.drums, drum_menu(rows, settings.drums));
                Shown::Drums
            }
            None => {
                for (name, id) in self.names.iter().enumerate() {
                    let on = settings.names & (1 << name) != 0;
                    put(tree, *id, name_button(name, on));
                }
                put(tree, self.octaves, octaves_button(settings.every_octave));
                let octave = octave_menu(settings.octave, !settings.every_octave);
                put(tree, self.octave, octave);
                Shown::Pitches
            }
        };
        for (id, value) in self
            .loudness
            .into_iter()
            .zip([settings.loudness.0, settings.loudness.1])
        {
            let field = tree.get_mut::<NumberField>(id);
            field
                .expect("this widget is a number")
                .set_value(value.into());
        }
        for (id, place) in self
            .length
            .into_iter()
            .zip([settings.shortest, settings.longest])
        {
            choose(tree, id, place.map_or(0, |place| place + 1));
        }
        choose(tree, self.every, settings.every);
        choose(tree, self.first, settings.first);
        choose(tree, self.beats[0], settings.beats.0);
        choose(tree, self.beats[1], settings.beats.1);
        put(tree, self.turn, turn_button(settings.turned));
        let controls = tree.get_mut::<Controls>(self.controls);
        controls.expect("this widget holds the controls").shown = ids;
    }

    /// What an action of one of them does to the settings. `None` if it is not one of them.
    pub fn asked(
        &self,
        id: WidgetId,
        action: &Action,
        settings: &mut Settings,
        rows: &[(u8, String)],
    ) -> Option<Asked> {
        let name = self.names.iter().position(|other| *other == id);
        match *action {
            Action::Pressed => {
                if let Some(name) = name {
                    settings.names ^= 1 << name;
                } else if id == self.octaves {
                    settings.every_octave = !settings.every_octave;
                } else if id == self.turn {
                    settings.turned = !settings.turned;
                } else if id == self.reset {
                    *settings = Settings::default();
                } else if id == self.done {
                    return Some(Asked::Done);
                } else {
                    return None;
                }
            }
            Action::Chosen(item) => {
                if id == self.octave {
                    settings.octave = item.min(OCTAVES - 1);
                } else if id == self.drums {
                    // The first item is any drum.
                    let pitch = item.checked_sub(1).and_then(|row| rows.get(row));
                    match pitch {
                        Some((pitch, _)) => settings.drums ^= 1 << pitch,
                        None => settings.drums = 0,
                    }
                } else if id == self.length[0] {
                    settings.shortest = item.checked_sub(1).filter(|at| *at < LENGTHS.len());
                } else if id == self.length[1] {
                    settings.longest = item.checked_sub(1).filter(|at| *at < LENGTHS.len());
                } else if id == self.every {
                    settings.every = item.min(EVERY.len() - 1);
                } else if id == self.first {
                    settings.first = item.min(FIRSTS.len() - 1);
                } else if id == self.beats[0] {
                    settings.beats.0 = item.min(BEATS - 1);
                    settings.beats.1 = settings.beats.1.max(settings.beats.0);
                } else if id == self.beats[1] {
                    settings.beats.1 = item.min(BEATS - 1);
                    settings.beats.0 = settings.beats.0.min(settings.beats.1);
                } else {
                    return None;
                }
            }
            Action::ValueChanged(value) => {
                let value = value.round().clamp(1.0, 127.0) as u8;
                let (low, high) = &mut settings.loudness;
                if id == self.loudness[0] {
                    *low = value;
                    *high = (*high).max(value);
                } else if id == self.loudness[1] {
                    *high = value;
                    *low = (*low).min(value);
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        Some(Asked::Choose)
    }
}

fn put<W: Widget>(tree: &mut Tree, id: WidgetId, widget: W) {
    *tree.get_mut::<W>(id).expect("this widget is of this kind") = widget;
}

fn choose(tree: &mut Tree, id: WidgetId, item: usize) {
    let menu = tree.get_mut::<MenuButton>(id);
    menu.expect("this widget is a menu").set_chosen(Some(item));
}

fn name_button(name: usize, on: bool) -> Button {
    let button = Button::new(NAMES[name]).width(NAME_WIDTH);
    if on { button.primary() } else { button }
}

fn octaves_button(on: bool) -> Button {
    let state = if on { "on" } else { "off" };
    let button = Button::new(format!("Every octave: {state}")).width(INSIDE);
    if on { button.primary() } else { button }
}

fn turn_button(on: bool) -> Button {
    let button = Button::new("Turn round")
        .width(INSIDE)
        .about("Chooses exactly the notes that the rules do not.");
    if on { button.primary() } else { button }
}

fn octave_menu(octave: usize, used: bool) -> MenuButton {
    let items = (0..OCTAVES).map(|octave| {
        let item = MenuItem::new(format!("Octave {}", octave as i8 + LOWEST_OCTAVE));
        if used { item } else { item.disabled() }
    });
    MenuButton::choice("Octave", items.collect(), Some(octave)).width(INSIDE)
}

fn drum_menu(rows: &[(u8, String)], chosen: u128) -> MenuButton {
    let any = MenuItem::new("Any drum").ticked(chosen == 0);
    let rows = rows
        .iter()
        .map(|(pitch, name)| MenuItem::new(name.clone()).ticked(chosen & (1 << pitch) != 0));
    MenuButton::new("Drums", std::iter::once(any).chain(rows).collect()).width(INSIDE)
}

fn loudness_field(name: &str, value: u32) -> NumberField {
    NumberField::new(name, "", 1..=127, value).width(HALF)
}

fn length_menu(name: &str, place: Option<usize>) -> MenuButton {
    let items = std::iter::once(ANY)
        .chain(LENGTHS.map(|(name, _)| name))
        .map(MenuItem::new);
    let place = place.map_or(0, |place| place + 1);
    MenuButton::choice(name, items.collect(), Some(place)).width(HALF)
}

fn menu<const N: usize>(name: &str, items: [&str; N], chosen: usize) -> MenuButton {
    let items = items.map(MenuItem::new);
    MenuButton::choice(name, items.into(), Some(chosen)).width(HALF)
}

fn beat_menu(name: &str, before: &str, chosen: usize) -> MenuButton {
    let items = (1..=BEATS).map(|beat| MenuItem::new(format!("{before} {beat}")));
    MenuButton::choice(name, items.collect(), Some(chosen)).width(HALF)
}

/// The title at the top, the rules below it, and how many are chosen and the two buttons at
/// the bottom, which stay in sight.
struct ChoosePanel;

impl Widget for ChoosePanel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [title, scroll, count, reset, done] = ctx.children()[..] else {
            return max;
        };
        let top = ctx.layout_child(title, Size::new(INSIDE, max.h));
        ctx.place_child(title, SIDE, ABOVE);
        let buttons = ctx.layout_child(reset, Size::new(56.0, max.h));
        ctx.place_child(reset, SIDE, max.h - ABOVE - buttons.h);
        let size = ctx.layout_child(done, Size::new(56.0, max.h));
        ctx.place_child(done, max.w - SIDE - size.w, max.h - ABOVE - size.h);
        let said = ctx.layout_child(count, Size::new(INSIDE, max.h));
        let bottom = max.h - ABOVE - buttons.h - GAP - said.h;
        ctx.place_child(count, SIDE, bottom);
        let below = ABOVE + top.h + GAP;
        // The scroll area leaves its own room around the controls.
        ctx.layout_child(
            scroll,
            Size::new(max.w - SIDE / 2.0, (bottom - GAP - below).max(0.0)),
        );
        ctx.place_child(scroll, SIDE - 4.0, below);
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let area = ctx.rect();
        let theme = ctx.theme();
        scene.fill(area, 0.0, theme.panel());
        let line = Rect::new(area.x, area.y, 1.0, area.h);
        scene.fill(line, 0.0, theme.field_edge());
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_label("Choose notes");
    }
}

#[derive(Clone, Copy, Default)]
enum Shown {
    #[default]
    Pitches,
    Drums,
}

/// The rules, one under another. Their children are in the order of [`Widgets::new`].
#[derive(Default)]
struct Controls {
    shown: Shown,
}

impl Widget for Controls {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let children = ctx.children().to_vec();
        let mut children = children.into_iter();
        let mut take = |count| children.by_ref().take(count).collect::<Vec<_>>();
        let pitch_name = take(1);
        let names = take(12);
        let octaves = take(2);
        let drums = take(1);
        // Each row, with how wide each of its controls is. Hidden ones are not laid out.
        let mut rows: Vec<(Vec<WidgetId>, f32, f32)> = vec![(pitch_name, INSIDE, 0.0)];
        match self.shown {
            Shown::Pitches => {
                for row in names.chunks(NAMES_IN_A_ROW) {
                    rows.push((row.to_vec(), NAME_WIDTH, NAME_GAP));
                }
                rows.extend(octaves.into_iter().map(|id| (vec![id], INSIDE, 0.0)));
            }
            Shown::Drums => rows.push((drums, INSIDE, 0.0)),
        }
        for _ in 0..4 {
            rows.push((take(1), INSIDE, 0.0));
            rows.push((take(2), HALF, GAP));
        }
        rows.push((take(1), INSIDE, 0.0));
        let mut y = 0.0;
        for (row, width, gap) in rows {
            let mut x = 0.0;
            let mut height = 0.0_f32;
            for id in row {
                let size = ctx.layout_child(id, Size::new(width, f32::INFINITY));
                ctx.place_child(id, x, y);
                height = height.max(size.h);
                x += width + gap;
            }
            y += height + GAP;
        }
        Size::new(max.w, (y - GAP).max(0.0))
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pitches(settings: &Settings) -> Vec<u8> {
        let bits = settings.rules(false).pitches.unwrap_or(0);
        (0..128).filter(|pitch| bits & (1 << pitch) != 0).collect()
    }

    #[test]
    fn a_note_name_is_every_octave_of_it_or_one() {
        let mut settings = Settings {
            names: 1 | 1 << 4,
            ..Settings::default()
        };
        assert!(pitches(&settings).len() > 20);
        assert!(
            pitches(&settings)
                .iter()
                .all(|pitch| [0, 4].contains(&(pitch % 12)))
        );
        settings.every_octave = false;
        assert_eq!(pitches(&settings), [60, 64]);
    }

    #[test]
    fn nothing_set_lets_every_note_through() {
        let rules = Rules {
            loudness: 1..=127,
            ..Rules::default()
        };
        assert_eq!(Settings::default().rules(false), rules);
        assert_eq!(Settings::default().rules(true), rules);
    }

    #[test]
    fn beats_and_every_become_ticks_and_counts() {
        let settings = Settings {
            every: 1,
            first: 1,
            beats: (3, 3),
            ..Settings::default()
        };
        let rules = settings.rules(false);
        assert_eq!(rules.every, Some((2, 1)));
        assert_eq!(
            rules.within,
            Some((3 * TICKS_PER_QUARTER, 4 * TICKS_PER_QUARTER))
        );
    }
}
