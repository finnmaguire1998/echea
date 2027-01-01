//! A box to find something by typing: a field, with a list of what matches below it.
//!
//! It is one widget, so it keeps the keyboard throughout and nothing behind it can get
//! any input. The program decides what matches, and gives it the rows.

use std::{collections::BTreeMap, ops::Range};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle};

use crate::{
    look::{self, Theme},
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

const WIDTH: f32 = 560.0;
/// From the top of the window.
const TOP: f32 = 64.0;
/// At least this far from the other edges of the window.
const MARGIN: f32 = 16.0;
const ROW: f32 = 28.0;
/// The most rows to show at once.
const MOST_ROWS: f32 = 10.0;
/// Around the field.
const EDGE: f32 = 8.0;
const HEAD: f32 = EDGE + look::CONTROL_HEIGHT + EDGE;
/// Above and below the rows, and between a highlight and the edges of the box.
const INSET: f32 = 4.0;
/// The line that says what the keys do.
const FOOT: f32 = 28.0;
/// The buttons below a question, and the space below them.
const ANSWERS: f32 = look::CONTROL_HEIGHT + EDGE;
/// The button in a row that shows its keys.
const KEYS_HEIGHT: f32 = 20.0;
const KEYS_PADDING: f32 = 6.0;
/// Where the groups are, from the left of the box.
const GROUP: f32 = 236.0;
const GROUP_WIDTH: f32 = 48.0;
const GAP: f32 = 12.0;
const BAR: f32 = 3.0;
const SHORTEST_BAR: f32 = 16.0;
const HINT: &str = "↑ ↓ choose     Enter does it     Tab changes its shortcut     Esc closes";
/// On the button of a highlighted row that has no keys.
const ADD: &str = "Add";

/// Something that was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub group: String,
    /// Why it cannot be chosen, or nothing.
    pub note: String,
    /// At the right, if it has any.
    pub keys: Option<String>,
    /// Whether the keys are a button that changes them.
    pub can_change: bool,
    pub enabled: bool,
}

/// Something to ask about the highlighted row, in place of the line at the bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    pub text: String,
    /// Up to three. With none, it only says something, and the box works as usual.
    pub buttons: Vec<String>,
    /// Shown in place of the row's keys.
    pub keys: Option<String>,
}

/// Where the pointer's button went down.
#[derive(Clone, Copy, PartialEq)]
enum Press {
    Row(usize),
    /// On the keys of a row.
    Keys(usize),
    /// On an answer to the question.
    Answer(usize),
    /// Anywhere else, while something is being asked.
    NoAnswer,
    /// In the box, but not on a row.
    Box,
    Outside,
}

/// Where everything is, for a window of some size.
struct Places {
    /// The whole box.
    all: Rect,
    field: Rect,
    rows: Rect,
    foot: Rect,
}

/// A field with a list below it, over the whole window. Sends [`Action::TextChanged`],
/// [`Action::Chosen`] and [`Action::ChangeKeys`] with the place of a row, and
/// [`Action::Closed`].
///
/// While it asks a [`Question`] that has buttons, it sends only [`Action::Selected`] with
/// the place of a button, or [`Action::Closed`] for no answer. The program can answer with
/// keys, if it takes those before the box does.
pub struct Finder {
    label: String,
    nothing: String,
    /// What the line at the bottom says.
    hint: String,
    field: TextField,
    rows: Vec<Row>,
    highlighted: usize,
    /// How far down the rows are scrolled, in points.
    scroll: f32,
    /// The height of the rows as of the last layout.
    height: f32,
    press: Option<Press>,
    question: Option<Question>,
    /// The answer beneath the pointer.
    hovered: Option<usize>,
    /// The name, group, note and keys of each row that was in sight.
    shaped: BTreeMap<usize, [TextLayout; 4]>,
    shaped_add: Option<TextLayout>,
    shaped_question: Option<ShapedQuestion>,
    shaped_nothing: Option<TextLayout>,
    shaped_hint: Option<TextLayout>,
}

struct ShapedQuestion {
    text: TextLayout,
    buttons: Vec<TextLayout>,
    keys: Option<TextLayout>,
}

impl Finder {
    /// `placeholder` shows while nothing is typed, and `nothing` while there are no rows.
    pub fn new(label: &str, placeholder: &str, nothing: &str) -> Self {
        Self {
            label: label.into(),
            nothing: nothing.into(),
            hint: HINT.into(),
            field: TextField::new(label, placeholder).bare(),
            rows: Vec::new(),
            highlighted: 0,
            scroll: 0.0,
            height: 0.0,
            press: None,
            question: None,
            hovered: None,
            shaped: BTreeMap::new(),
            shaped_add: None,
            shaped_question: None,
            shaped_nothing: None,
            shaped_hint: None,
        }
    }

    /// Says something else about the keys, for rows that have no shortcuts.
    pub fn with_hint(mut self, hint: &str) -> Self {
        self.hint = hint.into();
        self
    }

    pub fn text(&self) -> &str {
        self.field.text()
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Highlights the first row, and goes back to the top.
    pub fn set_rows(&mut self, rows: Vec<Row>) {
        self.scroll = 0.0;
        self.update_rows(rows, 0);
    }

    /// Replaces the rows, and scrolls no further than it takes to show the highlight.
    pub fn update_rows(&mut self, rows: Vec<Row>, highlighted: usize) {
        self.rows = rows;
        self.shaped.clear();
        self.highlighted = highlighted.min(self.rows.len().saturating_sub(1));
        self.reveal(self.height);
        // A release may be meant for a row that is no longer there.
        if matches!(self.press, Some(Press::Row(_) | Press::Keys(_))) {
            self.press = Some(Press::Box);
        }
    }

    pub fn highlighted(&self) -> usize {
        self.highlighted
    }

    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
    }

    /// Asks something, or goes back to finding.
    pub fn ask(&mut self, question: Option<Question>) {
        self.question = question;
        self.shaped_question = None;
        self.hovered = None;
        // A release must not answer a question that came after the press.
        self.press = self.press.map(|_| Press::Box);
    }

    fn is_asking(&self) -> bool {
        let question = self.question.as_ref();
        question.is_some_and(|question| !question.buttons.is_empty())
    }

    /// Makes a row faint after all, and says why.
    pub fn refuse(&mut self, row: usize, reason: &str) {
        if let Some(refused) = self.rows.get_mut(row) {
            (refused.enabled, refused.note) = (false, reason.into());
            self.shaped.remove(&row);
        }
    }

    fn places(&self, window: Size) -> Places {
        let width = WIDTH.min(window.w - 2.0 * MARGIN).max(0.0);
        let x = (window.w - width) / 2.0;
        let foot = if self.is_asking() {
            FOOT + ANSWERS
        } else {
            FOOT
        };
        let around = HEAD + 2.0 * INSET + foot;
        let fit = ((window.h - TOP - MARGIN - around) / ROW).floor();
        // One row's height is for what to say when there are none.
        let count = (self.rows.len().max(1) as f32).min(fit.clamp(1.0, MOST_ROWS));
        let rows = Rect::new(x, TOP + HEAD + INSET, width, count * ROW);
        let foot = Rect::new(x, rows.y + rows.h + INSET, width, foot);
        let field = (width - 2.0 * EDGE).max(0.0);
        Places {
            all: Rect::new(x, TOP, width, foot.y + foot.h - TOP),
            field: Rect::new(x + EDGE, TOP + EDGE, field, look::CONTROL_HEIGHT),
            rows,
            foot,
        }
    }

    fn rows_height(&self) -> f32 {
        self.rows.len() as f32 * ROW
    }

    /// The scroll position, now that the rows have this much height.
    fn scroll_in(&self, height: f32) -> f32 {
        self.scroll.min(self.rows_height() - height).max(0.0)
    }

    fn row_at(&self, places: &Places, point: [f32; 2]) -> Option<usize> {
        if !places.rows.contains(point) {
            return None;
        }
        let y = point[1] - places.rows.y + self.scroll_in(places.rows.h);
        Some((y / ROW) as usize).filter(|row| *row < self.rows.len())
    }

    fn row_area(&self, rows: Rect, index: usize) -> Rect {
        let y = rows.y + index as f32 * ROW - self.scroll_in(rows.h);
        Rect::new(rows.x, y, rows.w, ROW)
    }

    /// The text of a row's keys, and the button around it if they can be changed.
    /// Nothing before the row's first layout.
    fn keys_in(&self, area: Rect, index: usize) -> Option<(&TextLayout, Rect)> {
        let row = &self.rows[index];
        let highlighted = self.highlighted == index;
        let question = self.shaped_question.as_ref().filter(|_| highlighted);
        let asked = question.and_then(|question| question.keys.as_ref());
        let layout = match (asked, &row.keys) {
            (Some(keys), _) => keys,
            (None, Some(_)) => &self.shaped.get(&index)?[3],
            (None, None) if highlighted && row.can_change => self.shaped_add.as_ref()?,
            _ => return None,
        };
        let padding = if row.can_change { KEYS_PADDING } else { 0.0 };
        let width = layout.width() + 2.0 * padding;
        let x = area.x + area.w - look::PADDING - width;
        let y = area.y + (ROW - KEYS_HEIGHT) / 2.0;
        Some((layout, Rect::new(x, y, width, KEYS_HEIGHT)))
    }

    /// The row whose button for keys is at a point.
    fn keys_at(&self, places: &Places, point: [f32; 2]) -> Option<usize> {
        let index = self.row_at(places, point)?;
        let (_, button) = self.keys_in(self.row_area(places.rows, index), index)?;
        (self.rows[index].can_change && button.contains(point)).then_some(index)
    }

    /// Where each answer is.
    fn answers(&self, foot: Rect) -> Vec<Rect> {
        let mut x = foot.x + look::PADDING;
        let buttons = self.shaped_question.iter().flat_map(|asked| &asked.buttons);
        let buttons = buttons.map(|text| {
            let width = text.width() + 2.0 * look::BUTTON_PADDING;
            let button = Rect::new(x, foot.y + FOOT, width, look::CONTROL_HEIGHT);
            x += width + EDGE;
            button
        });
        buttons.collect()
    }

    /// Where each button below the question is, in a window of this size. For tests.
    #[doc(hidden)]
    pub fn answer_areas(&self, window: Size) -> Vec<Rect> {
        self.answers(self.places(window).foot)
    }

    /// Where the keys of a row are, in a window of this size. For tests.
    #[doc(hidden)]
    pub fn keys_area(&self, row: usize, window: Size) -> Option<Rect> {
        let area = self.row_area(self.places(window).rows, row);
        self.keys_in(area, row).map(|(_, area)| area)
    }

    fn answer_at(&self, places: &Places, point: [f32; 2]) -> Option<usize> {
        let answers = self.answers(places.foot);
        answers.iter().position(|area| area.contains(point))
    }

    /// The rows that show at least partly.
    fn seen(&self, height: f32) -> Range<usize> {
        let scroll = self.scroll_in(height);
        let end = ((scroll + height) / ROW).ceil() as usize;
        (scroll / ROW) as usize..end.min(self.rows.len())
    }

    fn highlight(&mut self, row: usize, ctx: &mut EventCtx) {
        if self.highlighted != row {
            self.highlighted = row;
            ctx.redraw();
        }
    }

    /// Moves the highlight, and scrolls just far enough to show it.
    fn step(&mut self, key: Key, ctx: &mut EventCtx) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let height = self.places(ctx.size()).rows.h;
        let page = (height / ROW) as usize;
        let now = self.highlighted;
        let next = match key {
            Key::Up => now.saturating_sub(1),
            Key::PageUp => now.saturating_sub(page),
            Key::PageDown => now + page,
            _ => now + 1,
        };
        self.highlight(next.min(last), ctx);
        self.reveal(height);
    }

    /// Scrolls just far enough to show the highlight.
    fn reveal(&mut self, height: f32) {
        let top = self.highlighted as f32 * ROW;
        self.scroll = self.scroll_in(height).min(top).max(top + ROW - height);
    }

    /// After scrolling, highlights the row at a point, or else the nearest that shows whole.
    /// Enter must never choose what is out of sight.
    fn highlight_seen(&mut self, places: &Places, point: [f32; 2], ctx: &mut EventCtx) {
        let first = (self.scroll / ROW).ceil() as usize;
        let last = ((self.scroll + places.rows.h) / ROW) as usize;
        let nearest = self.highlighted.min(last.saturating_sub(1)).max(first);
        let row = self.row_at(places, point).unwrap_or(nearest);
        self.highlight(row, ctx);
    }

    fn choose(&mut self, row: usize, ctx: &mut EventCtx) {
        if self.rows.get(row).is_some_and(|row| row.enabled) {
            ctx.emit(Action::Chosen(row));
        }
    }

    /// Passes on an event with its point measured from the field.
    fn type_in(&mut self, event: &Event, ctx: &mut EventCtx) -> Handled {
        let Rect { x, y, .. } = self.places(ctx.size()).field;
        let mut event = event.clone();
        if let Event::PointerDown { point, .. }
        | Event::PointerMove { point }
        | Event::PointerUp { point } = &mut event
        {
            *point = [point[0] - x, point[1] - y];
        }
        self.field.event(ctx, &event)
    }

    fn pointer_down(&mut self, event: &Event, point: [f32; 2], ctx: &mut EventCtx) {
        // A press on something that does not ask for the keyboard takes it away.
        ctx.request_focus();
        let places = self.places(ctx.size());
        if self.is_asking() {
            let answer = self.answer_at(&places, point);
            self.press = Some(answer.map_or(Press::NoAnswer, Press::Answer));
            return;
        }
        self.press = Some(if let Some(row) = self.row_at(&places, point) {
            self.highlight(row, ctx);
            match self.keys_at(&places, point) {
                Some(row) => Press::Keys(row),
                None => Press::Row(row),
            }
        } else if places.all.contains(point) {
            Press::Box
        } else {
            Press::Outside
        });
        if places.field.contains(point) {
            let _ = self.type_in(event, ctx);
        }
    }

    /// Everything happens when the button comes up, so that nothing behind the box hears
    /// of the release.
    fn pointer_up(&mut self, point: [f32; 2], ctx: &mut EventCtx) {
        let places = self.places(ctx.size());
        match self.press.take() {
            Some(Press::Row(row)) if self.row_at(&places, point) == Some(row) => {
                self.choose(row, ctx);
            }
            Some(Press::Keys(row)) if self.keys_at(&places, point) == Some(row) => {
                ctx.emit(Action::ChangeKeys(row));
            }
            Some(Press::Answer(answer)) if self.answer_at(&places, point) == Some(answer) => {
                ctx.emit(Action::Selected(answer));
            }
            Some(Press::NoAnswer) if self.answer_at(&places, point).is_none() => {
                ctx.emit(Action::Closed);
            }
            Some(Press::Outside) if !places.all.contains(point) => ctx.emit(Action::Closed),
            _ => {}
        }
    }

    fn key(&mut self, event: &Event, ctx: &mut EventCtx) -> Handled {
        let Event::KeyDown {
            key,
            modifiers,
            repeat,
        } = *event
        else {
            return Handled::No;
        };
        match key {
            Key::Escape => ctx.emit(Action::Closed),
            _ if self.is_asking() => {}
            Key::Up | Key::Down | Key::PageUp | Key::PageDown if !modifiers.command => {
                self.step(key, ctx);
            }
            // The key may still be held from opening the box.
            Key::Enter => {
                if !repeat && !modifiers.command {
                    self.choose(self.highlighted, ctx);
                }
            }
            // Nothing behind the box can have the keyboard.
            Key::Tab => {
                if !repeat && !modifiers.command && self.highlighted < self.rows.len() {
                    ctx.emit(Action::ChangeKeys(self.highlighted));
                }
            }
            // The program may have a use for what the field does not use.
            _ => return self.type_in(event, ctx),
        }
        Handled::Yes
    }

    fn paint_row(&self, theme: Theme, scene: &mut Scene, area: Rect, index: usize) {
        let row = &self.rows[index];
        let highlighted = self.highlighted == index;
        if highlighted {
            let fill = if row.enabled {
                theme.selection()
            } else {
                theme.control_hovered()
            };
            let inside = Rect::new(area.x + INSET, area.y, area.w - 2.0 * INSET, area.h);
            scene.fill(inside, look::RADIUS - INSET, fill);
        }
        // Changes made since the last layout have no text yet.
        let Some([name, group, note, _]) = self.shaped.get(&index) else {
            return;
        };
        let (left, right) = (area.x + look::PADDING, area.x + area.w - look::PADDING);
        let middle = area.x + GROUP;
        let strong = if row.enabled {
            theme.text()
        } else {
            theme.faint_text()
        };
        let weak = if highlighted {
            strong
        } else {
            theme.faint_text()
        };
        text(scene, name, area, left..(middle - GAP).min(right), strong);
        let after = middle + GROUP_WIDTH;
        let mut end = right;
        if let Some((keys, button)) = self.keys_in(area, index) {
            let mut start = button.x;
            if row.can_change {
                scene.push(Primitive::Quad {
                    rect: button,
                    radius: look::RADIUS - INSET,
                    fill: theme.control(),
                    border: 1.0,
                    border_color: theme.field_edge(),
                });
                start += KEYS_PADDING;
            }
            text(scene, keys, area, start..start + keys.width(), weak);
            end = button.x - GAP;
        }
        let start = end - note.width();
        // The reason matters more than the group, if there is no room for both.
        if row.note.is_empty() || start >= after {
            text(scene, group, area, middle..after.min(right), weak);
        }
        text(scene, note, area, start.max(middle)..end, weak);
    }

    fn paint_question(&self, theme: Theme, scene: &mut Scene, foot: Rect) {
        let Some(asked) = &self.shaped_question else {
            return;
        };
        let line = Rect::new(foot.x, foot.y, foot.w, FOOT);
        let across = foot.x + look::PADDING..foot.x + foot.w - look::PADDING;
        text(scene, &asked.text, line, across, theme.text());
        for (i, (area, name)) in self
            .answers(foot)
            .into_iter()
            .zip(&asked.buttons)
            .enumerate()
        {
            let pressed = self.press == Some(Press::Answer(i));
            scene.push(Primitive::Quad {
                rect: area,
                radius: look::RADIUS - INSET,
                fill: match self.hovered == Some(i) {
                    true if pressed => theme.control_pressed(),
                    true => theme.control_hovered(),
                    false => theme.control(),
                },
                border: 1.0,
                border_color: theme.field_edge(),
            });
            let start = area.x + look::BUTTON_PADDING;
            text(scene, name, area, start..start + name.width(), theme.text());
        }
    }
}

/// Draws one line of text in the middle of a row, cut off outside of `across`.
fn text(scene: &mut Scene, layout: &TextLayout, row: Rect, across: Range<f32>, color: Color) {
    let width = (across.end - across.start).max(0.0);
    scene.push_clip(Rect::new(across.start, row.y, width, row.h));
    scene.push(Primitive::Text {
        layout: layout.clone(),
        origin: [across.start, row.y + (row.h - layout.height()) / 2.0],
        color,
    });
    scene.pop_clip();
}

impl Widget for Finder {
    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        let places = self.places(at.size);
        if places.field.contains(at.point) {
            return PointerShape::Text;
        }
        let pressed = if self.is_asking() {
            self.answer_at(&places, at.point).is_some()
        } else {
            self.row_at(&places, at.point).is_some()
        };
        if pressed {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn takes_text(&self) -> bool {
        true
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let places = self.places(max);
        if self.height != places.rows.h {
            self.height = places.rows.h;
            self.reveal(self.height);
        }
        // This also accepts the keyboard, for the whole widget.
        let field = Size::new(places.field.w, places.field.h);
        self.field.layout(ctx, field);
        let mut shape = |text: &str, style: TextStyle| ctx.text.layout(text, style, None);
        for index in self.seen(places.rows.h) {
            let row = &self.rows[index];
            let keys = row.keys.as_deref().unwrap_or_default();
            let parts = [&row.name, &row.group, &row.note, keys];
            self.shaped
                .entry(index)
                .or_insert_with(|| parts.map(|part| shape(part, look::TEXT)));
        }
        self.shaped_add
            .get_or_insert_with(|| shape(ADD, look::TEXT));
        if let (Some(asked), None) = (&self.question, &self.shaped_question) {
            let buttons = asked.buttons.iter().map(|name| shape(name, look::TEXT));
            self.shaped_question = Some(ShapedQuestion {
                buttons: buttons.collect(),
                text: shape(&asked.text, look::SMALL_TEXT),
                keys: asked.keys.as_ref().map(|keys| shape(keys, look::TEXT)),
            });
        }
        self.shaped_nothing
            .get_or_insert_with(|| shape(&self.nothing, look::TEXT));
        self.shaped_hint
            .get_or_insert_with(|| shape(&self.hint, look::SMALL_TEXT));
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::PointerDown { point, .. } => {
                self.pointer_down(event, *point, ctx);
                ctx.redraw();
            }
            Event::PointerMove { point } if self.is_asking() => {
                let hovered = self.answer_at(&self.places(ctx.size()), *point);
                if self.hovered != hovered {
                    self.hovered = hovered;
                    ctx.redraw();
                }
            }
            Event::PointerMove { point } => {
                if self.press.is_none() {
                    let places = self.places(ctx.size());
                    if let Some(row) = self.row_at(&places, *point) {
                        self.highlight(row, ctx);
                    }
                }
                let _ = self.type_in(event, ctx);
            }
            Event::PointerUp { point } => {
                let _ = self.type_in(event, ctx);
                self.pointer_up(*point, ctx);
            }
            Event::PointerCancel => {
                self.press = None;
                let _ = self.type_in(event, ctx);
            }
            Event::Scroll { .. } if self.is_asking() => {}
            Event::Scroll { point, delta } => {
                let places = self.places(ctx.size());
                let before = self.scroll_in(places.rows.h);
                self.scroll = before + delta[1];
                self.scroll = self.scroll_in(places.rows.h);
                if self.scroll != before {
                    ctx.redraw();
                    self.highlight_seen(&places, *point, ctx);
                }
            }
            Event::SecondaryDown { .. } | Event::Zoom { .. } => {}
            Event::KeyDown { .. } => return self.key(event, ctx),
            Event::Text(_) | Event::ReplaceBefore { .. } | Event::Composition { .. }
                if self.is_asking() => {}
            // The Space that pressed the button to open the box also arrives as text.
            Event::Text(text) if self.text().is_empty() && text.trim().is_empty() => {}
            _ => return self.type_in(event, ctx),
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let window = ctx.rect();
        let mut places = self.places(Size::new(window.w, window.h));
        for area in [
            &mut places.all,
            &mut places.field,
            &mut places.rows,
            &mut places.foot,
        ] {
            (area.x, area.y) = (area.x + window.x, area.y + window.y);
        }
        let Places {
            all,
            field,
            rows,
            foot,
        } = places;
        scene.push(Primitive::Quad {
            rect: all,
            radius: look::RADIUS,
            fill: theme.control(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        self.field.paint(&mut ctx.within(field), scene);
        for y in [rows.y - INSET, foot.y] {
            let line = Rect::new(all.x + 1.0, y - 0.5, all.w - 2.0, 1.0);
            scene.fill(line, 0.0, theme.field_edge());
        }
        let across = |area: Rect| area.x + look::PADDING..area.x + area.w - look::PADDING;
        if self.question.is_some() {
            self.paint_question(theme, scene, foot);
        } else if let Some(hint) = &self.shaped_hint {
            text(scene, hint, foot, across(foot), theme.faint_text());
        }
        if self.rows.is_empty() {
            if let Some(nothing) = &self.shaped_nothing {
                text(scene, nothing, rows, across(rows), theme.faint_text());
            }
            return;
        }
        let scroll = self.scroll_in(rows.h);
        scene.push_clip(rows);
        for index in self.seen(rows.h) {
            self.paint_row(theme, scene, self.row_area(rows, index), index);
        }
        let whole = self.rows_height();
        if whole > rows.h {
            let length = (rows.h * rows.h / whole).max(SHORTEST_BAR).min(rows.h);
            let y = rows.y + (rows.h - length) * scroll / (whole - rows.h);
            let bar = Rect::new(rows.x + rows.w - BAR - 2.0, y, BAR, length);
            scene.fill(bar, BAR / 2.0, theme.scroll_bar());
        }
        scene.pop_clip();
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::TextInput);
        node.set_label(self.label.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        testing::{COMMAND, CONTROL, Fixture, NONE, SHIFT, actions, assert_finite},
        tree::{Outcome, Tree, WidgetId},
    };

    /// A window that its only child covers.
    struct Window;

    impl Widget for Window {
        fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
            for child in ctx.children() {
                ctx.layout_child(child, max);
                ctx.place_child(child, 0.0, 0.0);
            }
            max
        }

        fn access(&self, node: &mut accesskit::Node) {
            node.set_role(accesskit::Role::GenericContainer);
        }
    }

    const WINDOW: Size = Size::new(800.0, 600.0);

    fn rows(count: usize) -> Vec<Row> {
        let row = |i| Row {
            name: format!("Row {i}"),
            group: "Song".into(),
            // The third cannot be chosen.
            note: if i == 2 { "Not yet." } else { "" }.into(),
            // The fourth has no keys, and those of the fifth are fixed.
            keys: (i != 3).then(|| "⌘Z".into()),
            can_change: i != 4,
            enabled: i != 2,
        };
        (0..count).map(row).collect()
    }

    fn open(count: usize) -> (Fixture, WidgetId) {
        let mut f = Fixture::new();
        f.tree = Tree::new(Window);
        f.size = WINDOW;
        let id = f.add(Finder::new("Find", "What?", "Nothing."));
        f.focus(id);
        f.change::<Finder>(id, |finder, _| finder.set_rows(rows(count)));
        (f, id)
    }

    fn finder(f: &Fixture, id: WidgetId) -> &Finder {
        f.tree.get(id).unwrap()
    }

    fn places(f: &Fixture, id: WidgetId) -> Places {
        finder(f, id).places(f.size)
    }

    /// The middle of a row, counted from the first that shows.
    fn row(f: &Fixture, id: WidgetId, place: usize) -> [f32; 2] {
        let rows = places(f, id).rows;
        [rows.x + 50.0, rows.y + (place as f32 + 0.5) * ROW]
    }

    fn click(f: &mut Fixture, point: [f32; 2]) -> Vec<Action> {
        let pressed = f.down(point, 1, NONE);
        assert!(f.tree.focused().is_some(), "it keeps the keyboard");
        assert!(pressed.used);
        assert_eq!(actions(pressed), []);
        let released: Outcome = f.up(point);
        assert!(released.used);
        actions(released)
    }

    fn held(f: &mut Fixture, key: Key) -> Vec<Action> {
        actions(f.send(Event::KeyDown {
            key,
            modifiers: NONE,
            repeat: true,
        }))
    }

    #[test]
    fn typing_goes_to_the_field_and_is_reported() {
        let (mut f, id) = open(3);
        for text in ["o", "c", " ", "u"] {
            assert_eq!(
                actions(f.send(Event::Text(text.into()))),
                [Action::TextChanged]
            );
        }
        assert_eq!(finder(&f, id).text(), "oc u");
        // Everything that types uses up its key.
        for key in [Key::Character('p'), Key::Space] {
            assert!(f.key(key, NONE).used);
        }
        // The usual keys edit.
        f.key(Key::Left, NONE);
        f.key(Key::Backspace, NONE);
        assert_eq!(finder(&f, id).text(), "ocu");
        f.key(Key::Character('a'), COMMAND);
        assert!(f.key(Key::Character('x'), COMMAND).used);
        assert_eq!(finder(&f, id).text(), "");
        f.key(Key::Character('v'), COMMAND);
        assert_eq!(finder(&f, id).text(), "ocu");
    }

    #[test]
    fn a_space_that_comes_first_is_left_out() {
        let (mut f, id) = open(3);
        assert_eq!(actions(f.send(Event::Text(" ".into()))), []);
        assert_eq!(finder(&f, id).text(), "");
    }

    #[test]
    fn keys_move_the_highlight_and_scroll() {
        let (mut f, id) = open(30);
        let at = |f: &Fixture| finder(f, id).highlighted;
        for (key, expected) in [
            (Key::Up, 0),
            (Key::Down, 1),
            (Key::Down, 2),
            (Key::PageDown, 12),
            (Key::PageDown, 22),
            (Key::PageDown, 29),
            (Key::Down, 29),
            (Key::Up, 28),
            (Key::PageUp, 18),
            (Key::PageUp, 8),
            (Key::PageUp, 0),
        ] {
            assert_eq!(actions(f.key(key, NONE)), []);
            assert_eq!(at(&f), expected, "{key:?}");
            let height = places(&f, id).rows.h;
            let scroll = finder(&f, id).scroll_in(height);
            let top = expected as f32 * ROW;
            assert!(scroll <= top && top + ROW <= scroll + height, "{key:?}");
        }
        // New rows start from the top.
        f.key(Key::PageDown, NONE);
        f.key(Key::PageDown, NONE);
        f.change::<Finder>(id, |finder, _| finder.set_rows(rows(20)));
        assert_eq!((at(&f), finder(&f, id).scroll), (0, 0.0));
    }

    #[test]
    fn the_highlight_is_always_in_sight() {
        let (mut f, id) = open(30);
        let in_sight = |f: &Fixture| {
            let finder = finder(f, id);
            let height = places(f, id).rows.h;
            let (top, scroll) = (finder.highlighted as f32 * ROW, finder.scroll_in(height));
            let shows = scroll <= top && top + ROW <= scroll + height;
            assert!(shows, "{top} in {scroll}");
            finder.highlighted
        };
        // The pointer is over the field, so it is not on any row.
        let field = places(&f, id).field;
        let point = [field.x + 20.0, field.y + 5.0];
        f.wheel(point, [0.0, 7.5 * ROW]);
        assert_eq!(in_sight(&f), 8);
        f.key(Key::PageDown, NONE);
        f.wheel(point, [0.0, -f32::INFINITY]);
        assert_eq!(in_sight(&f), 9);
        // A smaller window shows fewer rows.
        f.size = Size::new(640.0, 300.0);
        f.layout();
        assert_eq!(in_sight(&f), 9);
        // Drawing again does not undo what was scrolled.
        f.wheel(point, [0.0, -f32::INFINITY]);
        f.layout();
        assert_eq!(finder(&f, id).scroll, 0.0);
    }

    #[test]
    fn enter_chooses_what_is_highlighted() {
        let (mut f, _) = open(4);
        assert_eq!(actions(f.key(Key::Enter, NONE)), [Action::Chosen(0)]);
        f.key(Key::Down, NONE);
        assert_eq!(actions(f.key(Key::Enter, NONE)), [Action::Chosen(1)]);
        // A held key is left over from opening the box.
        assert_eq!(held(&mut f, Key::Enter), []);
        // A faint row does nothing.
        f.key(Key::Down, NONE);
        let outcome = f.key(Key::Enter, NONE);
        assert!(outcome.used);
        assert_eq!(actions(outcome), []);
    }

    #[test]
    fn a_click_chooses_the_row_beneath_it() {
        let (mut f, id) = open(30);
        let point = row(&f, id, 1);
        assert_eq!(click(&mut f, point), [Action::Chosen(1)]);
        let point = row(&f, id, 2);
        assert_eq!(click(&mut f, point), [], "it is faint");
        // Only if the button comes up on the same row.
        f.down(row(&f, id, 3), 1, NONE);
        assert_eq!(actions(f.up(row(&f, id, 4))), []);
        // Or if other rows took its place meanwhile.
        let point = row(&f, id, 3);
        f.down(point, 1, NONE);
        f.change::<Finder>(id, |finder, _| finder.set_rows(rows(30)));
        assert_eq!(actions(f.up(point)), []);
        // After scrolling, the same place is another row.
        f.wheel(point, [0.0, 5.0 * ROW]);
        assert_eq!(click(&mut f, point), [Action::Chosen(8)]);
        f.wheel(point, [0.0, f32::INFINITY]);
        assert_eq!(click(&mut f, point), [Action::Chosen(23)]);
    }

    #[test]
    fn the_pointer_moves_the_highlight() {
        let (mut f, id) = open(5);
        let point = row(&f, id, 3);
        assert!(f.send(Event::PointerMove { point }).redraw);
        assert_eq!(finder(&f, id).highlighted, 3);
        assert!(!f.send(Event::PointerMove { point }).redraw);
        // Not while the pointer stays still.
        f.key(Key::Up, NONE);
        assert_eq!(finder(&f, id).highlighted, 2);
    }

    #[test]
    fn escape_and_a_click_outside_close_it() {
        let (mut f, id) = open(5);
        assert_eq!(actions(f.key(Key::Escape, NONE)), [Action::Closed]);
        assert_eq!(click(&mut f, [5.0, 5.0]), [Action::Closed]);
        let all = places(&f, id).all;
        assert_eq!(
            click(&mut f, [all.x + 1.0, all.y + 1.0]),
            [],
            "inside the box"
        );
        // Text can be selected with a drag that ends outside.
        let field = places(&f, id).field;
        f.down([field.x + 20.0, field.y + 5.0], 1, NONE);
        assert_eq!(actions(f.up([5.0, 5.0])), []);
    }

    #[test]
    fn nothing_behind_it_gets_input() {
        let (mut f, id) = open(5);
        for modifiers in [NONE, SHIFT] {
            assert_eq!(actions(f.key(Key::Tab, modifiers)), [Action::ChangeKeys(0)]);
            assert_eq!(f.tree.focused(), Some(id));
        }
        let point = [5.0, 5.0];
        for event in [
            Event::PointerMove { point },
            Event::Scroll {
                point,
                delta: [1.0, 1.0],
            },
            Event::Zoom {
                point,
                amount: [2.0, 2.0],
            },
            Event::SecondaryDown {
                point,
                modifiers: NONE,
            },
        ] {
            assert!(f.send(event).used);
        }
        // The program decides about these.
        assert!(!f.key(Key::Character('k'), COMMAND).used);
        assert!(!f.key(Key::Character('q'), CONTROL).used);
    }

    #[test]
    fn a_refused_row_says_why_and_keeps_its_place() {
        let (mut f, id) = open(3);
        f.key(Key::Down, NONE);
        f.change::<Finder>(id, |finder, _| finder.refuse(1, "Not now."));
        let finder = finder(&f, id);
        assert_eq!(finder.rows()[1].note, "Not now.");
        assert_eq!(finder.highlighted, 1);
        assert_eq!(actions(f.key(Key::Enter, NONE)), []);
    }

    #[test]
    fn it_fits_every_window() {
        for (w, h, shown) in [(640.0, 420.0, 9.0), (1280.0, 800.0, 10.0)] {
            let (mut f, id) = open(30);
            f.size = Size::new(w, h);
            f.layout();
            let Places {
                all, rows, field, ..
            } = places(&f, id);
            assert_eq!((all.y, all.w), (64.0, 560.0));
            assert_eq!(all.x, (w - 560.0) / 2.0);
            assert!(all.y + all.h <= h);
            assert_eq!(rows.h, shown * 28.0);
            assert_eq!(field.h, look::CONTROL_HEIGHT);
        }
        let (mut f, id) = open(30);
        f.size = Size::new(400.0, 300.0);
        f.layout();
        assert_eq!(places(&f, id).all.w, 368.0);
        // Fewer rows make a smaller box, but there is always room for a message.
        for (count, shown) in [(0, 1.0), (1, 1.0), (4, 4.0)] {
            let (f, id) = open(count);
            assert_eq!(places(&f, id).rows.h, shown * 28.0);
        }
    }

    #[test]
    fn whatever_it_shows_is_finite() {
        for size in [WINDOW, Size::new(0.0, 0.0), Size::new(30.0, 90.0)] {
            for count in [0, 1, 30] {
                let (mut f, id) = open(count);
                f.size = size;
                f.layout();
                f.send(Event::Text("a very long text ".repeat(50)));
                f.wheel([1.0, 1.0], [0.0, f32::INFINITY]);
                f.key(Key::PageDown, NONE);
                f.key(Key::Enter, NONE);
                if count == 30 {
                    ask(&mut f, id, question(&["Cancel"]));
                }
                let mut scene = Scene::default();
                let caret = f.tree.paint(&mut scene);
                assert_finite(&scene);
                if size == WINDOW {
                    let field = places(&f, id).field;
                    let caret = caret.expect("it takes text");
                    assert!(caret.x >= field.x && caret.x <= field.x + field.w);
                }
            }
        }
    }

    /// The middle of the button with a row's keys, if it shows one.
    fn keys_of(f: &Fixture, id: WidgetId, index: usize) -> Option<[f32; 2]> {
        let (finder, rows) = (finder(f, id), places(f, id).rows);
        let (_, area) = finder.keys_in(finder.row_area(rows, index), index)?;
        Some([area.x + area.w / 2.0, area.y + area.h / 2.0])
    }

    fn question(buttons: &[&str]) -> Question {
        Question {
            text: "Really?".into(),
            buttons: buttons.iter().map(|name| (*name).into()).collect(),
            keys: Some("Press keys…".into()),
        }
    }

    fn ask(f: &mut Fixture, id: WidgetId, question: Question) {
        f.change::<Finder>(id, |finder, _| finder.ask(Some(question)));
        f.layout();
    }

    #[test]
    fn tab_and_a_click_on_its_keys_ask_to_change_them() {
        let (mut f, id) = open(30);
        f.layout();
        f.key(Key::Down, NONE);
        assert_eq!(actions(f.key(Key::Tab, NONE)), [Action::ChangeKeys(1)]);
        assert_eq!(held(&mut f, Key::Tab), []);
        // A faint row can have other keys too.
        for index in [0, 2] {
            let point = keys_of(&f, id, index).unwrap();
            assert_eq!(click(&mut f, point), [Action::ChangeKeys(index)]);
        }
        // The rest of the row does what it did.
        let point = row(&f, id, 0);
        assert_eq!(click(&mut f, point), [Action::Chosen(0)]);
        // Keys that are fixed are not a button.
        let point = keys_of(&f, id, 4).unwrap();
        assert_eq!(click(&mut f, point), [Action::Chosen(4)]);
        // "Add" shows only while its row is highlighted.
        assert_eq!(keys_of(&f, id, 3), None);
        let point = row(&f, id, 3);
        f.send(Event::PointerMove { point });
        let point = keys_of(&f, id, 3).unwrap();
        assert_eq!(click(&mut f, point), [Action::ChangeKeys(3)]);
        // The button must come up on the same keys.
        f.down(point, 1, NONE);
        assert_eq!(actions(f.up(row(&f, id, 3))), []);
        // There may be no rows.
        f.change::<Finder>(id, |finder, _| finder.set_rows(Vec::new()));
        assert_eq!(actions(f.key(Key::Tab, NONE)), []);
    }

    #[test]
    fn while_it_asks_only_the_answers_do_anything() {
        let (mut f, id) = open(30);
        f.key(Key::Down, NONE);
        ask(&mut f, id, question(&["Cancel", "Use it here"]));
        let places = places(&f, id);
        let answers = finder(&f, id).answers(places.foot);
        assert_eq!(answers.len(), 2);
        for (i, area) in answers.iter().enumerate() {
            let point = [area.x + 5.0, area.y + 5.0];
            assert!(f.send(Event::PointerMove { point }).redraw);
            assert_eq!(click(&mut f, point), [Action::Selected(i)]);
        }
        // Anywhere else is no answer, even a row or its keys.
        for point in [[5.0, 5.0], row(&f, id, 4), keys_of(&f, id, 0).unwrap()] {
            assert_eq!(click(&mut f, point), [Action::Closed]);
        }
        let point = row(&f, id, 3);
        f.send(Event::PointerMove { point });
        f.wheel(point, [0.0, 100.0]);
        for key in [Key::Down, Key::Enter, Key::Tab, Key::Character('a')] {
            let outcome = f.key(key, NONE);
            assert!(outcome.used);
            assert_eq!(actions(outcome), []);
        }
        assert_eq!(actions(f.send(Event::Text("a".into()))), []);
        assert_eq!(actions(f.key(Key::Escape, NONE)), [Action::Closed]);
        assert_eq!(finder(&f, id).highlighted(), 1);
        assert_eq!(finder(&f, id).text(), "");
        f.change::<Finder>(id, |finder, _| finder.ask(None));
        assert_eq!(actions(f.key(Key::Enter, NONE)), [Action::Chosen(1)]);
    }

    #[test]
    fn something_that_is_only_said_stops_nothing() {
        let (mut f, id) = open(5);
        let before = places(&f, id).all;
        ask(&mut f, id, question(&[]));
        assert_eq!(places(&f, id).all, before);
        f.key(Key::Down, NONE);
        assert_eq!(actions(f.key(Key::Enter, NONE)), [Action::Chosen(1)]);
        let outcome = f.send(Event::Text("a".into()));
        assert_eq!(actions(outcome), [Action::TextChanged]);
    }

    #[test]
    fn a_question_fits_and_keeps_its_row_in_sight() {
        for (w, h) in [(640.0, 420.0), (1280.0, 800.0)] {
            let (mut f, id) = open(30);
            f.size = Size::new(w, h);
            f.layout();
            for _ in 0..8 {
                f.key(Key::Down, NONE);
            }
            ask(
                &mut f,
                id,
                question(&["Cancel", "No shortcut", "Use ⇧⌘Z again"]),
            );
            let Places {
                all, rows, foot, ..
            } = places(&f, id);
            assert!(all.y + all.h <= h);
            let row = finder(&f, id).row_area(rows, 8);
            assert!(row.y >= rows.y && row.y + row.h <= rows.y + rows.h);
            let answers = finder(&f, id).answers(foot);
            for (i, area) in answers.iter().enumerate() {
                assert!(area.x + area.w <= all.x + all.w && area.y + area.h <= all.y + all.h);
                assert!(answers[..i].iter().all(|other| other.x + other.w < area.x));
            }
        }
    }

    #[test]
    fn new_rows_can_keep_the_highlight_and_the_scroll() {
        let (mut f, id) = open(30);
        f.layout();
        f.key(Key::PageDown, NONE);
        f.key(Key::PageDown, NONE);
        f.key(Key::Up, NONE);
        let scroll = finder(&f, id).scroll;
        assert!(scroll > 0.0);
        f.change::<Finder>(id, |finder, _| finder.update_rows(rows(30), 19));
        assert_eq!(
            (finder(&f, id).scroll, finder(&f, id).highlighted()),
            (scroll, 19)
        );
        f.change::<Finder>(id, |finder, _| finder.update_rows(rows(2), 19));
        f.layout();
        assert_eq!(finder(&f, id).highlighted(), 1);
        assert_eq!(finder(&f, id).scroll_in(places(&f, id).rows.h), 0.0);
    }
}
