//! A button that opens a menu, or a list of values to choose from.
//!
//! The button draws its menu in a popup and handles its input, so it keeps the
//! keyboard throughout and the program hears about a choice from its id.

use std::borrow::Cow;

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextSystem};

use crate::{
    help::Help,
    icon::{Icon, SIZE},
    look::{self, Theme},
    motion,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

const ROW: f32 = 26.0;
/// The space a separator takes up above its item.
const LINE: f32 = 9.0;
/// Space between the rows and the menu's edges.
const INSET: f32 = 4.0;
/// The widest a menu becomes because of its items.
const MAX_WIDTH: f32 = 320.0;
const TICK: f32 = 10.0;
const TICK_GAP: f32 = 8.0;
/// Between a label and its shortcut.
const SHORTCUT_GAP: f32 = 24.0;
const ARROW: f32 = 8.0;
const ARROW_GAP: f32 = 8.0;
/// Between an icon and the text after it.
const ICON_GAP: f32 = 6.0;
/// Between a button's label and the note after it.
const NOTE_GAP: f32 = 5.0;
const BAR: f32 = 3.0;
const SHORTEST_BAR: f32 = 16.0;
/// The shadow below an open menu, and how far down it is moved.
const SHADOW_BLUR: f32 = 24.0;
const SHADOW_DOWN: f32 = 8.0;

// The level below the items of some menus.
const LEVEL_STEP: f64 = 0.05;
const LEVEL_TRACK: f32 = 96.0;
const LEVEL_GAP: f32 = 12.0;
/// Room for "200%".
const LEVEL_NUMBER: f32 = 36.0;
/// A small box, and the space between two.
const BOX: f32 = 16.0;
const BOX_GAP: f32 = 6.0;
const TRACK: f32 = 2.0;
const KNOB: f32 = 10.0;

/// The width of a button that shows only the arrow.
const ARROW_BUTTON: f32 = 16.0;

/// How far an opening menu rises.
const RISE: f32 = 4.0;

// What moves by itself.
const OVER: u8 = 0;
const PRESSED: u8 = 1;
const OPACITY: u8 = 2;
const BELOW: u8 = 3;

/// One thing to choose from a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    label: String,
    shortcut: Option<String>,
    disabled: bool,
    line_above: bool,
    ticked: bool,
    under: Option<&'static str>,
}

impl MenuItem {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
            disabled: false,
            line_above: false,
            ticked: false,
            under: None,
        }
    }

    /// Keeps it in a shorter list of its own, which a row of this name opens. Items under one
    /// name must be next to each other. Its index in the menu stays what it was.
    pub fn under(mut self, name: &'static str) -> Self {
        self.under = Some(name);
        self
    }

    /// The name of the shorter list that it is in, if it is in one.
    pub fn list(&self) -> Option<&'static str> {
        self.under
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn has_line_above(&self) -> bool {
        self.line_above
    }

    /// Whether it is faint and cannot be chosen.
    pub fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Shown beside the label, such as "⌘Z". The program runs the shortcut itself.
    pub fn shortcut(mut self, keys: impl Into<String>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Shows it faintly. It cannot be chosen.
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }

    /// Puts a tick beside the item.
    pub fn ticked(mut self, ticked: bool) -> Self {
        self.ticked = ticked;
        self
    }

    /// Whether it has a tick beside it.
    pub fn is_ticked(&self) -> bool {
        self.ticked
    }

    /// Draws a separator above it.
    pub fn line_above(mut self) -> Self {
        self.line_above = true;
        self
    }
}

/// A level below the items, from 0 to a few times the usual, which is 1. Changing it leaves the
/// menu open.
struct Level {
    label: String,
    most: f64,
    value: f64,
    dragging: bool,
    shaped_label: Option<TextLayout>,
    shaped_value: Option<TextLayout>,
}

impl Level {
    /// Moves to the nearest step in range. Returns whether that is a change.
    fn set(&mut self, value: f64) -> bool {
        let value = (value / LEVEL_STEP).round() * LEVEL_STEP;
        let value = value.clamp(0.0, self.most);
        let changed = value != self.value;
        if changed {
            self.value = value;
            self.shaped_value = None;
        }
        changed
    }

    fn width(&self) -> f32 {
        let label = self.shaped_label.as_ref().map_or(0.0, TextLayout::width);
        label + 2.0 * LEVEL_GAP + LEVEL_TRACK + LEVEL_NUMBER
    }

    /// The left end of the track in a menu this wide. It keeps to the right.
    fn track(menu: f32) -> f32 {
        menu - look::PADDING - LEVEL_NUMBER - LEVEL_GAP - LEVEL_TRACK
    }

    /// The value at this distance from the left of a menu this wide.
    fn value_at(&self, x: f32, menu: f32) -> f64 {
        let along = (x - Self::track(menu) - KNOB / 2.0) / (LEVEL_TRACK - KNOB);
        f64::from(along.clamp(0.0, 1.0)) * self.most
    }

    /// `left` is where the text of the items starts.
    fn paint(&self, scene: &mut Scene, theme: Theme, row: Rect, left: f32, highlighted: bool) {
        if highlighted {
            let area = Rect::new(row.x + INSET, row.y, row.w - 2.0 * INSET, row.h);
            scene.fill(area, look::RADIUS - INSET, theme.selection());
        }
        let x = row.x + Self::track(row.w);
        if let Some(label) = &self.shaped_label {
            cut_text(scene, label, left, x - LEVEL_GAP, row, theme.text());
        }
        if let Some(value) = &self.shaped_value {
            let right = row.x + row.w - look::PADDING;
            cut_text(
                scene,
                value,
                right - value.width(),
                right,
                row,
                theme.text(),
            );
        }
        let middle = row.y + row.h / 2.0;
        let along = (self.value / self.most) as f32 * (LEVEL_TRACK - KNOB);
        let track = Rect::new(x, middle - TRACK / 2.0, LEVEL_TRACK, TRACK);
        scene.fill(track, TRACK / 2.0, theme.slider_track());
        let used = Rect::new(x, track.y, along + KNOB / 2.0, TRACK);
        scene.fill(used, TRACK / 2.0, theme.accent());
        let knob = Rect::new(x + along, middle - KNOB / 2.0, KNOB, KNOB);
        scene.fill(knob, KNOB / 2.0, theme.text());
    }
}

/// How one of the [boxes](MenuButton::boxes) looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxLook {
    Lit,
    Plain,
    /// Struck through.
    Off,
}

/// A row of small boxes below the items. Clicking one leaves the menu open.
struct Boxes {
    label: String,
    looks: Vec<BoxLook>,
    /// Which one the keys act on.
    at: usize,
    shaped_label: Option<TextLayout>,
}

impl Boxes {
    fn width(&self) -> f32 {
        let label = self.shaped_label.as_ref().map_or(0.0, TextLayout::width);
        label + LEVEL_GAP + self.span()
    }

    /// The width of the boxes together.
    fn span(&self) -> f32 {
        let count = self.looks.len() as f32;
        (count * (BOX + BOX_GAP) - BOX_GAP).max(0.0)
    }

    /// The left end of a box in a menu this wide. They keep to the right.
    fn left(&self, index: usize, menu: f32) -> f32 {
        menu - look::PADDING - self.span() + index as f32 * (BOX + BOX_GAP)
    }

    /// The box at this distance from the left of a menu this wide.
    fn box_at(&self, x: f32, menu: f32) -> Option<usize> {
        (0..self.looks.len()).find(|index| {
            let left = self.left(*index, menu) - BOX_GAP / 2.0;
            (left..left + BOX + BOX_GAP).contains(&x)
        })
    }

    /// `left` is where the text of the items starts.
    fn paint(&self, scene: &mut Scene, theme: Theme, row: Rect, left: f32, highlighted: bool) {
        if highlighted {
            let area = Rect::new(row.x + INSET, row.y, row.w - 2.0 * INSET, row.h);
            scene.fill(area, look::RADIUS - INSET, theme.selection());
        }
        if let Some(label) = &self.shaped_label {
            let right = row.x + self.left(0, row.w) - LEVEL_GAP;
            cut_text(scene, label, left, right, row, theme.text());
        }
        let top = row.y + (row.h - BOX) / 2.0;
        for (index, look) in self.looks.iter().enumerate() {
            let rect = Rect::new(row.x + self.left(index, row.w), top, BOX, BOX);
            let edge = if highlighted && index == self.at {
                theme.text()
            } else {
                theme.faint_text()
            };
            let fill = match look {
                BoxLook::Lit => theme.accent(),
                BoxLook::Plain | BoxLook::Off => theme.slider_track(),
            };
            scene.push(Primitive::Quad {
                rect,
                radius: 3.0,
                fill,
                border: 1.0,
                border_color: edge,
            });
            if *look == BoxLook::Off {
                scene.push(Primitive::Line {
                    from: [rect.x + 3.0, rect.y + BOX - 3.0],
                    to: [rect.x + BOX - 3.0, rect.y + 3.0],
                    width: 1.5,
                    color: theme.text(),
                });
            }
        }
    }
}

/// An item's text, ready to draw.
struct Shaped {
    label: TextLayout,
    shortcut: Option<TextLayout>,
    /// The name of its shorter list, on the first item of that list.
    list: Option<TextLayout>,
}

/// One row of an open menu.
#[derive(Clone, Copy)]
struct Row {
    /// What is highlighted or chosen: see [`MenuButton::row_id`].
    id: usize,
    /// Measured from the top of the first row.
    top: f32,
    /// The item that it shows, or the first of the list that it opens or leaves.
    item: usize,
    kind: RowKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Item,
    /// Opens a shorter list.
    List,
    /// Goes back from one.
    Back,
}

/// The row that goes back from a shorter list.
const BACK: usize = usize::MAX;

/// The face of whatever floats above the rest, such as an open menu, with its shadow.
pub fn raised(scene: &mut Scene, theme: Theme, rect: Rect) {
    scene.push(Primitive::Shadow {
        rect: Rect::new(rect.x, rect.y + SHADOW_DOWN, rect.w, rect.h),
        radius: look::RADIUS,
        blur: SHADOW_BLUR,
        color: theme.shadow(),
    });
    scene.push(Primitive::Quad {
        rect,
        radius: look::RADIUS,
        fill: theme.control(),
        border: 1.0,
        border_color: theme.field_edge(),
    });
}

impl Shaped {
    fn width(&self) -> f32 {
        let shortcut = self.shortcut.as_ref();
        let item = self.label.width() + shortcut.map_or(0.0, |keys| SHORTCUT_GAP + keys.width());
        // The row of a list has an arrow beside its name.
        let list = self.list.as_ref();
        item.max(list.map_or(0.0, |name| name.width() + ARROW_GAP + ARROW))
    }
}

/// A button that opens a menu.
pub struct MenuButton {
    label: String,
    /// There is no button. See [`MenuButton::at_pointer`].
    at_pointer: bool,
    items: Vec<MenuItem>,
    boxes: Option<Boxes>,
    level: Option<Level>,
    /// Shows nothing but the arrow.
    arrow_only: bool,
    /// Shows no arrow, where there is no room for one.
    no_arrow: bool,
    /// Shows one of the items as chosen.
    is_choice: bool,
    chosen: Option<usize>,
    /// What the button shows in place of the chosen item's label. See [`Self::set_shows`].
    shows: Option<String>,
    width: Option<f32>,
    /// Shown instead of the label and the triangle.
    icon: Option<Icon>,
    /// Shown alone where there is less room than the button's width.
    narrow_icon: Option<Icon>,
    /// Shown before the text.
    before: Option<Icon>,
    /// Shown instead of the chosen item's text. See [`Self::set_face`].
    text: Option<String>,
    /// The last layout had no room for more than the icon.
    narrow: bool,
    /// Explains it. Can be empty.
    about: Cow<'static, str>,
    /// The usual name for it. Can be empty.
    also: Cow<'static, str>,
    faint: bool,
    /// What the button itself shows, unless it is an icon.
    face: Option<TextLayout>,
    /// Shown fainter after the label, unless it is empty. See [`Self::set_note`].
    note: String,
    note_face: Option<TextLayout>,
    shaped: Vec<Shaped>,
    open: bool,
    /// The shorter list that shows in place of the menu, by its name.
    list: Option<&'static str>,
    /// The row that Enter would choose, by its [`row_id`](Self::row_id). Never a disabled
    /// item.
    highlighted: Option<usize>,
    /// How far down the menu is scrolled, in points. See [`Self::scroll_in`].
    scroll: f32,
    /// An item to scroll to, once the menu's height is known.
    reveal: Option<usize>,
    /// The mouse button went down and has not been released.
    pressed: bool,
    /// The items were replaced since the pointer last moved, so a release may
    /// be meant for something that is no longer there.
    replaced: bool,
    /// A drag was cancelled and the menu closed, just before this moment. If a
    /// press comes next, it caused that, and must not open the menu again.
    just_cancelled: bool,
}

impl MenuButton {
    /// A menu of things to do. The button always shows `label`, and no item is
    /// ever marked as chosen.
    pub fn new(label: impl Into<String>, items: Vec<MenuItem>) -> Self {
        Self {
            label: label.into(),
            at_pointer: false,
            items,
            boxes: None,
            level: None,
            arrow_only: false,
            no_arrow: false,
            is_choice: false,
            chosen: None,
            shows: None,
            width: None,
            icon: None,
            narrow_icon: None,
            before: None,
            text: None,
            narrow: false,
            about: Cow::Borrowed(""),
            also: Cow::Borrowed(""),
            faint: false,
            face: None,
            note: String::new(),
            note_face: None,
            shaped: Vec::new(),
            open: false,
            list: None,
            highlighted: None,
            scroll: 0.0,
            reveal: None,
            pressed: false,
            replaced: false,
            just_cancelled: false,
        }
    }

    /// A menu with no button, for what was right-clicked. It takes no room: whatever holds
    /// it places it at the pointer, and [`open_at`](Self::open_at) gives it its items each
    /// time it opens. It sends [`Action::Chosen`], or [`Action::Closed`] if nothing was. Give
    /// it the keyboard after the next layout. `label` says what it is for.
    pub fn at_pointer(label: impl Into<String>) -> Self {
        let mut menu = Self::new(label, Vec::new());
        menu.at_pointer = true;
        menu
    }

    /// Opens a menu made by [`at_pointer`](Self::at_pointer), with nothing lit.
    pub fn open_at(&mut self, items: Vec<MenuItem>) {
        debug_assert!(self.at_pointer);
        self.set_items(items);
        self.open = !self.items.is_empty();
        (self.scroll, self.pressed, self.replaced) = (0.0, false, false);
    }

    /// A list of values, one of which can be chosen. The button shows the
    /// chosen one. `label` is shown if none is chosen.
    pub fn choice(label: impl Into<String>, items: Vec<MenuItem>, chosen: Option<usize>) -> Self {
        let mut button = Self::new(label, items);
        button.is_choice = true;
        button.set_chosen(chosen);
        button
    }

    /// Looks faint because the choice does nothing at the moment. It can still be changed.
    /// Returns whether that is a change.
    pub fn set_faint(&mut self, faint: bool) -> bool {
        std::mem::replace(&mut self.faint, faint) != faint
    }

    /// Fixes the button's width, so that nothing moves when the choice changes.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Shows only this icon, without the label or the triangle.
    pub fn icon_only(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Shows only this icon where there is less room than the button's width.
    pub fn icon_when_narrow(mut self, icon: Icon) -> Self {
        self.narrow_icon = Some(icon);
        self
    }

    /// Shown before the button's text. With less width than [`width`](Self::width) asked
    /// for, only the icon is shown, in the middle.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.before = Some(icon);
        self
    }

    /// Text for the button instead of the chosen item's. It ends with "…" if there is no
    /// room for all of it beside an icon.
    pub fn set_face(&mut self, text: impl Into<String>) {
        self.text = Some(text.into());
        self.face = None;
    }

    /// What [`set_face`](Self::set_face) was last given.
    pub fn face(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Shows the words without the arrow, in a button too narrow for both.
    pub fn without_arrow(mut self) -> Self {
        self.no_arrow = true;
        self
    }

    /// Shows only the arrow, for a menu that belongs to the button before it. The label then only
    /// says what it is.
    pub fn arrow_only(mut self) -> Self {
        self.arrow_only = true;
        self
    }

    /// Adds a row of small boxes below the items, which keep their looks until
    /// [`set_boxes`](Self::set_boxes). A click on one, or Enter on it after moving there with
    /// Left and Right, is an [`Action::BoxClicked`].
    pub fn boxes(mut self, label: impl Into<String>, looks: Vec<BoxLook>) -> Self {
        self.boxes = Some(Boxes {
            label: label.into(),
            looks,
            at: 0,
            shaped_label: None,
        });
        self
    }

    /// Changes how the boxes look. Returns whether that is a change.
    pub fn set_boxes(&mut self, looks: &[BoxLook]) -> bool {
        match &mut self.boxes {
            Some(boxes) if boxes.looks != looks => {
                boxes.looks = looks.to_vec();
                true
            }
            _ => false,
        }
    }

    /// How the boxes look, if there are any.
    pub fn box_looks(&self) -> &[BoxLook] {
        self.boxes.as_ref().map_or(&[], |boxes| &boxes.looks)
    }

    /// Adds a level below the items, from silent to `most` times the usual. A change is an
    /// [`Action::ValueChanged`], where 1 is the usual.
    pub fn level(mut self, label: impl Into<String>, most: f64, value: f64) -> Self {
        let mut level = Level {
            label: label.into(),
            most: most.max(LEVEL_STEP),
            value: 0.0,
            dragging: false,
            shaped_label: None,
            shaped_value: None,
        };
        level.set(value);
        self.level = Some(level);
        self
    }

    /// Explains what it is for, while the pointer rests on it.
    pub fn about(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        self.about = text.into();
        self
    }

    /// Says what others usually call it, in a line of its own in the box.
    pub fn also(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        self.also = text.into();
        self
    }

    /// Changes what [`about`](Self::about) said.
    /// What the button says it is for.
    pub fn about_text(&self) -> &str {
        &self.about
    }

    pub fn set_about(&mut self, text: impl Into<Cow<'static, str>>) {
        self.about = text.into();
    }

    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
        self.face = None;
    }

    /// Shows a second, fainter text after the label. It is never cut off while there is
    /// room for it, because the label gives way. An empty one shows nothing.
    pub fn set_note(&mut self, note: impl Into<String>) {
        self.note = note.into();
        self.note_face = None;
    }

    /// The button's label and the note after it.
    pub fn shown(&self) -> [&str; 2] {
        [&self.label, &self.note]
    }

    /// How wide a label can be before it is cut off, in a button of this width.
    pub fn label_room(&mut self, width: f32, text: &mut TextSystem) -> f32 {
        (width - self.note_width(text) - ARROW_GAP - ARROW - 2.0 * look::PADDING).max(0.0)
    }

    /// The note's width with the space before it.
    fn note_width(&mut self, text: &mut TextSystem) -> f32 {
        if self.note.is_empty() {
            return 0.0;
        }
        let note = &self.note;
        let face = self
            .note_face
            .get_or_insert_with(|| text.layout(note, look::TEXT, None));
        NOTE_GAP + face.width()
    }

    pub fn items(&self) -> &[MenuItem] {
        &self.items
    }

    /// Replaces every item, and chooses none.
    pub fn set_items(&mut self, items: Vec<MenuItem>) {
        self.items = items;
        self.shaped.clear();
        self.set_chosen(None);
        // An open menu stays open, but what was highlighted may be gone.
        (self.highlighted, self.reveal, self.list) = (None, None, None);
        self.replaced = true;
        self.open &= !self.items.is_empty();
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Changes the choice without reporting it. An index past the end chooses none.
    pub fn set_chosen(&mut self, index: Option<usize>) {
        self.chosen = index.filter(|index| self.is_choice && *index < self.items.len());
        self.face = None;
    }

    /// Shows this on the button in place of the chosen item's label, or that label again.
    /// Returns whether that is a change.
    pub fn set_shows(&mut self, shows: Option<String>) -> bool {
        if self.shows == shows {
            return false;
        }
        self.shows = shows;
        self.face = None;
        true
    }

    /// The text on the button.
    pub fn face_text(&self) -> &str {
        let chosen = self.chosen.map(|i| &self.items[i].label);
        self.shows.as_ref().or(chosen).unwrap_or(&self.label)
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether labels leave room for a tick.
    fn has_ticks(&self) -> bool {
        self.is_choice || self.items.iter().any(|item| item.ticked)
    }

    fn can_choose(&self, id: usize) -> bool {
        match self.items.get(id) {
            Some(item) => !item.disabled,
            None => id == BACK || self.list_of(id).is_some(),
        }
    }

    /// What the row of the level is highlighted by.
    fn level_id(&self) -> usize {
        self.items.len() + usize::from(self.boxes.is_some())
    }

    /// The first item of the list that the row with this id opens.
    fn list_of(&self, id: usize) -> Option<usize> {
        let first = id.checked_sub(self.items.len() + 2)?;
        self.items.get(first)?.under.map(|_| first)
    }

    /// What a row is highlighted by: the item's index, or for a list a number past them all.
    fn row_id(&self, item: usize, kind: RowKind) -> usize {
        match kind {
            RowKind::Item => item,
            RowKind::List => self.items.len() + 2 + item,
            RowKind::Back => BACK,
        }
    }

    /// The row that shows this item, which is that of its list if the menu shows it all.
    fn row_showing(&self, index: usize) -> usize {
        let name = self.items.get(index).and_then(|item| item.under);
        match name {
            Some(name) if self.list != Some(name) => {
                let first = self.items.iter().position(|item| item.under == Some(name));
                self.row_id(first.unwrap_or(index), RowKind::List)
            }
            _ => index,
        }
    }

    /// Every row that shows now.
    fn rows(&self) -> impl Iterator<Item = Row> + '_ {
        let mut shown = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            let starts = i == 0 || self.items[i - 1].under != item.under;
            match (self.list, item.under) {
                (None, None) => shown.push((i, RowKind::Item)),
                (None, Some(_)) if starts => shown.push((i, RowKind::List)),
                (Some(open), Some(name)) if open == name => {
                    if starts {
                        shown.push((i, RowKind::Back));
                    }
                    shown.push((i, RowKind::Item));
                }
                _ => {}
            }
        }
        let in_list = self.list.is_some();
        let mut next = 0.0;
        shown.into_iter().map(move |(item, kind)| {
            // A list has a line only under the way back.
            let line = match kind {
                RowKind::Back => false,
                _ => !in_list && self.items[item].line_above,
            };
            let top = next + if line { LINE } else { 0.0 };
            next = top + ROW + if kind == RowKind::Back { LINE } else { 0.0 };
            Row {
                id: self.row_id(item, kind),
                top,
                item,
                kind,
            }
        })
    }

    /// Where the items end.
    fn items_height(&self) -> f32 {
        self.rows().last().map_or(0.0, |row| row.top + ROW)
    }

    /// The top of the boxes' row, measured like those of the items.
    fn boxes_top(&self) -> Option<f32> {
        let boxes = self.boxes.as_ref().filter(|_| self.list.is_none());
        boxes.map(|_| self.items_height() + LINE)
    }

    /// Opens a shorter list at its chosen item, or its first.
    fn open_list(&mut self, first: usize, ctx: &mut EventCtx) {
        self.list = self.items[first].under;
        let in_list = |index: &usize| self.items[*index].under == self.list;
        let chosen = self.chosen.filter(in_list);
        let highlighted = chosen.or_else(|| {
            let mut all = (0..self.items.len()).filter(in_list);
            all.find(|index| self.can_choose(*index))
        });
        (self.highlighted, self.reveal, self.scroll) = (highlighted, highlighted, 0.0);
        ctx.redraw();
    }

    /// Goes back to the whole menu, at the row of the list that was left.
    fn close_list(&mut self, ctx: &mut EventCtx) {
        let Some(name) = self.list.take() else {
            return;
        };
        let first = self.items.iter().position(|item| item.under == Some(name));
        let highlighted = first.map(|first| self.row_id(first, RowKind::List));
        (self.highlighted, self.reveal, self.scroll) = (highlighted, highlighted, 0.0);
        ctx.redraw();
    }

    /// The top of the level's row, measured like those of the items.
    fn level_top(&self) -> Option<f32> {
        let above = self.boxes_top().map(|top| top + ROW);
        let above = above.unwrap_or_else(|| self.items_height());
        let level = self.level.as_ref().filter(|_| self.list.is_none());
        level.map(|_| above + LINE)
    }

    /// What [`highlighted`](Self::highlighted) says for the boxes.
    fn boxes_index(&self) -> Option<usize> {
        self.boxes.as_ref().map(|_| self.items.len())
    }

    /// The height of every row and separator together.
    fn rows_height(&self) -> f32 {
        let last = self.level_top().or_else(|| self.boxes_top());
        last.map_or_else(|| self.items_height(), |top| top + ROW)
    }

    /// Whether a point is on the level's row.
    fn is_on_level(&self, popup: Option<Rect>, point: [f32; 2]) -> bool {
        self.is_on_row(self.level_top(), popup, point)
    }

    /// Whether a point is on the row that starts here.
    fn is_on_row(&self, top: Option<f32>, popup: Option<Rect>, point: [f32; 2]) -> bool {
        let popup = popup.filter(|popup| popup.contains(point));
        let Some((popup, top)) = popup.zip(top) else {
            return false;
        };
        let height = room(popup);
        let y = point[1] - popup.y - INSET;
        (0.0..height).contains(&y) && (top..top + ROW).contains(&(y + self.scroll_in(height)))
    }

    /// Changes the level, and says so.
    fn change_level(&mut self, value: impl FnOnce(&Level) -> f64, ctx: &mut EventCtx) {
        let Some(level) = &mut self.level else { return };
        let value = value(level);
        if level.set(value) {
            ctx.emit(Action::ValueChanged(level.value));
            ctx.redraw();
        }
    }

    /// Clicks the box under the pointer, if there is one.
    fn click_box(&mut self, point: [f32; 2], ctx: &mut EventCtx) {
        if !self.is_on_row(self.boxes_top(), ctx.popup(), point) {
            return;
        }
        let Some((popup, boxes)) = ctx.popup().zip(self.boxes.as_mut()) else {
            return;
        };
        if let Some(index) = boxes.box_at(point[0] - popup.x, popup.w) {
            boxes.at = index;
            ctx.emit(Action::BoxClicked(index));
            ctx.redraw();
        }
    }

    /// Moves the level to where the pointer is.
    fn drag_level(&mut self, point: [f32; 2], ctx: &mut EventCtx) {
        if let Some(popup) = ctx.popup() {
            self.change_level(|level| level.value_at(point[0] - popup.x, popup.w), ctx);
        }
    }

    /// How far down a menu is scrolled if its rows have this much room. The
    /// tree decides that after layout, so work it out whenever it is needed.
    fn scroll_in(&self, height: f32) -> f32 {
        let mut scroll = self.scroll;
        let top = |id| {
            let row = self.rows().find(|row| row.id == id).map(|row| row.top);
            let boxes = self.boxes_top().filter(|_| self.boxes_index() == Some(id));
            row.or(boxes).or(self.level_top())
        };
        if let Some(top) = self.reveal.and_then(top) {
            scroll = scroll.min(top).max(top + ROW - height);
        }
        scroll.min(self.rows_height() - height).max(0.0)
    }

    /// Fixes the scroll position where the menu was drawn, before changing it.
    fn settle(&mut self, popup: Option<Rect>) {
        if let Some(popup) = popup {
            self.scroll = self.scroll_in(room(popup));
            self.reveal = None;
        }
    }

    /// The item at a point, if it can be chosen.
    fn item_at(&self, popup: Option<Rect>, point: [f32; 2]) -> Option<usize> {
        let popup = popup.filter(|popup| popup.contains(point))?;
        let height = room(popup);
        let y = point[1] - popup.y - INSET;
        if !(0.0..height).contains(&y) {
            return None;
        }
        let y = y + self.scroll_in(height);
        let mut rows = self.rows();
        let row = rows.find(|row| (row.top..row.top + ROW).contains(&y))?;
        Some(row.id).filter(|id| self.can_choose(*id))
    }

    fn open(&mut self, highlighted: Option<usize>, ctx: &mut EventCtx) {
        if self.items.is_empty() {
            return;
        }
        self.open = true;
        self.list = None;
        self.highlighted = highlighted.map(|index| self.row_showing(index));
        self.scroll = 0.0;
        self.reveal = self
            .highlighted
            .or_else(|| self.chosen.map(|index| self.row_showing(index)));
        self.replaced = false;
        ctx.redraw();
    }

    /// Closes it without a choice.
    fn close(&mut self, ctx: &mut EventCtx) {
        if self.open && self.at_pointer {
            ctx.emit(Action::Closed);
        }
        self.shut(ctx);
    }

    fn shut(&mut self, ctx: &mut EventCtx) {
        if let Some(level) = &mut self.level {
            level.dragging = false;
        }
        if self.open {
            self.open = false;
            (self.highlighted, self.list) = (None, None);
            ctx.redraw();
        }
    }

    fn choose(&mut self, index: usize, ctx: &mut EventCtx) {
        if index == BACK {
            return self.close_list(ctx);
        }
        if let Some(first) = self.list_of(index) {
            return self.open_list(first, ctx);
        }
        self.set_chosen(Some(index));
        self.shut(ctx);
        ctx.emit(Action::Chosen(index));
    }

    fn highlight(&mut self, index: Option<usize>, ctx: &mut EventCtx) {
        if self.highlighted != index {
            self.highlighted = index;
            ctx.redraw();
        }
    }

    /// Highlights whatever is under the pointer.
    fn point_at(&mut self, point: [f32; 2], ctx: &mut EventCtx) {
        self.settle(ctx.popup());
        self.replaced = false;
        let level = self.is_on_level(ctx.popup(), point);
        let level = level.then_some(self.level_id());
        let boxes = self.is_on_row(self.boxes_top(), ctx.popup(), point);
        let boxes = self.boxes_index().filter(|_| boxes);
        let item = self.item_at(ctx.popup(), point);
        self.highlight(item.or(boxes).or(level), ctx);
    }

    /// Where a key moves the highlight, among the items that can be chosen.
    fn next(&self, key: Key, popup: Option<Rect>) -> Option<usize> {
        let rows = self.rows().filter(|row| self.can_choose(row.id));
        let boxes = self.boxes_index().zip(self.boxes_top());
        let level = self.level_top().map(|top| (self.level_id(), top));
        let rows = rows.map(|row| (row.id, row.top));
        let rows: Vec<_> = rows.chain(boxes).chain(level).collect();
        let last = rows.len().checked_sub(1)?;
        let now = self.highlighted;
        let now = now.and_then(|now| rows.iter().position(|(i, _)| *i == now));
        // How far apart the first and last whole rows in view are.
        let page = popup.map_or(0.0, |popup| room(popup) - ROW).max(0.0);
        let next = match (key, now) {
            (Key::Home, _) | (Key::Down | Key::PageDown, None) => 0,
            (Key::End, _) | (Key::Up | Key::PageUp, None) => last,
            (Key::Down, Some(now)) => (now + 1).min(last),
            (Key::Up, Some(now)) => now.saturating_sub(1),
            (Key::PageDown, Some(now)) => {
                let furthest = rows[now].1 + page;
                let within = rows.iter().rposition(|(_, top)| *top <= furthest);
                within.unwrap_or(now).max(now + 1).min(last)
            }
            (Key::PageUp, Some(now)) => {
                let furthest = rows[now].1 - page;
                let within = rows.iter().position(|(_, top)| *top >= furthest);
                within.unwrap_or(now).min(now.saturating_sub(1))
            }
            _ => return now.map(|now| rows[now].0),
        };
        Some(rows[next].0)
    }

    /// A key while the menu is open.
    fn key(&mut self, key: Key, repeat: bool, ctx: &mut EventCtx) {
        let on_level = self.level.is_some() && self.highlighted == Some(self.level_id());
        let on_boxes = self.highlighted.is_some() && self.highlighted == self.boxes_index();
        match key {
            Key::Left | Key::Right if on_boxes => {
                if let Some(boxes) = &mut self.boxes {
                    let last = boxes.looks.len().saturating_sub(1);
                    boxes.at = match key {
                        Key::Left => boxes.at.saturating_sub(1),
                        _ => (boxes.at + 1).min(last),
                    };
                    ctx.redraw();
                }
            }
            Key::Enter | Key::Space if on_boxes => {
                if let (Some(boxes), false) = (&self.boxes, repeat) {
                    ctx.emit(Action::BoxClicked(boxes.at));
                }
            }
            Key::Left if self.list.is_some() => self.close_list(ctx),
            Key::Right if let Some(first) = self.highlighted.and_then(|id| self.list_of(id)) => {
                self.open_list(first, ctx);
            }
            Key::Left if on_level => self.change_level(|level| level.value - LEVEL_STEP, ctx),
            Key::Right if on_level => self.change_level(|level| level.value + LEVEL_STEP, ctx),
            Key::Enter | Key::Space if on_level => {}
            Key::Escape => self.close(ctx),
            Key::Enter | Key::Space => {
                // The key may still be held from opening the menu.
                if let (Some(index), false) = (self.highlighted, repeat) {
                    self.choose(index, ctx);
                }
            }
            Key::Down | Key::Up | Key::Home | Key::End | Key::PageDown | Key::PageUp => {
                let next = self.next(key, ctx.popup());
                self.settle(ctx.popup());
                self.reveal = next;
                self.highlight(next, ctx);
            }
            _ => {}
        }
    }

    /// How visible the menu is, and how far below its place. While it is closed, this
    /// must still be asked in every frame, so that it starts from there when it opens.
    fn appearance(&self, ctx: &PaintCtx) -> [f32; 2] {
        let ([opacity, below], time) = if self.open {
            ([1.0, 0.0], motion::MENU)
        } else {
            ([0.0, RISE], motion::AT_ONCE)
        };
        [
            ctx.ease(OPACITY, opacity, time),
            ctx.slide(BELOW, below, time),
        ]
    }

    fn paint_row(&self, scene: &mut Scene, theme: Theme, row: Rect, shown: Row) {
        let (item, shaped) = (&self.items[shown.item], &self.shaped[shown.item]);
        let highlighted = self.highlighted == Some(shown.id);
        if highlighted {
            let area = Rect::new(row.x + INSET, row.y, row.w - 2.0 * INSET, row.h);
            scene.fill(area, look::RADIUS - INSET, theme.selection());
        }
        let label = if item.disabled && shown.kind == RowKind::Item {
            theme.faint_text()
        } else {
            theme.text()
        };
        let mut left = row.x + look::PADDING;
        let mut right = row.x + row.w - look::PADDING;
        if self.has_ticks() {
            let chosen = self.chosen.map(|index| self.items[index].under);
            let ticked = match shown.kind {
                RowKind::Item => item.ticked || self.chosen == Some(shown.item),
                RowKind::List => chosen == Some(item.under),
                RowKind::Back => false,
            };
            if ticked {
                tick(scene, [left, row.y + (row.h - TICK) / 2.0], label);
            }
            left += TICK + TICK_GAP;
        }
        if let (Some(name), false) = (&shaped.list, shown.kind == RowKind::Item) {
            let middle = row.y + row.h / 2.0;
            let points = if shown.kind == RowKind::List {
                right -= ARROW;
                [[right + 2.0, -4.0], [right + 6.0, 0.0], [right + 2.0, 4.0]]
            } else {
                let at = left;
                left += ARROW + ARROW_GAP;
                [[at + 6.0, -4.0], [at + 2.0, 0.0], [at + 6.0, 4.0]]
            };
            scene.push(Primitive::Triangle {
                corners: points.map(|[x, y]| [x, middle + y]),
                rounding: 1.0,
                color: theme.faint_text(),
            });
            return cut_text(scene, name, left, right, row, label);
        }
        if let Some(keys) = &shaped.shortcut {
            right -= keys.width();
            scene.push(Primitive::Text {
                layout: keys.clone(),
                origin: [right, row.y + (row.h - keys.height()) / 2.0],
                color: if highlighted {
                    theme.text()
                } else {
                    theme.faint_text()
                },
            });
            right -= SHORTCUT_GAP;
        }
        cut_text(scene, &shaped.label, left, right, row, label);
    }
}

/// The button's text, cut short with "…" if it is wider than `room`.
fn cut_to(text: &str, room: Option<f32>, system: &mut TextSystem) -> TextLayout {
    let mut layout = system.layout(text, look::STRONG_TEXT, None);
    let mut kept = text;
    while room.is_some_and(|room| layout.width() > room) && !kept.is_empty() {
        let last = kept.char_indices().next_back().map_or(0, |(at, _)| at);
        kept = &kept[..last];
        let cut = format!("{}…", kept.trim_end());
        layout = system.layout(&cut, look::STRONG_TEXT, None);
    }
    layout
}

/// The height a popup leaves for rows.
fn room(popup: Rect) -> f32 {
    (popup.h - 2.0 * INSET).max(0.0)
}

/// Draws one line of text in the middle of a row, cut off at `right`.
fn cut_text(scene: &mut Scene, text: &TextLayout, left: f32, right: f32, row: Rect, color: Color) {
    scene.push_clip(Rect::new(left, row.y, (right - left).max(0.0), row.h));
    scene.push(Primitive::Text {
        layout: text.clone(),
        origin: [left, row.y + (row.h - text.height()) / 2.0],
        color,
    });
    scene.pop_clip();
}

/// Marks the chosen item, in a square of [`TICK`] points.
fn tick(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    let corner = [x + 3.75, y + 8.25];
    for end in [[x + 1.0, y + 5.5], [x + 9.0, y + 1.75]] {
        scene.push(Primitive::Line {
            from: corner,
            to: end,
            width: 1.5,
            color,
        });
    }
}

impl Widget for MenuButton {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if !self.at_pointer || self.open {
            ctx.accept_focus();
        }
        self.just_cancelled = false;
        if let Some(icon) = self.narrow_icon {
            let narrow = self.width.is_some_and(|width| max.w < width);
            self.icon = narrow.then_some(icon);
        }
        self.narrow = self.before.is_some() && self.width.is_some_and(|wanted| max.w < wanted);
        let usual = if self.at_pointer {
            0.0
        } else if self.icon.is_some() {
            look::ICON_BUTTON_WIDTH
        } else if self.arrow_only {
            ARROW_BUTTON
        } else {
            let chosen = self.chosen.map(|i| &self.items[i].label);
            let shown = self
                .text
                .as_ref()
                .or(self.shows.as_ref())
                .or(chosen)
                .unwrap_or(&self.label);
            // Beside an icon, the width is fixed and a long name has to fit in it.
            let fixed = self.width.filter(|_| self.before.is_some());
            let taken = SIZE + ICON_GAP + ARROW_GAP + ARROW + 2.0 * look::PADDING;
            let room = fixed.map(|width| width.min(max.w) - taken);
            let face = self
                .face
                .get_or_insert_with(|| cut_to(shown, room, ctx.text));
            let label = face.width();
            label + self.note_width(ctx.text) + ARROW_GAP + ARROW + 2.0 * look::PADDING
        };
        let width = match self.narrow_icon.and(self.icon) {
            Some(_) => usual,
            None => self.width.unwrap_or(usual),
        };
        let height = if self.at_pointer {
            0.0
        } else {
            look::CONTROL_HEIGHT
        };
        let size = Size::new(width.min(max.w), height.min(max.h));
        if self.open {
            if self.shaped.is_empty() {
                let mut shape = |text: &String| ctx.text.layout(text, look::TEXT, None);
                let mut before = None;
                let items = self.items.iter().map(|item| {
                    let starts = std::mem::replace(&mut before, item.under) != item.under;
                    Shaped {
                        label: shape(&item.label),
                        shortcut: item.shortcut.as_ref().map(&mut shape),
                        list: item
                            .under
                            .filter(|_| starts)
                            .map(|name| shape(&name.to_string())),
                    }
                });
                self.shaped = items.collect();
            }
            let mut widest = self.shaped.iter().map(Shaped::width).fold(0.0, f32::max);
            if let Some(boxes) = &mut self.boxes {
                let label = &boxes.label;
                boxes
                    .shaped_label
                    .get_or_insert_with(|| ctx.text.layout(label, look::TEXT, None));
                widest = widest.max(boxes.width());
            }
            if let Some(level) = &mut self.level {
                let mut shape = |text: &str| ctx.text.layout(text, look::TEXT, None);
                if level.shaped_label.is_none() {
                    level.shaped_label = Some(shape(&level.label));
                }
                if level.shaped_value.is_none() {
                    level.shaped_value = Some(shape(&format!("{:.0}%", level.value * 100.0)));
                }
                widest = widest.max(level.width());
            }
            let tick = if self.has_ticks() {
                TICK + TICK_GAP
            } else {
                0.0
            };
            let width = (widest + tick + 2.0 * look::PADDING).min(MAX_WIDTH);
            let height = self.rows_height() + 2.0 * INSET;
            ctx.open_popup(Size::new(width.max(size.w), height));
        }
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        // Nothing else may get what belongs to the menu. That includes the
        // release of a press that closed it, and whatever comes before the
        // next layout.
        let ours = self.open || self.pressed || ctx.popup().is_some();
        let ours = if ours { Handled::Yes } else { Handled::No };
        match *event {
            Event::PointerDown { point, .. } => {
                self.pressed = true;
                let cancelled = std::mem::take(&mut self.just_cancelled);
                if self.open {
                    if ctx.popup().is_some_and(|popup| popup.contains(point)) {
                        self.point_at(point, ctx);
                        let on_level = self.is_on_level(ctx.popup(), point);
                        if let (Some(level), true) = (&mut self.level, on_level) {
                            level.dragging = true;
                            self.drag_level(point, ctx);
                        }
                    } else {
                        self.close(ctx);
                    }
                } else if ctx.contains(point) {
                    ctx.request_focus();
                    if !cancelled {
                        let chosen = self.chosen.filter(|index| self.can_choose(*index));
                        self.open(chosen, ctx);
                    }
                }
                Handled::Yes
            }
            Event::PointerMove { point } => {
                if self.level.as_ref().is_some_and(|level| level.dragging) {
                    self.drag_level(point, ctx);
                } else if self.open {
                    self.point_at(point, ctx);
                }
                ours
            }
            // A right-click on an item chooses it. Elsewhere it closes the menu, and does
            // nothing else.
            Event::SecondaryDown { point, .. } if self.open => {
                if ctx.popup().is_some_and(|popup| popup.contains(point)) {
                    self.point_at(point, ctx);
                    if let Some(index) = self.item_at(ctx.popup(), point) {
                        self.choose(index, ctx);
                    }
                } else {
                    self.close(ctx);
                }
                Handled::Yes
            }
            Event::PointerUp { point } => {
                self.pressed = false;
                let level = self.level.as_mut();
                let dragged = level.is_some_and(|level| std::mem::take(&mut level.dragging));
                if self.open && !dragged {
                    if ctx.popup().is_some_and(|popup| popup.contains(point)) {
                        self.click_box(point, ctx);
                        let item = self.item_at(ctx.popup(), point);
                        if let (Some(index), false) = (item, self.replaced) {
                            self.choose(index, ctx);
                        }
                    } else if !ctx.contains(point) {
                        self.close(ctx);
                    }
                }
                ours
            }
            Event::PointerLeave => {
                self.highlight(None, ctx);
                ours
            }
            Event::PointerCancel => {
                self.just_cancelled = self.pressed && self.open;
                self.pressed = false;
                self.close(ctx);
                Handled::Yes
            }
            Event::Scroll { point, delta } => {
                if self.open
                    && let Some(popup) = ctx.popup()
                {
                    self.settle(Some(popup));
                    let before = self.scroll;
                    self.scroll += delta[1];
                    self.settle(Some(popup));
                    if self.scroll != before {
                        ctx.redraw();
                    }
                    self.point_at(point, ctx);
                }
                ours
            }
            Event::KeyDown {
                key,
                modifiers,
                repeat,
            } => match key {
                Key::Tab if self.open && !modifiers.command => {
                    self.close(ctx);
                    Handled::No
                }
                _ if self.open => {
                    if !modifiers.command {
                        self.key(key, repeat, ctx);
                    }
                    Handled::Yes
                }
                Key::Enter | Key::Space | Key::Down | Key::Up
                    if !modifiers.command && !self.at_pointer =>
                {
                    if !repeat {
                        let chosen = self.chosen.filter(|index| self.can_choose(*index));
                        let first = || (0..self.items.len()).find(|index| self.can_choose(*index));
                        self.open(chosen.or_else(first), ctx);
                    }
                    Handled::Yes
                }
                _ => Handled::No,
            },
            Event::Text(_) | Event::ReplaceBefore { .. } | Event::Composition { .. }
                if self.open =>
            {
                Handled::Yes
            }
            Event::FocusLost => {
                self.close(ctx);
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        self.appearance(ctx);
        if self.at_pointer {
            return;
        }
        let (hover, open) = (ctx.hovered(), self.open);
        let over = ctx.ease(OVER, hover.into(), motion::hover(hover));
        let pressed = ctx.ease(PRESSED, open.into(), motion::press(open));
        let fill = theme.control_hovered().with_opacity(over);
        let fill = fill.mix(theme.control_pressed(), pressed);
        if fill != Color::TRANSPARENT {
            scene.fill(rect, look::RADIUS, fill);
        }
        if ctx.shows_ring() {
            look::ring(scene, theme, rect, look::RADIUS);
        }
        if let Some(icon) = self.icon {
            let middle = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
            let color = theme.faint_text().mix(theme.text(), over.max(pressed));
            return icon.paint(scene, middle, color);
        }
        let padding = if self.no_arrow {
            look::BUTTON_PADDING
        } else {
            look::PADDING
        };
        let mut left = rect.x + padding;
        if let Some(icon) = self.before {
            let color = theme.faint_text().mix(theme.text(), over.max(pressed));
            let middle = rect.y + rect.h / 2.0;
            if self.narrow {
                return icon.paint(scene, [rect.x + rect.w / 2.0, middle], color);
            }
            icon.paint(scene, [left + SIZE / 2.0, middle], color);
            left += SIZE + ICON_GAP;
        }
        scene.push_clip(rect);
        // Just after the word, or at the right if the word needs all the room.
        let mut arrow = rect.x + rect.w - look::PADDING - ARROW;
        if self.arrow_only {
            arrow = rect.x + (rect.w - ARROW) / 2.0;
        } else if let Some(face) = &self.face {
            let note = self.note_face.as_ref();
            let beside = note.map_or(0.0, |note| NOTE_GAP + note.width());
            let end = if self.no_arrow {
                rect.x + rect.w - padding
            } else {
                (arrow - ARROW_GAP - beside).max(left)
            };
            let ink = if self.faint {
                theme.faint_text()
            } else {
                theme.text()
            };
            cut_text(scene, face, left, end, rect, ink);
            let end = end.min(left + face.width());
            if let Some(note) = note {
                let (left, right) = (end + NOTE_GAP, rect.x + rect.w);
                cut_text(scene, note, left, right, rect, theme.faint_text());
            }
            arrow = arrow.min(end + beside + ARROW_GAP);
        }
        let (rounding, middle) = (1.0, rect.y + rect.h / 2.0);
        let (top, bottom) = (middle - 1.5, middle + 2.0);
        if self.no_arrow {
            scene.pop_clip();
            return;
        }
        scene.push(Primitive::Triangle {
            corners: [
                [arrow + rounding, top],
                [arrow + ARROW - rounding, top],
                [arrow + ARROW / 2.0, bottom],
            ],
            rounding,
            color: theme.faint_text(),
        });
        scene.pop_clip();
    }

    fn paint_popup(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        // Only the drawing moves. The rows can be used where they end up.
        let [opacity, below] = self.appearance(ctx);
        let mut rect = ctx.rect();
        rect.y += below;
        scene.push_opacity(opacity);
        raised(scene, theme, rect);
        let height = room(rect);
        let view = Rect::new(rect.x, rect.y + INSET, rect.w, height);
        let scroll = self.scroll_in(height);
        scene.push_clip(view);
        for row in self.rows() {
            let y = view.y + row.top - scroll;
            if y >= view.y + view.h + LINE {
                break;
            }
            if y + ROW <= view.y {
                continue;
            }
            let after_back = row.kind == RowKind::Item && self.list.is_some();
            let first =
                after_back && (row.item == 0 || self.items[row.item - 1].under != self.list);
            let item_line = self.list.is_none() && self.items[row.item].line_above;
            if item_line || first {
                let line = Rect::new(rect.x + 1.0, y - LINE / 2.0 - 0.5, rect.w - 2.0, 1.0);
                scene.fill(line, 0.0, theme.field_edge());
            }
            // Changes made since the last layout have no text yet.
            if row.item < self.shaped.len() {
                self.paint_row(scene, theme, Rect::new(rect.x, y, rect.w, ROW), row);
            }
        }
        if let Some((boxes, top)) = self.boxes.as_ref().zip(self.boxes_top()) {
            let y = view.y + top - scroll;
            let line = Rect::new(rect.x + 1.0, y - LINE / 2.0 - 0.5, rect.w - 2.0, 1.0);
            scene.fill(line, 0.0, theme.field_edge());
            let ticks = if self.has_ticks() {
                TICK + TICK_GAP
            } else {
                0.0
            };
            let left = rect.x + look::PADDING + ticks;
            let row = Rect::new(rect.x, y, rect.w, ROW);
            let highlighted = self.highlighted == self.boxes_index();
            boxes.paint(scene, theme, row, left, highlighted);
        }
        if let Some((level, top)) = self.level.as_ref().zip(self.level_top()) {
            let y = view.y + top - scroll;
            let line = Rect::new(rect.x + 1.0, y - LINE / 2.0 - 0.5, rect.w - 2.0, 1.0);
            scene.fill(line, 0.0, theme.field_edge());
            let ticks = if self.has_ticks() {
                TICK + TICK_GAP
            } else {
                0.0
            };
            let left = rect.x + look::PADDING + ticks;
            let row = Rect::new(rect.x, y, rect.w, ROW);
            let highlighted = self.highlighted == Some(self.level_id());
            level.paint(scene, theme, row, left, highlighted);
        }
        let whole = self.rows_height();
        if height > 0.0 && whole > height {
            let length = (height * height / whole).max(SHORTEST_BAR).min(height);
            let y = view.y + (height - length) * scroll / (whole - height);
            let x = rect.x + rect.w - BAR - 2.0;
            scene.fill(Rect::new(x, y, BAR, length), BAR / 2.0, theme.scroll_bar());
        }
        scene.pop_clip();
        scene.pop_opacity();
    }

    fn help(&self) -> Option<Help> {
        let says_more =
            self.icon.is_some() || self.narrow || !self.about.is_empty() || !self.also.is_empty();
        says_more.then(|| Help {
            name: self.label.clone(),
            shortcut: String::new(),
            about: self.about.clone(),
            also: self.also.clone(),
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let Pointing { point, popup, .. } = at;
        let on_button = at.size.area().contains(point);
        if self.level.as_ref().is_some_and(|level| level.dragging) {
            PointerShape::Sideways
        } else if !self.open {
            PointerShape::Hand
        } else if self.is_on_level(popup, point) {
            PointerShape::Sideways
        } else if on_button || self.item_at(popup, point).is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(if self.at_pointer {
            accesskit::Role::Menu
        } else {
            accesskit::Role::Button
        });
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        button::Button,
        icon::{Icon, SIZE},
        list::List,
        slider::Slider,
        testing::{COMMAND, Fixture, NONE, Panel, SHIFT, actions, assert_finite},
        tree::{Motion, Outcome, WidgetId},
    };
    use std::time::{Duration, Instant};

    fn plain(count: usize) -> Vec<MenuItem> {
        (0..count)
            .map(|i| MenuItem::new(format!("Item {i}")))
            .collect()
    }

    /// Disabled at both ends and once in the middle: only 1, 3 and 4 can be chosen.
    fn mixed() -> Vec<MenuItem> {
        let mut items = plain(6);
        for i in [0, 2, 5] {
            items[i].disabled = true;
        }
        items[3].line_above = true;
        items
    }

    /// Items 2 and 3 are in a list called "More", after two that are not.
    fn listed() -> Vec<MenuItem> {
        let mut items = plain(4);
        for item in &mut items[2..] {
            *item = item.clone().under("More");
        }
        items[2].line_above = true;
        items
    }

    fn button(f: &Fixture, id: WidgetId) -> &MenuButton {
        f.tree.get(id).unwrap()
    }

    /// The items that the menu shows now, and `None` for the row of a list or the way back.
    fn showing(f: &Fixture, id: WidgetId) -> Vec<Option<usize>> {
        let rows = button(f, id).rows();
        rows.map(|row| (row.kind == RowKind::Item).then_some(row.item))
            .collect()
    }

    #[test]
    fn a_list_opens_by_keyboard_and_keeps_the_index_of_each_item() {
        let (mut f, id) = opened_at(PLACE, listed());
        assert_eq!(showing(&f, id), [Some(0), Some(1), None]);
        f.key(Key::End, NONE);
        f.key(Key::Enter, NONE);
        f.layout();
        assert!(button(&f, id).is_open());
        assert_eq!(showing(&f, id), [None, Some(2), Some(3)]);
        f.key(Key::Down, NONE);
        let outcome = f.key(Key::Enter, NONE);
        assert_eq!(actions(outcome), [Action::Chosen(3)]);
        assert!(!button(&f, id).is_open());
    }

    #[test]
    fn left_and_the_first_row_go_back_from_a_list() {
        let (mut f, id) = opened_at(PLACE, listed());
        for back in [Key::Left, Key::Enter] {
            f.key(Key::End, NONE);
            f.key(Key::Right, NONE);
            f.layout();
            assert_eq!(showing(&f, id), [None, Some(2), Some(3)]);
            if back == Key::Enter {
                f.key(Key::Home, NONE);
            }
            f.key(back, NONE);
            f.layout();
            assert_eq!(showing(&f, id), [Some(0), Some(1), None]);
            assert!(button(&f, id).is_open());
        }
        f.key(Key::Escape, NONE);
        assert!(!button(&f, id).is_open());
    }

    #[test]
    fn a_choice_in_a_list_shows_on_the_button_and_opens_at_the_list() {
        let mut f = Fixture::new();
        let id = f.add(MenuButton::choice("Size", listed(), Some(3)));
        f.layout();
        assert_eq!(button(&f, id).face_text(), "Item 3");
        f.focus(id);
        f.key(Key::Enter, NONE);
        f.layout();
        // Its list is lit, and opens at it.
        f.key(Key::Enter, NONE);
        f.layout();
        assert_eq!(showing(&f, id), [None, Some(2), Some(3)]);
        let outcome = f.key(Key::Enter, NONE);
        assert_eq!(actions(outcome), [Action::Chosen(3)]);
    }

    fn output() -> MenuButton {
        MenuButton::choice("Sound output", plain(3), Some(1))
            .icon(Icon::Speaker)
            .width(216.0)
    }

    /// The button alone, with this much room, and what it draws.
    fn drawn(widget: MenuButton, room: f32) -> (Fixture, WidgetId, Vec<Primitive>) {
        let mut f = Fixture::new();
        // The column leaves 24 points at each side.
        f.size = Size::new(room + 48.0, 420.0);
        let id = f.add(widget);
        let items = painted(&f).items().map(|(item, _)| item.clone()).collect();
        (f, id, items)
    }

    fn layouts(items: &[Primitive]) -> Vec<&TextLayout> {
        let texts = items.iter().filter_map(|item| match item {
            Primitive::Text { layout, .. } => Some(layout),
            _ => None,
        });
        texts.collect()
    }

    fn triangles(items: &[Primitive]) -> usize {
        let is_one = |item: &&Primitive| matches!(item, Primitive::Triangle { .. });
        items.iter().filter(is_one).count()
    }

    /// Where the lines of the icon are.
    fn icon_lines(items: &[Primitive]) -> Vec<[f32; 2]> {
        let ends = items.iter().filter_map(|item| match item {
            Primitive::Line { from, to, .. } => Some([*from, *to]),
            _ => None,
        });
        ends.flatten().collect()
    }

    #[test]
    fn an_icon_goes_before_the_text_where_there_is_room() {
        let (f, id, items) = drawn(output(), 640.0);
        let rect = f.tree.rect(id);
        assert_eq!(rect.w, 216.0);
        let lines = icon_lines(&items);
        assert!(!lines.is_empty());
        let [text] = layouts(&items)[..] else {
            panic!("one text: {items:?}")
        };
        let left = items.iter().find_map(|item| match item {
            Primitive::Text { origin, .. } => Some(origin[0]),
            _ => None,
        });
        let left = left.unwrap();
        assert!(
            lines
                .iter()
                .all(|point| point[0] > rect.x && point[0] < left)
        );
        assert!(left + text.width() <= rect.x + rect.w);
        assert_eq!(triangles(&items), 1, "the arrow");
    }

    #[test]
    fn with_less_room_only_the_icon_shows_in_the_middle() {
        let (f, id, items) = drawn(output(), 28.0);
        let rect = f.tree.rect(id);
        assert_eq!(rect.w, 28.0);
        assert!(layouts(&items).is_empty());
        assert_eq!(triangles(&items), 0);
        let middle = rect.x + rect.w / 2.0;
        let lines = icon_lines(&items);
        assert!(lines.iter().all(|point| (point[0] - middle).abs() <= 8.0));
        let help = menu(&f, id).help().expect("an icon needs its name");
        assert_eq!(help.name, "Sound output");
    }

    #[test]
    fn a_face_replaces_the_chosen_items_text() {
        let width = |widget: MenuButton| {
            let (_, _, items) = drawn(widget, 640.0);
            layouts(&items)[0].width()
        };
        let mut long = output();
        long.set_face("A much longer name");
        assert_eq!(long.face(), Some("A much longer name"));
        assert!(width(long) > width(output()));
        // Nor is it lost when the items change.
        let mut kept = output();
        kept.set_face("A much longer name");
        kept.set_items(plain(2));
        kept.set_chosen(Some(0));
        assert!(width(kept) > width(output()));
    }

    #[test]
    fn a_face_that_is_too_long_ends_with_dots() {
        let mut widget = output();
        widget.set_face("A very long name of some headphones that goes on and on");
        let (f, id, items) = drawn(widget, 640.0);
        let rect = f.tree.rect(id);
        let text = layouts(&items)[0];
        // The arrow and both paddings still fit beside it.
        assert!(text.width() <= rect.w - SIZE - ICON_GAP - ARROW_GAP - ARROW - 2.0 * look::PADDING);
    }

    fn menu(f: &Fixture, id: WidgetId) -> &MenuButton {
        f.tree.get(id).expect("this is a menu button")
    }

    #[test]
    fn a_faint_list_still_opens() {
        let mut f = Fixture::new();
        f.size = Size::new(640.0, 420.0);
        let id = f.add(MenuButton::choice("List", plain(2), Some(0)));
        let theme = Theme::Charcoal;
        assert_eq!(f.inks(), [theme.text()]);
        let set = |f: &mut Fixture, faint| {
            let list = f.tree.get_mut::<MenuButton>(id).unwrap();
            list.set_faint(faint)
        };
        assert!(set(&mut f, true));
        assert!(!set(&mut f, true));
        assert_eq!(f.inks(), [theme.faint_text()]);
        let point = f.at(id, 0.5, 0.5);
        click(&mut f, point);
        assert!(is_open(&f, id));
    }

    fn is_open(f: &Fixture, id: WidgetId) -> bool {
        let open = menu(f, id).is_open();
        assert_eq!(f.tree.popup().map(|(id, _)| id), open.then_some(id));
        open
    }

    fn click(f: &mut Fixture, point: [f32; 2]) -> Outcome {
        let pressed = f.down(point, 1, NONE);
        assert_eq!(actions(pressed), []);
        f.up(point)
    }

    /// A button with an open menu, opened with the mouse.
    fn opened(widget: MenuButton) -> (Fixture, WidgetId) {
        let mut f = Fixture::new();
        f.size = Size::new(640.0, 420.0);
        let id = f.add(widget);
        let point = f.at(id, 0.5, 0.5);
        click(&mut f, point);
        assert!(is_open(&f, id));
        (f, id)
    }

    /// The middle of an item's row in the window.
    fn row(f: &Fixture, id: WidgetId, index: usize) -> [f32; 2] {
        let (_, area) = f.tree.popup().expect("the menu is open");
        let menu = menu(f, id);
        let row = menu.rows().nth(index).expect("the item exists");
        let top = row.top;
        let y = area.y + INSET + top + ROW / 2.0 - menu.scroll_in(room(area));
        [area.x + area.w / 2.0, y]
    }

    fn point_at(f: &mut Fixture, point: [f32; 2]) -> Outcome {
        f.send(Event::PointerMove { point })
    }

    fn wheel(f: &mut Fixture, point: [f32; 2], y: f32) -> Outcome {
        let delta = [0.0, y];
        f.send(Event::Scroll { point, delta })
    }

    fn painted(f: &Fixture) -> Scene {
        let mut scene = Scene::default();
        f.tree.paint(&mut scene);
        assert_finite(&scene);
        scene
    }

    /// The areas drawn in one colour.
    fn filled(f: &Fixture, color: Color) -> Vec<Rect> {
        let scene = painted(f);
        let quads = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad { rect, fill, .. } if *fill == color => Some(*rect),
            _ => None,
        });
        quads.collect()
    }

    /// What is highlighted, after checking that it is drawn that way.
    fn highlighted(f: &Fixture, id: WidgetId) -> Option<usize> {
        let index = menu(f, id).highlighted;
        let drawn = filled(f, Theme::Charcoal.selection());
        assert_eq!(drawn.len(), usize::from(index.is_some()));
        if let Some(index) = index {
            assert!(drawn[0].contains(row(f, id, index)));
        }
        index
    }

    /// The heights of the ticks that are drawn, and where the first label starts.
    fn ticks(f: &Fixture) -> (Vec<f32>, f32) {
        let scene = painted(f);
        let (_, area) = f.tree.popup().expect("the menu is open");
        let mut ticks: Vec<f32> = Vec::new();
        let mut label = f32::MAX;
        for (item, _) in scene.items() {
            match item {
                // Both lines of a tick start from its corner.
                Primitive::Line { from, .. } if area.contains(*from) => ticks.push(from[1]),
                Primitive::Text { origin, .. } if area.contains(*origin) => {
                    label = label.min(origin[0] - area.x);
                }
                _ => {}
            }
        }
        ticks.dedup();
        (ticks, label)
    }

    /// Where each text on the button is, and its colour.
    fn texts(f: &Fixture) -> Vec<(Rect, Rect, Color)> {
        let scene = painted(f);
        let texts = scene.items().filter_map(|(item, clip)| match item {
            Primitive::Text {
                layout,
                origin: [x, y],
                color,
            } => Some((
                Rect::new(*x, *y, layout.width(), layout.height()),
                clip,
                *color,
            )),
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn a_note_is_fainter_and_only_the_label_is_cut() {
        let theme = Theme::Charcoal;
        let mut button = MenuButton::new("A song", plain(2));
        button.set_note("(edited)");
        assert_eq!(button.shown(), ["A song", "(edited)"]);
        let (mut f, id) = Fixture::with(button);
        let texts_now = texts(&f);
        let [(label, _, ink), (note, clip, faint)] = texts_now[..] else {
            panic!("{texts_now:?}");
        };
        assert_eq!((ink, faint), (theme.text(), theme.faint_text()));
        assert_eq!(note.x, label.x + label.w + NOTE_GAP);
        let right = |rect: Rect| rect.x + rect.w;
        assert!(right(note) <= right(clip));
        let whole = f.tree.rect(id);
        assert!((right(note) + ARROW_GAP + ARROW + look::PADDING - right(whole)).abs() < 0.01);

        // With less room, the label gives way.
        let button = f.tree.get_mut::<MenuButton>(id).unwrap();
        button.set_label("A song with a much longer name");
        button.width = Some(130.0);
        f.layout();
        let texts_now = texts(&f);
        let [(label, cut, _), (note, clip, _)] = texts_now[..] else {
            panic!("{texts_now:?}");
        };
        assert!(right(label) > right(cut), "some of the label is hidden");
        assert!(right(cut) <= note.x);
        assert!(note.x >= clip.x && right(note) <= right(clip));

        // Text of the width that it says there is room for is whole.
        let mut text = TextSystem::default();
        let button = f.tree.get_mut::<MenuButton>(id).unwrap();
        let room = button.label_room(130.0, &mut text);
        assert!((room - cut.w).abs() < 0.01);
        button.set_note("");
        assert!(button.label_room(130.0, &mut text) > room + note.w);
        f.layout();
        assert_eq!(texts(&f).len(), 1);
    }

    #[test]
    fn an_item_can_have_a_tick() {
        let (f, _) = opened(MenuButton::new("Add", plain(3)));
        let (drawn, plain_label) = ticks(&f);
        assert_eq!(drawn, []);
        let mut items = plain(3);
        items[1] = items[1].clone().ticked(true);
        items[2] = items[2].clone().ticked(false);
        let (mut f, id) = opened(MenuButton::new("Add", items));
        let (drawn, label) = ticks(&f);
        assert_eq!(drawn.len(), 1);
        assert!((drawn[0] - row(&f, id, 1)[1]).abs() < ROW / 2.0);
        assert_eq!(label, plain_label + TICK + TICK_GAP, "labels make room");
        // A tick is only a mark. The program decides when it moves.
        let point = row(&f, id, 2);
        assert_eq!(actions(click(&mut f, point)), [Action::Chosen(2)]);
        assert_eq!(menu(&f, id).chosen(), None);
        assert!(menu(&f, id).items()[1].ticked && !menu(&f, id).items()[2].ticked);
    }

    #[test]
    fn it_has_a_box_only_under_the_pointer_or_while_open() {
        for theme in Theme::ALL {
            let word = || MenuButton::choice("Grid", plain(3), Some(1));
            let icon = || MenuButton::new("More", plain(3)).icon_only(Icon::More);
            for (button, rest) in [(word(), theme.text()), (icon(), theme.faint_text())] {
                let is_icon = button.icon.is_some();
                let (mut f, id) = Fixture::with(button);
                f.tree.set_theme(theme);
                f.clear_focus();
                // The dots of the icon, or else the words.
                let ink = |f: &Fixture| {
                    if !is_icon {
                        return f.inks()[0];
                    }
                    let dot = f.painted().into_iter().find_map(|item| match item {
                        Primitive::Quad { rect, fill, .. } if rect.w < 5.0 => Some(fill),
                        _ => None,
                    });
                    dot.unwrap()
                };
                assert_eq!((f.box_of(id), ink(&f)), (None, rest));
                let point = f.at(id, 0.5, 0.5);
                point_at(&mut f, point);
                let hovered = Some(theme.control_hovered());
                assert_eq!((f.box_of(id), ink(&f)), (hovered, theme.text()));
                click(&mut f, point);
                let open = Some(theme.control_pressed());
                assert_eq!((f.box_of(id), ink(&f)), (open, theme.text()));
                f.key(Key::Escape, NONE);
                f.send(Event::PointerLeave);
                assert_eq!((f.box_of(id), ink(&f)), (None, rest));
            }
        }
    }

    #[test]
    fn the_triangle_follows_the_word_and_nothing_else_moves() {
        // The right edge of the word, and the left and right edges of the triangle.
        let look = |f: &Fixture| {
            let mut word = 0.0;
            let mut triangle = [0.0; 2];
            for item in f.painted() {
                match item {
                    Primitive::Text { layout, origin, .. } => word = origin[0] + layout.width(),
                    Primitive::Triangle { corners, .. } => {
                        triangle = [corners[0][0], corners[1][0]]
                    }
                    _ => {}
                }
            }
            (word, triangle)
        };
        let items =
            || ["Off", "Triangle", "A name that is much too long to fit"].map(MenuItem::new);
        for width in [120.0, 220.0] {
            let menu = |i| MenuButton::choice("Wave", items().into(), Some(i)).width(width);
            for index in 0..3 {
                let (mut f, id) = Fixture::with(menu(index));
                f.clear_focus();
                let area = f.tree.rect(id);
                assert_eq!(area.w, width, "the area to press");
                let (word, [left, right]) = look(&f);
                // The triangle's corners are rounded by one point.
                if index < 2 {
                    assert!(
                        (left - word - ARROW_GAP - 1.0).abs() < 0.01,
                        "{left} {word}"
                    );
                } else {
                    let end = area.x + area.w - look::PADDING - 1.0;
                    assert!(word > left, "it is shortened");
                    assert!((right - end).abs() < 0.01, "{right}");
                }
                // The box does not move it.
                f.move_to(f.at(id, 0.5, 0.5));
                assert!(f.box_of(id).is_some());
                assert_eq!(look(&f), (word, [left, right]));
                f.focus(id);
                assert_eq!(look(&f), (word, [left, right]));
                // Nor does a press far from the word miss it.
                click(&mut f, [area.x + area.w - 2.0, area.y + 12.0]);
                assert!(is_open(&f, id));
            }
        }
    }

    #[test]
    fn an_open_menu_has_a_soft_shadow_below_it() {
        for theme in Theme::ALL {
            let (mut f, _) = opened(MenuButton::new("Add", plain(3)));
            f.tree.set_theme(theme);
            let (_, menu) = f.tree.popup().unwrap();
            let painted = f.painted();
            let is_shadow = |item: &Primitive| matches!(item, Primitive::Shadow { .. });
            let place = painted.iter().position(is_shadow).unwrap();
            let Primitive::Shadow {
                rect, blur, color, ..
            } = painted[place]
            else {
                unreachable!()
            };
            assert_eq!(rect, Rect::new(menu.x, menu.y + 8.0, menu.w, menu.h));
            assert_eq!((blur, color), (24.0, theme.shadow()));
            // The menu is drawn just after it.
            assert!(matches!(painted[place + 1], Primitive::Quad { rect, .. } if rect == menu));
            let (f, _) = Fixture::with(MenuButton::new("Add", plain(3)));
            assert!(!f.painted().iter().any(is_shadow));
        }
    }

    // The mouse.

    #[test]
    fn a_press_opens_it_and_another_closes_it() {
        let mut f = Fixture::new();
        let id = f.add(MenuButton::new("Add", plain(3)));
        let point = f.at(id, 0.5, 0.5);
        assert!(f.down(point, 1, NONE).redraw);
        assert!(is_open(&f, id));
        assert_eq!(f.tree.focused(), Some(id));
        assert_eq!(actions(f.up(point)), []);
        assert!(is_open(&f, id));
        assert!(f.down(point, 1, NONE).redraw);
        assert!(!is_open(&f, id));
        f.up(point);
        assert!(!is_open(&f, id));
    }

    #[test]
    fn the_pointer_highlights_what_can_be_chosen() {
        let (mut f, id) = opened(MenuButton::new("Add", mixed()));
        let [x, line] = row(&f, id, 3);
        let line = [x, line - (ROW + LINE) / 2.0];
        let on_button = f.at(id, 0.5, 0.5);
        for (point, expected) in [
            (row(&f, id, 1), Some(1)),
            (row(&f, id, 2), None),
            (row(&f, id, 4), Some(4)),
            (line, None),
            (row(&f, id, 3), Some(3)),
            (on_button, None),
            (row(&f, id, 3), Some(3)),
            ([639.0, 419.0], None),
        ] {
            assert!(point_at(&mut f, point).used);
            assert_eq!(highlighted(&f, id), expected, "{point:?}");
        }
        let point = row(&f, id, 1);
        point_at(&mut f, point);
        assert!(f.send(Event::PointerLeave).redraw);
        assert_eq!(highlighted(&f, id), None);
        assert!(is_open(&f, id));
    }

    #[test]
    fn releasing_on_an_item_chooses_it() {
        let (mut f, id) = opened(MenuButton::choice("Grid", mixed(), Some(3)));
        for (index, drag) in [(4, false), (4, false), (1, true), (1, true)] {
            if !menu(&f, id).is_open() {
                f.down(f.at(id, 0.5, 0.5), 1, NONE);
                if !drag {
                    f.up(f.at(id, 0.5, 0.5));
                }
            }
            let point = row(&f, id, index);
            let outcome = if drag {
                f.up(point)
            } else {
                click(&mut f, point)
            };
            assert_eq!(outcome.actions, [(id, Action::Chosen(index))]);
            assert!(!is_open(&f, id));
            assert_eq!(menu(&f, id).chosen(), Some(index));
            assert_eq!(f.tree.focused(), Some(id));
        }
    }

    #[test]
    fn releasing_on_a_disabled_item_or_separator_does_nothing() {
        let (mut f, id) = opened(MenuButton::new("Add", mixed()));
        let [x, y] = row(&f, id, 3);
        for point in [
            row(&f, id, 0),
            row(&f, id, 2),
            row(&f, id, 5),
            [x, y - (ROW + LINE) / 2.0],
        ] {
            let outcome = click(&mut f, point);
            assert_eq!(outcome.actions, []);
            assert!(outcome.used && is_open(&f, id));
        }
    }

    #[test]
    fn a_press_outside_closes_it_and_reaches_nothing_else() {
        for under in 0..4 {
            let mut f = Fixture::new();
            let id = f.add(MenuButton::new("Add", plain(3)));
            let slider = f.add(Slider::new("Volume", "", 0.0..=1.0, 0.1, 0.0));
            let tracks = (0..20).map(|i| format!("Track {i}")).collect();
            let list = f.add(List::new("Tracks", tracks, 4));
            let others = [
                f.add(Button::new("Play")),
                slider,
                list,
                f.add(Panel {
                    width: Some(200.0),
                    ..Panel::default()
                }),
            ];
            f.focus(id);
            f.key(Key::Enter, NONE);
            let (_, area) = f.tree.popup().unwrap();
            let point = f.at(others[under], 0.9, 0.7);
            assert!(!area.contains(point) && is_open(&f, id));

            let scrolled = wheel(&mut f, point, 30.0);
            assert!(scrolled.used && scrolled.actions.is_empty());
            let moved = Event::PointerMove {
                point: [point[0] - 5.0, point[1]],
            };
            for event in [
                Event::PointerDown {
                    point,
                    clicks: 1,
                    modifiers: NONE,
                },
                moved,
                Event::PointerUp { point },
            ] {
                let outcome = f.send(event);
                assert!(outcome.used);
                assert_eq!(outcome.actions, [], "under: {under}");
                assert!(!is_open(&f, id));
            }
            assert_eq!(f.tree.focused(), Some(id));
            assert_eq!(f.panel(others[3]).events, []);
            assert_eq!(f.tree.get::<List>(list).unwrap().selected(), None);

            // The next press is an ordinary one.
            f.down(point, 1, NONE);
            assert_eq!(f.tree.focused(), Some(others[under]));
        }
    }

    #[test]
    fn a_release_outside_closes_it() {
        let mut f = Fixture::new();
        let id = f.add(MenuButton::new("Add", plain(3)));
        f.down(f.at(id, 0.5, 0.5), 1, NONE);
        assert!(is_open(&f, id));
        let released = f.up([299.0, 599.0]);
        assert!(released.redraw && released.actions.is_empty());
        assert!(!is_open(&f, id));
    }

    // The keyboard.

    #[test]
    fn keys_open_it_at_the_chosen_item_or_the_first() {
        for key in [Key::Enter, Key::Space, Key::Down, Key::Up] {
            for (chosen, expected) in [(None, 1), (Some(4), 4), (Some(5), 1)] {
                let (mut f, id) = Fixture::with(MenuButton::choice("Grid", mixed(), chosen));
                assert!(!f.key(key, COMMAND).used);
                assert!(!is_open(&f, id));
                let outcome = f.key(key, NONE);
                assert!(outcome.used && outcome.redraw && outcome.actions.is_empty());
                assert!(is_open(&f, id));
                assert_eq!(highlighted(&f, id), Some(expected), "{key:?} {chosen:?}");
            }
        }
        let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
        for key in [Key::Escape, Key::Home, Key::Character('a')] {
            assert!(!f.key(key, NONE).used);
        }
        assert!(!is_open(&f, id));
    }

    #[test]
    fn the_mouse_opens_it_with_only_the_chosen_item_highlighted() {
        for (chosen, expected) in [(None, None), (Some(4), Some(4)), (Some(5), None)] {
            let (f, id) = opened(MenuButton::choice("Grid", mixed(), chosen));
            assert_eq!(highlighted(&f, id), expected);
        }
    }

    #[test]
    fn keys_skip_disabled_items_and_stop_at_the_ends() {
        let (mut f, id) = Fixture::with(MenuButton::new("Add", mixed()));
        f.key(Key::Enter, NONE);
        for (key, expected) in [
            (Key::Up, 1),
            (Key::Down, 3),
            (Key::Down, 4),
            (Key::Down, 4),
            (Key::Up, 3),
            (Key::Home, 1),
            (Key::End, 4),
            (Key::PageUp, 1),
            (Key::PageUp, 1),
            (Key::PageDown, 4),
            (Key::PageDown, 4),
        ] {
            let outcome = f.key(key, NONE);
            assert!(outcome.used && outcome.actions.is_empty());
            assert_eq!(highlighted(&f, id), Some(expected), "{key:?}");
        }
    }

    #[test]
    fn keys_start_from_an_end_if_nothing_is_highlighted() {
        for (key, expected) in [
            (Key::Down, 1),
            (Key::PageDown, 1),
            (Key::Up, 4),
            (Key::PageUp, 4),
        ] {
            let (mut f, id) = opened(MenuButton::new("Add", mixed()));
            f.key(key, NONE);
            assert_eq!(highlighted(&f, id), Some(expected));
        }
    }

    fn with_level() -> MenuButton {
        MenuButton::new("Add", plain(3)).level("Level", 2.0, 1.0)
    }

    /// The level in percent, after checking that it can be drawn.
    fn level(f: &Fixture, id: WidgetId) -> f64 {
        painted(f);
        (menu(f, id).level.as_ref().unwrap().value * 100.0).round()
    }

    /// A point on the level's row, this far along its track.
    fn on_track(f: &Fixture, id: WidgetId, along: f32) -> [f32; 2] {
        let (_, area) = f.tree.popup().expect("the menu is open");
        let menu = menu(f, id);
        let top = menu.level_top().expect("it has a level");
        let x = area.x + Level::track(area.w) + KNOB / 2.0 + along * (LEVEL_TRACK - KNOB);
        [
            x,
            area.y + INSET + top + ROW / 2.0 - menu.scroll_in(room(area)),
        ]
    }

    #[test]
    fn dragging_the_level_changes_it_and_leaves_the_menu_open() {
        let (mut f, id) = opened(with_level());
        assert_eq!(level(&f, id), 100.0);
        let changed = |to: f64| vec![(id, Action::ValueChanged(to))];
        let point = on_track(&f, id, 0.75);
        assert_eq!(f.down(point, 1, NONE).actions, changed(1.5));
        assert_eq!(level(&f, id), 150.0);
        // Less than a step is no change.
        let near = [point[0] + 0.5, point[1]];
        assert_eq!(point_at(&mut f, near).actions, []);
        // Past either end, and over an item, which must not be chosen.
        let [_, over_item] = row(&f, id, 1);
        let far = [point[0] + 500.0, over_item];
        assert_eq!(point_at(&mut f, far).actions, changed(2.0));
        let left = [on_track(&f, id, 0.0)[0] - 40.0, over_item];
        assert_eq!(point_at(&mut f, left).actions, changed(0.0));
        assert_eq!(f.up(left).actions, []);
        assert!(is_open(&f, id));
        // Once it is let go, moving over it changes nothing.
        let half = on_track(&f, id, 0.5);
        assert_eq!(point_at(&mut f, half).actions, []);
        // The items still work.
        let item = row(&f, id, 2);
        f.down(item, 1, NONE);
        assert_eq!(f.up(item).actions, [(id, Action::Chosen(2))]);
        assert!(!is_open(&f, id));
    }

    #[test]
    fn keys_reach_the_level_and_change_it() {
        let (mut f, id) = Fixture::with(with_level());
        f.key(Key::Enter, NONE);
        assert_eq!(f.key(Key::Left, NONE).actions, [], "an item is highlighted");
        f.key(Key::End, NONE);
        assert_eq!(menu(&f, id).highlighted, Some(3));
        let mut values = Vec::new();
        for key in [Key::Left, Key::Left, Key::Right] {
            let outcome = f.key(key, NONE);
            let [(from, Action::ValueChanged(value))] = outcome.actions[..] else {
                panic!("{:?}", outcome.actions);
            };
            assert_eq!(from, id);
            values.push((value * 100.0).round());
        }
        assert_eq!(values, [95.0, 90.0, 95.0]);
        for key in [Key::Enter, Key::Space] {
            assert_eq!(f.key(key, NONE).actions, []);
            assert!(is_open(&f, id));
        }
        for _ in 0..50 {
            f.key(Key::Right, NONE);
        }
        assert_eq!(level(&f, id), 200.0);
        f.key(Key::Up, NONE);
        assert_eq!(highlighted(&f, id), Some(2));
        f.key(Key::Escape, NONE);
        assert!(!is_open(&f, id));
    }

    #[test]
    fn a_menu_can_do_without_its_arrow() {
        let (f, _) = Fixture::with(MenuButton::new("More", Vec::new()).without_arrow());
        let scene = painted(&f);
        let triangles = scene
            .items()
            .filter(|(item, _)| matches!(item, Primitive::Triangle { .. }));
        assert_eq!(triangles.count(), 0);
    }

    #[test]
    fn a_menu_can_show_only_its_arrow() {
        let (mut f, id) = Fixture::with(with_level().arrow_only().about("What it is for."));
        let rect = f.tree.rect(id);
        assert_eq!((rect.w, rect.h), (16.0, 24.0));
        assert_eq!(texts(&f), []);
        let scene = painted(&f);
        let mut arrows = scene.items().filter_map(|(item, _)| match item {
            Primitive::Triangle { corners, .. } => Some(*corners),
            _ => None,
        });
        let arrow = arrows.next().expect("it has an arrow");
        assert!(arrow.iter().all(|corner| rect.contains(*corner)));
        assert_eq!(menu(&f, id).help().unwrap().name, "Add");
        let point = f.at(id, 0.5, 0.5);
        click(&mut f, point);
        assert!(is_open(&f, id));
    }

    #[test]
    fn a_level_is_in_the_menu_and_scrolls_into_sight() {
        let (mut f, id) = opened(MenuButton::new("Add", plain(30)).level("Level", 2.0, 1.0));
        f.key(Key::End, NONE);
        let (_, area) = f.tree.popup().unwrap();
        assert!(area.contains(on_track(&f, id, 0.5)));
        assert!(menu(&f, id).is_on_level(Some(area), on_track(&f, id, 0.5)));
        painted(&f);
    }

    #[test]
    fn enter_and_space_choose() {
        for key in [Key::Enter, Key::Space] {
            let (mut f, id) = Fixture::with(MenuButton::new("Add", mixed()));
            f.key(Key::Down, NONE);
            f.key(Key::Down, NONE);
            let outcome = f.key(key, NONE);
            assert_eq!(outcome.actions, [(id, Action::Chosen(3))]);
            assert!(outcome.used && !is_open(&f, id));
            assert_eq!(f.tree.focused(), Some(id));
            // A menu of things to do has no lasting choice.
            assert_eq!(menu(&f, id).chosen(), None);
        }
    }

    #[test]
    fn escape_closes_it_and_keeps_the_keyboard() {
        let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
        f.key(Key::Enter, NONE);
        let outcome = f.key(Key::Escape, NONE);
        assert!(outcome.used && outcome.redraw && outcome.actions.is_empty());
        assert!(!is_open(&f, id));
        assert_eq!(f.tree.focused(), Some(id));
    }

    #[test]
    fn tab_closes_it_and_moves_on() {
        let mut f = Fixture::new();
        let before = f.add(Button::new("Before"));
        let id = f.add(MenuButton::new("Add", plain(3)));
        let after = f.add(Button::new("After"));
        for (modifiers, next) in [(NONE, after), (SHIFT, before)] {
            f.focus(id);
            f.key(Key::Enter, NONE);
            assert!(is_open(&f, id));
            assert_eq!(actions(f.key(Key::Tab, modifiers)), []);
            assert!(!is_open(&f, id));
            assert_eq!(f.tree.focused(), Some(next));
        }
    }

    #[test]
    fn it_uses_every_other_key_and_all_text() {
        let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
        f.key(Key::Enter, NONE);
        f.key(Key::Down, NONE);
        for key in [Key::Left, Key::Right, Key::Delete, Key::Character('z')] {
            assert!(f.key(key, NONE).used);
        }
        for key in [
            Key::Character('z'),
            Key::Enter,
            Key::Space,
            Key::Escape,
            Key::Tab,
            Key::Home,
        ] {
            let outcome = f.key(key, COMMAND);
            assert!(outcome.used && outcome.actions.is_empty(), "{key:?}");
        }
        assert!(f.send(Event::Text(" ".into())).used);
        assert!(is_open(&f, id));
        assert_eq!(highlighted(&f, id), Some(1));
        assert_eq!(f.tree.focused(), Some(id));
    }

    #[test]
    fn a_held_key_does_not_choose_or_open() {
        for key in [Key::Enter, Key::Space] {
            let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
            let held = Event::KeyDown {
                key,
                modifiers: NONE,
                repeat: true,
            };
            assert!(f.send(held.clone()).used);
            assert!(!is_open(&f, id));
            f.key(key, NONE);
            let outcome = f.send(held);
            assert!(outcome.used && outcome.actions.is_empty());
            assert!(is_open(&f, id));
        }
    }

    // Scrolling.

    /// A long menu near the top of the smallest window.
    fn long(chosen: Option<usize>) -> (Fixture, WidgetId) {
        let mut f = Fixture::new();
        f.size = Size::new(640.0, 420.0);
        let id = f.add(MenuButton::choice("Grid", plain(40), chosen));
        f.focus(id);
        f.key(Key::Enter, NONE);
        (f, id)
    }

    /// The highlighted row is wholly inside the menu.
    fn assert_in_view(f: &Fixture, id: WidgetId, index: usize) {
        assert_eq!(highlighted(f, id), Some(index));
        let (_, area) = f.tree.popup().unwrap();
        let drawn = filled(f, Theme::Charcoal.selection())[0];
        assert_eq!(drawn.intersect(area), drawn, "{index}");
    }

    #[test]
    fn keys_reach_every_item_of_a_long_menu() {
        let (mut f, id) = long(None);
        for index in 0..40 {
            assert_in_view(&f, id, index);
            f.key(Key::Down, NONE);
        }
        for index in (0..40).rev() {
            assert_in_view(&f, id, index);
            f.key(Key::Up, NONE);
        }
        f.key(Key::End, NONE);
        assert_in_view(&f, id, 39);
        f.key(Key::Home, NONE);
        assert_in_view(&f, id, 0);
        let mut last = 0;
        for _ in 0..4 {
            f.key(Key::PageDown, NONE);
            let now = highlighted(&f, id).unwrap();
            assert_in_view(&f, id, now);
            assert!(now == 39 || now > last + 5, "{last} to {now}");
            last = now;
        }
        assert_eq!(last, 39);
    }

    #[test]
    fn the_wheel_reaches_every_item_of_a_long_menu() {
        let (mut f, id) = long(None);
        let (_, area) = f.tree.popup().unwrap();
        let mut reached = std::collections::BTreeSet::new();
        // Whatever passes under the top row, and then under the bottom one.
        for y in [area.y + INSET + 1.0, area.y + area.h - INSET - 1.0] {
            let point = [area.x + 20.0, y];
            wheel(&mut f, point, -9999.0);
            for _ in 0..40 {
                reached.extend(highlighted(&f, id));
                assert!(wheel(&mut f, point, ROW).used);
            }
        }
        assert!(reached.into_iter().eq(0..40));
        // At the end, nothing moves, but nothing else may scroll either.
        let end = wheel(&mut f, [area.x + 20.0, area.y + 50.0], 9999.0);
        assert!(end.used);
        let end = wheel(&mut f, [area.x + 20.0, area.y + 50.0], 10.0);
        assert!(end.used && !end.redraw);
    }

    #[test]
    fn a_menu_opens_with_its_chosen_item_in_view() {
        let (f, id) = long(Some(30));
        assert_in_view(&f, id, 30);
        let (f, id) = opened(MenuButton::choice("Grid", plain(40), Some(30)));
        assert_in_view(&f, id, 30);
    }

    #[test]
    fn moving_the_pointer_never_scrolls() {
        let (mut f, id) = long(Some(30));
        let point = row(&f, id, 28);
        point_at(&mut f, point);
        assert_eq!(highlighted(&f, id), Some(28));
        assert_eq!(row(&f, id, 28), point);
    }

    // Closing, and awkward cases.

    #[test]
    fn it_closes_when_it_loses_the_keyboard_or_the_window_does() {
        for cancelled in [false, true] {
            let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
            f.key(Key::Enter, NONE);
            let outcome = if cancelled {
                f.send(Event::PointerCancel)
            } else {
                let outcome = f.clear_focus();
                f.layout();
                outcome
            };
            assert!(outcome.redraw && outcome.actions.is_empty());
            assert!(!is_open(&f, id));
            // An ordinary press opens it again.
            f.down(f.at(id, 0.5, 0.5), 1, NONE);
            assert!(is_open(&f, id));
        }
    }

    #[test]
    fn a_press_before_the_next_layout_only_opens_it_on_the_button() {
        for on_button in [false, true] {
            let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
            f.key(Key::Enter, NONE);
            let item = row(&f, id, 1);
            let point = if on_button { f.at(id, 0.5, 0.5) } else { item };
            let escape = Event::KeyDown {
                key: Key::Escape,
                modifiers: NONE,
                repeat: false,
            };
            f.send_early(&escape);
            assert!(f.tree.popup().is_some(), "there was no layout yet");
            assert_eq!(actions(f.down(point, 1, NONE)), []);
            assert_eq!(is_open(&f, id), on_button);
        }
    }

    #[test]
    fn a_press_after_a_missed_release_does_not_open_it_again() {
        let mut f = Fixture::new();
        let id = f.add(MenuButton::new("Add", plain(3)));
        let point = f.at(id, 0.5, 0.5);
        f.down(point, 1, NONE);
        assert!(is_open(&f, id));
        f.down(point, 1, NONE);
        assert!(!is_open(&f, id));
        f.up(point);
        assert!(!is_open(&f, id));
        f.down(point, 1, NONE);
        assert!(is_open(&f, id));
    }

    #[test]
    fn replacing_the_items_of_an_open_menu_keeps_it_open() {
        let (mut f, id) = opened(MenuButton::choice("Output", plain(3), Some(1)));
        let point = row(&f, id, 1);
        f.down(point, 1, NONE);
        let button = f.tree.get_mut::<MenuButton>(id).unwrap();
        button.set_items(vec![MenuItem::new("Speakers"), MenuItem::new("Display")]);
        assert_eq!((button.chosen(), button.items().len()), (None, 2));
        // Drawing before the next layout must not fail either.
        painted(&f);
        f.layout();
        assert!(is_open(&f, id));
        assert_eq!(highlighted(&f, id), None);
        assert_eq!(actions(f.key(Key::Enter, NONE)), []);
        assert_eq!(actions(f.up(point)), []);
        assert!(is_open(&f, id));
        // A new click is meant for what is there now.
        assert_eq!(actions(click(&mut f, point)), [Action::Chosen(1)]);

        let (mut f, id) = opened(MenuButton::new("Output", plain(3)));
        f.tree.get_mut::<MenuButton>(id).unwrap().set_items(vec![]);
        f.layout();
        assert!(!is_open(&f, id));
    }

    #[test]
    fn a_menu_without_items_does_not_open() {
        let (mut f, id) = Fixture::with(MenuButton::new("Add", vec![]));
        assert!(f.key(Key::Space, NONE).used);
        let point = f.at(id, 0.5, 0.5);
        click(&mut f, point);
        assert!(!is_open(&f, id));
    }

    #[test]
    fn nothing_can_be_chosen_if_everything_is_disabled() {
        let items = plain(3).into_iter().map(MenuItem::disabled).collect();
        let (mut f, id) = Fixture::with(MenuButton::new("Add", items));
        f.key(Key::Enter, NONE);
        assert!(is_open(&f, id));
        for key in [Key::Down, Key::End, Key::PageUp, Key::Enter] {
            let outcome = f.key(key, NONE);
            assert!(outcome.used && outcome.actions.is_empty());
            assert_eq!(highlighted(&f, id), None);
        }
        let point = row(&f, id, 1);
        assert_eq!(actions(click(&mut f, point)), []);
        assert!(is_open(&f, id));
    }

    #[test]
    fn a_hidden_or_removed_button_takes_its_menu_with_it() {
        for removed in [false, true] {
            let mut f = Fixture::new();
            let parent = f.add(Panel::default());
            let id = f.add_to(parent, MenuButton::new("Add", plain(3)));
            f.focus(id);
            f.key(Key::Enter, NONE);
            assert!(is_open(&f, id));
            if removed {
                let _ = f.remove(id);
            } else {
                f.panel(parent).hidden = vec![id];
                f.layout();
            }
            assert_eq!(f.tree.popup(), None);
            assert_eq!(filled(&f, Theme::Charcoal.control()), []);
            if !removed {
                point_at(&mut f, [1.0, 1.0]);
                f.panel(parent).hidden.clear();
                f.layout();
                assert!(!is_open(&f, id), "it does not come back open");
            }
        }
    }

    // Everything else.

    #[test]
    fn the_program_can_change_the_choice() {
        let (mut f, id) = Fixture::with(MenuButton::choice("Grid", plain(3), Some(9)));
        assert_eq!(menu(&f, id).chosen(), None);
        let button = f.tree.get_mut::<MenuButton>(id).unwrap();
        button.set_chosen(Some(2));
        assert_eq!(button.chosen(), Some(2));
        button.set_chosen(Some(3));
        assert_eq!(button.chosen(), None);
    }

    #[test]
    fn the_button_shows_the_choice_at_any_width() {
        let items = || vec![MenuItem::new("A"), MenuItem::new("A much longer choice")];
        let mut f = Fixture::new();
        let ids = [Some(0), Some(1)].map(|i| f.add(MenuButton::choice("Grid", items(), i)));
        assert!(f.tree.rect(ids[0]).w < f.tree.rect(ids[1]).w);
        f.tree
            .get_mut::<MenuButton>(ids[0])
            .unwrap()
            .set_chosen(Some(1));
        f.layout();
        assert_eq!(f.tree.rect(ids[0]).w, f.tree.rect(ids[1]).w);
        for chosen in [None, Some(0), Some(1)] {
            let id = f.add(MenuButton::choice("Grid", items(), chosen).width(90.0));
            assert_eq!(f.tree.rect(id).w, 90.0);
        }
    }

    #[test]
    fn a_menu_is_as_wide_as_its_items_within_limits() {
        let width = |button: MenuButton| {
            let (f, id) = opened(button);
            painted(&f);
            (f.tree.popup().unwrap().1.w, f.tree.rect(id).w)
        };
        let items = |label: &str| vec![MenuItem::new(label), MenuItem::new("B")];
        let (short, button) = width(MenuButton::new("Add", items("A")));
        assert_eq!(short, button);
        let (middle, _) = width(MenuButton::new("Add", items("A track for a synth")));
        assert!(short < middle && middle < MAX_WIDTH);
        let with_keys = vec![MenuItem::new("A track for a synth").shortcut("⌘T")];
        assert!(width(MenuButton::new("Add", with_keys)).0 > middle + SHORTCUT_GAP);
        let long = "A very long label ".repeat(9);
        assert_eq!(width(MenuButton::new("Add", items(&long))).0, MAX_WIDTH);
        assert_eq!(
            width(MenuButton::new("Add", items("A")).width(400.0)).0,
            400.0
        );
    }

    fn count(f: &Fixture, test: impl Fn(&Primitive) -> bool) -> usize {
        painted(f).items().filter(|(item, _)| test(item)).count()
    }

    #[test]
    fn it_draws_a_tick_a_triangle_and_a_scroll_bar() {
        let lines = |f: &Fixture| count(f, |item| matches!(item, Primitive::Line { .. }));
        let (f, _) = opened(MenuButton::choice("Grid", plain(3), Some(1)));
        assert_eq!(lines(&f), 2);
        assert_eq!(filled(&f, Theme::Charcoal.scroll_bar()), []);
        assert_eq!(
            count(&f, |item| matches!(item, Primitive::Triangle { .. })),
            1
        );
        let (f, _) = opened(MenuButton::choice("Grid", plain(3), None));
        assert_eq!(lines(&f), 0);

        let (mut f, _) = long(None);
        let (_, area) = f.tree.popup().unwrap();
        let top = filled(&f, Theme::Charcoal.scroll_bar());
        f.key(Key::End, NONE);
        let bottom = filled(&f, Theme::Charcoal.scroll_bar());
        assert_eq!((top.len(), bottom.len()), (1, 1));
        assert_eq!(top[0].y, area.y + INSET);
        assert!((bottom[0].y + bottom[0].h - (area.y + area.h - INSET)).abs() < 0.01);
    }

    #[test]
    fn drawing_is_finite_in_any_window() {
        for size in [(640.0, 420.0), (100.0, 60.0), (10.0, 10.0), (0.0, 0.0)] {
            let mut f = Fixture::new();
            f.size = Size::new(size.0, size.1);
            let items = mixed().into_iter().map(|item| item.shortcut("⌘Z"));
            let id = f.add(MenuButton::choice("Grid", items.collect(), Some(3)));
            f.focus(id);
            f.key(Key::Enter, NONE);
            for key in [Key::Down, Key::PageDown, Key::PageUp] {
                f.key(key, NONE);
                painted(&f);
            }
            wheel(&mut f, [5.0, 5.0], 7.0);
            painted(&f);
        }
    }

    #[test]
    fn everything_else_carries_on_while_it_is_open() {
        let (mut f, id) = opened(MenuButton::new("Add", plain(3)));
        let other = f.add(Button::new("Play"));
        let point = row(&f, id, 1);
        point_at(&mut f, point);
        let play = f.tree.get_mut::<Button>(other).unwrap();
        *play = Button::new("Play").width(200.0);
        f.layout();
        assert_eq!(f.box_of(other), Some(Theme::Charcoal.control()));
        assert_eq!(f.tree.rect(other).w, 200.0);
        assert!(is_open(&f, id));
        assert_eq!(highlighted(&f, id), Some(1));
        // Moving within one item changes nothing.
        let nearby = [point[0] + 5.0, point[1] + 3.0];
        assert!(!point_at(&mut f, nearby).redraw);
        assert_eq!(highlighted(&f, id), Some(1));
    }

    #[test]
    fn it_describes_itself() {
        let (f, id) = Fixture::with(MenuButton::new("Add", plain(3)));
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::Button);
        assert_eq!(node.label(), Some("Add"));
    }

    #[test]
    fn an_icon_alone_replaces_the_label_and_the_triangle() {
        let icon_menu = || MenuButton::new("More", plain(3)).icon_only(Icon::More);
        let (f, id) = Fixture::with(icon_menu());
        let rect = f.tree.rect(id);
        assert_eq!((rect.w, rect.h), (28.0, 24.0));
        let words =
            |item: &Primitive| matches!(item, Primitive::Text { .. } | Primitive::Triangle { .. });
        assert_eq!(count(&f, words), 0);
        let dots = filled(&f, Theme::Charcoal.faint_text());
        assert_eq!(dots.len(), 3, "three dots");
        let node = f.access(id);
        assert_eq!(node.role(), accesskit::Role::Button);
        assert_eq!(node.label(), Some("More"));
        let (f, id) = Fixture::with(icon_menu().width(24.0));
        assert_eq!(f.tree.rect(id).w, 24.0);
    }

    #[test]
    fn help_shows_for_an_icon_or_an_explanation_but_not_for_an_open_menu() {
        let (mut f, id) = Fixture::with(MenuButton::new("More", plain(3)).icon_only(Icon::More));
        let point = f.at(id, 0.5, 0.5);
        point_at(&mut f, point);
        f.rest();
        assert_eq!(f.help().as_deref(), Some("More"));
        click(&mut f, point);
        assert_eq!(f.help(), None);
        let item = row(&f, id, 1);
        for place in [item, point] {
            point_at(&mut f, place);
            f.rest();
            assert_eq!(f.help(), None);
        }
        for (about, help) in [("", None), ("Adds.", Some("Add Adds."))] {
            let (mut f, id) = Fixture::with(MenuButton::new("Add", plain(3)).about(about));
            f.move_to(f.at(id, 0.5, 0.5));
            f.rest();
            assert_eq!(f.help().as_deref(), help);
        }
    }

    #[test]
    fn an_icon_alone_opens_its_menu_by_mouse_and_keyboard() {
        let icon_menu = || MenuButton::new("More", plain(3)).icon_only(Icon::More);
        let (mut f, id) = opened(icon_menu());
        let point = row(&f, id, 1);
        assert_eq!(actions(click(&mut f, point)), [Action::Chosen(1)]);
        for key in [Key::Enter, Key::Space] {
            let (mut f, id) = Fixture::with(icon_menu());
            f.key(key, NONE);
            assert!(is_open(&f, id));
            assert_eq!(actions(f.key(key, NONE)), [Action::Chosen(0)]);
        }
    }

    /// A closed menu that has been drawn once, and when that was.
    fn closed(motion: Motion) -> (Fixture, WidgetId, Instant) {
        let mut f = Fixture::new();
        f.size = Size::new(640.0, 420.0);
        let id = f.add(MenuButton::new("Add", plain(4)));
        let start = Instant::now();
        f.tree.set_motion(motion);
        f.tree.set_time(start);
        f.painted();
        (f, id, start)
    }

    /// How far below its place the menu is drawn, and its opacity.
    fn panel(f: &mut Fixture, now: Instant) -> [f32; 2] {
        f.tree.set_time(now);
        let (_, area) = f.tree.popup().expect("the menu is open");
        let panel = f.painted().into_iter().find_map(|item| match item {
            Primitive::Quad { rect, fill, .. } if (rect.w, rect.h) == (area.w, area.h) => {
                Some([rect.y - area.y, fill.0[3]])
            }
            _ => None,
        });
        panel.expect("the menu is drawn")
    }

    #[test]
    fn a_menu_fades_in_while_it_rises_and_closes_at_once() {
        for motion in [Motion::Full, Motion::FadesOnly] {
            let rise = if motion == Motion::Full { 4.0 } else { 0.0 };
            let (mut f, id, start) = closed(motion);
            let at = |ms| start + Duration::from_millis(ms);
            let button = f.at(id, 0.5, 0.5);
            // The second time is no different.
            for from in [0, 1_000] {
                f.tree.set_time(at(from));
                click(&mut f, button);
                assert_eq!(panel(&mut f, at(from)), [rise, 0.0]);
                let [below, opacity] = panel(&mut f, at(from + 70));
                assert!((below - rise / 8.0).abs() < 1e-3, "{below}");
                assert!((opacity - 0.875).abs() < 1e-3, "{opacity}");
                assert_eq!(panel(&mut f, at(from + 140)), [0.0, 1.0]);
                f.key(Key::Escape, NONE);
                f.tree.set_time(at(from + 140));
                assert!(!is_open(&f, id));
                f.painted();
            }
        }
    }

    #[test]
    fn a_menu_works_in_its_first_frame() {
        for index in 0..4 {
            let (mut f, id, start) = closed(Motion::Full);
            let button = f.at(id, 0.5, 0.5);
            click(&mut f, button);
            assert_eq!(panel(&mut f, start), [4.0, 0.0]);
            // At the top of where the row ends up. The row above is drawn there now.
            let [x, middle] = row(&f, id, index);
            let point = [x, middle - ROW / 2.0 + 1.0];
            assert_eq!(actions(click(&mut f, point)), [Action::Chosen(index)]);
        }
    }

    #[test]
    fn the_button_fades_under_the_pointer_and_opens_at_once() {
        let theme = Theme::default();
        let (mut f, id, start) = closed(Motion::Full);
        let at = |ms| start + Duration::from_millis(ms);
        let button = f.at(id, 0.5, 0.5);
        point_at(&mut f, button);
        assert_eq!(f.box_of(id), None);
        f.tree.set_time(at(60));
        let half = f.box_of(id).expect("it has a box");
        assert!((half.0[3] - 0.875).abs() < 1e-5);
        click(&mut f, button);
        assert_eq!(f.box_of(id), Some(theme.control_pressed()));
        f.key(Key::Escape, NONE);
        f.tree.set_time(at(500));
        assert_eq!(f.box_of(id), Some(theme.control_pressed()));
        f.tree.set_time(at(740));
        assert_eq!(f.box_of(id), Some(theme.control_hovered()));
    }

    /// Covers the window, with its only child at this place.
    struct At([f32; 2]);

    impl Widget for At {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            if let [menu] = ctx.children()[..] {
                ctx.layout_child(menu, Size::new(0.0, 0.0));
                ctx.place_child(menu, self.0[0], self.0[1]);
            }
            max
        }

        fn access(&self, node: &mut accesskit::Node) {
            node.set_role(accesskit::Role::GenericContainer);
        }
    }

    const PLACE: [f32; 2] = [120.0, 90.0];

    /// A menu that was opened at this place and given the keyboard.
    fn opened_at(at: [f32; 2], items: Vec<MenuItem>) -> (Fixture, WidgetId) {
        let mut f = Fixture::new();
        let holder = f.add(At(at));
        let id = f.add_to(holder, MenuButton::at_pointer("For this"));
        assert_eq!(f.tree.popup(), None);
        f.tree.get_mut::<MenuButton>(id).unwrap().open_at(items);
        f.layout();
        f.focus(id);
        (f, id)
    }

    fn area(f: &Fixture) -> Rect {
        f.tree.popup().expect("it is open").1
    }

    fn secondary(point: [f32; 2]) -> Event {
        Event::SecondaryDown {
            point,
            modifiers: NONE,
        }
    }

    #[test]
    fn a_right_click_on_an_item_chooses_it() {
        let (mut f, id) = opened_at(PLACE, plain(3));
        let popup = area(&f);
        let outcome = f.send(secondary([popup.x + 8.0, popup.y + INSET + ROW * 1.5]));
        assert_eq!(outcome.actions, [(id, Action::Chosen(1))]);
    }

    #[test]
    fn it_opens_beside_the_point_and_stays_in_the_window_at_each_edge() {
        let (f, id) = opened_at(PLACE, plain(3));
        let (popup, point) = (area(&f), f.tree.rect(id));
        assert_eq!((point.w, point.h), (0.0, 0.0));
        assert_eq!(popup.x, point.x);
        assert!(popup.y >= point.y && popup.y - point.y <= 8.0);
        assert_eq!(popup.h, 3.0 * ROW + 2.0 * INSET);
        let size = Fixture::new().size;
        for point in [
            [0.0, 0.0],
            [size.w - 1.0, 0.0],
            [0.0, size.h - 1.0],
            [size.w - 1.0, size.h - 1.0],
        ] {
            let (f, _) = opened_at(point, plain(8));
            let popup = area(&f);
            assert!(popup.x >= 0.0 && popup.x + popup.w <= size.w, "{point:?}");
            assert!(popup.y >= 0.0 && popup.y + popup.h <= size.h, "{point:?}");
        }
    }

    #[test]
    fn its_arrows_and_enter_choose_and_escape_closes() {
        let (mut f, _) = opened_at(PLACE, mixed());
        f.key(Key::Down, NONE);
        let chosen = f.key(Key::Enter, NONE);
        assert_eq!(actions(chosen), [Action::Chosen(1)]);
        assert_eq!(f.tree.popup(), None);
        let (mut f, _) = opened_at(PLACE, plain(3));
        let closed = f.key(Key::Escape, NONE);
        assert_eq!(actions(closed), [Action::Closed]);
        assert_eq!(f.tree.popup(), None);
        // Closed, it opens by no key.
        for key in [Key::Enter, Key::Space, Key::Down] {
            f.key(key, NONE);
            assert_eq!(f.tree.popup(), None);
        }
    }

    #[test]
    fn a_click_on_an_item_chooses_it_and_one_elsewhere_only_closes() {
        let (mut f, _) = opened_at(PLACE, plain(3));
        let popup = area(&f);
        let second = [popup.x + 20.0, popup.y + INSET + 1.5 * ROW];
        f.move_to(second);
        f.down(second, 1, NONE);
        assert_eq!(actions(f.up(second)), [Action::Chosen(1)]);
        for secondary_button in [false, true] {
            let (mut f, _) = opened_at(PLACE, plain(3));
            let away = [5.0, 5.0];
            let pressed = if secondary_button {
                f.send(secondary(away))
            } else {
                f.down(away, 1, NONE)
            };
            assert!(pressed.used);
            assert_eq!(actions(pressed), [Action::Closed]);
            assert_eq!(f.tree.popup(), None);
        }
    }

    #[test]
    fn opening_again_starts_again_with_new_items() {
        let (mut f, id) = opened_at(PLACE, plain(3));
        f.key(Key::Down, NONE);
        f.key(Key::Escape, NONE);
        f.tree.get_mut::<MenuButton>(id).unwrap().open_at(plain(2));
        f.layout();
        assert_eq!(area(&f).h, 2.0 * ROW + 2.0 * INSET);
        // Nothing is lit yet, so Enter chooses nothing.
        f.focus(id);
        assert_eq!(actions(f.key(Key::Enter, NONE)), []);
    }

    #[test]
    fn a_box_is_clicked_by_mouse_and_by_keys_and_the_menu_stays_open() {
        let items = vec![MenuItem::new("One")];
        let looks = vec![BoxLook::Lit, BoxLook::Plain, BoxLook::Off];
        let menu = MenuButton::new("Menu", items).boxes("Beats", looks);
        let (mut f, id) = opened(menu);
        f.key(Key::Down, NONE);
        f.key(Key::Down, NONE);
        f.key(Key::Right, NONE);
        let pressed = f.key(Key::Enter, NONE);
        assert_eq!(pressed.actions, [(id, Action::BoxClicked(1))]);
        assert!(f.tree.get::<MenuButton>(id).unwrap().is_open());
        let (_, popup) = f.tree.popup().unwrap();
        let boxes = f.tree.get::<MenuButton>(id).unwrap();
        let boxes = boxes.boxes.as_ref().unwrap();
        let point = [
            popup.x + boxes.left(2, popup.w) + BOX / 2.0,
            popup.y + INSET + ROW + LINE + ROW / 2.0,
        ];
        assert_eq!(actions(click(&mut f, point)), [Action::BoxClicked(2)]);
        assert!(f.tree.get::<MenuButton>(id).unwrap().is_open());
    }
}
