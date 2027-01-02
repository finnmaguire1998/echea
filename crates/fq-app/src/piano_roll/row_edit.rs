//! Turning a drum row round, filling it and clearing it.

use super::*;

/// Something to do with a whole drum row, over the whole part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowChoice {
    /// Every hit moves a grid step to the left, and one at the first step goes to the last.
    Earlier,
    Later,
    /// Hits on every step this many apart, from the first, and no others.
    Fill(u8),
    Clear,
    /// The row repeats after the step that the keyboard is on.
    EndHere,
    /// The row is as long as the part again.
    Whole,
    /// The repeats become ordinary hits, and the row is as long as the part.
    WriteOut,
}

impl RowChoice {
    /// In the order of the menu.
    pub const ALL: [Self; 9] = [
        Self::Earlier,
        Self::Later,
        Self::Fill(2),
        Self::Fill(4),
        Self::Fill(8),
        Self::Clear,
        Self::EndHere,
        Self::Whole,
        Self::WriteOut,
    ];

    /// In the row's own menu, where it is clear which row is meant.
    pub fn name(self) -> &'static str {
        match self {
            Self::Earlier => "One step earlier",
            Self::Later => "One step later",
            Self::Fill(2) => "Fill every 2 steps",
            Self::Fill(4) => "Fill every 4 steps",
            Self::Fill(_) => "Fill every 8 steps",
            Self::Clear => "Clear the row",
            Self::EndHere => "Repeat after this step",
            Self::Whole => "As long as the part",
            Self::WriteOut => "Write out the repeats",
        }
    }

    pub fn name_in_find(self) -> &'static str {
        match self {
            Self::Earlier => "Turn the row one step earlier",
            Self::Later => "Turn the row one step later",
            Self::Fill(2) => "Fill the row every 2 steps",
            Self::Fill(4) => "Fill the row every 4 steps",
            Self::Fill(_) => "Fill the row every 8 steps",
            Self::Clear => "Clear the row",
            Self::EndHere => "Repeat the row after this step",
            Self::Whole => "Make the row as long as the part",
            Self::WriteOut => "Write out the row's repeats",
        }
    }
}

impl PianoRoll {
    /// The pitch of the row whose name is at this point of the step grid.
    pub(super) fn row_at_name(&self, size: Size, point: [f32; 2]) -> Option<u8> {
        let roll = size.area();
        let grid = self.grid(roll);
        let beside = (roll.x..grid.x).contains(&point[0]);
        let level = (grid.y..grid.y + grid.h).contains(&point[1]);
        let shown = self.shows_steps() && self.clip.is_some() && !self.is_dragging();
        let row = self.place(size, point).0;
        self.rows
            .pitch(usize::try_from(row).ok()?)
            .filter(|_| shown && beside && level)
    }

    /// Remembers a right-click on a row's name, for the menu. The keyboard goes to the row.
    pub(super) fn point_at_row(&mut self, size: Size, point: [f32; 2]) {
        if let Some(pitch) = self.row_at_name(size, point) {
            self.pitch = pitch;
            self.pointed_row = Some(pitch);
        }
    }

    /// Does as a right-click on the name of the keyboard's row, and returns where that name
    /// is. `None` if there are no steps.
    pub fn point_at_own_row(&mut self, size: Size) -> Option<[f32; 2]> {
        if !self.shows_steps() || self.clip.is_none() || self.is_dragging() {
            return None;
        }
        self.reveal_keyboard();
        let here = self.area(size.area(), self.pitch, 0..0);
        self.pointed_row = Some(self.pitch);
        Some([
            size.area().x + self.rows.names() / 2.0,
            here.y + here.h / 2.0,
        ])
    }

    /// The right-click on a row's name since the last call.
    pub fn take_pointed_row(&mut self) -> Option<u8> {
        self.pointed_row.take()
    }

    fn row_hits(&self, pitch: u8) -> Vec<(NoteId, Note)> {
        let hits = self.reachable().filter(|(_, note)| note.pitch == pitch);
        hits.copied().collect()
    }

    /// Whether the choice would do anything.
    pub fn can_change_row(&self, pitch: u8, choice: RowChoice) -> bool {
        if !self.shows_steps() || self.clip.is_none() || self.is_dragging() {
            return false;
        }
        let has_own = self.row_lengths.contains_key(&pitch);
        match choice {
            RowChoice::Fill(_) => true,
            RowChoice::EndHere => self.is_drums() && self.end_here() < self.length,
            RowChoice::Whole | RowChoice::WriteOut => has_own,
            _ => !self.row_hits(pitch).is_empty(),
        }
    }

    /// How long a row is that ends with the step that the keyboard is on.
    fn end_here(&self) -> i64 {
        self.grid.after(self.grid.before(self.tick))
    }

    pub fn change_row(&mut self, pitch: u8, choice: RowChoice) {
        if !self.can_change_row(pitch, choice) {
            return;
        }
        match choice {
            RowChoice::EndHere => return self.set_row_length(pitch, Some(self.end_here())),
            RowChoice::Whole => return self.set_row_length(pitch, None),
            RowChoice::WriteOut => return self.write_out(pitch),
            _ => {}
        }
        // The last step can be a short one, as can the last of a bar on a dotted grid.
        let size = self.grid;
        let steps = size.index(self.length - 1) + 1;
        let hits = self.row_hits(pitch);
        let mut switched_on = Vec::new();
        let new = match choice {
            RowChoice::Clear => Vec::new(),
            // Done above.
            RowChoice::EndHere | RowChoice::Whole | RowChoice::WriteOut => return,
            RowChoice::Earlier | RowChoice::Later => {
                let by = if choice == RowChoice::Later { 1 } else { -1 };
                let turn = |(id, note): (NoteId, Note)| {
                    let line = size.before(note.start);
                    let to = size.line((size.index(line) + by).rem_euclid(steps));
                    let start = to + note.start - line;
                    // Too far along a short last step.
                    let start = if start < self.length { start } else { to };
                    (id, Note { start, ..note })
                };
                hits.iter().copied().map(turn).collect()
            }
            RowChoice::Fill(every) => {
                let mut ids = (self.new_id.number()..).map(NoteId::new);
                let mut new = Vec::new();
                for at in (0..steps).step_by(usize::from(every.max(1))) {
                    let there: Vec<_> = self.hits_in(pitch, at).collect();
                    if there.is_empty() {
                        let note = Note {
                            velocity: VELOCITY,
                            ..self.new_hit(pitch, at)
                        };
                        new.extend(ids.next().map(|id| (id, note)));
                    }
                    let off = there.iter().filter(|(id, _)| !self.is_on(*id));
                    switched_on.extend(off.map(|(id, _)| Command::SwitchNote(*id, true)));
                    new.extend(there);
                }
                new
            }
        };
        let mut commands = self.row_commands(pitch, &hits, new);
        if !self.has_room(&commands) {
            return;
        }
        commands.append(&mut switched_on);
        self.commands.extend(commands);
    }

    /// What makes the hits of a row, which are now `old`, into `new`.
    fn row_commands(
        &self,
        pitch: u8,
        old: &[(NoteId, Note)],
        mut new: Vec<(NoteId, Note)>,
    ) -> Vec<Command> {
        let Some(clip) = self.clip else {
            return Vec::new();
        };
        new.sort_by_key(|(_, note)| note.start);
        new.dedup_by_key(|(_, note)| note.start);
        // A long hit stops where the next one now starts, or a hidden one.
        let hidden = self.notes.iter().filter(|(_, note)| note.pitch == pitch);
        let hidden = hidden
            .map(|(_, note)| note.start)
            .filter(|start| *start >= self.length)
            .min();
        let mut next = hidden;
        for (_, note) in new.iter_mut().rev() {
            if let Some(next) = next {
                note.length = note.length.min(next - note.start);
            }
            next = Some(note.start);
        }
        let was: BTreeMap<_, _> = old.iter().copied().collect();
        let now: BTreeMap<_, _> = new.iter().copied().collect();
        // All that go or move are removed before any is added, so none meets another.
        let removed = old.iter().filter(|(id, note)| now.get(id) != Some(note));
        let added = new.iter().filter(|(id, note)| was.get(id) != Some(note));
        removed
            .map(|(id, _)| Command::RemoveNote(*id))
            .chain(added.map(|(id, note)| Command::AddNote(clip, *id, *note)))
            .collect()
    }
}
