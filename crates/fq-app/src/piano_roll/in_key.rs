//! Keeping notes in the key of the clip, and showing only its rows.

use super::*;

/// The key.
impl PianoRoll {
    pub fn set_keep_in_key(&mut self, keep: bool) {
        self.keep_in_key = keep;
    }

    pub fn keeps_in_key(&self) -> bool {
        self.keep_in_key
    }

    pub fn shows_only_key(&self) -> bool {
        self.only_key
    }

    /// Takes effect at the next [`PianoRoll::show`].
    pub fn set_only_key(&mut self, only: bool) {
        self.only_key = only;
    }

    /// The key that notes are kept in, if they are.
    pub(super) fn keeping(&self) -> Option<SongKey> {
        let pitched = !self.is_drums();
        self.scale_key.filter(|_| self.keep_in_key && pitched)
    }

    /// The pitch that a note asked for here gets.
    pub(super) fn kept(&self, pitch: u8) -> u8 {
        self.keeping().map_or(pitch, |key| key.nearest(pitch))
    }

    /// Puts notes that were moved up or down from `from` on the key, if notes are kept in
    /// it. Where there is no room for them, they stay where they were.
    pub(super) fn put_in_key(
        &self,
        placed: &mut Vec<(NoteId, Note)>,
        from: &[(NoteId, Note)],
        up: bool,
    ) {
        let Some(key) = self.keeping() else { return };
        for (_, note) in placed.iter_mut() {
            note.pitch = key.nearest(note.pitch);
        }
        if !note_drag::keep_apart(placed, from, key, up) {
            from.clone_into(placed);
        }
    }

    /// The notes outside the key among those chosen, or all if none are.
    pub(super) fn outside_key(&self) -> impl Iterator<Item = &(NoteId, Note)> {
        let key = self.scale_key.filter(|_| !self.is_drums());
        let chosen = |id: &NoteId| self.chosen.is_empty() || self.chosen.contains(id);
        self.reachable().filter(move |(id, note)| {
            key.is_some_and(|key| !key.contains(note.pitch)) && chosen(id)
        })
    }

    /// What [`outside_key`](Self::outside_key) finds, on the nearest note of the key where no
    /// other is in the way. So no note is lost.
    pub(super) fn moved_to_key(&self) -> Vec<(NoteId, Note)> {
        let Some(key) = self.scale_key else {
            return Vec::new();
        };
        let outside: Vec<_> = self.outside_key().copied().collect();
        let moving: BTreeSet<_> = outside.iter().map(|(id, _)| *id).collect();
        let mut taken = Taken::default();
        for (id, note) in &self.notes {
            if !moving.contains(id) {
                taken.add(note);
            }
        }
        let moved = outside.into_iter().map(|(id, note)| {
            let mut near = key.by_distance(note.pitch);
            let free = near.find(|pitch| {
                let pitch = *pitch;
                taken.is_free(&Note { pitch, ..note })
            });
            let pitch = free.unwrap_or(note.pitch);
            let note = Note { pitch, ..note };
            taken.add(&note);
            (id, note)
        });
        moved.filter(|(_, note)| key.contains(note.pitch)).collect()
    }

    /// What a row is called.
    pub(super) fn row_name(&self, row: usize) -> String {
        match (self.scale_key, self.rows.pitch(row)) {
            (Some(key), Some(pitch)) if !self.is_drums() => {
                let octave = i32::from(pitch / 12) - 1;
                format!("{}{octave}", key.note_name(pitch))
            }
            _ if matches!(self.rows, Rows::Pads(_)) => {
                self.pad_names.get(row).cloned().unwrap_or_default()
            }
            _ => self.rows.name(row),
        }
    }

    /// Drawn darker: outside the key, or else as [`Rows::is_dark`] has it.
    pub(super) fn is_dark_row(&self, row: usize) -> bool {
        match self.scale_key {
            Some(key) if !self.is_drums() => self
                .rows
                .pitch(row)
                .is_some_and(|pitch| !key.contains(pitch)),
            _ => self.rows.is_dark(row),
        }
    }

    /// Named more strongly: the key's first note, or else C.
    pub(super) fn is_root_row(&self, row: usize) -> bool {
        match self.scale_key {
            Some(key) if !self.is_drums() => self
                .rows
                .pitch(row)
                .is_some_and(|pitch| pitch % 12 == key.root()),
            _ => self.rows.is_c(row),
        }
    }

    pub(super) fn is_named_row(&self, row: usize) -> bool {
        let height = self.down.scale();
        // Few rows, or boxes, are no use without their names.
        if height >= NAMED_ROW && (self.shows_used() || self.shows_steps()) {
            return true;
        }
        match self.scale_key {
            Some(key) if !self.is_drums() => {
                let above = |pitch: u8| (pitch % 12 + 12 - key.root()) % 12;
                let third_or_fifth = self
                    .rows
                    .pitch(row)
                    .is_some_and(|pitch| key.contains(pitch) && matches!(above(pitch), 3 | 4 | 7));
                self.is_root_row(row) || third_or_fifth && height >= NAMED_ROW
            }
            _ => self.rows.is_named(row, height),
        }
    }

    /// Hides the rows that are not in use, or outside the key, or shows them again, around
    /// what was in the middle. A row with a note on it always shows.
    pub(super) fn show_pitched_rows(&mut self) {
        if self.is_drums() {
            return;
        }
        let rows = match self.scale_key {
            _ if self.shows_used() => self.used_rows(),
            Some(key) if self.only_key => {
                let mut shown = 0;
                let of_key = (0..=MIDI_MAX).filter(|pitch| key.contains(*pitch));
                for pitch in of_key.chain(self.notes.iter().map(|(_, note)| note.pitch)) {
                    shown |= 1_u128 << pitch.min(MIDI_MAX);
                }
                Rows::Some(shown)
            }
            _ => Rows::Pitches,
        };
        if rows == self.rows {
            return;
        }
        self.cancel_drag();
        let seen = self.down.visible();
        let middle = (seen.start + seen.end) / 2.0;
        let pitch = self.rows.pitch(middle as usize).unwrap_or(MIDDLE_C);
        let (height, scale) = (self.grid_height, self.down.scale());
        self.rows = rows;
        self.down = rows.axis(self.steps);
        self.names.clear();
        if height > 0.0 {
            self.down.set_view(height);
            self.down.set_scale(scale);
            let near = (0..=MIDI_MAX)
                .rev()
                .find(|p| *p <= pitch && rows.row(*p).is_some());
            let row = near.and_then(|pitch| rows.row(pitch)).unwrap_or(0);
            let top = (row as f64 + 0.5) * self.down.scale() - f64::from(height) / 2.0;
            self.down.scroll_by(f32::NEG_INFINITY);
            self.down.scroll_by(top as f32);
            if self.first_middle.is_some() {
                self.first_middle = Some(row as f64 + 0.5);
            }
        }
        if rows.row(self.pitch).is_none() {
            self.pitch = near_pitch(rows, self.pitch);
        }
        self.anchor = None;
    }
}
