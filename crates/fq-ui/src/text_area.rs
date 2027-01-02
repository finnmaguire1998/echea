//! Several lines of editable text, wrapped to the width of the box.
//!
//! It edits like [`TextField`](crate::text_field::TextField), and can also undo. It takes no
//! input method's unfinished text, only what is typed or pasted.

use accesskit::Role;
use fq_gfx::{CaretSide, Primitive, Rect, Scene, TextLayout, TextSystem};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    edit::{EditState, Movement},
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
};

/// Above and below the text.
const INSET: f32 = 6.0;
/// The most changes that can be undone.
const MOST_UNDOS: usize = 200;

/// How wide the margin is, when there is one.
pub const MARGIN: f32 = 48.0;
/// The most digits that can be typed in the margin.
const DIGITS: usize = 4;

/// A column at the left with a number for each line that was typed, which a click changes.
struct Margin {
    /// One for each line. `None` shows as a dash.
    numbers: Vec<Option<i64>>,
    /// The line whose number is being typed, and what has been typed.
    typing: Option<(usize, String)>,
    /// What was typed last, until it is taken.
    typed: Option<(usize, Option<i64>)>,
    /// Each number that shows, and how far down the text it is.
    shaped: Vec<(f32, TextLayout)>,
}

/// What the last change did, so that a run of the same kind is undone at once.
#[derive(Clone, Copy, PartialEq)]
enum Change {
    Typing,
    Deleting,
    Other,
}

pub struct TextArea {
    label: String,
    placeholder: String,
    /// The most characters it holds.
    limit: usize,
    edit: EditState,
    /// Which line the caret is on where a wrapped line ends and the next one starts.
    side: CaretSide,
    /// Where Up and Down try to keep the caret, across.
    column: Option<f32>,
    undos: Vec<EditState>,
    redos: Vec<EditState>,
    /// The change that a following one of the same kind joins.
    joins: Option<Change>,
    shaped: Option<TextLayout>,
    shaped_placeholder: Option<TextLayout>,
    /// The width of the text as of the last layout.
    width: f32,
    /// The height of the box as of the last layout.
    shown: f32,
    most_height: f32,
    /// How far down the text is scrolled.
    scroll: f32,
    /// The caret moved, so the next layout scrolls to it.
    follow: bool,
    /// Whether the caret and the selection show.
    active: bool,
    dragging: bool,
    /// Someone else keeps the undo steps, and may want Command with Return.
    handed_on: bool,
    margin: Option<Margin>,
    /// The line, counted from 0, that is lit.
    lit: Option<usize>,
}

impl TextArea {
    /// `placeholder` is a hint shown while it is empty, and `limit` counts characters.
    pub fn new(label: &str, placeholder: &str, limit: usize) -> Self {
        Self {
            label: label.into(),
            placeholder: placeholder.into(),
            limit,
            edit: EditState::default(),
            side: CaretSide::Next,
            column: None,
            undos: Vec::new(),
            redos: Vec::new(),
            joins: None,
            shaped: None,
            shaped_placeholder: None,
            width: 0.0,
            shown: 0.0,
            most_height: f32::INFINITY,
            scroll: 0.0,
            follow: true,
            active: true,
            dragging: false,
            handed_on: false,
            margin: None,
            lit: None,
        }
    }

    /// Leaves undo, redo and Command with Return to whatever is around it.
    pub fn without_undo(mut self) -> Self {
        self.handed_on = true;
        self
    }

    /// Adds a column of numbers at the left, one for each line. A click on one lets another
    /// be typed, and Return then sends [`Action::Submitted`].
    pub fn margin(mut self) -> Self {
        self.margin = Some(Margin {
            numbers: Vec::new(),
            typing: None,
            typed: None,
            shaped: Vec::new(),
        });
        self
    }

    /// Replaces the text, without saying so. The caret stays as near as it can.
    pub fn set_text(&mut self, text: &str) {
        if self.edit.text() == text {
            return;
        }
        let mut caret = self.edit.caret().min(text.len());
        while !text.is_char_boundary(caret) {
            caret -= 1;
        }
        self.edit.select_all();
        self.edit.insert(text);
        self.edit.set_selection(caret, caret);
        self.shaped = None;
        self.joins = None;
        self.column = None;
        if let Some(margin) = &mut self.margin {
            margin.typing = None;
        }
    }

    pub fn set_numbers(&mut self, numbers: Vec<Option<i64>>) {
        if let Some(margin) = &mut self.margin {
            margin.numbers = numbers;
        }
    }

    pub fn set_lit(&mut self, line: Option<usize>) {
        self.lit = line;
    }

    /// The line that the caret is in, counted from 0.
    pub fn caret_line(&self) -> usize {
        let before = &self.edit.text()[..self.edit.caret()];
        before.matches('\n').count()
    }

    /// Where a line starts in the text.
    fn line_start(&self, line: usize) -> Option<usize> {
        let text = self.edit.text();
        let breaks = text.match_indices('\n').map(|(at, _)| at + 1);
        std::iter::once(0).chain(breaks).nth(line)
    }

    /// Puts the caret at the start of a line, if there is such a line.
    pub fn go_to_line(&mut self, line: usize) {
        if let Some(start) = self.line_start(line) {
            self.select_to(start, false);
            self.side = CaretSide::Next;
        }
    }

    /// Starts typing the number of a line.
    pub fn type_number(&mut self, line: usize) {
        self.go_to_line(line);
        if let Some(margin) = &mut self.margin {
            margin.typing = Some((line, String::new()));
        }
    }

    /// The line and the number that were typed in the margin, once. No number means that the
    /// line is to have none.
    pub fn take_number(&mut self) -> Option<(usize, Option<i64>)> {
        self.margin.as_mut()?.typed.take()
    }

    fn margin_width(&self) -> f32 {
        if self.margin.is_some() { MARGIN } else { 0.0 }
    }

    /// Takes the keys and the text while a number is being typed. Returns `None` if none is.
    fn number_event(&mut self, ctx: &mut EventCtx, event: &Event) -> Option<Handled> {
        let margin = self.margin.as_mut()?;
        let (line, typed) = margin.typing.as_mut()?;
        match event {
            Event::Text(text) => {
                let digits = text.chars().filter(char::is_ascii_digit);
                let room = DIGITS - typed.len();
                typed.extend(digits.take(room));
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => match key {
                Key::Enter => {
                    margin.typed = Some((*line, typed.parse().ok()));
                    margin.typing = None;
                    ctx.emit(Action::Submitted);
                }
                Key::Escape => margin.typing = None,
                Key::Backspace => {
                    typed.pop();
                }
                Key::Tab => return Some(Handled::No),
                _ => {}
            },
            Event::PointerDown { .. } | Event::FocusLost => {
                margin.typing = None;
                return None;
            }
            _ => return None,
        }
        ctx.redraw();
        Some(Handled::Yes)
    }

    /// Makes it no higher than this.
    pub fn height(mut self, height: f32) -> Self {
        self.most_height = height;
        self
    }

    pub fn text(&self) -> &str {
        self.edit.text()
    }

    pub fn set_placeholder(&mut self, placeholder: &str) {
        if self.placeholder != placeholder {
            self.placeholder = placeholder.into();
            self.shaped_placeholder = None;
        }
    }

    /// Hides the caret and the selection while something else in the same widget has the
    /// keyboard.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn shape(&mut self, text: &mut TextSystem) -> TextLayout {
        let width = self.width;
        let shown = self.edit.text();
        self.shaped
            .get_or_insert_with(|| text.layout(shown, look::TEXT, Some(width)))
            .clone()
    }

    #[cfg(test)]
    fn line_height(&self) -> f32 {
        let layout = self.shaped.as_ref();
        layout.map_or(0.0, |layout| layout.caret(0, CaretSide::Next).h)
    }

    /// Where the caret is within the text.
    fn caret_rect(&self, layout: &TextLayout) -> Rect {
        layout.caret(self.edit.caret(), self.side)
    }

    /// The text offset nearest a place, and which side of a wrap it is on.
    fn place(layout: &TextLayout, point: [f32; 2]) -> (usize, CaretSide) {
        let offset = layout.offset_at(point);
        let next = layout.caret(offset, CaretSide::Next);
        let on_line = point[1] >= next.y && point[1] < next.y + next.h;
        let side = if on_line {
            CaretSide::Next
        } else {
            CaretSide::Previous
        };
        (offset, side)
    }

    fn select_to(&mut self, offset: usize, extend: bool) {
        let anchor = if extend { self.edit.anchor() } else { offset };
        self.edit.set_selection(anchor, offset);
        self.joins = None;
        self.follow = true;
    }

    /// Keeps the text as it is now, to be undone back to.
    fn remember(&mut self, change: Change) {
        if change == Change::Other || self.joins != Some(change) {
            if self.undos.len() == MOST_UNDOS {
                self.undos.remove(0);
            }
            self.undos.push(self.edit.clone());
        }
        self.redos.clear();
        self.joins = Some(change);
    }

    fn changed(&mut self, ctx: &mut EventCtx) {
        self.shaped = None;
        self.side = CaretSide::Next;
        self.column = None;
        self.follow = true;
        ctx.redraw();
        ctx.emit(Action::TextChanged);
    }

    fn undo(&mut self, redo: bool, ctx: &mut EventCtx) {
        let (from, to) = if redo {
            (&mut self.redos, &mut self.undos)
        } else {
            (&mut self.undos, &mut self.redos)
        };
        if let Some(state) = from.pop() {
            to.push(std::mem::replace(&mut self.edit, state));
            self.joins = None;
            self.changed(ctx);
        }
    }

    /// Replaces the selection with as much of `text` as there is room for.
    fn insert(&mut self, text: &str, change: Change, ctx: &mut EventCtx) {
        let text = lines(text);
        let selected = self.edit.selected_text().map_or(0, |s| s.chars().count());
        let mut room = self.limit + selected - self.edit.text().chars().count().min(self.limit);
        let mut end = 0;
        for piece in text.graphemes(true) {
            let count = piece.chars().count();
            if count > room {
                break;
            }
            room -= count;
            end += piece.len();
        }
        if end == 0 {
            return;
        }
        // A new word is a new step to undo.
        let change = match change {
            Change::Typing if text.ends_with(char::is_whitespace) => Change::Other,
            change => change,
        };
        let joins = change == Change::Other && text == " " && self.joins == Some(Change::Typing);
        if joins {
            self.redos.clear();
            self.joins = None;
        } else {
            self.remember(change);
        }
        self.edit.insert(&text[..end]);
        self.changed(ctx);
    }

    fn delete(&mut self, movement: Movement, ctx: &mut EventCtx) {
        let mut after = self.edit.clone();
        after.delete(movement);
        if after.text().len() != self.edit.text().len() {
            self.remember(Change::Deleting);
            self.edit = after;
            self.changed(ctx);
        }
    }

    /// Deletes from the caret to a place, if nothing is selected.
    fn delete_to(&mut self, offset: usize, ctx: &mut EventCtx) {
        if self.edit.selection().is_empty() {
            self.edit.set_selection(self.edit.caret(), offset);
        }
        if !self.edit.selection().is_empty() {
            self.remember(Change::Other);
            self.edit.insert("");
            self.changed(ctx);
        }
    }

    /// Returns whether the selected text, if any, reached the clipboard.
    fn copy(&self, ctx: &mut EventCtx) -> bool {
        let Some(selected) = self.edit.selected_text() else {
            return false;
        };
        match ctx.clipboard.write(selected) {
            Ok(()) => true,
            Err(error) => {
                ctx.report_error(error);
                false
            }
        }
    }

    fn shortcut(&mut self, letter: char, shift: bool, ctx: &mut EventCtx) {
        match letter {
            'a' => {
                self.edit.select_all();
                self.joins = None;
            }
            'c' => {
                self.copy(ctx);
            }
            // Only cut what was safely copied.
            'x' if self.copy(ctx) => {
                self.remember(Change::Other);
                self.edit.insert("");
                self.changed(ctx);
            }
            'v' => match ctx.clipboard.read() {
                Ok(text) => self.insert(&text.unwrap_or_default(), Change::Other, ctx),
                Err(error) => ctx.report_error(error),
            },
            'z' => self.undo(shift, ctx),
            _ => {}
        }
        ctx.redraw();
    }

    /// The start or end of the line that the caret is on.
    fn line_end(&mut self, end: bool, ctx: &mut EventCtx) -> (usize, CaretSide) {
        let layout = self.shape(ctx.text);
        let caret = self.caret_rect(&layout);
        let x = if end { 1.0e6 } else { 0.0 };
        Self::place(&layout, [x, caret.y + caret.h / 2.0])
    }

    /// A line up or down, as near as can be to the same place across.
    fn vertical(&mut self, down: bool, extend: bool, ctx: &mut EventCtx) {
        let layout = self.shape(ctx.text);
        let caret = self.caret_rect(&layout);
        let x = *self.column.get_or_insert(caret.x);
        let y = match down {
            true => caret.y + 1.5 * caret.h,
            false => caret.y - 0.5 * caret.h,
        };
        let (offset, side) = if y < 0.0 {
            (0, CaretSide::Next)
        } else if y >= layout.height() {
            (self.edit.text().len(), CaretSide::Previous)
        } else {
            Self::place(&layout, [x, y])
        };
        self.select_to(offset, extend);
        self.side = side;
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, ctx: &mut EventCtx) -> Handled {
        let Modifiers {
            shift,
            command,
            word,
            control,
        } = modifiers;
        if let Key::Character(letter) = key {
            if command {
                if letter == 'z' && self.handed_on {
                    return Handled::No;
                }
                if !matches!(letter, 'a' | 'c' | 'x' | 'v' | 'z') {
                    return Handled::No;
                }
                self.shortcut(letter, shift, ctx);
            } else if control && !word {
                // The Control shortcuts that every text field on a Mac has.
                match letter {
                    'a' | 'e' => {
                        let (offset, side) = self.line_end(letter == 'e', ctx);
                        self.select_to(offset, shift);
                        self.side = side;
                    }
                    'k' => {
                        let (offset, _) = self.line_end(true, ctx);
                        self.delete_to(offset, ctx);
                    }
                    _ => return Handled::No,
                }
                ctx.redraw();
            }
            // Otherwise it arrives again as text.
            return Handled::Yes;
        }
        let line = command && !word;
        let column = self.column.take();
        match key {
            Key::Enter if command && self.handed_on => return Handled::No,
            Key::Enter => self.insert("\n", Change::Other, ctx),
            Key::Space => {}
            Key::Backspace | Key::Delete => {
                let back = key == Key::Backspace;
                if line {
                    let (offset, _) = self.line_end(!back, ctx);
                    self.delete_to(offset, ctx);
                } else {
                    let movement = match (back, word) {
                        (true, true) => Movement::PreviousWord,
                        (false, true) => Movement::NextWord,
                        (true, false) => Movement::Previous,
                        (false, false) => Movement::Next,
                    };
                    self.delete(movement, ctx);
                }
            }
            Key::Up | Key::Down if command => {
                let end = if key == Key::Up {
                    0
                } else {
                    self.edit.text().len()
                };
                self.select_to(end, shift);
                self.side = CaretSide::Previous;
                if end == 0 {
                    self.side = CaretSide::Next;
                }
            }
            Key::Up | Key::Down => {
                self.column = column;
                self.vertical(key == Key::Down, shift, ctx);
            }
            Key::Left | Key::Right if !line => {
                let movement = match (key == Key::Left, word) {
                    (true, true) => Movement::PreviousWord,
                    (false, true) => Movement::NextWord,
                    (true, false) => Movement::Previous,
                    (false, false) => Movement::Next,
                };
                self.edit.move_caret(movement, shift);
                self.side = CaretSide::Next;
                self.joins = None;
                self.follow = true;
            }
            Key::Left | Key::Right | Key::Home | Key::End => {
                let (offset, side) = self.line_end(matches!(key, Key::Right | Key::End), ctx);
                self.select_to(offset, shift);
                self.side = side;
            }
            _ => return Handled::No,
        }
        ctx.redraw();
        Handled::Yes
    }

    /// The place in the text under the pointer.
    fn under(&mut self, point: [f32; 2], text: &mut TextSystem) -> (usize, CaretSide) {
        let layout = self.shape(text);
        let x = point[0] - look::PADDING - self.margin_width();
        let y = point[1] - INSET + self.scroll;
        Self::place(&layout, [x, y.clamp(0.0, (layout.height() - 1.0).max(0.0))])
    }

    fn pointer_down(
        &mut self,
        point: [f32; 2],
        clicks: u32,
        modifiers: Modifiers,
        ctx: &mut EventCtx,
    ) {
        ctx.request_focus();
        ctx.redraw();
        let (offset, side) = self.under(point, ctx.text);
        self.column = None;
        self.joins = None;
        self.dragging = clicks <= 1;
        match clicks {
            0 | 1 => {
                self.select_to(offset, modifiers.shift);
                self.side = side;
            }
            2 => self.edit.select_word(offset),
            // The paragraph.
            _ => {
                let text = self.edit.text();
                let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
                let end = text[offset..]
                    .find('\n')
                    .map_or(text.len(), |at| offset + at);
                self.edit.set_selection(start, end);
            }
        }
    }

    /// The areas behind the selected text, one for the first line, one for the last and one
    /// for all between.
    fn highlights(&self, layout: &TextLayout) -> Vec<Rect> {
        let selection = self.edit.selection();
        if selection.is_empty() {
            return Vec::new();
        }
        let a = layout.caret(selection.start, CaretSide::Next);
        let b = layout.caret(selection.end, CaretSide::Previous);
        if (a.y - b.y).abs() < 1.0 {
            return vec![Rect::new(a.x, a.y, (b.x - a.x).max(0.0), a.h)];
        }
        let between = (b.y - a.y - a.h).max(0.0);
        vec![
            Rect::new(a.x, a.y, (self.width - a.x).max(0.0), a.h),
            Rect::new(0.0, a.y + a.h, self.width, between),
            Rect::new(0.0, b.y, b.x, b.h),
        ]
    }

    /// Shapes the numbers of the lines that show.
    fn shape_numbers(&mut self, layout: &TextLayout, text: &mut TextSystem) {
        let Some(margin) = &mut self.margin else {
            return;
        };
        margin.shaped.clear();
        let typed = self.edit.text();
        if typed.is_empty() {
            return;
        }
        // The last line that starts above the top, so that a wrapped line keeps its number.
        let mut offset = 0;
        for (line, words) in typed.split('\n').enumerate() {
            let top = layout.caret(offset, CaretSide::Next).y;
            offset += words.len() + 1;
            if top - self.scroll > self.shown {
                break;
            }
            let number = match &margin.typing {
                Some((typing, digits)) if *typing == line => format!("{digits}_"),
                _ => match margin.numbers.get(line).copied().flatten() {
                    Some(number) => number.to_string(),
                    None => "–".into(),
                },
            };
            let shaped = text.layout(&number, look::SMALL_TEXT, None);
            if top - self.scroll >= -shaped.height() {
                margin.shaped.push((top, shaped));
            }
        }
    }

    /// The line whose number is at this height in the box.
    fn number_at(&mut self, y: f32, text: &mut TextSystem) -> Option<usize> {
        if self.edit.text().is_empty() {
            return None;
        }
        let layout = self.shape(text);
        let (offset, _) = Self::place(&layout, [0.0, y - INSET + self.scroll]);
        let below = y - INSET + self.scroll >= layout.height();
        (!below).then(|| self.edit.text()[..offset].matches('\n').count())
    }

    fn furthest(&self) -> f32 {
        let height = self.shaped.as_ref().map_or(0.0, TextLayout::height);
        (height + 2.0 * INSET - self.shown).max(0.0)
    }
}

/// Keeps line breaks as one kind, and drops what cannot be seen.
fn lines(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let spaced = text.chars().map(|c| match c {
        '\r' | '\u{2028}' | '\u{2029}' => '\n',
        '\t' => ' ',
        c => c,
    });
    spaced.filter(|c| *c == '\n' || !c.is_control()).collect()
}

impl Widget for TextArea {
    fn takes_text(&self) -> bool {
        true
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let width = (max.w - 2.0 * look::PADDING - self.margin_width()).max(0.0);
        if width != self.width {
            (self.width, self.shaped, self.shaped_placeholder) = (width, None, None);
        }
        let size = Size::new(max.w, max.h.min(self.most_height));
        self.shown = size.h;
        let layout = self.shape(ctx.text);
        let placeholder = &self.placeholder;
        self.shaped_placeholder
            .get_or_insert_with(|| ctx.text.layout(placeholder, look::TEXT, Some(width)));
        if std::mem::take(&mut self.follow) {
            let caret = self.caret_rect(&layout);
            let below = caret.y + caret.h + 2.0 * INSET - self.shown;
            self.scroll = self.scroll.max(below).min(caret.y);
        }
        self.scroll = self.scroll.clamp(0.0, self.furthest());
        self.shape_numbers(&layout, ctx.text);
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if let Some(handled) = self.number_event(ctx, event) {
            return handled;
        }
        if let Event::PointerDown { point, .. } = event
            && point[0] < self.margin_width()
        {
            if let Some(line) = self.number_at(point[1], ctx.text) {
                ctx.request_focus();
                self.type_number(line);
                ctx.redraw();
            }
            return Handled::Yes;
        }
        match event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => self.pointer_down(*point, *clicks, *modifiers, ctx),
            Event::PointerMove { point } if self.dragging => {
                let (offset, side) = self.under(*point, ctx.text);
                self.select_to(offset, true);
                self.side = side;
                ctx.redraw();
            }
            Event::PointerUp { .. } | Event::PointerCancel | Event::FocusLost => {
                self.dragging = false;
            }
            Event::Scroll { delta, .. } => {
                let before = self.scroll;
                self.scroll = (before + delta[1]).clamp(0.0, self.furthest());
                if self.scroll != before {
                    ctx.redraw();
                }
            }
            Event::KeyDown { key, modifiers, .. } => return self.key(*key, *modifiers, ctx),
            // A line break is a key press, which may also send this.
            Event::Text(text) => {
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                self.insert(&text, Change::Typing, ctx);
            }
            Event::ReplaceBefore { text, units } => {
                let mut after = self.edit.clone();
                after.replace_before(*units, &lines(text));
                if after.text().chars().count() <= self.limit {
                    self.remember(Change::Other);
                    self.edit = after;
                    self.changed(ctx);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let focused = ctx.focused() && self.active;
        look::field(scene, theme, rect, focused);
        let (Some(layout), Some(placeholder)) = (&self.shaped, &self.shaped_placeholder) else {
            return;
        };
        let left = rect.x + look::PADDING + self.margin_width();
        let origin = [left, rect.y + INSET - self.scroll];
        let [x, y] = origin;
        if let Some(margin) = &self.margin {
            scene.push_clip(Rect::new(
                rect.x,
                rect.y + 1.0,
                rect.w,
                (rect.h - 2.0).max(0.0),
            ));
            for (top, number) in &margin.shaped {
                scene.push(Primitive::Text {
                    layout: number.clone(),
                    origin: [x - look::PADDING - number.width(), y + top],
                    color: theme.faint_text(),
                });
            }
            scene.pop_clip();
        }
        if let Some(start) = self.lit.and_then(|line| self.line_start(line)) {
            let end = self.edit.text()[start..].find('\n');
            let end = end.map_or(self.edit.text().len(), |at| start + at);
            let top = layout.caret(start, CaretSide::Next).y;
            let last = layout.caret(end, CaretSide::Previous);
            let area = Rect::new(rect.x + 1.0, y + top, rect.w - 2.0, last.y + last.h - top);
            scene.push_clip(rect);
            scene.fill(area, 0.0, theme.control_hovered());
            scene.pop_clip();
        }
        // One extra point on each side leaves room for the caret.
        scene.push_clip(Rect::new(
            x - 1.0,
            rect.y + 1.0,
            self.width + 2.0,
            (rect.h - 2.0).max(0.0),
        ));
        if focused {
            for area in self.highlights(layout) {
                let area = Rect::new(x + area.x, y + area.y, area.w, area.h);
                scene.fill(area, 0.0, theme.selection());
            }
        }
        let empty = self.edit.text().is_empty();
        scene.push(Primitive::Text {
            layout: if empty { placeholder } else { layout }.clone(),
            origin,
            color: if empty {
                theme.faint_text()
            } else {
                theme.text()
            },
        });
        if focused {
            let caret = self.caret_rect(layout);
            let area = Rect::new(x + caret.x - 0.75, y + caret.y, 1.5, caret.h);
            scene.fill(area, 0.0, theme.accent());
            ctx.set_caret_area(area);
        }
        scene.pop_clip();
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Text
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(Role::MultilineTextInput);
        node.set_label(self.label.as_str());
        node.set_value(self.edit.text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        testing::{COMMAND, Fixture, NONE, SHIFT, WORD, actions},
        tree::{Outcome, WidgetId},
    };

    struct Area {
        f: Fixture,
        id: WidgetId,
    }

    impl Area {
        fn with(text: &str) -> Self {
            let widget = TextArea::new("Message", "What happened?", 2000).height(80.0);
            let (f, id) = Fixture::with(widget);
            let mut area = Self { f, id };
            if !text.is_empty() {
                area.paste(text);
            }
            area
        }

        fn paste(&mut self, text: &str) -> Outcome {
            self.f.clipboard.text = Some(text.into());
            let out = self.command('v');
            self.f.layout();
            out
        }

        fn type_text(&mut self, text: &str) {
            for c in text.chars() {
                self.f.send(Event::Text(c.to_string()));
            }
            self.f.layout();
        }

        fn command(&mut self, letter: char) -> Outcome {
            self.f.key(Key::Character(letter), COMMAND)
        }

        fn widget(&self) -> &TextArea {
            self.f.tree.get(self.id).unwrap()
        }

        fn text(&self) -> &str {
            self.widget().text()
        }

        fn caret(&self) -> usize {
            self.widget().edit.caret()
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            self.f.key(key, modifiers);
            self.f.layout();
        }

        fn lines(&self) -> usize {
            let layout = self.widget().shaped.as_ref().unwrap();
            let line = layout.caret(0, CaretSide::Next).h;
            (layout.height() / line).round() as usize
        }
    }

    #[test]
    fn a_margin_takes_a_number_for_a_line() {
        let widget = TextArea::new("Words", "", 2000).without_undo().margin();
        let (f, id) = Fixture::with(widget);
        let mut area = Area { f, id };
        area.paste("one\ntwo");
        let line = {
            let layout = area.widget().shaped.as_ref().unwrap();
            layout.caret(0, CaretSide::Next).h
        };
        let at = area.f.tree.rect(id);
        area.f.send(Event::PointerDown {
            point: [at.x + 10.0, at.y + INSET + 1.5 * line],
            clicks: 1,
            modifiers: NONE,
        });
        area.type_text("1x7");
        assert_eq!(area.text(), "one\ntwo");
        area.key(Key::Backspace, NONE);
        area.type_text("2");
        let out = area.f.key(Key::Enter, NONE);
        assert_eq!(actions(out), [Action::Submitted]);
        let widget = area.f.tree.get_mut::<TextArea>(id).unwrap();
        assert_eq!(widget.take_number(), Some((1, Some(12))));
        assert_eq!(widget.take_number(), None);
        // Undo and Command with Return are left for others.
        assert!(!area.command('z').used);
        assert!(!area.f.key(Key::Enter, COMMAND).used);
        assert_eq!(area.text(), "one\ntwo");
    }

    const LONG: &str = "one two three four five six seven eight nine ten eleven twelve \
        thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty";

    #[test]
    fn long_text_wraps_and_paragraphs_stay() {
        let t = Area::with(LONG);
        assert!(t.lines() > 1, "{}", t.lines());
        assert_eq!(t.text(), LONG);
        let t = Area::with("a\r\n\r\nb\tc\u{1b}");
        assert_eq!(t.text(), "a\n\nb c");
        assert_eq!(t.lines(), 3);
    }

    #[test]
    fn a_word_wider_than_the_box_is_broken() {
        let address = format!("https://example.com/{}", "a".repeat(400));
        let t = Area::with(&address);
        assert!(t.lines() > 2, "{}", t.lines());
        let widget = t.widget();
        assert!(widget.shaped.as_ref().unwrap().width() <= widget.width);
    }

    #[test]
    fn enter_starts_a_new_line_once() {
        let mut t = Area::with("a");
        t.key(Key::Enter, NONE);
        // The window may send the key's own text as well.
        t.f.send(Event::Text("\r".into()));
        t.type_text("b");
        assert_eq!(t.text(), "a\nb");
    }

    #[test]
    fn up_and_down_move_between_wrapped_lines() {
        let mut t = Area::with(LONG);
        let end = t.caret();
        t.key(Key::Up, NONE);
        let above = t.caret();
        assert!(above > 0 && above < end, "{above}");
        t.key(Key::Down, NONE);
        assert_eq!(t.caret(), end);
        for _ in 0..20 {
            t.key(Key::Up, NONE);
        }
        assert_eq!(t.caret(), 0);
        for _ in 0..20 {
            t.key(Key::Down, NONE);
        }
        assert_eq!(t.caret(), end);
    }

    #[test]
    fn home_and_end_stay_on_their_line() {
        let mut t = Area::with("first\nsecond\nthird");
        t.key(Key::Up, NONE);
        t.key(Key::Home, NONE);
        assert_eq!(t.caret(), 6);
        t.key(Key::End, NONE);
        assert_eq!(t.caret(), 12);
        t.key(Key::Up, COMMAND);
        assert_eq!(t.caret(), 0);
        t.key(Key::Down, COMMAND);
        assert_eq!(t.caret(), t.text().len());
        let mut t = Area::with(LONG);
        t.key(Key::Up, COMMAND);
        t.key(Key::Right, COMMAND);
        let end = t.caret();
        assert!(end > 0 && end < LONG.len());
        t.key(Key::Left, COMMAND);
        assert_eq!(t.caret(), 0);
    }

    #[test]
    fn it_takes_no_more_than_its_limit() {
        let mut t = Area::with("");
        t.paste(&"é".repeat(2500));
        assert_eq!(t.text().chars().count(), 2000);
        t.type_text("x");
        assert_eq!(t.text().chars().count(), 2000);
        // Replacing a selection makes room for only as much.
        t.command('a');
        t.paste(&"a".repeat(1999));
        t.paste("bcd");
        assert_eq!(t.text().chars().count(), 2000);
        assert!(t.text().ends_with("ab"));
    }

    #[test]
    fn selection_copy_cut_paste_and_undo() {
        let mut t = Area::with("one two");
        t.key(
            Key::Left,
            Modifiers {
                shift: true,
                ..WORD
            },
        );
        t.command('x');
        assert_eq!(t.text(), "one ");
        assert_eq!(t.f.clipboard.text.as_deref(), Some("two"));
        t.command('v');
        t.command('v');
        assert_eq!(t.text(), "one twotwo");
        t.command('z');
        assert_eq!(t.text(), "one two");
        t.command('z');
        t.command('z');
        assert_eq!(t.text(), "one two", "back to before the cut");
        t.f.key(
            Key::Character('z'),
            Modifiers {
                shift: true,
                ..COMMAND
            },
        );
        assert_eq!(t.text(), "one ");
        t.command('a');
        t.command('c');
        assert_eq!(t.f.clipboard.text.as_deref(), Some("one "));
        t.key(Key::Left, NONE);
        t.key(Key::Right, SHIFT);
        t.type_text("O");
        assert_eq!(t.text(), "One ");
    }

    #[test]
    fn words_typed_together_are_undone_together() {
        let mut t = Area::with("");
        t.type_text("hello world");
        t.command('z');
        assert_eq!(t.text(), "hello ");
        t.command('z');
        assert_eq!(t.text(), "");
    }

    #[test]
    fn a_drag_selects_across_lines_and_scrolling_follows_the_caret() {
        let mut t = Area::with(&"line\n".repeat(20));
        assert!(t.widget().scroll > 0.0, "the caret is in view");
        t.key(Key::Up, COMMAND);
        assert_eq!(t.widget().scroll, 0.0);
        let rect = t.f.tree.rect(t.id);
        let start = [rect.x + look::PADDING, rect.y + INSET + 2.0];
        t.f.down(start, 1, NONE);
        let line = t.widget().line_height();
        t.f.send(Event::PointerMove {
            point: [start[0] + 200.0, start[1] + line],
        });
        t.f.up([start[0] + 200.0, start[1] + line]);
        assert_eq!(t.widget().edit.selected_text(), Some("line\nline"));
        t.f.down(start, 2, NONE);
        t.f.up(start);
        assert_eq!(t.widget().edit.selected_text(), Some("line"));
        t.f.send(Event::Scroll {
            point: start,
            delta: [0.0, 30.0],
        });
        t.f.layout();
        assert_eq!(t.widget().scroll, 30.0);
    }

    #[test]
    fn changes_are_reported() {
        let mut t = Area::with("");
        assert_eq!(
            actions(t.f.send(Event::Text("a".into()))),
            [Action::TextChanged]
        );
        assert_eq!(
            actions(t.f.key(Key::Backspace, NONE)),
            [Action::TextChanged]
        );
        assert_eq!(actions(t.f.key(Key::Backspace, NONE)), []);
    }
}
