//! How the notes move after an edit.

use super::*;

/// What made a change to the notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// A note that was added, which grows.
    Add,
    /// Quantise or a note tool: notes slide to their new places, and new ones grow.
    Move,
    /// Undo or Redo: as for a move, and what changed keeps a line around it.
    History,
    /// Copies, which come out from originals this many ticks before them.
    Copy(i64),
    /// They are already where they were shown, or were just played.
    Still,
}

impl PianoRoll {
    /// Starts what the notes do on their way to being these.
    pub(super) fn follow_edit(&mut self, new: &[(NoteId, Note)]) {
        let cause = self.cause.take();
        let motion = self.glides.motion();
        if cause == Some(Cause::Still) || motion == Motion::Off || self.notes == new {
            return;
        }
        let seen = self.across.visible();
        let in_view =
            |note: &Note| (note.start as f64) < seen.end && note.end() as f64 > seen.start;
        let old: BTreeMap<_, _> = self.notes.iter().copied().collect();
        let kept: BTreeSet<_> = new.iter().map(|(id, _)| *id).collect();
        for (id, note) in &self.notes {
            if !kept.contains(id) {
                // It fades where it was drawn, which may still be on its way.
                let offset = self.glides.drawn(*id).offset;
                self.glides.stop(*id);
                if in_view(note) {
                    let fade = Glide::new(movement::REMOVE);
                    self.removed.push((*note, offset, fade, 1.0));
                }
            }
        }
        // Where each old note is, to find what a copy was made from.
        let places: BTreeSet<_> = match cause {
            Some(Cause::Copy(_)) => old.values().map(|n| (n.start, n.pitch)).collect(),
            _ => BTreeSet::new(),
        };
        for (id, note) in new {
            match (old.get(id), cause) {
                (Some(before), Some(Cause::Move | Cause::History)) if before != note => {
                    if !in_view(before) && !in_view(note) {
                        continue;
                    }
                    let row = |pitch| self.rows.row(pitch);
                    let rows = row(before.pitch).zip(row(note.pitch));
                    let from = Offset {
                        start: (before.start - note.start) as f64,
                        end: (before.end() - note.end()) as f64,
                        row: rows.map_or(0.0, |(old, new)| old as f64 - new as f64),
                    };
                    if from != Offset::default() {
                        self.glides.slide(*id, from);
                    }
                    if cause == Some(Cause::History) {
                        self.glides.mark(*id);
                    }
                }
                (None, _) if !in_view(note) => {}
                (None, Some(Cause::Add | Cause::Move)) => self.glides.grow(*id),
                (None, Some(Cause::History)) => {
                    self.glides.appear(*id);
                    self.glides.mark(*id);
                }
                (None, Some(Cause::Copy(later))) => {
                    let original = note.start - later;
                    let shows = places.contains(&(original, note.pitch))
                        && in_view(&Note {
                            start: original,
                            ..*note
                        });
                    let from = shows.then(|| Offset {
                        start: -later as f64,
                        end: -later as f64,
                        row: 0.0,
                    });
                    self.glides.come_out(*id, from);
                }
                _ => {}
            }
        }
    }

    /// A press on steps shows its result at once: new hits grow, and removed ones fade.
    pub(super) fn show_step_press(&mut self) {
        let Some(held) = &self.step_drag else {
            return;
        };
        let added: Vec<_> = held.added.iter().map(|(id, _)| *id).collect();
        for id in added {
            self.glides.grow(id);
        }
        self.fade_removed_step();
    }

    /// Fades away what a press on steps takes out.
    pub(super) fn fade_removed_step(&mut self) {
        let Some(held) = &self.step_drag else {
            return;
        };
        let removed = held.beneath.iter().filter(|(_, new)| new.is_none());
        let removed: BTreeSet<_> = removed.map(|(id, _)| *id).collect();
        if self.glides.motion() != Motion::Off {
            let gone = self.notes.iter().filter(|(id, _)| removed.contains(id));
            let faded = gone.map(|(id, note)| {
                let offset = self.glides.drawn(*id).offset;
                (*note, offset, Glide::new(movement::REMOVE), 1.0)
            });
            self.removed.extend(faded);
        }
    }

    /// Takes what moves on to here. Returns whether anything moved.
    pub(super) fn follow_glides(&mut self, now: Instant) -> bool {
        let fading = !self.removed.is_empty();
        self.removed.retain_mut(|(_, _, glide, shows)| {
            *shows = 1.0 - glide.progress(now);
            *shows > 0.0
        });
        self.glides.follow(now) || fading
    }

    /// How to draw a note now. One that is dragged while still on its way keeps what is left
    /// of the way, so that it does not jump.
    pub(super) fn moving_note(&self, id: NoteId) -> Drawn {
        self.glides.drawn(id)
    }

    /// Where a note is drawn while it moves, if any of it is in sight.
    pub(super) fn drawn_area(&self, grid: Rect, note: Note, drawn: Drawn) -> Option<Rect> {
        if drawn == Drawn::STILL {
            return self.note_area(grid, note);
        }
        let start = note.start as f64 + drawn.offset.start;
        let end = note.end() as f64 + drawn.offset.end;
        let end = start + (end - start) * f64::from(drawn.length);
        let seen = self.across.visible();
        let row = self.rows.row(note.pitch)? as f64 + drawn.offset.row;
        if start >= seen.end || end <= seen.start {
            return None;
        }
        let left = f64::from(grid.x);
        let gap = f64::from(NOTE_GAP);
        let from = left + self.across.place(start) + gap;
        let to = left + self.across.place(end) - gap;
        let edges = crop(from..to, grid.x..grid.x + grid.w);
        Some(Rect::new(
            edges.start,
            (f64::from(grid.y) + self.down.place(row)) as f32 + NOTE_GAP,
            (edges.end - edges.start).max(1.0),
            self.down.scale() as f32 - 2.0 * NOTE_GAP,
        ))
    }
}
