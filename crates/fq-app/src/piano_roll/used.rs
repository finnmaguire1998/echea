//! Showing only the rows that are in use, which a track chooses.

use super::*;

/// The pitches from C3 up one octave, for a part with no notes.
const FIRST_OCTAVE: RangeInclusive<u8> = 48..=59;

impl PianoRoll {
    /// Whether only the rows in use show. Drum tracks always show every drum.
    pub fn shows_used(&self) -> bool {
        !self.is_drums() && self.used_tracks.contains(&self.track)
    }

    /// Takes effect at the next [`PianoRoll::show`]. Returns whether it changed.
    pub fn set_used(&mut self, used: bool) -> bool {
        if self.is_drums() || used == self.shows_used() {
            return false;
        }
        self.cancel_drag();
        if used {
            self.used_tracks.insert(self.track);
        } else {
            self.used_tracks.remove(&self.track);
        }
        // The rows are chosen again, here and in the other clips of this track.
        self.kept_rows = 0;
        for ((track, _), view) in &mut self.views {
            if *track == self.track {
                view.kept_rows = 0;
            }
        }
        true
    }

    /// Scrolls to the notes, which may be anywhere among rows that have just been chosen.
    pub fn reveal_all(&mut self) {
        let notes = self.notes.clone();
        self.reveal_notes(&notes);
    }

    /// The rows that show while only those in use do.
    pub(super) fn used_rows(&mut self) -> Rows {
        // A note past the end of the part is not heard, so it gets no row.
        for (_, note) in self.notes.iter().filter(|(_, n)| n.start < self.length) {
            self.kept_rows |= 1 << note.pitch.min(MIDI_MAX);
        }
        if self.kept_rows == 0 {
            let octave = FIRST_OCTAVE.filter(|pitch| self.may_add(*pitch));
            self.kept_rows = octave.fold(0, |rows, pitch| rows | 1 << pitch);
        }
        Rows::Some(self.kept_rows)
    }

    /// Whether a row of this pitch can be offered: one of the key's, if only those are meant.
    fn may_add(&self, pitch: u8) -> bool {
        let key = self.scale_key.filter(|_| self.only_key || self.keep_in_key);
        key.is_none_or(|key| key.contains(pitch))
    }

    /// Shows the next pitch past the highest row, or past the lowest.
    pub fn add_row(&mut self, above: bool) {
        let Rows::Some(shown) = self.rows else { return };
        if !self.shows_used() || shown == 0 {
            return;
        }
        let highest = 127 - shown.leading_zeros() as u8;
        let lowest = shown.trailing_zeros() as u8;
        let next = if above {
            (highest + 1..=MIDI_MAX).find(|pitch| self.may_add(*pitch))
        } else {
            (0..lowest).rev().find(|pitch| self.may_add(*pitch))
        };
        let Some(pitch) = next else {
            let side = if above { "above" } else { "below" };
            self.message = Some(format!("There are no more rows {side}."));
            return;
        };
        self.kept_rows |= 1 << pitch;
        self.show_pitched_rows();
        self.show_pitch(pitch);
    }

    /// The pitch of the first row past this one, up or down, that is in the key.
    pub(super) fn next_row_in_key(&self, pitch: u8, rows: isize, key: SongKey) -> Option<u8> {
        let mut row = self.rows.row(pitch)?;
        loop {
            row = row.checked_add_signed(rows)?;
            let next = self.rows.pitch(row)?;
            if key.contains(next) {
                return Some(next);
            }
        }
    }

    /// Says what a note that was moved up or down is now, as its row alone may not show how
    /// far it went.
    pub(super) fn say_moved(&mut self, old: u8, new: u8) {
        if !self.shows_used() || old == new {
            return;
        }
        let octave = i32::from(new / 12) - 1;
        let name = match self.scale_key {
            Some(key) => format!("{}{octave}", key.note_name(new)),
            None => name(new),
        };
        self.message = Some(format!("Moved to {name}."));
    }

    #[cfg(test)]
    pub fn pitches_shown(&self) -> Vec<u8> {
        let rows = 0..self.rows.len();
        rows.filter_map(|row| self.rows.pitch(row)).collect()
    }
}
