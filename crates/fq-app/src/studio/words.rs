//! Typing the words of the song, and following them while it plays.

use fq_model::{StepId, WordLine, words};
use fq_time::{bar_at, bar_start};
use fq_ui::{button::Button, text_area::TextArea};

use super::*;
use crate::words::{Shown, Stage, WordsPanel};

const BAD_BAR: &str = "Type a bar from 1 to 1000, or nothing to take the bar away.";
const OPEN_FIRST: &str = "Open Words first.";

/// The widgets of the words, and what they show.
pub(super) struct Words {
    pub panel: WidgetId,
    pub typing: WidgetId,
    pub stage: WidgetId,
    pub open_full: WidgetId,
    /// The view over the whole window.
    pub full: WidgetId,
    pub close: WidgetId,
    /// The words as the typing last showed them.
    shown: Vec<WordLine>,
    /// The undo step for the line that is being typed.
    step: Option<(StepId, usize)>,
    /// What had the keyboard before the full window opened.
    back: Option<WidgetId>,
}

/// The panel and its widgets, which are the typing, the large view and its button.
pub(super) fn add_panel(tree: &mut Tree, root: WidgetId) -> [WidgetId; 4] {
    let most = WordLine::MOST * (WordLine::LONGEST + 1);
    let typing = TextArea::new(
        "Words of the song",
        "Type the words here, one line of the song on each.",
        most,
    );
    let panel = tree.add(root, WordsPanel);
    let typing = tree.add(panel, typing.without_undo().margin());
    let stage = tree.add(panel, Stage::new(false));
    let open_full = tree.add(panel, Button::new("Full window"));
    [panel, typing, stage, open_full]
}

impl Words {
    /// Adds the view over the whole window, which goes on top of the panel's widgets.
    pub fn new(tree: &mut Tree, root: WidgetId, panel: [WidgetId; 4]) -> Self {
        let [panel, typing, stage, open_full] = panel;
        let full = tree.add(root, Stage::new(true));
        let close = tree.add(full, Button::new("Close"));
        Self {
            panel,
            typing,
            stage,
            open_full,
            full,
            close,
            shown: Vec::new(),
            step: None,
            back: None,
        }
    }
}

impl<O: Output> Studio<O> {
    fn typing(&mut self) -> &mut TextArea {
        let typing = self.tree.get_mut(self.words.typing);
        typing.expect("this widget is the typing")
    }

    fn shows_words(&mut self) -> bool {
        self.shell().shown_panel() == WORDS
    }

    /// Where the song that is heard is, or where it would start.
    fn heard_place(&mut self) -> i64 {
        let heard = self.sound.heard_position(self.history.song().tempo());
        heard.unwrap_or_else(|| self.shown_place())
    }

    /// What the status line says while the words show.
    pub(super) fn words_hint(&mut self) -> Option<String> {
        if !self.shows_words() {
            return None;
        }
        let keys = shown_keys(ActionId::MarkLine, &self.shortcuts);
        Some(match keys.as_str() {
            "" => "Click the number beside a line to type its bar.".into(),
            keys => format!("While the song plays, {keys} starts a line at that bar."),
        })
    }

    /// Makes the typing and the large views follow the song. Returns whether to draw again.
    pub(super) fn show_words(&mut self) -> bool {
        let changed = self.words.shown != self.history.song().words();
        if changed {
            self.words.shown = self.history.song().words().to_vec();
            let lines: Vec<&str> = self.words.shown.iter().map(|l| l.text.as_str()).collect();
            let text = lines.join("\n");
            let bars = self.words.shown.iter().map(WordLine::bar).collect();
            let typing = self.typing();
            // A single empty line has no text either.
            typing.set_text(&text);
            typing.set_numbers(bars);
        }
        if !self.shows_words() && !self.shell().is_words_full() {
            return changed;
        }
        let place = match self.sound.count_left() {
            Some(_) => self.tracks.list.timeline().cursor(),
            None => self.heard_place(),
        };
        let lines = &self.words.shown;
        let present = words::present(lines, place);
        let text = |i: usize| lines[i].text.clone();
        let shown = Shown {
            step: present.map_or(0, |present| present + 1),
            present: present.map(text),
            next: words::next(lines, present, 2)
                .into_iter()
                .map(text)
                .collect(),
            bar: bar_at(place) + 1,
            recording: self.live.is_recording(),
        };
        let lit = present.filter(|_| self.is_playing());
        self.typing().set_lit(lit);
        let mut changed = changed;
        for id in [self.words.stage, self.words.full] {
            let stage = self.tree.get_mut::<Stage>(id);
            changed |= stage.expect("this widget is a stage").show(shown.clone());
        }
        changed
    }

    /// Acts on what the words' widgets did. Returns whether `id` is one of them.
    pub(super) fn answer_words(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        match action {
            Action::TextChanged if id == self.words.typing => self.words_typed(),
            Action::Submitted if id == self.words.typing => self.bar_typed(),
            Action::Closed if id == self.words.full => self.close_words_full(text),
            _ => return false,
        }
        true
    }

    fn words_typed(&mut self) {
        let typed = self.typing().text().to_owned();
        let caret = self.typing().caret_line();
        let Some(splice) = words::retyped(self.history.song().words(), &typed, caret) else {
            // What was typed may all be past the limits.
            self.words.shown.clear();
            self.show_words();
            return;
        };
        let line = (splice.remove <= 1 && splice.insert.len() == 1).then_some(splice.at);
        // A word typed into one line is undone at once.
        let step = self.words.step.filter(|(_, typed)| Some(*typed) == line);
        let ends_word = line.is_some_and(|_| splice.insert[0].text.ends_with(' '));
        let command = [Command::SpliceWords(splice)];
        let step = self.history.apply_to(step.map(|(step, _)| step), &command);
        self.words.step = step.ok().zip(line).filter(|_| !ends_word);
        // What is past the limits goes from the typing too.
        self.words.shown.clear();
        self.show_words();
    }

    /// Starts a line at a place, as one step to undo.
    fn time_line(&mut self, splice: words::Splice) {
        self.history.end_step();
        self.apply_words(splice);
        self.history.end_step();
        self.words.step = None;
        self.show_words();
    }

    fn apply_words(&mut self, splice: words::Splice) {
        let made = self.history.apply(Command::SpliceWords(splice));
        debug_assert!(made.is_ok(), "{made:?}");
    }

    /// A bar was typed beside a line, which may move it.
    fn bar_typed(&mut self) {
        let Some((line, bar)) = self.typing().take_number() else {
            return;
        };
        let most = Song::LONGEST / bar_start(1);
        if bar.is_some_and(|bar| !(1..=most).contains(&bar)) {
            self.note_message = Some(BAD_BAR.into());
            return;
        }
        let at = bar.map(|bar| bar_start(bar - 1));
        if let Some((splice, to)) = words::timed(self.history.song().words(), line, at) {
            self.time_line(splice);
            self.typing().go_to_line(to);
        }
    }

    /// Starts the caret's line at the bar that is playing, and goes to the next line. No line
    /// moves, so that the next one to tap stays below.
    pub(super) fn mark_line(&mut self) {
        if !self.shows_words() {
            self.note_message = Some(OPEN_FIRST.into());
            return;
        }
        let line = self.typing().caret_line();
        let place = self.heard_place().clamp(0, Song::LONGEST - 1);
        let at = bar_start(bar_at(place));
        let Some(mut marked) = self.history.song().words().get(line).cloned() else {
            return;
        };
        if marked.at != Some(at) {
            marked.at = Some(at);
            self.time_line(words::Splice {
                at: line,
                remove: 1,
                insert: vec![marked],
            });
        }
        self.typing().go_to_line(line + 1);
    }

    /// Opens a box beside the caret's line for its bar.
    pub(super) fn type_line_bar(&mut self, text: &mut TextSystem) {
        if !self.shows_words() {
            self.note_message = Some(OPEN_FIRST.into());
            return;
        }
        if self.history.song().words().is_empty() {
            self.note_message = Some("There are no words yet.".into());
            return;
        }
        let typing = self.typing();
        let line = typing.caret_line();
        typing.type_number(line);
        self.focus_words(text);
    }

    /// Shows the Words panel with the keyboard in the typing.
    pub(super) fn open_words(&mut self, text: &mut TextSystem) {
        self.cancel_drag(text);
        // Taking the keyboard would otherwise lose a name that is being typed.
        self.finish_renaming(true);
        self.show_panel(WORDS, false);
        self.bring_main();
        self.show_words();
        self.focus_words(text);
    }

    fn focus_words(&mut self, text: &mut TextSystem) {
        self.tracks.to_focus = Some(self.words.typing);
        self.move_keyboard(text);
    }

    /// Escape gives the keyboard back, so that Space plays. Returns whether it did.
    pub(super) fn leave_words(&mut self, text: &mut TextSystem) -> bool {
        if self.tree.focused() != Some(self.words.typing) {
            return false;
        }
        self.tracks.to_focus = Some(self.words.panel);
        self.move_keyboard(text);
        true
    }

    /// Whether this can be done. The full window covers everything, so then only what can be
    /// heard or closed can.
    pub(super) fn words_allow(&mut self, action: ActionId) -> bool {
        let heard = matches!(
            action,
            ActionId::Play
                | ActionId::PlayOn
                | ActionId::Record
                | ActionId::Loop
                | ActionId::StopAll
        );
        heard || action == ActionId::WordsFull || !self.shell().is_words_full()
    }

    pub(super) fn open_words_full(&mut self, text: &mut TextSystem) {
        if self.shell().is_words_full() || self.tree.is_dragging() {
            return;
        }
        self.finish_renaming(true);
        self.words.back = self.tree.focused();
        self.bring_main();
        self.shell().set_words_full(true);
        self.show_words();
        self.tracks.to_focus = Some(self.words.full);
        self.move_keyboard(text);
    }

    pub(super) fn close_words_full(&mut self, text: &mut TextSystem) {
        self.shell().set_words_full(false);
        self.tracks.to_focus = self.words.back.take();
        self.move_keyboard(text);
    }
}
