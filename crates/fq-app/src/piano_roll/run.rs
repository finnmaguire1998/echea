//! Painting a run of notes: with Draw on, Option and a drag lay down a note at every line of
//! the grid.

use super::*;

/// A run that is being painted. Its steps are counted from the first note's.
pub(super) struct Run {
    /// Where the first note starts.
    anchor: i64,
    /// The first note ignores the grid, and so the others keep their distance from it.
    free: bool,
    /// The row of each step of the run.
    rows: BTreeMap<i64, i64>,
    /// The step that the pointer is on.
    at: i64,
}

impl Run {
    pub(super) fn new(anchor: i64, free: bool, row: i64) -> Self {
        Self {
            anchor,
            free,
            rows: BTreeMap::from([(0, row)]),
            at: 0,
        }
    }

    /// Where a step of the run starts.
    fn start(&self, step: i64, grid: GridSize) -> i64 {
        if self.free {
            self.anchor + step * grid.ticks()
        } else {
            grid.line(grid.index(self.anchor) + step)
        }
    }

    /// The step that a tick is in.
    fn step(&self, tick: i64, grid: GridSize) -> i64 {
        if self.free {
            (tick - self.anchor).div_euclid(grid.ticks())
        } else {
            grid.index(tick) - grid.index(self.anchor)
        }
    }

    /// The pointer is on this step and row now. It may have passed others since the last
    /// time, which take the rows on the way, and those past it go again.
    fn move_to(&mut self, step: i64, row: i64) {
        let (from, old) = (self.at, self.rows.get(&self.at).copied().unwrap_or(row));
        let way = (step - from).signum();
        let mut passed = from;
        while passed != step {
            passed += way;
            let part = (passed - from) as f64 / (step - from) as f64;
            let row = old + ((row - old) as f64 * part).round() as i64;
            self.rows.insert(passed, row);
        }
        self.rows.insert(step, row);
        let keep = step.min(0)..=step.max(0);
        self.rows.retain(|step, _| keep.contains(step));
        self.at = step;
    }
}

impl PianoRoll {
    /// Follows the pointer with a run.
    pub(super) fn paint_run(&mut self, drag: &mut Drag, size: Size, point: [f32; 2]) {
        let (row, at) = self.place(size, point);
        let Some(run) = &mut drag.run else { return };
        let last = self.rows.len() as i64 - 1;
        // No further than the part can be, however far away the pointer is.
        let at = (at.max(0.0) as i64).min(self.reach() - 1);
        let step = run.step(at, self.grid);
        run.move_to(step, row.clamp(0, last));
        let (placed, now) = self.run_notes(run, drag.free);
        if placed.len() > self.spare {
            self.message = Some(FULL.into());
        }
        let mut placed = placed;
        placed.truncate(self.spare);
        if let Some((_, note)) = placed.iter().find(|(_, note)| note.start == now) {
            // Only the note under the pointer is heard, and only when it changes.
            if (note.pitch, note.start) != (drag.now.pitch, drag.now.start) {
                self.hear(*note);
            }
            drag.now = *note;
        }
        if placed != drag.placed {
            drag.commands = self.place_notes(&placed);
            drag.placed = placed;
            drag.changed = true;
        }
    }

    /// The notes of a run, from the step nearest its start, and where the one under the
    /// pointer starts. A step where a note is already gets none.
    fn run_notes(&self, run: &Run, free: bool) -> (Vec<(NoteId, Note)>, i64) {
        let mut taken = Taken::default();
        // Every note, as a part that grows shows those that were past its end.
        for (_, note) in &self.notes {
            taken.add(note);
        }
        let mut steps: Vec<_> = run.rows.iter().map(|(step, row)| (*step, *row)).collect();
        // So that a full song keeps the notes nearest the start.
        steps.sort_by_key(|(step, _)| step.abs());
        let notes = steps.into_iter().filter_map(|(step, row)| {
            let start = run.start(step, self.grid);
            let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
            let pitch = if free { pitch } else { self.kept(pitch) };
            let width = run.start(step + 1, self.grid) - start;
            let width = width.min(self.reach() - start);
            let length = if self.is_drums() {
                width.min(HIT)
            } else {
                width
            };
            let note = Note {
                pitch,
                start,
                length,
                velocity: self.last.1,
            };
            let cell = Note {
                length: width,
                ..note
            };
            (start >= 0 && width > 0 && taken.is_free(&cell)).then_some(note)
        });
        let ids = (self.new_id.number()..).map(NoteId::new);
        (ids.zip(notes).collect(), run.start(run.at, self.grid))
    }
}
