//! What the menus and shortcuts do with notes: cutting, copying, quantising and the like.

use super::*;
use crate::note_rules::Rules;

impl PianoRoll {
    /// Whether an action would do anything now.
    pub fn can(&self, action: NoteAction) -> bool {
        let pitches = || note_edits::pitch_to_move(&self.group());
        let can_move_octave = !self.is_drums();
        match action {
            _ if self.clip.is_none() => false,
            NoteAction::Fit => true,
            _ if self.is_dragging() => false,
            NoteAction::Row(choice) => self.can_change_row(self.pitch, choice),
            NoteAction::ChooseAll
            | NoteAction::Choose
            | NoteAction::Quantise
            | NoteAction::Tidy => self.reachable().next().is_some(),
            // A part with no notes can be given a melody, or a rhythm if it has drums.
            NoteAction::Reshape => !self.is_drums() || !self.drums().is_empty(),
            NoteAction::ChooseRow | NoteAction::AddRow => {
                let pitch = self.pitch;
                self.reachable().any(|(_, note)| note.pitch == pitch)
            }
            NoteAction::ShowOthers => self.can_show_others(),
            NoteAction::SwitchPart => self.seen_behind().next().is_some(),
            NoteAction::PlayChosen => !self.chosen.is_empty(),
            NoteAction::Paste => !self.copied.is_empty(),
            NoteAction::Cut
            | NoteAction::Copy
            | NoteAction::Duplicate
            | NoteAction::Delete
            | NoteAction::SwitchOff => self.has_target(),
            NoteAction::ClearMoves => self
                .target_moves()
                .iter()
                .any(|(_, moves)| moves.count() > 0),
            NoteAction::ToKey => self.outside_key().next().is_some(),
            NoteAction::MarkCrowded => true,
            NoteAction::PitchFromKeys => !self.is_drums(),
            NoteAction::Chords => !self.is_drums() && !self.shows_steps(),
            NoteAction::ChordSize | NoteAction::ChordTurn | NoteAction::ChordSpread => {
                self.places_chords()
            }
            NoteAction::ChordTry => self.places_chords() && self.scale_key.is_some(),
            NoteAction::ChangeChord => {
                let chosen: Vec<_> = self.chosen.iter().copied().collect();
                self.chord_of(&chosen).is_some()
            }
            NoteAction::OpenUp => {
                !self.crowding.marked().is_empty() && self.crowding.can_open(&self.open_targets())
            }
            NoteAction::EditLane => self.lane_for_keys().control().is_some(),
            NoteAction::StretchLonger => self.can_stretch(true),
            NoteAction::StretchShorter => self.can_stretch(false),
            _ if self.chosen.is_empty() => false,
            NoteAction::Join => !self.is_drums() && !self.joined().is_empty(),
            NoteAction::OctaveUp => can_move_octave && *pitches().end() > 0,
            NoteAction::OctaveDown => can_move_octave && *pitches().start() < 0,
        }
    }

    pub fn act(&mut self, action: NoteAction) {
        if !self.can(action) {
            return;
        }
        if !matches!(
            action,
            NoteAction::Fit
                | NoteAction::Reshape
                | NoteAction::MarkCrowded
                | NoteAction::Tidy
                | NoteAction::ShowOthers
                | NoteAction::PlayChosen
                | NoteAction::Choose
                | NoteAction::PitchFromKeys
                | NoteAction::Chords
                | NoteAction::ChordSize
                | NoteAction::ChordTurn
                | NoteAction::ChordSpread
                | NoteAction::ChordTry
        ) {
            self.anchor = None;
        }
        match action {
            NoteAction::ChooseAll => {
                // The keys are for the notes again, which now look chosen.
                self.lane_place = None;
                self.chosen = self.reachable().map(|(id, _)| *id).collect();
            }
            NoteAction::Copy => self.copy(),
            NoteAction::Cut => {
                self.copy();
                self.remove_targets();
            }
            NoteAction::Paste => {
                // After undo, nothing that was pasted is left, so its place is free again.
                let at = if self.pasted_to_end && !self.chosen.is_empty() {
                    self.length
                } else {
                    self.tick
                };
                let copied = self.copied.iter().copied();
                let mut copied: Vec<_> = copied
                    // A row is added for one that has none, while only those in use show.
                    .filter(|note| self.shows_used() || self.rows.row(note.pitch).is_some())
                    .collect();
                // The keyboard goes past what is pasted, which no key asked for.
                self.key_place = false;
                if self.is_drums() {
                    for note in &mut copied {
                        note.length = note.length.min(HIT);
                    }
                }
                let mut copies = note_edits::paste(&copied, at, self.reach(), self.new_id);
                copies.left_out += self.copied.len() - copied.len();
                let end = copies.notes.iter().map(|(_, note)| note.end()).max();
                let moving = self.copied_moves.clone();
                if self.add_copies(copies, &moving)
                    && let Some(end) = end
                {
                    // The first line where nothing that was pasted still sounds.
                    let line = self.grid.at_or_after(end);
                    self.tick = line.min(self.last_line());
                    self.pasted_to_end = line >= self.length;
                }
            }
            NoteAction::Duplicate => {
                let copies = note_edits::duplicate(&self.target_notes(), self.reach(), self.new_id);
                let first = earliest(&copies.notes);
                if self.add_copies(copies, &self.target_moves())
                    && let Some((_, first)) = first
                {
                    (self.pitch, self.tick) = (first.pitch, self.grid.before(first.start));
                    self.pasted_to_end = false;
                }
            }
            NoteAction::Delete => self.remove_targets(),
            NoteAction::SwitchOff => {
                let targets = self.targets();
                let all_off = targets.iter().all(|(id, _)| !self.is_on(*id));
                let others = targets
                    .into_iter()
                    .filter(|(id, _)| self.is_on(*id) != all_off);
                let switch = |(id, _)| Command::SwitchNote(id, all_off);
                let commands: Vec<_> = others.map(switch).collect();
                self.commands.extend(commands);
            }
            NoteAction::Join => {
                self.commands.extend(self.joined());
                self.expect(Cause::Move);
            }
            NoteAction::ToKey => {
                let placed = self.moved_to_key();
                self.commands.extend(self.place_notes(&placed));
                self.expect(Cause::Move);
            }
            NoteAction::ClearMoves => {
                for (id, _) in self.targets() {
                    let Some(moves) = self.moves.get(&id) else {
                        continue;
                    };
                    let kinds = NoteMoveKind::ALL.into_iter();
                    let kinds = kinds.filter(|kind| !moves.points(*kind).is_empty());
                    let clear = |kind| Command::SetNoteMoves(id, kind, Vec::new());
                    self.commands.extend(kinds.map(clear));
                }
            }
            NoteAction::OctaveUp => {
                self.nudge_octave(true);
                self.expect(Cause::Move);
            }
            NoteAction::OctaveDown => {
                self.nudge_octave(false);
                self.expect(Cause::Move);
            }
            NoteAction::Fit => self.fit(),
            NoteAction::EditLane => self.enter_lane(),
            NoteAction::StretchLonger => {
                self.stretch_by_step(true);
                self.expect(Cause::Move);
            }
            NoteAction::StretchShorter => {
                self.stretch_by_step(false);
                self.expect(Cause::Move);
            }
            NoteAction::Quantise => self.quantise(),
            NoteAction::OpenUp => {
                self.open_up();
                self.expect(Cause::Move);
            }
            NoteAction::Row(choice) => self.change_row(self.pitch, choice),
            NoteAction::MarkCrowded => self.marks_crowded = !self.marks_crowded,
            NoteAction::ChooseRow => self.choose_row(self.pitch, false),
            NoteAction::AddRow => self.choose_row(self.pitch, true),
            NoteAction::ShowOthers => self.show_others = !self.show_others,
            NoteAction::SwitchPart => self.ask_for_part(),
            NoteAction::PitchFromKeys => self.set_pitches_from_keys(!self.from_keys),
            NoteAction::Chords => {
                self.chord_mode = !self.chord_mode;
                self.shape.tried = None;
            }
            NoteAction::ChordSize => {
                self.shape.size = if self.shape.size >= 5 {
                    3
                } else {
                    self.shape.size + 1
                };
            }
            NoteAction::ChordTurn => {
                self.shape.inversion = (self.shape.inversion + 1) % self.shape.size;
            }
            NoteAction::ChordSpread => {
                self.shape.spread = match self.shape.spread {
                    fq_model::Spread::Close => fq_model::Spread::Open,
                    fq_model::Spread::Open => fq_model::Spread::Close,
                };
            }
            NoteAction::ChordTry => self.try_next_chord(),
            NoteAction::ChangeChord => {
                let ids: Vec<_> = self.chosen.iter().copied().collect();
                let at = [self.rows.names(), NUMBERS];
                self.ask_about(ids, at);
            }
            // The studio does these.
            NoteAction::Reshape
            | NoteAction::Tidy
            | NoteAction::Choose
            | NoteAction::PlayChosen => {}
        }
    }

    /// Chooses exactly the notes that fit these rules.
    pub fn choose_matching(&mut self, rules: &Rules) {
        if self.is_dragging() {
            return;
        }
        self.chosen = rules.matching(self.reachable());
        (self.anchor, self.key_place) = (None, false);
    }

    /// The drum rows, from the top, if the rows are drums.
    pub fn drum_rows(&self) -> Option<Vec<(u8, String)>> {
        let rows = 0..self.rows.len();
        let rows = rows.filter_map(|row| Some((self.rows.pitch(row)?, self.row_name(row))));
        self.is_drums().then(|| rows.collect())
    }

    /// Chooses every note on this row, as well as those chosen already if `keeps`.
    pub(super) fn choose_row(&mut self, pitch: u8, keeps: bool) {
        let rules = Rules {
            pitches: 1_u128.checked_shl(pitch.into()),
            ..Rules::default()
        };
        let row = rules.matching(self.reachable());
        if !keeps {
            self.chosen.clear();
        }
        self.chosen.extend(row);
        self.anchor = None;
    }

    /// Puts the keyboard's place on this row.
    #[cfg(test)]
    pub fn set_keyboard_pitch(&mut self, pitch: u8) {
        self.pitch = pitch;
    }

    /// Remembers a right-click, for the menu.
    pub(super) fn point_out(&mut self, under: NoteId, tick: i64, steps: bool) {
        self.pointed = Some(Pointed {
            ids: self.chosen.iter().copied().collect(),
            under,
            tick,
            steps,
        });
    }

    /// The right-click since the last call.
    /// How the next chord is to be: its notes, how far it is turned and whether spread.
    pub fn chord_shape(&self) -> (u8, u8, bool) {
        let shape = self.shape;
        let spread = shape.spread == fq_model::Spread::Open;
        (shape.size, shape.inversion, spread)
    }

    pub fn take_pointed(&mut self) -> Option<Pointed> {
        self.pointed.take()
    }

    /// Chooses those of these notes that are still there. Returns whether any are.
    pub fn choose_these(&mut self, ids: &[NoteId]) -> bool {
        let left: BTreeSet<_> = self
            .reachable()
            .map(|(id, _)| *id)
            .filter(|id| ids.contains(id))
            .collect();
        if left.is_empty() {
            return false;
        }
        self.chosen = left;
        true
    }

    /// Whether the note can be cut in two at all.
    pub fn can_cut(&self, id: NoteId) -> bool {
        let note = self.reachable().find(|(other, _)| *other == id);
        !self.is_drums()
            && note.is_some_and(|(_, note)| {
                note.start + SHORTEST <= (note.end() - SHORTEST).min(self.length - 1)
            })
    }

    /// Cuts the note in two at the grid line nearest this tick, as Option and a right-click
    /// there do.
    pub fn cut_at(&mut self, id: NoteId, tick: i64) {
        let note = self.reachable().find(|(other, _)| *other == id).copied();
        if let Some((id, note)) = note {
            self.cut_here(id, note, tick, false);
        }
    }

    /// Cuts a note in two at the grid line nearest the pointer, or where the pointer is if
    /// there is no line inside it, Snap is off or Command is held. A hit has no length to cut.
    pub(super) fn cut_here(&mut self, id: NoteId, note: Note, tick: i64, free: bool) {
        if self.is_drums() || !self.reachable().any(|(other, _)| *other == id) {
            return;
        }
        // Neither half is shorter than 1/128, and the second is heard.
        let first = note.start + SHORTEST;
        let last = (note.end() - SHORTEST).min(self.length - 1);
        if first > last {
            self.message = Some(TOO_SHORT_TO_CUT.into());
            return;
        }
        // The first and last grid lines inside the note, if any are.
        let lowest = self.grid.at_or_after(first);
        let highest = self.grid.before(last);
        let free = free || !self.snap;
        let at = if !free && lowest <= highest {
            self.grid.nearest(tick).clamp(lowest, highest)
        } else {
            tick.clamp(first, last)
        };
        let before = Note {
            length: at - note.start,
            ..note
        };
        let after = Note {
            start: at,
            length: note.end() - at,
            ..note
        };
        let clip = self.clip.expect("there is a note");
        let mut commands = vec![
            Command::ChangeNote(id, before),
            Command::AddNote(clip, self.new_id, after),
        ];
        if !self.has_room(&commands) {
            return;
        }
        // Each half moves as the note did there.
        if let Some(moves) = self.moves.get(&id) {
            let (first_half, second_half) = moves.split(at - note.start);
            let gained = (first_half.count() + second_half.count()).saturating_sub(moves.count());
            if gained > self.spare_moves {
                self.message = Some(FULL_OF_MOVES.into());
                return;
            }
            let kinds = NoteMoveKind::ALL.into_iter();
            let kinds = kinds.filter(|kind| !moves.points(*kind).is_empty());
            let change = |kind| {
                let points = first_half.points(kind).to_vec();
                Command::SetNoteMoves(id, kind, points)
            };
            // The first half is shortened before there is a second, which leaves room for it.
            let mut changed: Vec<_> = kinds.map(change).collect();
            changed.append(&mut commands);
            commands = changed;
            note_edits::add_moves(&mut commands, |_, _| Some(second_half.clone()));
        }
        if self.chosen.contains(&id) {
            self.chosen.insert(self.new_id);
        }
        self.commands.extend(commands);
    }

    /// What would join the chosen notes.
    pub(super) fn joined(&self) -> Vec<Command> {
        let notes: Vec<_> = self.reachable().copied().collect();
        patterns::join(&notes, &self.chosen)
    }

    /// Moves the chosen notes to the nearest lines, or every note if none is chosen.
    pub(super) fn quantise(&mut self) {
        let notes: Vec<_> = self.reachable().copied().collect();
        let (notes, size, end) = (&notes, self.grid, self.length);
        let changes = if self.chosen.is_empty() {
            quantised(notes, size, end)
        } else {
            quantised_among(notes, &self.chosen, size, end)
        };
        if changes.is_empty() {
            let mut asked = notes
                .iter()
                .filter(|(id, _)| self.chosen.is_empty() || self.chosen.contains(id));
            let on_lines = asked.all(|(_, note)| size.nearest(note.start) == note.start);
            let message = if on_lines { ON_GRID } else { NONE_CAN_MOVE };
            self.quantised = Some(message.into());
            return;
        }
        // Others were only shortened, to make room.
        let start = |id| {
            notes
                .iter()
                .find(|(other, _)| *other == id)
                .map(|(_, note)| note.start)
        };
        let moved = changes
            .iter()
            .filter(|(id, note)| start(*id) != Some(note.start));
        self.quantised = Some(moved_text(moved.count(), size));
        // The keyboard stays on the note that it means.
        let here = self.note_here().map(|(id, _)| id);
        if let Some((_, note)) = changes.iter().find(|(id, _)| Some(*id) == here) {
            self.tick = self.grid.before(note.start);
        }
        self.pasted_to_end = false;
        let commands = self.place_notes(&changes);
        self.commands.extend(commands);
        self.expect(Cause::Move);
    }

    /// The chosen notes.
    pub(super) fn group(&self) -> Vec<(NoteId, Note)> {
        let notes = self.notes.iter();
        let chosen = notes.filter(|(id, _)| self.chosen.contains(id));
        chosen.copied().collect()
    }

    /// What Delete, Copy, Louder and the like act on: the chosen notes, or with none chosen,
    /// what is at the keyboard's place if a key put it there.
    pub(super) fn targets(&self) -> Vec<(NoteId, Note)> {
        if !self.chosen.is_empty() || !self.key_place {
            return self.group();
        }
        if self.shows_steps() {
            let step = self.grid.index(self.tick);
            return self.hits_in(self.pitch, step).collect();
        }
        self.note_here().into_iter().collect()
    }

    /// Whether there is anything to make louder or softer.
    pub fn has_target(&self) -> bool {
        // Asked of many menu items, so the chosen notes are not copied out each time.
        if !self.chosen.is_empty() {
            return self.notes.iter().any(|(id, _)| self.chosen.contains(id));
        }
        !self.targets().is_empty()
    }

    pub(super) fn target_notes(&self) -> Vec<Note> {
        self.targets().into_iter().map(|(_, note)| note).collect()
    }

    /// How those move by themselves, for those that do.
    pub(super) fn target_moves(&self) -> Moving {
        let moves = |(id, note)| Some((note, Arc::clone(self.moves.get(&id)?)));
        self.targets().into_iter().filter_map(moves).collect()
    }

    pub(super) fn copy(&mut self) {
        self.copied = self.target_notes();
        self.copied_moves = self.target_moves();
    }

    pub(super) fn remove_targets(&mut self) {
        let targets = self.targets().into_iter();
        self.commands
            .extend(targets.map(|(id, _)| Command::RemoveNote(id)));
    }

    /// Adds and chooses these notes, if the song has room. `moving` is how the notes move that
    /// they are copies of. Returns whether any were added.
    pub(super) fn add_copies(&mut self, copies: Copies, moving: &Moving) -> bool {
        let mut commands = self.place_notes(&copies.notes);
        note_edits::copy_moves(&mut commands, &copies, moving);
        let Copies {
            notes,
            left_out,
            later,
        } = copies;
        if !self.has_room(&commands) {
            return false;
        }
        if left_out > 0 {
            let notes = if left_out == 1 { "note" } else { "notes" };
            self.message = Some(format!("{left_out} {notes} did not fit."));
        }
        if notes.is_empty() {
            return false;
        }
        self.commands.extend(commands);
        self.expect(Cause::Copy(later));
        self.chosen = notes.iter().map(|(id, _)| *id).collect();
        self.reveal_notes(&notes);
        true
    }

    /// Whether the song could have all the notes after these commands. If not, says so.
    pub(super) fn has_room(&mut self, commands: &[Command]) -> bool {
        let count = |adds: bool| {
            let commands = commands.iter().filter(|command| match command {
                Command::AddNote(..) | Command::AddMovingNote(..) => adds,
                Command::RemoveNote(_) => !adds,
                _ => false,
            });
            commands.count()
        };
        if count(true) > self.spare + count(false) {
            self.message = Some(FULL.into());
            return false;
        }
        // A note that is only made shorter is removed and added again.
        let mut removed = BTreeSet::new();
        let mut added = 0;
        for command in commands {
            match command {
                Command::RemoveNote(id) => _ = removed.insert(*id),
                Command::AddNote(_, id, _) => _ = removed.remove(id),
                Command::AddMovingNote(_, _, _, moves) => added += moves.count(),
                _ => {}
            }
        }
        let gone = removed.iter().filter_map(|id| self.moves.get(id));
        let gone: usize = gone.map(|moves| moves.count()).sum();
        if added > self.spare_moves + gone {
            self.message = Some(FULL_OF_MOVES.into());
            return false;
        }
        true
    }
}
