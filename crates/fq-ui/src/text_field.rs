//! A single line of editable text.

use std::{cell::OnceCell, ops::Range};

use accesskit::{TextDirection, TextPosition, TextSelection};
use fq_gfx::{CaretSide, Primitive, Rect, Scene, TextLayout, TextSystem};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    access::{AccessCtx, Request},
    edit::{EditState, Movement, is_part_of_a_word},
    icon::{self, Icon},
    look,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Size, Widget,
    },
};

const LABEL_HEIGHT: f32 = 22.0;
const SNUG_PADDING: f32 = 5.0;

pub struct TextField {
    label: String,
    placeholder: String,
    edit: EditState,
    shaped_label: Option<TextLayout>,
    shaped_placeholder: Option<TextLayout>,
    /// The shown text, or `None` when it must be measured again.
    shaped: Option<TextLayout>,
    /// `shaped` as screen readers are told about it. Worked out only if one
    /// asks, because it is slow for long text.
    runs: OnceCell<Vec<Run>>,
    /// How far the text is moved left to keep the caret visible.
    scroll: f32,
    /// The width available for text, as of the last layout.
    width: f32,
    dragging: bool,
    /// Whether the label is above the field.
    shows_label: bool,
    /// See [`set_active`](Self::set_active).
    active: bool,
    /// Drawn before the text.
    icon: Option<Icon>,
    /// The height of the part to type in.
    height: f32,
    /// Between the ends of the field and its text.
    padding: f32,
}

impl TextField {
    /// `placeholder` is a hint shown while the field is empty.
    pub fn new(label: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            placeholder: placeholder.into(),
            edit: EditState::default(),
            shaped_label: None,
            shaped_placeholder: None,
            shaped: None,
            runs: OnceCell::new(),
            scroll: 0.0,
            width: 0.0,
            dragging: false,
            shows_label: true,
            active: true,
            icon: None,
            height: look::CONTROL_HEIGHT,
            padding: look::PADDING,
        }
    }

    /// Draws a picture at the start of the field, before the text.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Makes the part to type in higher than other controls.
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// Leaves less room at both ends, for a field with very little of it.
    pub fn snug(mut self) -> Self {
        self.padding = SNUG_PADDING;
        self
    }

    /// Hides the caret and the selection while something else in the same widget has the
    /// keyboard.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// From the left of the field to where the text starts.
    fn inset(&self) -> f32 {
        let icon = self.icon.map_or(0.0, |_| icon::SIZE + look::BUTTON_PADDING);
        self.padding + icon
    }

    /// Shows only the part to type in, without the label above it.
    pub fn bare(mut self) -> Self {
        self.shows_label = false;
        self
    }

    fn label_height(&self) -> f32 {
        if self.shows_label { LABEL_HEIGHT } else { 0.0 }
    }

    /// The text, without any composition.
    pub fn text(&self) -> &str {
        self.edit.text()
    }

    /// Replaces the text without reporting it, and drops any composition. Call
    /// it through [`Tree::change`](crate::tree::Tree::change).
    pub fn set_text(&mut self, text: &str, ctx: &mut EventCtx) {
        if self.edit.shown_composition().is_some() {
            ctx.reset_input_method();
        }
        self.edit.set_text(&one_line(text));
        self.shaped = None;
    }

    /// Measures the shown text if it changed, and keeps the caret in view.
    fn shape(&mut self, text: &mut TextSystem) -> TextLayout {
        let shown = self.edit.shown_text();
        if self.shaped.is_none() {
            self.runs.take();
        }
        let layout = self
            .shaped
            .get_or_insert_with(|| text.layout(&shown, look::TEXT, None))
            .clone();
        let end = layout.caret(shown.len(), CaretSide::Previous).x;
        let furthest = (layout.width().max(end) - self.width).max(0.0);
        if let Some(caret) = self.edit.shown_caret() {
            let x = layout.caret(caret, CaretSide::Next).x;
            self.scroll = self.scroll.min(x).max(x - self.width);
        }
        self.scroll = self.scroll.clamp(0.0, furthest);
        layout
    }

    fn runs(&self, layout: &TextLayout) -> &[Run] {
        self.runs
            .get_or_init(|| Run::split(&self.edit.shown_text(), layout))
    }

    /// Finishes any composition as shown, before the field changes otherwise.
    fn finish_composition(&mut self, ctx: &mut EventCtx) {
        if self.edit.finish_composition() {
            self.shaped = None;
            ctx.reset_input_method();
            ctx.emit(Action::TextChanged);
        }
    }

    fn insert(&mut self, text: &str, ctx: &mut EventCtx) {
        let text = one_line(text);
        if !text.is_empty() {
            self.edit.commit_composition(&text);
            self.shaped = None;
            ctx.emit(Action::TextChanged);
        }
    }

    fn replace_before(&mut self, units: usize, text: &str, ctx: &mut EventCtx) {
        self.edit.replace_before(units, &one_line(text));
        self.shaped = None;
        ctx.emit(Action::TextChanged);
    }

    /// Shows unfinished text. It can be kept as it is, so it follows the same
    /// rules as finished text.
    fn compose(&mut self, text: &str, cursor: Option<(usize, usize)>, ctx: &mut EventCtx) {
        // Removing characters moves the cursor.
        let place = |at| one_line(&text[..text.floor_char_boundary(at)]).len();
        let cursor = cursor.map(|(start, end)| (place(start), place(end)));
        self.edit.set_composition(&one_line(text), cursor);
        self.shaped = None;
        ctx.redraw();
    }

    fn delete(&mut self, movement: Movement, ctx: &mut EventCtx) {
        let length = self.edit.text().len();
        self.edit.delete(movement);
        if self.edit.text().len() != length {
            self.shaped = None;
            ctx.emit(Action::TextChanged);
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

    fn shortcut(&mut self, letter: char, ctx: &mut EventCtx) -> Handled {
        if !matches!(letter, 'a' | 'c' | 'x' | 'v') {
            return Handled::No;
        }
        self.finish_composition(ctx);
        match letter {
            'a' => self.edit.select_all(),
            'c' => {
                self.copy(ctx);
            }
            // Only cut what was safely copied.
            'x' if self.copy(ctx) => {
                self.edit.insert("");
                self.shaped = None;
                ctx.emit(Action::TextChanged);
            }
            'v' => match ctx.clipboard.read() {
                Ok(text) => self.insert(&text.unwrap_or_default(), ctx),
                Err(error) => ctx.report_error(error),
            },
            _ => {}
        }
        ctx.redraw();
        Handled::Yes
    }

    /// The Control shortcuts that every text field on a Mac has.
    fn control_shortcut(&mut self, letter: char, extend: bool, ctx: &mut EventCtx) -> Handled {
        if !matches!(letter, 'a' | 'e' | 'k') {
            return Handled::No;
        }
        self.finish_composition(ctx);
        match letter {
            'a' => self.edit.move_caret(Movement::Start, extend),
            'e' => self.edit.move_caret(Movement::End, extend),
            _ => self.delete(Movement::End, ctx),
        }
        ctx.redraw();
        Handled::Yes
    }

    fn key(&mut self, key: Key, modifiers: Modifiers, ctx: &mut EventCtx) -> Handled {
        if let Key::Character(letter) = key {
            return if modifiers.command {
                self.shortcut(letter, ctx)
            } else if modifiers.control && !modifiers.word {
                self.control_shortcut(letter, modifiers.shift, ctx)
            } else {
                will_be_typed(modifiers)
            };
        }
        // The same key can mean both, and then moving by word wins.
        let word = modifiers.word;
        let line = modifiers.command && !word;
        let layout = self.shape(ctx.text);
        let start = layout.caret(0, CaretSide::Next).x;
        let end = layout.caret(self.edit.shown_text().len(), CaretSide::Previous);
        let right_to_left = end.x < start;
        let back = match key {
            Key::Left => !right_to_left,
            Key::Right => right_to_left,
            Key::Backspace | Key::Home | Key::Up => true,
            Key::Delete | Key::End | Key::Down => false,
            Key::Space => return will_be_typed(modifiers),
            Key::Enter => {
                self.finish_composition(ctx);
                ctx.emit(Action::Submitted);
                return Handled::Yes;
            }
            _ => return Handled::No,
        };
        let whole = line || matches!(key, Key::Home | Key::End | Key::Up | Key::Down);
        let movement = match (back, whole, word) {
            (true, true, _) => Movement::Start,
            (false, true, _) => Movement::End,
            (true, _, true) => Movement::PreviousWord,
            (false, _, true) => Movement::NextWord,
            (true, ..) => Movement::Previous,
            (false, ..) => Movement::Next,
        };
        self.finish_composition(ctx);
        if matches!(key, Key::Backspace | Key::Delete) {
            self.delete(movement, ctx);
        } else {
            self.edit.move_caret(movement, modifiers.shift);
        }
        ctx.redraw();
        Handled::Yes
    }

    /// The text offset under the pointer, and whether the pointer is over the
    /// character before that offset.
    fn offset_at(&mut self, point: [f32; 2], text: &mut TextSystem) -> (usize, bool) {
        let layout = self.shape(text);
        let x = point[0] - self.inset() + self.scroll;
        let offset = layout.offset_at([x, layout.height() / 2.0]);
        let before = layout.caret(offset, CaretSide::Previous).x;
        let neighbour = layout.caret(offset.saturating_sub(1), CaretSide::Next).x;
        (offset, (neighbour < before) == (x < before))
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
        self.finish_composition(ctx);
        let (offset, over_previous) = self.offset_at(point, ctx.text);
        self.dragging = clicks <= 1;
        match clicks {
            0 | 1 if modifiers.shift => self.edit.set_selection(self.edit.anchor(), offset),
            0 | 1 => self.edit.set_selection(offset, offset),
            2 if over_previous => self.edit.select_word(offset.saturating_sub(1)),
            2 => self.edit.select_word(offset),
            _ => self.edit.select_all(),
        }
    }

    /// The areas behind the selected text. Text in one direction needs one,
    /// but mixed directions can split the selection into several.
    fn highlights(&self, layout: &TextLayout) -> Vec<[f32; 2]> {
        let text = self.edit.text();
        let selection = self.edit.selection();
        let piece = |start, end| {
            let a = layout.caret(start, CaretSide::Next).x;
            let b = layout.caret(end, CaretSide::Previous).x;
            [a.min(b), a.max(b)]
        };
        if !text.chars().any(may_run_right_to_left) {
            return vec![piece(selection.start, selection.end)];
        }
        let selected = &text[selection.clone()];
        let characters = selected.grapheme_indices(true);
        characters
            .map(|(i, c)| piece(selection.start + i, selection.start + i + c.len()))
            .collect()
    }
}

/// Text in one direction, as screen readers are told about it.
struct Run {
    /// Where it starts within the shown text.
    start: usize,
    /// How many bytes each character has.
    lengths: Vec<u8>,
    /// Where each character starts and ends on screen, in reading order.
    edges: Vec<[f32; 2]>,
    right_to_left: bool,
}

/// `accesskit` counts the characters in a run, and their bytes, in one byte.
const RUN_LIMIT: usize = u8::MAX as usize;

impl Run {
    fn len(&self) -> usize {
        self.lengths.iter().map(|length| usize::from(*length)).sum()
    }

    /// Splits text into runs. There is always at least one.
    fn split(text: &str, layout: &TextLayout) -> Vec<Self> {
        let mut runs: Vec<Self> = Vec::new();
        for (mut start, character) in text.grapheme_indices(true) {
            let end = start + character.len();
            let mut from = layout.caret(start, CaretSide::Next).x;
            let to = layout.caret(end, CaretSide::Previous).x;
            // Something without a width goes the way of its neighbour.
            let before = runs.last().is_some_and(|run| run.right_to_left);
            let right_to_left = to < from || (to == from && before);
            while start < end {
                let length = text[start..end].floor_char_boundary(RUN_LIMIT);
                let last = runs.last().filter(|run| {
                    run.right_to_left == right_to_left && run.lengths.len() < RUN_LIMIT
                });
                if last.is_none() {
                    runs.push(Self {
                        start,
                        lengths: Vec::new(),
                        edges: Vec::new(),
                        right_to_left,
                    });
                }
                let run = runs.last_mut().expect("a run was just added");
                run.lengths.push(length as u8);
                run.edges.push([from, to]);
                // Only a character too long for one length has a second piece.
                (start, from) = (start + length, to);
            }
        }
        if runs.is_empty() {
            runs.push(Self {
                start: 0,
                lengths: Vec::new(),
                edges: Vec::new(),
                right_to_left: false,
            });
        }
        runs
    }

    /// The left and right ends.
    fn ends(&self) -> [f32; 2] {
        let all = || self.edges.iter().flatten().copied();
        match all().next() {
            Some(first) => [all().fold(first, f32::min), all().fold(first, f32::max)],
            None => [0.0, 0.0],
        }
    }

    /// The run and character at a text offset.
    fn find(runs: &[Self], offset: usize) -> (usize, usize) {
        let index = runs.partition_point(|run| run.start <= offset);
        let index = index.saturating_sub(1);
        let mut at = runs[index].start;
        let mut lengths = runs[index].lengths.iter();
        let before = lengths.position(|length| {
            let found = at >= offset;
            at += usize::from(*length);
            found
        });
        (index, before.unwrap_or(runs[index].lengths.len()))
    }

    /// The text offset of a character, or of the nearest end if there is none.
    fn offset(runs: &[Self], (run, character): (u32, usize)) -> usize {
        match runs.get(run as usize) {
            Some(run) => {
                let before = run.lengths.iter().take(character);
                run.start + before.map(|length| usize::from(*length)).sum::<usize>()
            }
            None => runs.last().map_or(0, |run| run.start + run.len()),
        }
    }
}

/// Uses up a key that arrives again as text, so that nothing else acts on it.
fn will_be_typed(modifiers: Modifiers) -> Handled {
    match modifiers.command || modifiers.control {
        true => Handled::No,
        false => Handled::Yes,
    }
}

/// Fields hold one line, so line breaks and tabs become spaces.
fn one_line(text: &str) -> String {
    let text = text.replace("\r\n", " ");
    let spaced = text.chars().map(|c| match c {
        '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
        c => c,
    });
    spaced.filter(|c| !c.is_control()).collect()
}

/// Whether a character belongs to a block for right-to-left scripts, or is a
/// mark that changes direction.
fn may_run_right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8FF}' | '\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2066}'..='\u{2069}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}'
        | '\u{10800}'..='\u{10FFF}' | '\u{1E800}'..='\u{1EFFF}')
}

impl Widget for TextField {
    fn takes_text(&self) -> bool {
        true
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        if self.shaped_label.is_none() {
            self.shaped_label = Some(ctx.text.layout(&self.label, look::TEXT, None));
        }
        if self.shaped_placeholder.is_none() {
            let layout = ctx.text.layout(&self.placeholder, look::TEXT, None);
            self.shaped_placeholder = Some(layout);
        }
        self.width = (max.w - self.inset() - self.padding).max(0.0);
        self.shape(ctx.text);
        Size::new(max.w, (self.label_height() + self.height).min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::PointerDown {
                point,
                clicks,
                modifiers,
            } => self.pointer_down(*point, *clicks, *modifiers, ctx),
            Event::PointerMove { point } if self.dragging => {
                let (offset, _) = self.offset_at(*point, ctx.text);
                self.edit.set_selection(self.edit.anchor(), offset);
                ctx.redraw();
            }
            Event::PointerUp { .. } if self.dragging => self.dragging = false,
            Event::KeyDown { key, modifiers, .. } => return self.key(*key, *modifiers, ctx),
            Event::Text(text) => self.insert(text, ctx),
            Event::ReplaceBefore { text, units } => self.replace_before(*units, text, ctx),
            Event::Composition { text, cursor } => self.compose(text, *cursor, ctx),
            Event::PointerCancel => self.dragging = false,
            Event::FocusLost => {
                self.dragging = false;
                self.finish_composition(ctx);
            }
            Event::Access(Request::SetText(text)) => {
                let changed = one_line(text) != self.text();
                self.set_text(text, ctx);
                ctx.redraw();
                if changed {
                    ctx.emit(Action::TextChanged);
                }
            }
            Event::Access(Request::SelectText { anchor, caret }) => {
                let layout = self.shape(ctx.text);
                let runs = self.runs(&layout);
                let [anchor, caret] = [anchor, caret].map(|at| Run::offset(runs, *at));
                // Keeps the shown text as it is, so the offsets still fit.
                self.finish_composition(ctx);
                self.edit.set_selection(anchor, caret);
                ctx.redraw();
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let has_keyboard = ctx.focused() && self.active;
        let rect = ctx.rect();
        if let (true, Some(layout)) = (self.shows_label, &self.shaped_label) {
            scene.push(Primitive::Text {
                layout: layout.clone(),
                origin: [rect.x, rect.y],
                color: theme.faint_text(),
            });
        }
        let label = self.label_height();
        let field = Rect::new(rect.x, rect.y + label, rect.w, rect.h - label);
        look::field(scene, theme, field, has_keyboard);
        let Some(layout) = &self.shaped else {
            return;
        };

        let left = field.x + self.inset();
        if let Some(icon) = self.icon {
            let x = field.x + self.padding + icon::SIZE / 2.0;
            icon.paint(scene, [x, field.y + field.h / 2.0], theme.faint_text());
        }
        let place = |layout: &TextLayout| field.y + (field.h - layout.height()) / 2.0;
        let (x, y) = (left - self.scroll, place(layout));
        // One extra point on each side leaves room for the caret.
        scene.push_clip(Rect::new(left - 1.0, field.y, self.width + 2.0, field.h));
        let composition = self.edit.shown_composition();
        if has_keyboard && composition.is_none() && self.edit.selected_text().is_some() {
            for [start, end] in self.highlights(layout) {
                let area = Rect::new(x + start, y, end - start, layout.height());
                scene.fill(area, 0.0, theme.selection());
            }
        }
        if let (true, Some(placeholder)) =
            (self.edit.shown_text().is_empty(), &self.shaped_placeholder)
        {
            scene.push(Primitive::Text {
                layout: placeholder.clone(),
                origin: [left, place(placeholder)],
                color: theme.faint_text(),
            });
        }
        scene.push(Primitive::Text {
            layout: layout.clone(),
            origin: [x, y],
            color: theme.text(),
        });
        // Underline unfinished text, and thicken the part being converted.
        let clause = self.edit.shown_clause().filter(|clause| !clause.is_empty());
        for (part, thickness) in [(composition, 1.0), (clause, 2.0)] {
            if let Some(part) = part {
                let a = layout.caret(part.start, CaretSide::Next).x;
                let b = layout.caret(part.end, CaretSide::Previous).x;
                let line = Rect::new(
                    x + a.min(b),
                    y + layout.height() - 1.0,
                    (a - b).abs(),
                    thickness,
                );
                scene.fill(line, 0.0, theme.text());
            }
        }
        if has_keyboard {
            let shown = self.edit.shown_caret();
            // The input method's window still needs a place when it hides the caret.
            let offset = shown
                .or(self.edit.shown_composition().map(|c| c.end))
                .unwrap_or(0);
            let caret = layout.caret(offset, CaretSide::Next);
            let area = Rect::new(x + caret.x - 0.75, y + caret.y, 1.5, caret.h);
            if shown.is_some() {
                scene.fill(area, 0.0, theme.accent());
            }
            ctx.set_caret_area(area);
        }
        scene.pop_clip();
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Text
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::TextInput);
        node.set_label(self.label.as_str());
        node.set_placeholder(self.placeholder.as_str());
        node.set_value(self.edit.shown_text());
        node.add_action(accesskit::Action::Focus);
        node.add_action(accesskit::Action::SetValue);
        node.add_action(accesskit::Action::SetTextSelection);
    }

    fn access_parts(&self, ctx: &mut AccessCtx) {
        let Some(layout) = &self.shaped else {
            return;
        };
        let shown = self.edit.shown_text();
        let words: Vec<usize> = shown
            .split_word_bound_indices()
            .filter(|(_, word)| word.chars().any(is_part_of_a_word))
            .map(|(start, _)| start)
            .collect();
        let rect = ctx.rect();
        let left = rect.x + self.inset() - self.scroll;
        let label = self.label_height();
        let y = rect.y + label + (rect.h - label - layout.height()) / 2.0;
        let runs = self.runs(layout);
        for (i, run) in runs.iter().enumerate() {
            let text: Range<usize> = run.start..run.start + run.len();
            let [start, end] = run.ends();
            let origin = if run.right_to_left { end } else { start };
            let positions = run.edges.iter().map(|[from, _]| (from - origin).abs());
            let widths = run.edges.iter().map(|[from, to]| (to - from).abs());
            let starts = words.iter().filter(|word| text.contains(word));
            let starts = starts.map(|word| Run::find(runs, *word).1 as u8);

            let mut node = accesskit::Node::new(accesskit::Role::TextRun);
            node.set_value(&shown[text.clone()]);
            node.set_character_lengths(run.lengths.as_slice());
            node.set_character_positions(positions.collect::<Vec<_>>());
            node.set_character_widths(widths.collect::<Vec<_>>());
            node.set_word_starts(starts.collect::<Vec<_>>());
            node.set_text_direction(match run.right_to_left {
                true => TextDirection::RightToLeft,
                false => TextDirection::LeftToRight,
            });
            if let Some(before) = i.checked_sub(1) {
                node.set_previous_on_line(ctx.part_id(before as u32));
            }
            if i + 1 < runs.len() {
                node.set_next_on_line(ctx.part_id(i as u32 + 1));
            }
            let area = Rect::new(left + start, y, end - start, layout.height());
            ctx.add(i as u32, area, node);
        }
        let place = |offset| {
            let (run, character_index) = Run::find(runs, offset);
            TextPosition {
                node: ctx.part_id(run as u32),
                character_index,
            }
        };
        // A composition replaces the selection, and has a caret of its own.
        let [anchor, caret] = match self.edit.shown_composition() {
            Some(composition) => [self.edit.shown_caret().unwrap_or(composition.end); 2],
            None => [self.edit.anchor(), self.edit.caret()],
        };
        let selection = TextSelection {
            anchor: place(anchor),
            focus: place(caret),
        };
        ctx.node().set_text_selection(selection);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        testing::{COMMAND, CONTROL, Fixture, NONE, SHIFT, WORD, actions},
        tree::{Outcome, WidgetId},
    };

    struct Field {
        f: Fixture,
        id: WidgetId,
    }

    impl Field {
        fn with(text: &str) -> Self {
            let (f, id) = Fixture::with(TextField::new("Name", "Untitled"));
            let mut field = Self { f, id };
            if !text.is_empty() {
                field.type_text(text);
            }
            field
        }

        fn type_text(&mut self, text: &str) -> Outcome {
            self.f.send(Event::Text(text.into()))
        }

        fn compose(&mut self, text: &str) -> Outcome {
            let cursor = (!text.is_empty()).then_some((text.len(), text.len()));
            self.f.send(Event::Composition {
                text: text.into(),
                cursor,
            })
        }

        fn widget(&self) -> &TextField {
            self.f.tree.get(self.id).unwrap()
        }

        fn text(&self) -> &str {
            self.widget().text()
        }

        /// A point in the window at the caret for a text offset.
        fn point(&self, offset: usize) -> [f32; 2] {
            let rect = self.f.tree.rect(self.id);
            let layout = self.widget().shaped.as_ref().unwrap();
            let x = layout.caret(offset, CaretSide::Next).x - self.widget().scroll;
            [rect.x + look::PADDING + x, rect.y + LABEL_HEIGHT + 16.0]
        }
    }

    #[test]
    fn typing_and_deleting_report_changes() {
        let mut t = Field::with("");
        assert_eq!(actions(t.type_text("hé")), [Action::TextChanged]);
        assert_eq!(
            actions(t.f.key(Key::Backspace, NONE)),
            [Action::TextChanged]
        );
        assert_eq!(t.text(), "h");
        t.f.key(Key::Backspace, NONE);
        assert_eq!(actions(t.f.key(Key::Backspace, NONE)), []);
        assert_eq!(actions(t.f.key(Key::Enter, NONE)), [Action::Submitted]);
    }

    #[test]
    fn control_characters_never_enter_the_text() {
        let mut t = Field::with("");
        assert_eq!(actions(t.type_text("\u{7f}")), []);
        t.type_text("a\r\nb\tc\u{1b}");
        assert_eq!(t.text(), "a b c");
    }

    #[test]
    fn a_composition_cannot_bring_in_a_second_line() {
        let mut t = Field::with("");
        t.f.send(Event::Composition {
            text: "a\u{1b}\nb".into(),
            cursor: Some((3, 4)),
        });
        assert_eq!(t.widget().edit.shown_text(), "a b");
        assert_eq!(t.widget().edit.shown_clause(), Some(2..3));
        t.f.down(t.point(0), 1, NONE);
        assert_eq!(t.text(), "a b");
    }

    #[test]
    fn an_accent_can_replace_the_letter_before_it() {
        let mut t = Field::with("cafe");
        let outcome = t.f.send(Event::ReplaceBefore {
            text: "é".into(),
            units: 1,
        });
        assert_eq!(actions(outcome), [Action::TextChanged]);
        assert_eq!(t.text(), "café");
    }

    #[test]
    fn a_cancelled_drag_stops_selecting() {
        let mut t = Field::with("one two");
        t.f.down(t.point(0), 1, NONE);
        t.f.send(Event::PointerCancel);
        t.f.send(Event::PointerMove { point: t.point(7) });
        assert!(t.widget().edit.selection().is_empty());
    }

    #[test]
    fn copy_cut_paste_and_select_all() {
        let mut t = Field::with("one two");
        t.f.key(Key::Character('c'), COMMAND);
        assert_eq!(t.f.clipboard.text, None, "nothing is selected");
        t.f.key(Key::Character('a'), COMMAND);
        t.f.key(Key::Character('c'), COMMAND);
        assert_eq!(t.f.clipboard.text.as_deref(), Some("one two"));
        t.f.key(Key::Right, NONE);
        t.f.key(Key::Character('v'), COMMAND);
        assert_eq!(t.text(), "one twoone two");
        t.f.key(Key::Character('a'), COMMAND);
        let cut = t.f.key(Key::Character('x'), COMMAND);
        assert_eq!(actions(cut), [Action::TextChanged]);
        assert_eq!(t.text(), "");
        assert_eq!(t.f.clipboard.text.as_deref(), Some("one twoone two"));
    }

    #[test]
    fn a_failed_cut_keeps_the_text() {
        let mut t = Field::with("one");
        t.f.clipboard.broken = true;
        t.f.key(Key::Character('a'), COMMAND);
        let cut = t.f.key(Key::Character('x'), COMMAND);
        assert_eq!(cut.error.as_deref(), Some("broken"));
        assert_eq!(t.text(), "one");
        let paste = t.f.key(Key::Character('v'), COMMAND);
        assert_eq!(paste.error.as_deref(), Some("broken"));
        assert_eq!(t.text(), "one");
    }

    #[test]
    fn keys_move_and_delete_by_character_word_and_line() {
        let mut t = Field::with("one two three");
        t.f.key(Key::Left, WORD);
        assert_eq!(t.widget().edit.caret(), 8);
        t.f.key(Key::Left, COMMAND);
        assert_eq!(t.widget().edit.caret(), 0);
        t.f.key(Key::Right, WORD);
        t.f.key(Key::Right, NONE);
        assert_eq!(t.widget().edit.caret(), 4);
        t.f.key(Key::End, SHIFT);
        assert_eq!(t.widget().edit.selected_text(), Some("two three"));
        t.f.key(Key::Right, NONE);
        t.f.key(Key::Backspace, WORD);
        assert_eq!(t.text(), "one two ");
        t.f.key(Key::Backspace, COMMAND);
        assert_eq!(t.text(), "");
    }

    #[test]
    fn on_systems_where_control_does_both_words_win_but_shortcuts_work() {
        let both = Modifiers {
            command: true,
            word: true,
            ..NONE
        };
        let mut t = Field::with("one two");
        t.f.key(Key::Left, both);
        assert_eq!(t.widget().edit.caret(), 4);
        t.f.key(Key::Character('a'), both);
        assert_eq!(t.widget().edit.selected_text(), Some("one two"));
    }

    #[test]
    fn typed_keys_are_used_but_other_shortcuts_are_not() {
        let mut t = Field::with("");
        let mut ctx_used = |key, modifiers| {
            let mut services = crate::tree::Services {
                text: &mut t.f.text,
                clipboard: &mut t.f.clipboard,
            };
            let event = Event::KeyDown {
                key,
                modifiers,
                repeat: false,
            };
            t.f.tree.event(&event, &mut services).used
        };
        assert!(ctx_used(Key::Space, NONE), "space must not reach play");
        assert!(ctx_used(Key::Character('r'), NONE));
        assert!(!ctx_used(Key::Character('s'), COMMAND));
        assert!(!ctx_used(Key::Escape, NONE));
        let control = Modifiers {
            control: true,
            ..NONE
        };
        assert!(!ctx_used(Key::Character('r'), control), "types nothing");
        assert!(!ctx_used(Key::Space, control));
    }

    #[test]
    fn a_composition_is_shown_but_only_reported_once_finished() {
        let mut t = Field::with("x");
        assert_eq!(actions(t.compose("に")), []);
        assert_eq!(t.text(), "x");
        assert_eq!(t.widget().edit.shown_text(), "xに");
        t.compose("");
        assert_eq!(actions(t.type_text("日本")), [Action::TextChanged]);
        assert_eq!(t.text(), "x日本");
    }

    #[test]
    fn clicking_or_leaving_keeps_the_composition_and_resets_the_input_method() {
        let mut t = Field::with("x");
        t.compose("に");
        let outcome = t.f.down(t.point(0), 1, NONE);
        assert!(outcome.reset_input_method);
        assert_eq!((t.text(), t.widget().edit.caret()), ("xに", 0));

        t.compose("´");
        let other = t.f.add(TextField::new("Other", ""));
        let outcome = t.f.focus(other);
        assert!(outcome.reset_input_method);
        assert_eq!(t.text(), "´xに");
    }

    #[test]
    fn the_caret_area_follows_the_composition() {
        let mut t = Field::with("abc");
        let before = t.f.caret().unwrap();
        t.compose("にほん");
        let after = t.f.caret().unwrap();
        // How far depends on the fonts installed.
        assert!(after.x > before.x);
        let rect = t.f.tree.rect(t.id);
        assert!(after.y > rect.y + LABEL_HEIGHT && after.y + after.h < rect.y + rect.h);
    }

    #[test]
    fn there_is_no_caret_without_the_keyboard() {
        let mut t = Field::with("abc");
        t.f.tree.set_window_active(false);
        assert_eq!(t.f.caret(), None);
    }

    #[test]
    fn long_text_scrolls_to_keep_the_caret_visible() {
        let mut t = Field::with(&"wide words ".repeat(20));
        let rect = t.f.tree.rect(t.id);
        let visible = rect.x..rect.x + rect.w;
        assert!(visible.contains(&t.f.caret().unwrap().x));
        assert!(t.widget().scroll > 0.0);
        t.f.key(Key::Home, NONE);
        assert_eq!(t.widget().scroll, 0.0);
        assert!(visible.contains(&t.f.caret().unwrap().x));
    }

    #[test]
    fn the_mouse_places_the_caret_and_selects() {
        let mut t = Field::with("one two");
        t.f.down(t.point(1), 1, NONE);
        t.f.send(Event::PointerMove { point: t.point(5) });
        t.f.up(t.point(5));
        assert_eq!(t.widget().edit.selected_text(), Some("ne t"));
        t.f.send(Event::PointerMove { point: t.point(7) });
        assert_eq!(t.widget().edit.selected_text(), Some("ne t"));
        t.f.down(t.point(7), 1, SHIFT);
        assert_eq!(t.widget().edit.selected_text(), Some("ne two"));
    }

    #[test]
    fn double_clicks_select_the_word_under_the_pointer() {
        let mut t = Field::with("one two");
        // The right half of the "e" is nearest to the caret after it.
        let [x, y] = t.point(3);
        t.f.down([x - 1.0, y], 2, NONE);
        assert_eq!(t.widget().edit.selected_text(), Some("one"));
        t.f.down(t.point(5), 2, NONE);
        assert_eq!(t.widget().edit.selected_text(), Some("two"));
        t.f.down(t.point(5), 3, NONE);
        assert_eq!(t.widget().edit.selected_text(), Some("one two"));
    }

    /// Needs a Hebrew font.
    #[cfg(target_os = "macos")]
    #[test]
    fn arrows_follow_the_screen_in_right_to_left_text() {
        let mut t = Field::with("שלום");
        t.f.key(Key::Right, NONE);
        assert_eq!(t.widget().edit.caret(), 6);
        t.f.key(Key::Left, NONE);
        assert_eq!(t.widget().edit.caret(), 8);
    }

    #[test]
    fn replacing_the_text_resets_the_input_method() {
        let mut t = Field::with("x");
        let set = |t: &mut Field, text: &'static str| {
            let change = move |field: &mut TextField, ctx: &mut EventCtx| {
                field.set_text(text, ctx);
            };
            t.f.change(t.id, change)
        };
        assert!(!set(&mut t, "y").reset_input_method);
        t.compose("に");
        let outcome = set(&mut t, "");
        assert!(outcome.reset_input_method);
        assert_eq!(outcome.actions, [], "the program knows already");
        assert_eq!(t.widget().edit.shown_text(), "");
    }

    #[test]
    fn it_describes_itself() {
        let mut t = Field::with("Kick");
        t.compose("に");
        let node = t.f.access(t.id);
        assert_eq!(node.role(), accesskit::Role::TextInput);
        assert_eq!(node.label(), Some("Name"));
        // As in other Mac apps, this includes unfinished text. It must match
        // the text runs, which say where each character is on screen.
        assert_eq!(node.value(), Some("Kickに"));
        assert_eq!(node.placeholder(), Some("Untitled"));
    }

    const CONTROL_SHIFT: Modifiers = Modifiers {
        shift: true,
        ..CONTROL
    };

    impl Field {
        fn control(&mut self, letter: char, modifiers: Modifiers) -> Outcome {
            let outcome = self.f.key(Key::Character(letter), modifiers);
            assert!(outcome.used, "{letter} is a shortcut");
            assert!(outcome.redraw);
            outcome
        }

        fn select(&mut self, anchor: usize, caret: usize) {
            let change = |field: &mut TextField, _: &mut EventCtx| {
                field.edit.set_selection(anchor, caret);
            };
            let _ = self.f.change(self.id, change);
        }

        fn ends(&self) -> (usize, usize) {
            (self.widget().edit.anchor(), self.widget().edit.caret())
        }
    }

    #[test]
    fn control_a_and_e_move_to_the_start_and_end() {
        // The second is Hebrew, whose start is on the right.
        for text in ["one two", "שלום"] {
            let mut t = Field::with(text);
            let end = text.len();
            t.select(2, 4);
            assert_eq!(actions(t.control('a', CONTROL)), []);
            assert_eq!(t.ends(), (0, 0));
            t.control('e', CONTROL);
            assert_eq!(t.ends(), (end, end));

            t.select(2, 4);
            t.control('a', CONTROL_SHIFT);
            assert_eq!(t.ends(), (2, 0));
            t.control('e', CONTROL_SHIFT);
            assert_eq!(t.ends(), (2, end));
            assert_eq!(t.text(), text);
        }
    }

    #[test]
    fn control_k_deletes_the_selection_or_the_rest() {
        for (text, rest) in [("one two", "on"), ("שלום", "ש")] {
            let mut t = Field::with(text);
            t.f.clipboard.text = Some("kept".into());
            t.select(2, 2);
            assert_eq!(actions(t.control('k', CONTROL)), [Action::TextChanged]);
            assert_eq!(t.text(), rest);
            assert_eq!(actions(t.control('k', CONTROL)), [], "nothing is left");

            let mut t = Field::with(text);
            t.f.clipboard.text = Some("kept".into());
            t.select(0, 2);
            assert_eq!(actions(t.control('k', CONTROL)), [Action::TextChanged]);
            assert_eq!(t.text(), &text[2..]);
            assert_eq!(t.ends(), (0, 0));
            assert_eq!(t.f.clipboard.text.as_deref(), Some("kept"));
        }
    }

    #[test]
    fn control_shortcuts_finish_a_composition_first() {
        for (letter, text, caret) in [('a', "xにyz", 0), ('e', "xにyz", 6), ('k', "xに", 4)] {
            let mut t = Field::with("xyz");
            t.select(1, 1);
            t.compose("に");
            let outcome = t.control(letter, CONTROL);
            assert!(outcome.reset_input_method);
            assert!(actions(outcome).contains(&Action::TextChanged));
            assert_eq!((t.text(), t.ends()), (text, (caret, caret)));
        }
    }

    #[test]
    fn other_uses_of_control_are_left_alone() {
        let with = |modifiers: Modifiers| Modifiers {
            control: true,
            ..modifiers
        };
        let mut t = Field::with("one two");
        t.select(2, 2);
        t.compose("に");
        for (letter, modifiers) in [('r', CONTROL), ('c', CONTROL), ('k', with(WORD))] {
            let outcome = t.f.key(Key::Character(letter), modifiers);
            assert_eq!(outcome, Outcome::default());
        }
        assert_eq!(t.widget().edit.shown_text(), "onにe two");
        // Command decides when both are held, as before.
        t.f.key(Key::Character('a'), with(COMMAND));
        assert_eq!(t.widget().edit.selected_text(), Some("onにe two"));
        assert!(!t.f.key(Key::Character('k'), with(COMMAND)).used);
        assert_eq!(t.text(), "onにe two");
    }
}
