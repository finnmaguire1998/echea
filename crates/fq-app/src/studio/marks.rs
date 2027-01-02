//! Marking what bothers someone while they listen, and going through the marks.

use fq_model::{Mark, Sounding};
use fq_time::{TICKS_PER_SIXTEENTH, bar_at, bar_start};
use fq_ui::piano;

use super::*;
use crate::{
    marks_window::{Asked, ROWS, View},
    mixer::is_heard,
};

/// The window is open.
pub struct Reading {
    /// The place of the mark that is shown in full.
    chosen: usize,
    /// The undo step that the words being typed about it are in.
    step: Option<StepId>,
}

/// The bar and the beat, counted from 1.
fn place_name(at: i64) -> String {
    let bar = bar_at(at);
    let beat = (at - bar_start(bar)) / (4 * TICKS_PER_SIXTEENTH);
    format!("Bar {}, beat {}", bar + 1, beat + 1)
}

fn line(mark: &Mark) -> String {
    let place = place_name(mark.at);
    if mark.words.is_empty() {
        place
    } else {
        format!("{place}: {}", mark.words)
    }
}

/// The tracks that `is_heard` lets through which have something sounding, and the notes of
/// each, as they are heard: with the pedal, the timing and the track's swing. `ears` is where
/// the song has got to in what is heard. Without it, nothing plays, and it is the notes of
/// the written place `at`.
fn sounding(
    song: &Song,
    at: i64,
    ears: Option<i64>,
    is_heard: impl Fn(TrackId, &Track) -> bool,
) -> Vec<Sounding> {
    let tracks = song.tracks().filter(|(id, track)| is_heard(*id, track));
    let sounding = tracks.filter_map(|(id, track)| {
        let tick = ears.unwrap_or_else(|| song.swing_of(id).heard(at));
        let heard = fq_compiler::track_notes(song, id).into_iter();
        let heard = heard.filter(|note| (note.start..note.start + note.length).contains(&tick));
        let mut notes: Vec<_> = heard.map(|note| note.pitch).collect();
        notes.sort_unstable();
        notes.dedup();
        let mut sounds = track.sound_places(song.tempo());
        let has_sound = sounds.any(|(.., place)| (place.start..place.end).contains(&at));
        (has_sound || !notes.is_empty()).then(|| Sounding {
            track: track.info().name.clone(),
            notes,
        })
    });
    sounding.collect()
}

fn sounding_text(sounding: &[Sounding]) -> String {
    if sounding.is_empty() {
        return "Nothing was sounding.".to_owned();
    }
    let each = sounding.iter().map(|one| {
        let names: Vec<_> = one.notes.iter().map(|pitch| piano::name(*pitch)).collect();
        if names.is_empty() {
            one.track.clone()
        } else {
            format!("{} {}", one.track, names.join(" "))
        }
    });
    each.collect::<Vec<_>>().join("; ")
}

impl<O: Output> Studio<O> {
    /// Marks the place that is heard now, or the cursor while nothing plays.
    pub(super) fn mark_here(&mut self) {
        let swing = self.song().swing();
        let heard = self.sound.heard_position(self.song().tempo());
        let at = heard.map_or_else(
            || self.tracks.list.timeline().cursor(),
            |at| swing.written(at),
        );
        let at = at.clamp(0, Song::LONGEST - 1);
        let solo = &self.solo;
        let sounding = sounding(self.song(), at, heard, |id, track| {
            is_heard(solo, id, track.info())
        });
        let mut marks = self.song().marks().to_vec();
        if marks.len() >= Mark::MOST {
            let full = format!("A song keeps at most {} marks.", Mark::MOST);
            self.note_message = Some(full);
            return;
        }
        marks.push(Mark {
            at,
            sounding,
            ..Mark::default()
        });
        self.change_marks(marks);
        self.note_message = Some(format!("Marked {}.", place_name(at).to_lowercase()));
    }

    /// Changes the marks in one undo step.
    fn change_marks(&mut self, marks: Vec<Mark>) {
        self.history.end_step();
        self.apply(Command::SetMarks(marks));
        self.history.end_step();
    }

    /// Opens the list, at this mark or else at the first that is not ticked off.
    pub(super) fn open_marks(&mut self, chosen: Option<usize>, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        self.finish_typing_length(true);
        self.bring_main();
        let marks = self.song().marks();
        let chosen = chosen.unwrap_or_else(|| marks.iter().position(|m| !m.done).unwrap_or(0));
        self.marks_open = Some(Reading { chosen, step: None });
        self.shell().set_marks_open(true);
        let view = self.show_marks(text);
        self.tracks.to_focus = view.map(|view| self.marks_window.first(&view));
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    pub(super) fn close_marks(&mut self) {
        if self.marks_open.take().is_some() {
            self.shell().set_marks_open(false);
        }
    }

    /// Looks again and shows what there is, such as after Undo.
    pub(super) fn show_marks(&mut self, text: &mut TextSystem) -> Option<View> {
        let keys = shown_keys(ActionId::MarkProblem, &self.shortcuts);
        let marks = self.history.song().marks();
        let reading = self.marks_open.as_mut()?;
        reading.chosen = reading.chosen.min(marks.len().saturating_sub(1));
        let first = reading.chosen / ROWS * ROWS;
        let page = marks.iter().skip(first).take(ROWS);
        let chosen = marks.get(reading.chosen);
        let view = View {
            lines: page.map(|mark| (line(mark), mark.done)).collect(),
            chosen: reading.chosen - first,
            sounding: chosen.map_or_else(String::new, |mark| sounding_text(&mark.sounding)),
            words: chosen.map_or_else(String::new, |mark| mark.words.clone()),
            earlier: first > 0,
            later: first + ROWS < marks.len(),
            nothing: match keys.as_str() {
                "" => "No marks yet.".to_owned(),
                keys => format!("No marks yet. Press {keys} while the song plays."),
            },
        };
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.marks_window
            .show(&mut self.tree, view.clone(), &mut services);
        Some(view)
    }

    pub(super) fn follow_marks_window(&mut self, asked: Asked, text: &mut TextSystem) {
        let Some(reading) = &self.marks_open else {
            return;
        };
        let chosen = reading.chosen;
        let first = chosen / ROWS * ROWS;
        let mut marks = self.song().marks().to_vec();
        let choose = |studio: &mut Self, place| {
            if let Some(reading) = &mut studio.marks_open {
                // What is typed about one mark is not part of the next one's step.
                *reading = Reading {
                    chosen: place,
                    step: None,
                };
            }
        };
        match asked {
            Asked::Close => {
                self.close_marks();
                return;
            }
            Asked::Line(place) => {
                choose(self, first + place);
                if let Some(mark) = marks.get(first + place) {
                    self.go_to_mark(mark.at);
                }
            }
            Asked::Tick(place) => {
                choose(self, first + place);
                if let Some(mark) = marks.get_mut(first + place) {
                    mark.done = !mark.done;
                    self.change_marks(marks);
                }
            }
            Asked::Words => {
                let typed = self.marks_window.typed(&self.tree);
                let typed = typed.chars().take(Mark::LONGEST).collect();
                if let Some(mark) = marks.get_mut(chosen) {
                    mark.words = typed;
                    // Letters typed one after another are one step.
                    let step = self.marks_open.as_ref().and_then(|reading| reading.step);
                    let made = self.history.apply_to(step, &[Command::SetMarks(marks)]);
                    if let (Ok(step), Some(reading)) = (made, &mut self.marks_open) {
                        reading.step = Some(step);
                    }
                    self.show_song();
                }
            }
            Asked::Said => {
                let line = self.marks_window.line(chosen - first);
                self.tracks.to_focus = Some(line);
            }
            Asked::Earlier => choose(self, first.saturating_sub(ROWS)),
            Asked::Later => choose(self, (first + ROWS).min(marks.len().saturating_sub(1))),
            Asked::Remove => {
                if chosen < marks.len() {
                    marks.remove(chosen);
                    self.change_marks(marks);
                }
            }
        }
        self.show_marks(text);
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    /// Puts the cursor at a mark and shows it.
    fn go_to_mark(&mut self, at: i64) {
        self.move_cursor(at);
        self.show_song();
    }
}
