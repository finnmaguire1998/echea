//! Giving the chosen notes the pitch of a key.

use super::*;

/// What the notes were before the first key, which every later key starts from.
pub(super) struct Pitching {
    all: Vec<(NoteId, Note)>,
    chosen: Vec<(NoteId, Note)>,
}

impl PianoRoll {
    pub fn pitches_from_keys(&self) -> bool {
        self.from_keys
    }

    pub fn set_pitches_from_keys(&mut self, on: bool) {
        self.from_keys = on;
        self.pitching = None;
    }

    /// Whether a key would change a note of this part, if one were chosen.
    pub fn takes_pitches(&self) -> bool {
        self.from_keys && self.clip.is_some() && !self.is_drums()
    }

    /// What gives the chosen notes the pitch of a key. The earliest takes it and the others
    /// move as far, or with `all` every one takes it. `None` if nothing is chosen. With
    /// `continues`, the last key's change is still the latest, and this may take its place:
    /// the answer is true if it does, because the same notes are chosen.
    pub fn pitch_from_key(
        &mut self,
        pitch: u8,
        all: bool,
        continues: bool,
    ) -> Option<(Vec<Command>, bool)> {
        if self.is_dragging() {
            return None;
        }
        let same = |pitching: &Pitching| {
            let ids = pitching.chosen.iter().map(|(id, _)| id);
            continues && ids.eq(self.group().iter().map(|(id, _)| id))
        };
        let replaces = self.pitching.as_ref().is_some_and(same);
        if !replaces {
            let chosen = self.group();
            if chosen.is_empty() {
                return None;
            }
            self.pitching = Some(Pitching {
                all: self.notes.to_vec(),
                chosen,
            });
        }
        let Pitching { all: notes, chosen } = self.pitching.as_ref()?;
        let placed = self.pitched(chosen, pitch, all)?;
        let clip = self.clip?;
        let commands = note_edits::place(clip, notes, self.length, &placed);
        let (_, first) = earliest(&placed)?;
        (self.pitch, self.tick) = (first.pitch, self.grid.before(first.start));
        Some((commands, replaces))
    }

    fn pitched(
        &self,
        chosen: &[(NoteId, Note)],
        pitch: u8,
        all: bool,
    ) -> Option<Vec<(NoteId, Note)>> {
        let (_, first) = earliest(chosen)?;
        let wanted = self.kept(pitch);
        let far = i16::from(wanted) - i16::from(first.pitch);
        let mut order: Vec<_> = chosen.to_vec();
        order.sort_by_key(|(_, note)| (note.start, note.pitch));
        let mut taken = Taken::default();
        let mut placed = Vec::with_capacity(order.len());
        for (id, note) in order {
            let target = if all {
                wanted
            } else {
                let mut moved = i16::from(note.pitch) + far;
                // By whole octaves until it fits.
                while moved < 0 {
                    moved += 12;
                }
                while moved > i16::from(MIDI_MAX) {
                    moved -= 12;
                }
                self.kept(moved as u8)
            };
            let at = |pitch| Note { pitch, ..note };
            // Notes that sound together cannot share a pitch, so one of them has to make do
            // with its own, or the nearest that is free.
            let free = [target, note.pitch]
                .into_iter()
                .chain((1..=MIDI_MAX).flat_map(|far| {
                    let above = target.checked_add(far).filter(|pitch| *pitch <= MIDI_MAX);
                    [target.checked_sub(far), above].into_iter().flatten()
                }))
                .filter(|pitch| self.kept(*pitch) == *pitch || *pitch == note.pitch)
                .find(|pitch| taken.is_free(&at(*pitch)));
            let new = at(free.unwrap_or(note.pitch));
            taken.add(&new);
            placed.push((id, new));
        }
        Some(placed)
    }
}
