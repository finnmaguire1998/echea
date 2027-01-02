//! Drum rows that repeat after their own length: the small flag at the end of each row on the
//! step grid, the faint hits that the repeats are, and writing them out.

use fq_model::{RowNote, written_out};

use super::*;

/// How far left of the end of a row a press still takes hold of its flag, in points.
const GRAB: f32 = 7.0;
/// The flag, which hangs to the left of the end of its row.
const FLAG: [f32; 2] = [5.0, 8.0];
const POLE: f32 = 1.5;
/// The part of its colour that a repeat keeps, and a hit past the end of its row.
const REPEAT: f32 = 0.35;

/// A flag that is being dragged. The song has not changed yet.
#[derive(Clone, Copy)]
pub(super) struct FlagDrag {
    pitch: u8,
    /// How long the row would be if the button were released now.
    length: i64,
}

impl PianoRoll {
    /// How long a row is, as it is shown.
    pub(super) fn row_end(&self, pitch: u8) -> i64 {
        let dragged = self.flag_drag.filter(|drag| drag.pitch == pitch);
        let length = dragged.map(|drag| drag.length);
        let length = length.or_else(|| self.row_lengths.get(&pitch).copied());
        length.map_or(self.length, |length| length.min(self.length))
    }

    /// The row whose flag is at this point of the step grid.
    pub(super) fn flag_at(&self, size: Size, [x, y]: [f32; 2]) -> Option<u8> {
        let grid = self.grid(size.area());
        if !self.is_drums() || !self.shows_steps() || !grid.contains([x, y]) {
            return None;
        }
        let row = self.place(size, [x, y]).0;
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        let end = self.x(grid, self.row_end(pitch));
        (end - GRAB..=end).contains(&x).then_some(pitch)
    }

    /// Takes hold of a flag. Two clicks make the row as long as the part again.
    pub(super) fn press_flag(&mut self, pitch: u8, clicks: u32) {
        if clicks == 2 {
            self.set_row_length(pitch, None);
            return;
        }
        let length = self.row_end(pitch);
        self.flag_drag = Some(FlagDrag { pitch, length });
        self.say_length(length);
    }

    pub(super) fn drag_flag(&mut self, size: Size, [x, _]: [f32; 2]) {
        let grid = self.grid(size.area());
        let at = self.across.at(x - grid.x);
        let step = self.grid.ticks();
        let steps = (at / step as f64).round() as i64;
        let length = (steps.max(1) * step).min(self.length);
        if let Some(drag) = &mut self.flag_drag {
            drag.length = length;
            self.say_length(length);
        }
    }

    pub(super) fn finish_flag(&mut self) {
        if let Some(drag) = self.flag_drag.take() {
            self.set_row_length(drag.pitch, Some(drag.length));
        }
    }

    fn say_length(&mut self, length: i64) {
        self.message = Some(if length >= self.length {
            "As long as the part".into()
        } else {
            repeats_every(length, self.grid)
        });
    }

    /// Gives a row its own length. One as long as the part, or longer, has none.
    pub(super) fn set_row_length(&mut self, pitch: u8, length: Option<i64>) {
        let Some(clip) = self.clip else { return };
        let length = length.filter(|length| *length < self.length);
        if self.row_lengths.get(&pitch).copied() == length {
            return;
        }
        self.message = Some(match length {
            Some(length) => repeats_every(length, self.grid),
            None => "As long as the part".into(),
        });
        self.commands
            .push(Command::SetRowLength(clip, pitch, length));
    }

    /// The hits of one time round the part: its own, and the repeats of rows.
    fn round(&self) -> Vec<RowNote> {
        let lengths: BTreeMap<_, _> = (self.row_lengths.keys())
            .map(|pitch| (*pitch, self.row_end(*pitch)))
            .chain(self.flag_drag.map(|drag| (drag.pitch, drag.length)))
            .filter(|(_, length)| *length < self.length)
            .collect();
        written_out(self.notes.iter().copied(), &lengths, 0..self.length, 0)
    }

    /// Whether a hit is past the end of its row, so that it is not heard.
    pub(super) fn is_past_row(&self, note: &Note) -> bool {
        note.start < self.length && note.start >= self.row_end(note.pitch)
    }

    /// The repeats of rows, as faint hits. They cannot be edited.
    pub(super) fn repeats(&self) -> impl Iterator<Item = Note> + '_ {
        let round = if self.row_lengths.is_empty() && self.flag_drag.is_none() {
            Vec::new()
        } else {
            self.round()
        };
        let repeats = round.into_iter().filter(|heard| heard.repeat > 0);
        repeats
            .filter(|heard| self.is_on(heard.id))
            .map(|heard| heard.note)
    }

    /// The part of its colour that a hit keeps for where it is in its row.
    pub(super) fn in_row(&self, note: &Note) -> f32 {
        if self.is_past_row(note) { REPEAT } else { 1.0 }
    }

    pub(super) fn paint_repeats(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        let color = theme.track_note(self.color, VELOCITY).with_opacity(REPEAT);
        for note in self.repeats() {
            if !self.shows_steps() {
                self.paint_note(grid, note, color, scene);
                continue;
            }
            let Some(row) = self.rows.row(note.pitch) else {
                continue;
            };
            let start = self.grid.before(note.start);
            let x = self.x(grid, start);
            let end = self.x(grid, self.grid.after(start).min(self.length));
            let step = Rect::new(x, self.y(grid, row), end - x, self.down.scale() as f32);
            steps::paint_faded(step, color, scene);
        }
    }

    /// The flag of each row of the step grid.
    pub(super) fn paint_flags(&self, grid: Rect, theme: Theme, scene: &mut Scene) {
        if !self.is_drums() {
            return;
        }
        let height = self.down.scale() as f32;
        for row in self.rows_seen() {
            let Some(pitch) = self.rows.pitch(row) else {
                continue;
            };
            let end = self.row_end(pitch);
            let (x, y) = (self.x(grid, end), self.y(grid, row));
            // One that is as long as the part stays out of the way.
            let color = if end < self.length {
                theme.accent()
            } else {
                theme.faint_text()
            };
            let [wide, high] = FLAG;
            scene.fill(Rect::new(x - POLE, y, POLE, height), 0.0, color);
            scene.fill(Rect::new(x - wide, y + 1.0, wide, high), 1.0, color);
        }
    }

    /// Makes the faint hits of a row ordinary ones, and the row as long as the part. The hits
    /// past its end, which were not heard, go.
    pub(super) fn write_out(&mut self, pitch: u8) {
        let Some(clip) = self.clip else { return };
        if !self.row_lengths.contains_key(&pitch) {
            return;
        }
        let row = |note: &Note| note.pitch == pitch;
        let repeats: Vec<_> = (self.round().into_iter())
            .filter(|heard| row(&heard.note) && heard.repeat > 0)
            .collect();
        let past = self.notes.iter().filter(|(_, note)| row(note));
        let past: Vec<_> = past.filter(|(_, note)| self.is_past_row(note)).collect();
        if repeats.len() > self.spare + past.len() {
            self.message = Some(FULL.into());
            return;
        }
        let gone = past.iter().map(|(id, _)| Command::RemoveNote(*id));
        let mut commands: Vec<_> = gone.collect();
        commands.push(Command::SetRowLength(clip, pitch, None));
        let ids = (self.new_id.number()..).map(NoteId::new);
        for (id, heard) in ids.zip(repeats) {
            // A repeat plays as often as the hit that it repeats.
            let mut note = heard.note;
            note.length = note.length.min(self.length - note.start);
            commands.push(Command::AddNote(clip, id, note));
            if !self.is_on(heard.id) {
                commands.push(Command::SwitchNote(id, false));
            }
            if self.chance(heard.id) < NoteMoves::ALWAYS {
                commands.push(Command::SetChance(id, self.chance(heard.id)));
            }
        }
        self.commands.extend(commands);
    }
}

/// What to say of a row that is shorter than its part, counting grid steps.
fn repeats_every(length: i64, grid: GridSize) -> String {
    let step = grid.ticks();
    if length % step != 0 {
        return "Repeats before the part does".into();
    }
    match length / step {
        1 => "Repeats every step".into(),
        steps => format!("Repeats every {steps} steps"),
    }
}
