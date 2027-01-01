//! Changing shortcuts inside the box that finds actions, and remembering them.

use fq_ui::{finder::Question, tree::Modifiers};

use super::*;
use crate::actions::{Change, Keys};

const FORGOTTEN: &str = "This shortcut will be forgotten when you quit.";
const COMES_BACK: &str = "Your own shortcuts will be back when you next open the app.";
pub(super) const DAMAGED: &str = "Your settings could not be read, so the usual ones are in use.";

/// What the box is waiting for an answer to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asked {
    /// New keys for this action.
    Keys(ActionId),
    /// Whether to take keys from the action that has them.
    Taken {
        action: ActionId,
        keys: Keys,
    },
    Restore,
}

/// What a button below the question does.
#[derive(Clone, Copy)]
enum Answer {
    Cancel,
    NoShortcut,
    Default,
    UseHere,
    Restore,
}

#[derive(Default)]
pub struct Asking {
    asked: Option<Asked>,
    /// One for each button.
    answers: Vec<Answer>,
    /// The key that answered may still be held down, and must do nothing else.
    held: bool,
}

impl<O: Output> Studio<O> {
    /// Whether a question in the box uses up this input, before any widget can.
    pub(super) fn answers_question(&mut self, event: &Event) -> bool {
        let asked = self.asking.asked;
        match *event {
            Event::Text(_) | Event::ReplaceBefore { .. } | Event::Composition { .. } => {
                asked.is_some()
            }
            Event::KeyDown { repeat: true, .. } => asked.is_some() || self.asking.held,
            Event::KeyDown { key, modifiers, .. } => {
                self.asking.held = asked.is_some();
                if let Some(asked) = asked {
                    self.answer_with_key(asked, key, modifiers);
                    return true;
                }
                self.finder().ask(None);
                false
            }
            Event::PointerDown { .. } => {
                if asked.is_none() {
                    self.finder().ask(None);
                }
                false
            }
            _ => false,
        }
    }

    fn answer_with_key(&mut self, asked: Asked, key: Key, modifiers: Modifiers) {
        let plain = modifiers == Modifiers::default();
        match (asked, key) {
            (_, Key::Escape) => self.answer(Answer::Cancel),
            (Asked::Keys(_), Key::Backspace | Key::Delete) if plain => {
                self.answer(Answer::NoShortcut);
            }
            (Asked::Taken { .. }, Key::Enter) if plain => self.answer(Answer::UseHere),
            (Asked::Restore, Key::Enter) if plain => self.answer(Answer::Restore),
            (Asked::Keys(action), _) => match Keys::chosen(key, modifiers) {
                Ok(keys) => self.try_keys(action, keys),
                Err(Some(reason)) => self.ask_for_keys(action, reason),
                Err(None) => {}
            },
            // Other keys are another try.
            (Asked::Taken { action, .. }, _) => {
                if let Ok(keys) = Keys::chosen(key, modifiers) {
                    self.try_keys(action, keys);
                }
            }
            (Asked::Restore, _) => {}
        }
    }

    /// Someone pressed a button below the question.
    pub(super) fn press_answer(&mut self, button: usize) {
        if let Some(answer) = self.asking.answers.get(button) {
            self.answer(*answer);
        }
    }

    pub(super) fn is_asking(&self) -> bool {
        self.asking.asked.is_some()
    }

    /// Ends the question, and changes nothing.
    pub(super) fn stop_asking(&mut self) {
        self.asking.asked = None;
        self.asking.answers.clear();
        self.finder().ask(None);
    }

    fn answer(&mut self, answer: Answer) {
        match (answer, self.asking.asked) {
            (Answer::NoShortcut, Some(Asked::Keys(action))) => self.set_keys(action, None),
            (Answer::Default, Some(Asked::Keys(action))) => {
                if let Some(keys) = action.default_keys() {
                    self.try_keys(action, keys);
                }
            }
            (Answer::UseHere, Some(Asked::Taken { action, keys })) => {
                self.set_keys(action, Some(keys));
            }
            (Answer::Restore, Some(Asked::Restore)) => {
                self.change_shortcuts(COMES_BACK, Shortcuts::restore);
                let saved = self.settings.as_ref().map(SettingsFile::last);
                if saved.is_none_or(|saved| Shortcuts::with(&saved.shortcuts).are_default()) {
                    // There are none in the file that could come back.
                    self.settings_message = None;
                }
                self.stop_asking();
                self.show_again(ActionId::RestoreShortcuts);
            }
            _ => self.stop_asking(),
        }
    }

    /// Someone wants other keys for the action in a row of the box.
    pub(super) fn change_keys(&mut self, action: ActionId) {
        if action.can_change_keys() {
            self.ask_for_keys(action, "Hold ⌘ and press a key.");
            return;
        }
        let text = match action {
            ActionId::ChooseTrack(_) => "A track belongs to one song, so it cannot have one.",
            ActionId::ShowEffect(_) => "An effect belongs to one song, so it cannot have one.",
            ActionId::Preset(_) => "An instrument from a pack cannot have one yet.",
            _ => "These keys cannot be changed.",
        };
        self.finder().ask(Some(Question {
            text: text.into(),
            ..Question::default()
        }));
    }

    fn ask_for_keys(&mut self, action: ActionId, text: &str) {
        let mut answers = vec![(Answer::Cancel, "Cancel".into())];
        if self.shortcuts.keys(action).is_some() {
            answers.push((Answer::NoShortcut, "No shortcut".into()));
        }
        if let Some(keys) = action.default_keys()
            && !self.shortcuts.is_default(action)
        {
            answers.push((Answer::Default, format!("Use {} again", keys.shown())));
        }
        let keys = Some("Press keys…".into());
        self.ask(Asked::Keys(action), text.into(), answers, keys);
    }

    /// Asks before putting every shortcut back. The box is open.
    pub(super) fn ask_to_restore(&mut self) {
        self.show_again(ActionId::RestoreShortcuts);
        let answers = vec![
            (Answer::Cancel, "Cancel".into()),
            (Answer::Restore, "Restore all".into()),
        ];
        let text = "Put every shortcut back as it was at first?";
        self.ask(Asked::Restore, text.into(), answers, None);
    }

    fn ask(
        &mut self,
        asked: Asked,
        text: String,
        answers: Vec<(Answer, String)>,
        keys: Option<String>,
    ) {
        self.asking.asked = Some(asked);
        let buttons;
        (self.asking.answers, buttons) = answers.into_iter().unzip();
        self.finder().ask(Some(Question {
            text,
            buttons,
            keys,
        }));
    }

    /// Gives an action these keys, or first asks if another has them.
    fn try_keys(&mut self, action: ActionId, keys: Keys) {
        match self.shortcuts.action(keys) {
            None => self.set_keys(action, Some(keys)),
            Some(owner) if owner == action => self.stop_asking(),
            Some(owner) => {
                let (owner, name) = (self.name_of(owner), self.name_of(action));
                let shown = keys.shown();
                let text = format!("{shown} is for {owner}. Use it for {name} instead?");
                let answers = vec![
                    (Answer::Cancel, "Cancel".into()),
                    (Answer::UseHere, "Use it here".into()),
                ];
                self.ask(Asked::Taken { action, keys }, text, answers, Some(shown));
            }
        }
    }

    fn set_keys(&mut self, action: ActionId, keys: Option<Keys>) {
        if self.shortcuts.keys(action) != keys {
            self.change_shortcuts(FORGOTTEN, |shortcuts| shortcuts.set(action, keys));
        }
        self.stop_asking();
        self.show_again(action);
    }

    /// Changes them here and in the file. `otherwise` is what to say if that cannot be saved.
    fn change_shortcuts(
        &mut self,
        otherwise: &'static str,
        change: impl Fn(&mut Shortcuts) -> Vec<(String, Change)>,
    ) {
        let lines = change(&mut self.shortcuts);
        self.show_keys_in_help();
        let saved = self.settings.as_mut().is_some_and(|file| {
            let saved = file.change(|settings| {
                let shortcuts = &mut settings.shortcuts;
                for (id, line) in lines {
                    line.make(id, shortcuts);
                }
                // A second copy of the app may have given the same keys to something else.
                for (id, line) in change(&mut Shortcuts::with(shortcuts)) {
                    line.make(id, shortcuts);
                }
            });
            saved.is_ok()
        });
        self.settings_message = (!saved).then_some(otherwise);
    }

    /// Tells every button its keys, which its help shows.
    fn show_keys_in_help(&mut self) {
        let ids = &self.ids;
        for (id, action) in [
            (ids.play, ActionId::Play),
            (ids.record, ActionId::Record),
            (ids.keep, ActionId::Keep),
            (ids.click, ActionId::Metronome),
            (ids.undo, ActionId::Undo),
            (ids.redo, ActionId::Redo),
            (ids.export, ActionId::Export),
            (ids.find, ActionId::Find),
            (ids.steps, ActionId::Steps),
            (ids.draw, ActionId::Draw),
            (ids.snap, ActionId::Snap),
            (ids.turn_loop, ActionId::Loop),
            (ids.quantise, ActionId::Note(NoteAction::Quantise)),
            (ids.expand, ActionId::Expand),
            (
                ids.own_window,
                window_action(self.shell_ref().shown_panel()),
            ),
            (ids.show_keys, ActionId::ShowKeys),
        ] {
            let button = self.tree.get_mut::<Button>(id);
            let button = button.expect("this widget is a button");
            button.set_shortcut(shown_keys(action, &self.shortcuts));
        }
        self.show_rail_keys();
    }
}
