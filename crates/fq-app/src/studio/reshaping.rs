//! The Reshape panel at work. The song holds the result while a control is turned, so that
//! it can be heard, and it is one step to undo.

use fq_model::{ClipId, EditError, Key as SongKey, Note, NoteId, NoteMoves, Song, StepId};
use fq_time::grid::GridSize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use super::*;
use crate::{
    note_edits,
    piano_roll::{FULL, FULL_OF_MOVES},
    reshape::{
        Chosen, Tool, ToolKind,
        curves::has_chord,
        follow::{Drawn, Outline},
        intervals::octave,
        movements::has_next,
        reshape,
        rhythms::Spread,
    },
    reshape_panel::{Asked, Fits},
};

const NO_KEY: &str = "Choose a key first.";

/// A result that the song holds and that has not been kept.
struct Pending {
    clip: ClipId,
    /// Every note in the clip as it was, and what was chosen.
    all: Vec<(NoteId, Note)>,
    ids: BTreeSet<NoteId>,
    /// How those that move by themselves did so.
    moves: BTreeMap<NoteId, Arc<NoteMoves>>,
    /// Those that could be changed before the result. One that met another and went is
    /// still among them.
    reachable: BTreeSet<NoteId>,
    /// The end of the part.
    end: i64,
    drums: bool,
    /// The drum for Spread, if none is chosen in the panel. It is kept, so that moving
    /// about does not move what was written.
    drum: Option<u8>,
    /// The undo step, if the result changes anything.
    step: Option<StepId>,
    /// What the song shows, so that nothing is worked out twice.
    applied: Option<(Tool, GridSize, u64, Option<SongKey>)>,
    /// The notes and the chosen ones as the result left them. If they are not so any more,
    /// someone else changed them.
    result: Vec<(NoteId, Note)>,
    chosen: BTreeSet<NoteId>,
}

/// Spread with its drum named, if it had none.
fn with_drum(tool: Tool, drum: Option<u8>) -> Tool {
    match tool {
        Tool::Spread(spread) => Tool::Spread(Spread {
            row: spread.row.or(drum),
            ..spread
        }),
        _ => tool,
    }
}

#[cfg(test)]
impl Reshaping {
    /// Throws the dice, so that the next frame works everything out again.
    pub fn roll_again(&mut self, seed: u64) {
        self.seed = seed + 100;
    }
}

#[derive(Default)]
pub struct Reshaping {
    pub open: bool,
    /// What the menu shows.
    pub tool: Option<Tool>,
    pending: Option<Pending>,
    seed: u64,
    /// What the status line was told last.
    said: Option<String>,
}

impl<O: Output> Studio<O> {
    /// Whether there is a result that is not kept yet.
    pub(super) fn is_reshaping(&self) -> bool {
        self.reshaping.pending.is_some()
    }

    /// Opens the panel, or keeps the result and closes it.
    pub(super) fn toggle_reshape(&mut self) {
        if self.reshaping.open {
            self.keep_reshape();
            self.show_reshape_panel(false);
        } else {
            self.reshaping.tool = None;
            self.show_reshape_panel(true);
        }
    }

    pub(super) fn show_reshape_panel(&mut self, open: bool) {
        self.reshaping.open = open;
        let panel = self.tree.get_mut::<NotesPanel>(self.ids.notes);
        panel.expect("this widget is the notes panel").show_reshape = open;
    }

    /// Puts the keyboard on the tool menu.
    pub(super) fn focus_reshape(&mut self, text: &mut TextSystem) {
        self.tracks.to_focus = Some(self.reshape.tools);
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    /// Opens the panel with this tool, which acts at once.
    pub(super) fn choose_tool(&mut self, kind: ToolKind) {
        self.show_reshape_panel(true);
        self.keep_reshape();
        self.reshaping.tool = Some(kind.starting());
        self.start_reshape();
        self.apply_reshape();
        if kind.writes_in_key() && self.clip_key().is_none() {
            self.note_message = Some(NO_KEY.into());
            self.refresh();
        }
    }

    /// The key of the part that is shown.
    pub(super) fn clip_key(&self) -> Option<SongKey> {
        self.song().key_of(self.tracks.clip?)
    }

    /// Does what the panel asks for.
    pub(super) fn follow_reshape(&mut self, asked: Asked) {
        // So that what is asked for starts from the notes as they are now.
        self.follow_reshaped();
        match asked {
            Asked::Tool(kind) => self.choose_tool(kind),
            Asked::Set(tool) => {
                self.reshaping.tool = Some(tool);
                // It happens with the next frame.
                self.start_reshape();
            }
            Asked::Dice => {
                self.reshaping.seed += 1;
                self.start_reshape();
            }
            Asked::Reset => {
                self.reshaping.tool = self.reshaping.tool.map(|tool| tool.kind().starting());
            }
            Asked::Cancel => self.cancel_reshape(),
            Asked::Keep => {
                self.keep_reshape();
                self.note_message = Some("Kept. Undo takes it back.".into());
            }
        }
    }

    /// Remembers the notes as they are, if there is not a result already.
    fn start_reshape(&mut self) {
        if self.reshaping.pending.is_some() {
            return;
        }
        let Some(clip) = self.tracks.clip else { return };
        // A melody can be written where there are no notes, but not without a key.
        let tool = self.reshaping.tool;
        let melody = tool.is_some_and(|tool| tool.kind().writes_in_key());
        if melody && self.clip_key().is_none() {
            return;
        }
        let writes = melody || matches!(self.reshaping.tool, Some(Tool::Spread(_)));
        let roll = self.roll();
        let (ids, drums, end) = (roll.chosen_ids().clone(), roll.is_drums(), roll.part_end());
        let (all, moves) = (roll.notes().to_vec(), roll.moving().clone());
        let reachable = roll.reachable_ids();
        // A drum that was kept in the tool may be of another track.
        let listed = roll.drums();
        let drum = roll.meant_drum();
        if let Some(Tool::Spread(spread)) = &mut self.reshaping.tool {
            let has = |row| listed.iter().any(|(pitch, _)| *pitch == row);
            spread.row = spread.row.filter(|row| has(*row));
        }
        if all.is_empty() && !writes {
            return;
        }
        self.reshaping.pending = Some(Pending {
            clip,
            result: all.clone(),
            all,
            chosen: ids.clone(),
            ids,
            moves,
            reachable,
            end,
            drums,
            drum,
            step: None,
            applied: None,
        });
    }

    /// Makes the song hold what the tool makes now, if it does not already.
    pub(super) fn apply_reshape(&mut self) {
        // Recorded notes may have arrived, and the result must not be made over them.
        self.follow_reshaped();
        let Some(tool) = self.reshaping.tool else {
            return;
        };
        let drum = self
            .reshaping
            .pending
            .as_ref()
            .and_then(|pending| pending.drum);
        let tool = with_drum(tool, drum);
        let seed = self.reshaping.seed;
        let grid = self.roll().grid_size();
        let new_id = self.song().new_note_id();
        let tempo = self.song().tempo().bpm();
        let clip = self.reshaping.pending.as_ref().map(|pending| pending.clip);
        let key = clip.and_then(|clip| self.song().key_of(clip));
        let Some(pending) = &mut self.reshaping.pending else {
            return;
        };
        let key = key.filter(|_| !pending.drums);
        if pending.applied == Some((tool, grid, seed, key)) {
            return;
        }
        // With none chosen, all of them.
        let acts_on = |id: &NoteId| {
            pending.reachable.contains(id) && (pending.ids.is_empty() || pending.ids.contains(id))
        };
        let (notes, others): (Vec<_>, Vec<_>) = pending.all.iter().partition(|(id, _)| acts_on(id));
        let outcome = reshape(
            &tool,
            &Chosen {
                notes: &notes,
                others: &others,
                picked: !pending.ids.is_empty(),
                grid,
                end: pending.end,
                drums: pending.drums,
                seed,
                tempo,
                key,
            },
        );
        let mut commands =
            outcome.commands(pending.clip, &pending.all, &notes, pending.end, new_id);
        // The parts of a note that is cut each move as it did there. Other new notes do not
        // move.
        let mut cut = Vec::new();
        if matches!(tool, Tool::Split(_)) {
            let moves = |(id, note): &(_, _)| Some((*note, Arc::clone(pending.moves.get(id)?)));
            cut = notes.iter().filter_map(moves).collect();
        }
        // A copy of a note that is switched off is switched off too.
        let off = |id: NoteId| {
            let place = usize::try_from(id.number().checked_sub(new_id.number())?).ok()?;
            let source = outcome.copied_from.get(place)?;
            let on = pending.moves.get(source)?.is_on();
            (!on).then(|| NoteMoves::default().with_on(false))
        };
        note_edits::add_moves(&mut commands, |id, note| match pending.moves.get(&id) {
            Some(moves) => Some(NoteMoves::clone(moves)),
            None => note_edits::moves_of_part(&cut, note).or_else(|| off(id)),
        });
        // So many notes would take a while to be refused one by one.
        let count = pending.all.len() + outcome.added.len() - outcome.removed.len();
        let step = if count > Song::MOST_NOTES {
            Err(EditError::TooManyNotes)
        } else {
            self.history.replace_step(pending.step, &commands)
        };
        pending.applied = Some((tool, grid, seed, key));
        let step = match step {
            Ok(step) => step,
            // The last result that fits stays.
            Err(error) => {
                let reason = match error {
                    EditError::TooManyNoteMoves | EditError::TooManyNoteMovesToPlay => {
                        FULL_OF_MOVES
                    }
                    _ => FULL,
                };
                debug_assert!(
                    reason == FULL_OF_MOVES
                        || matches!(error, EditError::TooManyNotes | EditError::TooMuchToPlay),
                    "{tool:?} was refused: {error}"
                );
                self.note_message = Some(reason.into());
                self.reshaping.said = Some(reason.into());
                self.refresh();
                return;
            }
        };
        pending.step = (!commands.is_empty()).then_some(step);
        let mut ids = pending.ids.clone();
        if tool.keeps_main_notes() {
            ids = notes.iter().map(|(id, _)| *id).collect();
        }
        if tool.chooses_added() && !ids.is_empty() {
            let added = (new_id.number()..).map(NoteId::new);
            ids.extend(added.take(outcome.added.len()));
        }
        self.show_song();
        let roll = self.roll();
        roll.set_chosen(&ids);
        let (result, chosen) = (roll.notes().to_vec(), roll.chosen_ids().clone());
        if let Some(pending) = &mut self.reshaping.pending {
            (pending.result, pending.chosen) = (result, chosen);
        }
        let message = outcome.message();
        if message.is_some() || self.note_message == self.reshaping.said {
            self.note_message.clone_from(&message);
        }
        self.reshaping.said = message;
        self.record();
        // This can be between two events, and the status line must not wait for the next.
        self.refresh();
    }

    /// Makes the shape of Follow a shape what was drawn on the grid.
    pub(super) fn follow_drawn(&mut self, path: &[Drawn]) {
        let Some(Tool::Follow(follow)) = self.reshaping.tool else {
            return;
        };
        self.follow_reshaped();
        self.start_reshape();
        let Some(pending) = &self.reshaping.pending else {
            return;
        };
        let mut from = 0;
        let mut to = pending.end;
        let picked = || {
            let all = pending.all.iter();
            all.filter(|(id, _)| pending.ids.contains(id))
                .map(|(_, n)| n)
        };
        if let Some(first) = picked().map(|note| note.start).min() {
            from = first;
            to = picked().map(Note::end).max().unwrap_or(to).min(to);
        }
        self.reshaping.tool = Some(Tool::Follow(follow.drawn_as(path, from, to)));
        self.apply_reshape();
    }

    /// Keeps the result, if there is one, as one step to undo.
    pub(super) fn keep_reshape(&mut self) {
        self.apply_reshape();
        // The next turn of a control must not move Spread to another drum.
        let drum = match self.reshaping.pending {
            Some(_) => self.spread_drum(),
            None => None,
        };
        self.forget_result();
        if let Some(Tool::Spread(spread)) = &mut self.reshaping.tool {
            spread.row = drum;
        }
    }

    /// The tool has not been used on the notes as they are now.
    fn forget_result(&mut self) {
        if self.reshaping.pending.take().is_some() {
            self.reshaping.tool = self.reshaping.tool.map(|tool| tool.kind().starting());
            self.history.end_step();
        }
    }

    /// Puts back the exact notes, and closes the panel.
    pub(super) fn cancel_reshape(&mut self) {
        if let Some(pending) = self.reshaping.pending.take() {
            if pending.step.is_some() {
                let taken = self.history.replace_step(pending.step, &[]);
                debug_assert!(taken.is_ok(), "{taken:?}");
                self.show_song();
                self.record();
            }
            self.roll().set_chosen(&pending.ids);
        }
        self.show_reshape_panel(false);
        self.to_panel = true;
    }

    /// Undo has taken the step back, or is about to. Returns what was chosen before it.
    pub(super) fn undo_reshape(&mut self) -> Option<BTreeSet<NoteId>> {
        self.apply_reshape();
        let pending = self.reshaping.pending.as_ref()?;
        // Without a step of its own, undo takes back the one before.
        let ids = pending.ids.clone();
        self.forget_result();
        Some(ids)
    }

    /// Keeps the result if something else has happened to the notes, or to what is chosen.
    pub(super) fn follow_reshaped(&mut self) {
        let Some(pending) = &self.reshaping.pending else {
            return;
        };
        let clip = self.tracks.clip;
        let roll = self.tree.get::<PianoRoll>(self.ids.roll);
        let roll = roll.expect("this widget is the piano roll");
        let same = clip == Some(pending.clip)
            && roll.notes() == pending.result
            && roll.part_end() == pending.end
            && *roll.chosen_ids() == pending.chosen
            && pending.step.is_none_or(|step| self.history.is_latest(step));
        if !same {
            self.forget_result();
        }
    }

    /// Makes the panel and the faint notes agree.
    pub(super) fn show_reshape(&mut self) {
        let was: Vec<Note> = match &self.reshaping.pending {
            Some(pending) if pending.step.is_some() => {
                let roll = self.tree.get::<PianoRoll>(self.ids.roll);
                let notes = roll.expect("this widget is the piano roll").notes();
                let old = pending.all.iter().filter(|old| !notes.contains(old));
                old.map(|(_, note)| *note).collect()
            }
            _ => Vec::new(),
        };
        self.roll().set_ghosts(was);
        let own = matches!(
            self.reshaping.tool,
            Some(Tool::Follow(follow)) if follow.outline == Outline::Own
        );
        let draws = self.reshaping.open && own && self.clip_key().is_some();
        self.roll().want_shape(draws);
        if !self.reshaping.open {
            return;
        }
        let notes = self.reshape_notes();
        let fits = Fits {
            drums: self.roll().is_drums(),
            chords: has_chord(&notes),
            notes: notes.len(),
            apart: has_next(&notes),
            brightens: self.roll().brightens(),
            keyed: self.clip_key().is_some(),
            octave: octave(self.clip_key()),
        };
        let pending = self.is_reshaping();
        let drums = self.roll().drums();
        self.reshape.list_drums(&mut self.tree, &drums);
        let drum = self.spread_drum();
        let tool = self.reshaping.tool.map(|tool| with_drum(tool, drum));
        self.reshape.show(&mut self.tree, tool, fits, pending);
    }

    /// The drum that Spread writes for now.
    pub(super) fn spread_drum(&mut self) -> Option<u8> {
        let kept = self.reshaping.pending.as_ref().map(|pending| pending.drum);
        let drum = kept.unwrap_or_else(|| self.roll().meant_drum());
        match self.reshaping.tool {
            Some(Tool::Spread(spread)) => spread.row.or(drum),
            _ => drum,
        }
    }

    /// The notes that a tool would be given: the chosen ones, or all that can be changed.
    /// While there is a result, as they were before it.
    pub(super) fn reshape_notes(&mut self) -> Vec<Note> {
        let now = self.roll().reachable_ids();
        let pending = self.reshaping.pending.as_ref();
        let roll = self.tree.get::<PianoRoll>(self.ids.roll);
        let roll = roll.expect("this widget is the piano roll");
        let (notes, ids, reachable) = match pending {
            Some(pending) => (pending.all.as_slice(), &pending.ids, &pending.reachable),
            None => (roll.notes(), roll.chosen_ids(), &now),
        };
        let acted = notes
            .iter()
            .filter(|(id, _)| reachable.contains(id) && (ids.is_empty() || ids.contains(id)));
        acted.map(|(_, note)| *note).collect()
    }

    /// Whether Enter keeps the result, rather than doing what it does where the keyboard is.
    pub(super) fn is_enter_for_keep(&mut self, event: &Event) -> bool {
        let is_enter = matches!(
            event,
            Event::KeyDown { key: Key::Enter, modifiers, repeat: false }
                if *modifiers == Modifiers::default()
        );
        let focused = self.tree.focused();
        is_enter
            && self.is_reshaping()
            && self.shows_notes()
            && self.tree.popup().is_none()
            && !self.shell().is_finder_open()
            && focused.is_none_or(|id| id == self.ids.roll || self.reshape.is_control(id))
    }
}
