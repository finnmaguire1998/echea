//! Writing notes about the song, a track or a clip.

use fq_model::{Jot, Retype, StepId};
use fq_ui::text_area::TextArea;

use super::*;
use crate::jot_window::{Asked, DONE};

const GONE: &str = "Choose a clip first.";

/// What the window of notes is doing.
#[derive(Default)]
pub(super) struct Jotting {
    /// The undo step for what is being typed, and where it is typed.
    step: Option<(StepId, Jot)>,
    /// What had the keyboard before the window opened.
    back: Option<WidgetId>,
}

impl<O: Output> Studio<O> {
    /// Opens the window about the whole song, or with `about`, one track or clip.
    pub(super) fn open_jots(&mut self, about: Option<Jot>, text: &mut TextSystem) -> bool {
        if self.tree.is_dragging() {
            return false;
        }
        self.finish_renaming(true);
        self.jotting.back = self.tree.focused();
        self.jotting.step = None;
        self.history.end_step();
        let title = match about {
            Some(Jot::Track(id)) => {
                let track = self.song().track(id);
                let name = track.map_or("", |track| &track.info().name);
                format!("Note for “{name}”")
            }
            Some(_) => "Note for this clip".into(),
            None => "Song notes".into(),
        };
        let first = self.jot_window.open(&mut self.tree, about, title);
        self.bring_main();
        self.shell().set_jots_open(true);
        self.show_jots();
        self.tracks.to_focus = Some(first);
        self.move_keyboard(text);
        true
    }

    /// Opens the window about the chosen clip, if there is one.
    pub(super) fn open_clip_note(&mut self, text: &mut TextSystem) -> bool {
        match self.tracks.clip {
            Some(clip) => self.open_jots(Some(Jot::Clip(clip)), text),
            None => {
                self.note_message = Some(GONE.into());
                true
            }
        }
    }

    pub(super) fn close_jots(&mut self, text: &mut TextSystem) {
        self.shell().set_jots_open(false);
        self.history.end_step();
        self.jotting.step = None;
        let back = self.jotting.back.take();
        self.tracks.to_focus = back.filter(|id| self.tree.window_of_widget(*id) == 0.0);
        self.move_keyboard(text);
    }

    pub(super) fn follow_jot_window(&mut self, asked: Asked, text: &mut TextSystem) {
        match asked {
            Asked::Typed(of) => self.jot_typed(of),
            Asked::Tick => self.tick_line(),
            Asked::Close => self.close_jots(text),
        }
    }

    /// Makes the window's boxes agree with the song, which undo may have changed.
    pub(super) fn show_jots(&mut self) {
        if !self.shell().is_jots_open() {
            return;
        }
        for of in self.jot_window.shown(&self.tree) {
            let now = self.history.song().jot(of).to_owned();
            if let Some(area) = self.jot_area(of) {
                area.set_text(&now);
            }
        }
    }

    fn jot_area(&mut self, of: Jot) -> Option<&mut TextArea> {
        let id = self.jot_window.area(&self.tree, of)?;
        self.tree.get_mut(id)
    }

    fn jot_typed(&mut self, of: Jot) {
        let Some(typed) = self.jot_area(of).map(|area| area.text().to_owned()) else {
            return;
        };
        let fitted = of.fitted(&typed);
        if let Some(change) = Retype::between(of, self.history.song().jot(of), &fitted) {
            // What is typed into one box is undone a word at a time.
            let ends_word = change.insert.ends_with([' ', '\n']);
            let step = self.jotting.step.filter(|(_, typed)| *typed == of);
            let step = self
                .history
                .apply_to(step.map(|(step, _)| step), &[Command::Jot(change)]);
            self.jotting.step = step.ok().map(|step| (step, of)).filter(|_| !ends_word);
            // The names that show it when the pointer rests on them.
            self.show_notes();
        }
        if fitted != typed {
            self.show_jots();
        }
    }

    /// Marks the line of the things to do that the caret is on as done, or not done.
    fn tick_line(&mut self) {
        let Some(area) = self.jot_area(Jot::Tasks) else {
            return;
        };
        let line = area.caret_line();
        let old = self.history.song().jot(Jot::Tasks).to_owned();
        let mut lines: Vec<String> = old.split('\n').map(str::to_owned).collect();
        let Some(chosen) = lines.get_mut(line).filter(|line| !line.is_empty()) else {
            return;
        };
        *chosen = match chosen.strip_prefix(DONE) {
            Some(rest) => rest.to_owned(),
            None => format!("{DONE}{chosen}"),
        };
        if let Some(change) = Retype::between(Jot::Tasks, &old, &lines.join("\n")) {
            self.history.end_step();
            self.apply(Command::Jot(change));
            self.history.end_step();
            self.jotting.step = None;
        }
        self.show_jots();
    }
}
