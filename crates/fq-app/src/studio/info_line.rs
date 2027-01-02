//! The line above the note grid. It shows the chosen notes' values, which can be typed into,
//! and what "Tidy up notes" would take away.

use fq_gfx::{Scene, TextSystem};
use fq_model::{ClipId, NoteId};
use fq_ui::{
    accesskit,
    button::Button,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, Services, Size,
        Tree, Widget, WidgetId,
    },
};
use std::collections::BTreeSet;

use super::*;
use crate::{label::Label, piano_roll::Value, shell::MARGIN};

/// The height of each row of the line, and the room around what is on it.
pub const ROW: f32 = 32.0;
/// A panel lower than this has no height to give the line, which then lies over the grid
/// while it has something to show.
pub const LOW: f32 = 300.0;
const GAP: f32 = 16.0;
const NEAR: f32 = 6.0;
/// The widths of the names of the boxes, and of the boxes.
const NAME_WIDTHS: [f32; 4] = [32.0, 44.0, 32.0, 54.0];
const BOX_WIDTHS: [f32; 4] = [76.0, 56.0, 56.0, 52.0];
const VALUES_WIDTH: f32 = 70.0;
const HINT_WIDTH: f32 = 300.0;
const DOUBLED_WIDTH: f32 = 96.0;
const SHORT_WIDTH: f32 = 108.0;
const ANSWER_WIDTH: f32 = 64.0;
/// What a box shows when the chosen notes differ.
const MIXED: &str = "–";

const ALREADY_TIDY: &str = "These notes are already tidy.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    /// There is no clip, so the line is bare.
    #[default]
    Bare,
    Hint,
    Values,
    Tidy,
}

/// The line itself. Its children are the name and box of each value, then "Values", the
/// hint, the two kinds of fault, "Tidy" and "Cancel".
#[derive(Default)]
pub struct InfoLine {
    mode: Mode,
    /// Whether the boxes show although they had to fold into "Values".
    open: bool,
    /// Which box the keyboard is in.
    in_box: Option<usize>,
}

impl Widget for InfoLine {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let children = ctx.children().to_vec();
        let [
            names_and_boxes @ ..,
            values,
            hint,
            doubled,
            short,
            tidy,
            cancel,
        ] = &children[..]
        else {
            return Size::new(max.w, 0.0);
        };
        let low = max.h < LOW;
        // Each group stays on one row.
        let mut groups: Vec<Vec<(WidgetId, f32)>> = Vec::new();
        match self.mode {
            Mode::Bare => {}
            Mode::Hint if low => {}
            Mode::Hint => groups.push(vec![(*hint, HINT_WIDTH.min(max.w - 2.0 * MARGIN))]),
            Mode::Tidy => groups.extend(
                [
                    (*doubled, DOUBLED_WIDTH),
                    (*short, SHORT_WIDTH),
                    (*tidy, ANSWER_WIDTH),
                    (*cancel, ANSWER_WIDTH),
                ]
                .map(|item| vec![item]),
            ),
            Mode::Values => {
                let pairs = names_and_boxes.chunks(2).enumerate();
                let pairs = pairs
                    .map(|(i, pair)| vec![(pair[0], NAME_WIDTHS[i]), (pair[1], BOX_WIDTHS[i])]);
                let pairs: Vec<_> = pairs.collect();
                let all: f32 = pairs.iter().map(|group| width(group) + GAP).sum();
                if !low && all - GAP <= max.w - 2.0 * MARGIN {
                    groups = pairs;
                } else {
                    groups.push(vec![(*values, VALUES_WIDTH)]);
                    if self.open {
                        groups.extend(pairs);
                    }
                }
            }
        }
        // Where each widget goes, from the left of the first row.
        let (mut x, mut row, mut widest) = (MARGIN, 0, 0.0_f32);
        let empty = groups.is_empty();
        let mut places = Vec::new();
        for group in groups {
            if x > MARGIN && x + width(&group) > max.w - MARGIN {
                (x, row) = (MARGIN, row + 1);
            }
            for (id, wide) in group {
                places.push((id, wide, x, row));
                widest = widest.max(x + wide + MARGIN);
                x += wide + NEAR;
            }
            x += GAP - NEAR;
        }
        // Over the grid, it takes no more of it than it needs, on the right.
        let size = if !low {
            // It keeps its height with nothing to show, so that the grid does not jump.
            Size::new(max.w, ((row + 1) as f32 * ROW).min(max.h))
        } else if empty {
            Size::new(0.0, 0.0)
        } else {
            Size::new(widest.min(max.w), ((row + 1) as f32 * ROW).min(max.h))
        };
        for (id, wide, x, row) in places {
            let child = ctx.layout_child(id, Size::new(wide, ROW));
            ctx.place_child(id, x, row as f32 * ROW + (ROW - child.h) / 2.0);
        }
        size
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, area) = (ctx.theme(), ctx.rect());
        scene.fill(area, 0.0, theme.panel());
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.mode != Mode::Bare => ctx.emit(Action::Pressed),
            Event::KeyDown {
                key: Key::Tab,
                modifiers,
                ..
            } if !modifiers.command => {
                let Some(at) = self.in_box else {
                    return Handled::No;
                };
                // The box counted from one, below zero to go back. It goes with the
                // key, as the tree moves the keyboard on before this is answered.
                let from = (at + 1) as f64;
                ctx.emit(Action::ValueChanged(if modifiers.shift {
                    -from
                } else {
                    from
                }));
                // Past the ends, Tab carries on to what is next.
                if at == if modifiers.shift { 0 } else { 3 } {
                    return Handled::No;
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

fn width(group: &[(WidgetId, f32)]) -> f32 {
    let widths: f32 = group.iter().map(|(_, width)| width + NEAR).sum();
    widths - NEAR
}

struct Tidying {
    clip: ClipId,
    doubled: bool,
    short: bool,
}

pub struct Info {
    line: WidgetId,
    pub boxes: [WidgetId; 4],
    values: WidgetId,
    hint: WidgetId,
    pub doubled: WidgetId,
    pub short: WidgetId,
    pub tidy: WidgetId,
    pub cancel: WidgetId,
    /// What each box was last given to show.
    shown: [String; 4],
    /// The box that has had the keyboard, whose words have been selected.
    entered: Option<WidgetId>,
    tidying: Option<Tidying>,
    /// The counts on the two kinds of fault, and whether each is lit.
    faults: [(usize, bool); 2],
}

fn answer(name: &'static str) -> Button {
    Button::new(name).width(ANSWER_WIDTH)
}

fn doubled_button(count: usize, on: bool) -> Button {
    let button = Button::new(format!("{count} doubled"))
        .width(DOUBLED_WIDTH)
        .about("Two notes of one pitch that start together. While this is lit, the softer goes.");
    if count == 0 {
        return button.disabled();
    }
    lit_if(on, button)
}

fn short_button(count: usize, on: bool) -> Button {
    let button = Button::new(format!("{count} very short"))
        .width(SHORT_WIDTH)
        .about("Very short, soft notes. While this is lit, they go.");
    if count == 0 {
        return button.disabled();
    }
    lit_if(on, button)
}

impl Info {
    #[cfg(test)]
    pub fn values_button(&self) -> WidgetId {
        self.values
    }

    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let line = tree.add(parent, InfoLine::default());
        let boxes = Value::ALL.map(|value| {
            tree.add(line, Label::new(value.name()));
            let field = TextField::new(value.name(), "");
            tree.add(line, field.bare().snug())
        });
        Self {
            line,
            boxes,
            values: tree.add(line, Button::new("Values").width(VALUES_WIDTH)),
            hint: tree.add(line, Label::new("")),
            doubled: tree.add(line, doubled_button(0, true)),
            short: tree.add(line, short_button(0, true)),
            tidy: tree.add(line, answer("Tidy").primary()),
            cancel: tree.add(line, answer("Cancel")),
            shown: Default::default(),
            entered: None,
            tidying: None,
            faults: [(0, true); 2],
        }
    }
}

impl<O: Output> Studio<O> {
    #[cfg(test)]
    pub(super) fn is_tidying(&self) -> bool {
        self.info.tidying.is_some()
    }

    /// Shows what tidying would take away, or says that there is nothing.
    pub(super) fn start_tidying(&mut self) {
        let Some(clip) = self.tracks.clip else { return };
        let found = self.roll().untidy();
        if found.doubled.is_empty() && found.short.is_empty() {
            self.note_message = Some(ALREADY_TIDY.into());
            return;
        }
        self.keep_reshape();
        // Out of date, so that the buttons are made anew.
        self.info.faults = [(0, false); 2];
        self.info.tidying = Some(Tidying {
            clip,
            doubled: true,
            short: true,
        });
    }

    /// Returns whether tidying was going on.
    pub(super) fn stop_tidying(&mut self) -> bool {
        self.info.tidying.take().is_some()
    }

    /// The notes that "Tidy" would take away now.
    fn tidy_now(&mut self) -> BTreeSet<NoteId> {
        let Some(tidying) = &self.info.tidying else {
            return BTreeSet::new();
        };
        let (doubled, short) = (tidying.doubled, tidying.short);
        let found = self.roll().untidy();
        let mut ids = BTreeSet::new();
        if doubled {
            ids.extend(found.doubled);
        }
        if short {
            ids.extend(found.short);
        }
        ids
    }

    /// Makes the line agree with the notes. Returns whether it changed.
    pub(super) fn show_info(&mut self, text: &mut TextSystem) -> bool {
        let clip = self.tracks.clip;
        let mut changed = false;
        let found = self
            .info
            .tidying
            .as_ref()
            .map(|tidying| (tidying.clip, tidying.doubled, tidying.short));
        if let Some((of, doubled, short)) = found {
            let faults = self.roll().untidy();
            let (first, second) = (faults.doubled.len(), faults.short.len());
            if clip != Some(of) || first + second == 0 {
                self.info.tidying = None;
            } else {
                // A button that is replaced forgets that it is held down.
                let now = [(first, doubled), (second, short)];
                if std::mem::replace(&mut self.info.faults, now) != now {
                    self.set_button(self.info.doubled, doubled_button(first, doubled));
                    self.set_button(self.info.short, short_button(second, short));
                    changed = true;
                }
            }
        }
        let ids = self.tidy_now();
        changed |= self.roll().mark_untidy(ids);
        let values = self.roll().values();
        let mode = if clip.is_none() {
            Mode::Bare
        } else if self.info.tidying.is_some() {
            Mode::Tidy
        } else if values.is_some() {
            Mode::Values
        } else {
            Mode::Hint
        };
        let hint = if self.roll().is_drums() {
            "Choose a hit to see its values."
        } else {
            "Choose a note to see its values."
        };
        let label = self.tree.get_mut::<Label>(self.info.hint);
        changed |= label.expect("this widget is a label").set(hint);
        let focused = self.tree.focused();
        let line = self.tree.get_mut::<InfoLine>(self.info.line);
        let line = line.expect("this widget is the line above the grid");
        changed |= std::mem::replace(&mut line.mode, mode) != mode;
        line.in_box = focused.and_then(|id| self.info.boxes.iter().position(|field| *field == id));
        // A box that has gone must not keep the keyboard.
        let gone = mode != Mode::Values && focused.is_some_and(|id| self.info.boxes.contains(&id));
        if gone {
            self.tracks.to_focus = Some(self.ids.roll);
        }
        for (i, value) in values.into_iter().flatten().enumerate() {
            let field = self.info.boxes[i];
            let value = value.unwrap_or_else(|| MIXED.into());
            // What is being typed stays, unless the notes have changed.
            let typing = focused == Some(field) && self.info.shown[i] == value;
            let now = self.tree.get::<TextField>(field);
            if !typing && now.expect("this widget is a field").text() != value {
                let mut services = Services {
                    text,
                    clipboard: &mut *self.clipboard,
                };
                self.tree
                    .change::<TextField>(field, &mut services, |field, ctx| {
                        field.set_text(&value, ctx);
                    });
                changed = true;
            }
            self.info.shown[i] = value;
        }
        changed
    }

    fn set_button(&mut self, id: WidgetId, new: Button) {
        let button = self.tree.get_mut::<Button>(id);
        *button.expect("this widget is a button") = new;
    }

    /// Selects everything in a box, so that typing replaces it.
    fn enter_box(&mut self, field: WidgetId, text: &mut TextSystem) {
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                let all = Event::KeyDown {
                    key: Key::Character('a'),
                    modifiers: Modifiers {
                        command: true,
                        ..Modifiers::default()
                    },
                    repeat: false,
                };
                let _ = field.event(ctx, &all);
            });
        self.info.entered = Some(field);
    }

    /// Selects a box's words when a click first puts the keyboard there.
    pub(super) fn follow_info(&mut self, event: &Event, text: &mut TextSystem) {
        let focused = self.tree.focused();
        let field = focused.filter(|id| self.info.boxes.contains(id));
        match (field, event) {
            (None, _) => self.info.entered = None,
            (Some(field), Event::PointerUp { .. } | Event::KeyDown { key: Key::Tab, .. })
                if self.info.entered != Some(field) =>
            {
                self.enter_box(field, text);
            }
            _ => {}
        }
    }

    /// Gives the notes what is in a box, if it was changed.
    fn use_box(&mut self, i: usize, text: &mut TextSystem) {
        let field = self.tree.get::<TextField>(self.info.boxes[i]);
        let typed = field.expect("this widget is a field").text().to_owned();
        if typed == self.info.shown[i] {
            return;
        }
        self.roll().set_value(Value::ALL[i], &typed);
        self.edit_notes();
        // So that the box shows what the notes now have, even if nothing changed.
        self.info.shown[i].clear();
        self.show_info(text);
    }

    /// Acts on what the line and what is on it ask for. Returns whether they did.
    pub(super) fn answer_info(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        let focused = self.tree.focused();
        let at = focused.and_then(|id| self.info.boxes.iter().position(|field| *field == id));
        if let Some(i) = self.info.boxes.iter().position(|field| *field == id) {
            if *action == Action::Submitted {
                self.use_box(i, text);
                self.tracks.to_focus = Some(self.ids.roll);
            }
        } else if id == self.info.line {
            match *action {
                // Escape.
                Action::Pressed => {
                    self.stop_tidying();
                    if let Some(i) = at {
                        self.info.shown[i].clear();
                    }
                    self.tracks.to_focus = Some(self.ids.roll);
                }
                // Tab.
                Action::ValueChanged(from) => {
                    let i = (from.abs() as usize).saturating_sub(1);
                    self.use_box(i, text);
                    let next = if from > 0.0 {
                        i.checked_add(1)
                    } else {
                        i.checked_sub(1)
                    };
                    // Past the ends, the tree moves the keyboard on.
                    if let Some(field) = next.and_then(|next| self.info.boxes.get(next).copied()) {
                        self.show_info(text);
                        let mut services = Services {
                            text,
                            clipboard: &mut *self.clipboard,
                        };
                        self.tree.focus(field, &mut services);
                        self.enter_box(field, text);
                    }
                }
                _ => {}
            }
        } else if *action != Action::Pressed {
            return false;
        } else if id == self.info.values {
            let line = self.tree.get_mut::<InfoLine>(self.info.line);
            let line = line.expect("this widget is the line above the grid");
            line.open = !line.open;
        } else if id == self.info.doubled {
            if let Some(tidying) = &mut self.info.tidying {
                tidying.doubled = !tidying.doubled;
            }
        } else if id == self.info.short {
            if let Some(tidying) = &mut self.info.tidying {
                tidying.short = !tidying.short;
            }
        } else if id == self.info.tidy {
            let ids = self.tidy_now();
            self.info.tidying = None;
            self.roll().remove(&ids);
            self.edit_notes();
            self.tracks.to_focus = Some(self.ids.roll);
        } else if id == self.info.cancel {
            self.info.tidying = None;
            self.tracks.to_focus = Some(self.ids.roll);
        } else {
            return false;
        }
        true
    }
}
