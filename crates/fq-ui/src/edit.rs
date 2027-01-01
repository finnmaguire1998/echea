//! Editing one line of text, without knowing how it looks.
//!
//! Every offset is a count of UTF-8 bytes. The caret and both ends of the
//! selection always rest between visible characters.

use std::{borrow::Cow, ops::Range};

use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

/// Where the caret can go, in reading order. In Arabic or Hebrew text the next
/// character is on the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Movement {
    Previous,
    Next,
    PreviousWord,
    NextWord,
    Start,
    End,
}

/// Text with a caret, a selection and possibly a composition.
///
/// A composition is unfinished text from an input method, such as Japanese
/// before its characters are chosen. It is kept apart from the text and takes
/// the place of the selection on screen, so cancelling it restores everything.
#[derive(Clone, Debug, Default)]
pub struct EditState {
    text: String,
    /// The end of the selection that stays put.
    anchor: usize,
    /// The end of the selection that moves.
    caret: usize,
    composition: Option<Composition>,
}

#[derive(Clone, Debug)]
struct Composition {
    text: String,
    /// The part being converted, or an empty range for a plain caret.
    cursor: Option<Range<usize>>,
}

impl EditState {
    /// The text, without any composition.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces everything, and puts the caret at the end.
    pub fn set_text(&mut self, text: &str) {
        *self = Self::default();
        self.insert(text);
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The end of the selection that stays put while the caret moves.
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    /// The text to copy, if any is selected.
    pub fn selected_text(&self) -> Option<&str> {
        Some(&self.text[self.selection()]).filter(|text| !text.is_empty())
    }

    pub fn set_selection(&mut self, anchor: usize, caret: usize) {
        self.finish_composition();
        self.anchor = self.snap_back(anchor);
        self.caret = self.snap_back(caret);
    }

    pub fn select_all(&mut self) {
        self.set_selection(0, self.text.len());
    }

    /// Selects the word, space or punctuation around an offset.
    pub fn select_word(&mut self, offset: usize) {
        self.finish_composition();
        let mut pieces = self.text.split_word_bound_indices();
        let piece = pieces.find(|(start, piece)| offset < start + piece.len());
        let piece = piece.or_else(|| self.text.split_word_bound_indices().next_back());
        if let Some((start, piece)) = piece {
            let end = start + piece.len();
            self.set_selection(start, end);
        }
    }

    /// Moves the caret. `extend` keeps the other end of the selection in place.
    pub fn move_caret(&mut self, movement: Movement, extend: bool) {
        self.finish_composition();
        let selection = self.selection();
        self.caret = match movement {
            Movement::Previous if !extend && !selection.is_empty() => selection.start,
            Movement::Next if !extend && !selection.is_empty() => selection.end,
            _ => self.destination(movement),
        };
        if !extend {
            self.anchor = self.caret;
        }
    }

    /// Replaces the selection with finished text.
    pub fn insert(&mut self, text: &str) {
        self.finish_composition();
        self.replace_selection(text);
    }

    /// Deletes the selection, or else everything the movement passes over.
    pub fn delete(&mut self, movement: Movement) {
        self.finish_composition();
        if self.selection().is_empty() {
            self.caret = self.destination(movement);
        }
        self.replace_selection("");
    }

    pub fn delete_backward(&mut self) {
        self.delete(Movement::Previous);
    }

    /// Shows unfinished text. Empty text cancels the composition.
    ///
    /// `cursor` is a range within `text`. Without one, the caret is hidden.
    pub fn set_composition(&mut self, text: &str, cursor: Option<(usize, usize)>) {
        self.composition = (!text.is_empty()).then(|| Composition {
            text: text.to_owned(),
            cursor: cursor.map(|(start, end)| {
                let start = text.floor_char_boundary(start);
                start..text.floor_char_boundary(end).max(start)
            }),
        });
    }

    /// Replaces the composition, and the selection it covered, with final text.
    pub fn commit_composition(&mut self, text: &str) {
        self.composition = None;
        self.replace_selection(text);
    }

    /// Replaces the selection and some text before it, measured in UTF-16
    /// units. Cancels any composition.
    pub fn replace_before(&mut self, units: usize, new: &str) {
        self.composition = None;
        let selection = self.selection();
        let (mut start, mut left) = (selection.start, units);
        // This may take only part of a visible character, such as its accent.
        for c in self.text[..selection.start].chars().rev() {
            if left == 0 {
                break;
            }
            left = left.saturating_sub(c.len_utf16());
            start -= c.len_utf8();
        }
        (self.anchor, self.caret) = (start, selection.end);
        self.replace_selection(new);
    }

    /// Keeps the composition exactly as shown. Returns whether there was one,
    /// in which case the input method must be told to forget it.
    pub fn finish_composition(&mut self) -> bool {
        let Some(composition) = self.composition.take() else {
            return false;
        };
        self.replace_selection(&composition.text);
        true
    }

    /// The text to draw, including any composition.
    pub fn shown_text(&self) -> Cow<'_, str> {
        let Some(composition) = &self.composition else {
            return Cow::Borrowed(&self.text);
        };
        let mut shown = self.text.clone();
        shown.replace_range(self.selection(), &composition.text);
        Cow::Owned(shown)
    }

    /// Where the composition is within the shown text.
    pub fn shown_composition(&self) -> Option<Range<usize>> {
        let start = self.selection().start;
        let composition = self.composition.as_ref()?;
        Some(start..start + composition.text.len())
    }

    /// The part of the composition being converted, within the shown text.
    pub fn shown_clause(&self) -> Option<Range<usize>> {
        let start = self.selection().start;
        let cursor = self.composition.as_ref()?.cursor.clone()?;
        Some(start + cursor.start..start + cursor.end)
    }

    /// The caret within the shown text, unless the input method hides it.
    pub fn shown_caret(&self) -> Option<usize> {
        match self.composition {
            Some(_) => self.shown_clause().map(|clause| clause.end),
            None => Some(self.caret),
        }
    }

    fn replace_selection(&mut self, new: &str) {
        let selection = self.selection();
        let end = selection.start + new.len();
        self.text.replace_range(selection, new);
        // New text can join with its neighbours into one visible character.
        self.caret = self.snap_forward(end);
        self.anchor = self.caret;
    }

    fn destination(&self, movement: Movement) -> usize {
        let caret = self.caret;
        let pieces = self.text.split_word_bound_indices();
        let mut words = pieces.filter(|(_, piece)| piece.chars().any(is_part_of_a_word));
        match movement {
            Movement::Previous => self.step_back(caret),
            Movement::Next => self.step_forward(caret),
            Movement::PreviousWord => words
                .take_while(|(start, _)| *start < caret)
                .last()
                .map_or(0, |(start, _)| start),
            Movement::NextWord => words
                .find_map(|(start, word)| Some(start + word.len()).filter(|end| *end > caret))
                .unwrap_or(self.text.len()),
            Movement::Start => 0,
            Movement::End => self.text.len(),
        }
    }

    fn step_back(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        // The whole text is supplied, so looking for a boundary cannot fail.
        let found = cursor.prev_boundary(&self.text, 0);
        found.ok().flatten().unwrap_or(0)
    }

    fn step_forward(&self, offset: usize) -> usize {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        let found = cursor.next_boundary(&self.text, 0);
        found.ok().flatten().unwrap_or(self.text.len())
    }

    fn is_between_characters(&self, offset: usize) -> bool {
        let mut cursor = GraphemeCursor::new(offset, self.text.len(), true);
        cursor.is_boundary(&self.text, 0).unwrap_or(false)
    }

    fn snap_back(&self, offset: usize) -> usize {
        let offset = self.text.floor_char_boundary(offset);
        if self.is_between_characters(offset) {
            offset
        } else {
            self.step_back(offset)
        }
    }

    fn snap_forward(&self, offset: usize) -> usize {
        if self.is_between_characters(offset) {
            offset
        } else {
            self.step_forward(offset)
        }
    }
}

/// Letters, numbers and emoji. Spaces and punctuation only separate words.
pub(crate) fn is_part_of_a_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\u{2600}'..='\u{27BF}' | '\u{1F000}'..='\u{1FAFF}')
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAMILY: &str = "👩‍👩‍👧";

    fn with(text: &str) -> EditState {
        let mut e = EditState::default();
        e.insert(text);
        e
    }

    #[test]
    fn backspace_removes_a_whole_visible_character() {
        let mut e = EditState::default();
        e.insert("a👩‍👩‍👧");
        e.delete_backward();
        assert_eq!(e.text(), "a");
    }

    #[test]
    fn committing_replaces_the_composition() {
        let mut e = EditState::default();
        e.insert("x");
        e.set_composition("に", None);
        e.set_composition("にほ", None);
        e.commit_composition("日本");
        assert_eq!(e.text(), "x日本");
    }

    #[test]
    fn cancelling_a_composition_leaves_no_trace() {
        let mut e = EditState::default();
        e.insert("x");
        e.set_composition("に", None);
        e.set_composition("", None);
        assert_eq!(e.text(), "x");
    }

    #[test]
    fn text_leaves_out_the_composition_but_shown_text_has_it() {
        let mut e = with("ab");
        e.move_caret(Movement::Previous, false);
        e.set_composition("に", Some((3, 3)));
        assert_eq!(e.text(), "ab");
        assert_eq!(e.shown_text(), "aにb");
        assert_eq!(e.shown_composition(), Some(1..4));
        assert_eq!(e.shown_caret(), Some(4));
    }

    #[test]
    fn the_input_method_can_hide_the_caret() {
        let mut e = with("a");
        e.set_composition("に", None);
        assert_eq!(e.shown_caret(), None);
    }

    #[test]
    fn a_composition_covers_the_selection_and_cancelling_restores_it() {
        let mut e = with("abc");
        e.select_all();
        e.set_composition("に", None);
        assert_eq!(e.shown_text(), "に");
        e.set_composition("", None);
        assert_eq!((e.text(), e.selection()), ("abc", 0..3));
        e.set_composition("に", None);
        e.commit_composition("日");
        assert_eq!(e.text(), "日");
    }

    #[test]
    fn text_before_the_caret_can_be_replaced() {
        let mut edit = with("cafe");
        edit.replace_before(1, "é");
        assert_eq!((edit.text(), edit.caret()), ("café", 5));
        let mut edit = with("a🎸b");
        edit.set_selection(5, 5);
        edit.replace_before(2, "x");
        assert_eq!((edit.text(), edit.caret()), ("axb", 2));
        edit.replace_before(9, "");
        assert_eq!((edit.text(), edit.caret()), ("b", 0));
        // Only the combining accent goes, not the letter beneath it.
        let mut edit = with("e\u{301}");
        edit.replace_before(1, "\u{300}");
        assert_eq!(edit.text(), "e\u{300}");
    }

    #[test]
    fn finishing_a_composition_keeps_what_was_shown() {
        let mut e = with("a");
        e.set_composition("´", Some((2, 2)));
        assert!(e.finish_composition());
        assert_eq!((e.text(), e.caret()), ("a´", 3));
        assert!(!e.finish_composition());
    }

    #[test]
    fn a_broken_composition_cursor_is_moved_to_a_safe_place() {
        let mut e = with("a");
        e.set_composition("に", Some((1, 99)));
        assert_eq!(e.shown_clause(), Some(1..4));
        assert_eq!(e.shown_caret(), Some(4));
    }

    #[test]
    fn the_caret_steps_over_whole_visible_characters() {
        let mut e = with(&format!("e\u{301}{FAMILY}🇬🇧"));
        let ends = [3 + FAMILY.len(), 3, 0, 0];
        for end in ends {
            e.move_caret(Movement::Previous, false);
            assert_eq!(e.caret(), end);
        }
        e.move_caret(Movement::Next, false);
        assert_eq!(e.caret(), 3);
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut e = with("one two");
        e.move_caret(Movement::PreviousWord, true);
        assert_eq!(e.selected_text(), Some("two"));
        e.insert("2");
        assert_eq!((e.text(), e.caret()), ("one 2", 5));
    }

    #[test]
    fn moving_without_extending_first_closes_the_selection() {
        let mut e = with("abc");
        e.select_all();
        e.move_caret(Movement::Previous, false);
        assert_eq!(e.selection(), 0..0);
        e.select_all();
        e.move_caret(Movement::Next, false);
        assert_eq!(e.selection(), 3..3);
    }

    #[test]
    fn a_selection_can_shrink_back_past_where_it_began() {
        let mut e = with("abc");
        e.set_selection(1, 2);
        e.move_caret(Movement::Previous, true);
        assert_eq!((e.selection(), e.selected_text()), (1..1, None));
        e.move_caret(Movement::Previous, true);
        assert_eq!((e.selection(), e.caret()), (0..1, 0));
    }

    #[test]
    fn words_end_going_forwards_and_start_going_backwards() {
        let mut e = with("Kick, don't  stop");
        e.move_caret(Movement::Start, false);
        for end in [4, 11, 17, 17] {
            e.move_caret(Movement::NextWord, false);
            assert_eq!(e.caret(), end);
        }
        for start in [13, 6, 0, 0] {
            e.move_caret(Movement::PreviousWord, false);
            assert_eq!(e.caret(), start);
        }
    }

    #[test]
    fn word_movement_works_in_japanese() {
        let mut e = with("カタカナ と");
        e.move_caret(Movement::PreviousWord, false);
        assert_eq!(e.caret(), "カタカナ ".len());
        e.move_caret(Movement::PreviousWord, false);
        assert_eq!(e.caret(), 0);
    }

    #[test]
    fn an_emoji_counts_as_a_word() {
        let mut e = with("Kick 🎸🥁");
        e.delete(Movement::PreviousWord);
        assert_eq!(e.text(), "Kick 🎸");
        e.delete(Movement::PreviousWord);
        assert_eq!(e.text(), "Kick ");
        let mut e = with("👩‍👩‍👧 Kick");
        e.move_caret(Movement::Start, false);
        e.move_caret(Movement::NextWord, false);
        assert_eq!(e.caret(), FAMILY.len());
    }

    #[test]
    fn deleting_takes_the_selection_or_else_the_movement() {
        let mut e = with("one two three");
        e.delete(Movement::PreviousWord);
        assert_eq!(e.text(), "one two ");
        e.set_selection(0, 3);
        e.delete(Movement::PreviousWord);
        assert_eq!(e.text(), " two ");
        e.delete(Movement::Next);
        assert_eq!(e.text(), "two ");
        e.delete(Movement::End);
        assert_eq!(e.text(), "");
        e.delete_backward();
        assert_eq!(e.text(), "");
    }

    #[test]
    fn a_word_can_be_selected_around_any_place_in_it() {
        let mut e = with("one two");
        e.select_word(5);
        assert_eq!(e.selected_text(), Some("two"));
        e.select_word(7);
        assert_eq!(e.selected_text(), Some("two"));
        let mut empty = EditState::default();
        empty.select_word(0);
        assert_eq!(empty.selection(), 0..0);
    }

    #[test]
    fn selections_snap_to_visible_characters() {
        let mut e = with(&format!("a{FAMILY}b"));
        e.set_selection(3, 999);
        assert_eq!(e.selection(), 1..e.text().len());
    }

    #[test]
    fn the_caret_stays_between_characters_when_new_text_joins_old() {
        // The new letter and the old accent become one visible character.
        let mut e = with("\u{301}");
        e.move_caret(Movement::Start, false);
        e.insert("e");
        assert_eq!(e.caret(), 3);
    }
}
