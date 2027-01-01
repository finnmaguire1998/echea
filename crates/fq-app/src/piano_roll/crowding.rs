//! Finding and opening up low notes that are too close.

use super::*;

/// Low notes that crowd each other.
impl PianoRoll {
    pub fn set_crowding(&mut self, crowding: Crowding) {
        self.crowding = crowding;
    }

    pub fn set_marks_crowded(&mut self, marks: bool) {
        self.marks_crowded = marks;
    }

    pub fn marks_crowded(&self) -> bool {
        self.marks_crowded
    }

    /// The chosen notes, or all if none are.
    pub(super) fn open_targets(&self) -> BTreeSet<NoteId> {
        if self.chosen.is_empty() {
            self.reachable_ids()
        } else {
            self.chosen.clone()
        }
    }

    pub(super) fn open_up(&mut self) {
        let opened = self.crowding.open_up(&self.notes, &self.open_targets());
        let stayed = match opened.stayed {
            0 => None,
            1 => Some("1 note stayed, because the place an octave up is taken.".to_owned()),
            n => Some(format!(
                "{n} notes stayed, because the places an octave up are taken."
            )),
        };
        let elsewhere = opened.elsewhere.and_then(|track| self.crowding.name(track));
        let elsewhere = elsewhere
            .map(|name| format!("The higher note is on {name}. Open that clip to move it."));
        let said: Vec<_> = stayed.into_iter().chain(elsewhere).collect();
        if !said.is_empty() {
            self.message = Some(said.join(" "));
        }
        let commands = self.place_notes(&opened.moved);
        self.commands.extend(commands);
    }

    /// Why the marked note at this point of the roll is marked.
    pub fn crowded_note_at(&self, size: Size, point: [f32; 2]) -> Option<String> {
        let shows = self.marks_crowded && !self.shows_steps() && !self.is_dragging();
        if !shows || !self.grid(size.area()).contains(point) {
            return None;
        }
        let (row, tick) = self.place(size, point);
        let pitch = self.rows.pitch(usize::try_from(row).ok()?)?;
        let (id, _) = self.note_at(pitch, tick.floor() as i64)?;
        let (other, track, below) = self.crowding.neighbour(id)?;
        let other = other.clamp(0, i16::from(MIDI_MAX)) as u8;
        let octave = i32::from(other / 12) - 1;
        let other = self.scale_key.map_or_else(
            || name(other),
            |key| format!("{}{octave}", key.note_name(other)),
        );
        Some(match track {
            Some(track) => format!("Close to {other} on {track}."),
            None => {
                let side = if below { "below" } else { "above" };
                format!("Close to {other} {side}. Low notes this near can sound muddy.")
            }
        })
    }

    /// The notes that are too close to another, whether or not that shows.
    pub fn marked(&self) -> &BTreeSet<NoteId> {
        self.crowding.marked()
    }

    #[cfg(test)]
    pub fn crowding_lines(&self, roll: Rect) -> Vec<Rect> {
        self.crowded_lines(self.grid(roll))
    }
}
