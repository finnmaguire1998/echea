//! Choosing and moving notes with the keyboard.

use super::*;

impl PianoRoll {
    /// Moves the chosen notes by a step of the grid, or their ends if `stretch`. With `fine`,
    /// by 1/128 instead, except in steps.
    pub(super) fn nudge_time(&mut self, direction: i64, stretch: bool, fine: bool) {
        if stretch && self.is_drums() {
            return;
        }
        let group = self.group();
        // The others keep their distance from this one.
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let fine = fine && !self.shows_steps();
        let free = fine || !self.snap && !self.shows_steps();
        let from = if stretch { note.end() } else { note.start };
        let on_line = self.grid.line(self.grid.index(from)) == from;
        let by = if fine {
            direction * SHORTEST
        } else if !free && on_line {
            // The next line, which on a dotted grid can be nearer than a step.
            let line = self.grid.index(from) + direction;
            self.grid.line(line) - from
        } else {
            direction * self.grid.ticks()
        };
        let placed = if stretch {
            self.stretch(&group, (id, note), Edge::End, by, free)
        } else {
            let ticks = self.ticks_to_move(&group, note, by, free);
            // Staying within the limits must not take them the other way.
            if ticks * direction <= 0 {
                return;
            }
            note_edits::shift(&group, 0, ticks, self.reach())
        };
        self.put(&placed, id, stretch);
    }

    /// Changes the chosen notes as an arrow or page key asks. Shift means their length,
    /// or an octave.
    pub(super) fn edit_chosen(&mut self, key: Key, shift: bool, fine: bool) {
        self.anchor = None;
        self.key_place = true;
        match key {
            Key::Left => self.nudge_time(-1, shift, fine),
            Key::Right => self.nudge_time(1, shift, fine),
            // An octave means nothing on drums.
            Key::PageUp | Key::PageDown if self.is_drums() => {}
            Key::Up | Key::Down if shift && self.is_drums() => {}
            Key::Up if shift => self.nudge_octave(true),
            Key::Down if shift => self.nudge_octave(false),
            Key::PageUp => self.nudge_octave(true),
            Key::PageDown => self.nudge_octave(false),
            _ => self.nudge_pitch(rows_moved(key)),
        }
    }

    /// Command with Left or Right, when no shortcut of one's own has those keys. Returns
    /// whether it means anything here.
    pub fn command_arrow(&mut self, key: Key, shift: bool) -> bool {
        let is_sideways = matches!(key, Key::Left | Key::Right);
        if is_sideways && self.lane_place().is_some() && !self.is_dragging() {
            self.lane_sideways(key == Key::Right, shift, false, true);
            return true;
        }
        if !is_sideways || self.chosen.is_empty() || self.is_dragging() {
            return false;
        }
        self.edit_chosen(key, shift, true);
        true
    }

    /// Chooses the nearest note that starts earlier or later, or the next higher or lower
    /// one that sounds at the same time. It looks from the chosen notes, or from the
    /// keyboard's place.
    pub(super) fn choose_near(&mut self, key: Key) {
        let steps = self.shows_steps();
        let span = |note: &Note| {
            if steps && !self.is_long(note) {
                let start = self.grid.before(note.start);
                start..self.grid.after(start)
            } else {
                note.start..note.end()
            }
        };
        let row_of = |note: &Note| self.rows.row(note.pitch).unwrap_or(0);
        let group = self.group();
        let from = match key {
            Key::Left => earliest(&group),
            Key::Right => {
                let last = group
                    .iter()
                    .max_by_key(|(_, note)| (note.start, note.pitch));
                last.copied()
            }
            // The highest row is the least.
            Key::Up => group.iter().min_by_key(|(_, note)| row_of(note)).copied(),
            _ => group.iter().max_by_key(|(_, note)| row_of(note)).copied(),
        };
        let place = self.rows.row(self.pitch).unwrap_or(0);
        let (row, start, time) = match &from {
            Some((_, note)) => (row_of(note), note.start, span(note)),
            None => {
                let time = self.tick..self.grid.after(self.tick);
                // A note that starts here counts as later.
                (place, self.tick, time)
            }
        };
        let from_note = from.is_some();
        let notes = self.reachable();
        let found = match key {
            Key::Left => notes
                .filter(|(_, note)| note.start < start)
                .max_by_key(|(_, note)| (note.start, usize::MAX - row_of(note).abs_diff(row))),
            Key::Right => notes
                .filter(|(_, note)| note.start > start || !from_note && note.start == start)
                .min_by_key(|(_, note)| (note.start, row_of(note).abs_diff(row))),
            _ => notes
                .filter(|(_, note)| {
                    let other = span(note);
                    let above = row_of(note) < row;
                    let beyond = if key == Key::Up {
                        above
                    } else {
                        row_of(note) > row
                    };
                    beyond && other.start < time.end && other.end > time.start
                })
                .min_by_key(|(_, note)| (row_of(note).abs_diff(row), note.start.abs_diff(start))),
        };
        let Some((id, note)) = found.copied() else {
            return;
        };
        self.choose(id, note);
        (self.pitch, self.tick) = (note.pitch, self.grid.before(note.start));
        self.key_place = true;
        self.pasted_to_end = false;
        self.reveal_keyboard();
    }

    /// Moves the chosen notes by this many rows down, as far as they can all go.
    pub(super) fn nudge_pitch(&mut self, rows: isize) {
        let group = self.group();
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let placed = match self.keeping() {
            // One step of the key, for every note or for none. Where only the rows in use
            // show, that is the next row in sight that is in the key.
            Some(key) if rows.abs() == 1 => {
                let step = |(id, note): &(NoteId, Note)| {
                    let pitch = if self.shows_used() {
                        self.next_row_in_key(note.pitch, rows, key)
                    } else {
                        key.step(note.pitch, rows < 0)
                    }?;
                    Some((*id, Note { pitch, ..*note }))
                };
                let stepped: Option<Vec<_>> = group.iter().map(step).collect();
                let Some(mut placed) = stepped else {
                    return;
                };
                if !keep_apart(&mut placed, &group, key, rows < 0) {
                    return;
                }
                placed
            }
            _ => self.shift(&group, note.pitch, rows, 0),
        };
        let placed: Vec<(NoteId, Note)> = placed;
        self.put_and_hear(&placed, id, note.pitch);
    }

    /// Moves the chosen notes an octave, which need not be twelve rows.
    pub(super) fn nudge_octave(&mut self, up: bool) {
        let group = self.group();
        let Some((id, note)) = earliest(&group) else {
            return;
        };
        let octave = if up { OCTAVE as i16 } else { -(OCTAVE as i16) };
        let placed = note_edits::shift(&group, octave, 0, self.reach());
        self.put_and_hear(&placed, id, note.pitch);
    }

    /// Puts the chosen notes here, and the keyboard on one of them. Plays that one if it no
    /// longer has its old pitch.
    pub(super) fn put_and_hear(&mut self, placed: &[(NoteId, Note)], id: NoteId, old: u8) {
        self.put(placed, id, false);
        let now = placed.iter().find(|(other, _)| *other == id);
        if let Some((_, now)) = now.filter(|(_, now)| now.pitch != old) {
            self.hear_of(id, *now);
            self.say_moved(old, now.pitch);
        }
    }

    /// Puts the chosen notes here, and the keyboard on one of them, or on its end.
    pub(super) fn put(&mut self, placed: &[(NoteId, Note)], id: NoteId, at_end: bool) {
        let commands = self.place_notes(placed);
        let now = placed.iter().find(|(other, _)| *other == id);
        let Some((_, now)) = now.filter(|_| !commands.is_empty()) else {
            return;
        };
        self.commands.extend(commands);
        self.remember(*now);
        let here = if at_end { now.end() - 1 } else { now.start };
        (self.pitch, self.tick) = (now.pitch, self.grid.before(here));
        self.pasted_to_end = false;
        self.reveal_keyboard();
    }

    /// The row this many further down than a pitch, or as far as there are.
    pub(super) fn row_from(&self, pitch: u8, by: isize) -> usize {
        let row = self.rows.row(pitch).unwrap_or(0);
        row.saturating_add_signed(by).min(self.rows.len() - 1)
    }

    /// Moves the keyboard by this many rows, or as far as there are.
    pub(super) fn move_by_rows(&mut self, by: isize) {
        let row = self.row_from(self.pitch, by);
        self.pitch = self.rows.pitch(row).unwrap_or(self.pitch);
    }

    /// Handles a key. Returns whether it means anything here.
    pub(super) fn key(&mut self, key: Key, shift: bool) -> bool {
        let old = (self.pitch, self.tick);
        let is_end = matches!(key, Key::Home | Key::End);
        match key {
            Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::PageUp
            | Key::PageDown
            | Key::Home
            | Key::End => {}
            Key::Enter => {
                (self.anchor, self.pasted_to_end, self.key_place) = (None, false, true);
                let step = self.grid.index(self.tick);
                if self.shows_steps() && self.is_longer_at(self.pitch, step) {
                    self.message = Some(LONGER.into());
                    self.reveal_keyboard();
                    return true;
                }
                // With steps, a long note that is off is switched on, as it is by a click.
                let hits = self.shows_steps().then(|| self.in_step(self.pitch, step));
                let hits = hits.unwrap_or_default().into_iter().map(|(id, _)| id);
                let hits: Vec<_> = hits.collect();
                if !hits.is_empty() && hits.iter().all(|id| !self.is_on(*id)) {
                    // A hollow box comes back on, as it does from a click.
                    let on = hits.into_iter().map(|id| Command::SwitchNote(id, true));
                    self.commands.extend(on);
                } else if !hits.is_empty() {
                    // A longer note that only passes through the step stays.
                    let short = self.hits_in(self.pitch, step);
                    let short = short.filter(|(_, note)| !self.is_long(note));
                    let short: Vec<_> = short.map(|(id, _)| Command::RemoveNote(id)).collect();
                    self.commands.extend(short);
                } else if self.shows_steps() && !self.is_drums() {
                    self.add_step(step);
                } else if let Some((id, _)) = self.note_here() {
                    self.commands.push(Command::RemoveNote(id));
                } else if self.places_chords() {
                    let pitch = self.kept(self.pitch);
                    if self.place_chord(pitch, self.tick) {
                        self.pitch = pitch;
                    }
                    // Not chosen, so the arrows carry on along the grid.
                    self.chosen.clear();
                } else if let Some((id, note)) = self.new_note(self.kept(self.pitch), self.tick) {
                    self.pitch = note.pitch;
                    let commands = self.place_notes(&[(id, note)]);
                    self.commands.extend(commands);
                    self.expect(Cause::Add);
                    // Not chosen, so the arrows carry on along the grid.
                    self.chosen.clear();
                    self.remember(note);
                    self.hear(note);
                }
                // It may have been scrolled away since the last key.
                self.reveal_keyboard();
                return true;
            }
            Key::Delete | Key::Backspace => {
                self.pasted_to_end = false;
                self.act(NoteAction::Delete);
                return true;
            }
            _ => return false,
        }
        // Shift goes on choosing, or begins to if there is nothing to change.
        let chooses = shift && (self.anchor.is_some() || self.chosen.is_empty() || is_end);
        if !chooses && !is_end && !self.chosen.is_empty() {
            self.edit_chosen(key, shift, false);
            return true;
        }
        (self.pasted_to_end, self.key_place) = (false, true);
        match key {
            Key::Left => self.tick = self.grid.before(self.tick - 1).max(0),
            Key::Right => {
                self.tick = self.grid.after(self.tick).min(self.last_add_line());
                if self.tick >= self.length {
                    self.see_past_end();
                }
            }
            Key::Home => self.tick = 0,
            Key::End => self.tick = self.last_line(),
            _ => self.move_by_rows(rows_moved(key)),
        }
        if chooses {
            let from = *self.anchor.get_or_insert(old);
            self.choose_between(from, (self.pitch, self.tick));
        } else {
            self.anchor = None;
            self.chosen.clear();
        }
        self.reveal_keyboard();
        true
    }

    /// Chooses every note between two of the keyboard's places, and in both.
    pub(super) fn choose_between(&mut self, (pitch, tick): (u8, i64), (other, to): (u8, i64)) {
        if let (Some(a), Some(b)) = (self.rows.row(pitch), self.rows.row(other)) {
            let end = self.grid.after(tick.max(to));
            let time = tick.min(to) as f64..end as f64;
            self.chosen = self
                .touched(a.min(b)..=a.max(b), time)
                .into_iter()
                .collect();
        }
    }
}

/// How many rows further down a key goes.
pub(super) fn rows_moved(key: Key) -> isize {
    match key {
        Key::Up => -1,
        Key::Down => 1,
        Key::PageUp => -(OCTAVE as isize),
        Key::PageDown => OCTAVE as isize,
        _ => 0,
    }
}

/// Whether a key without Command moves the keyboard's place or changes a note.
pub(super) fn is_edit(key: Key) -> bool {
    !matches!(key, Key::Tab | Key::Space | Key::Escape | Key::Character(_))
}
