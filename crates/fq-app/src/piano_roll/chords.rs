//! Whole chords in the note view: placing one with one click, naming those that are there, and
//! changing the shape of one from its name.

use fq_model::{Chord, ChordKind, Spread};

use super::*;

/// The shape of the chord that the next click places.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    /// From 3 to 5 notes.
    pub size: u8,
    pub inversion: u8,
    pub spread: Spread,
    /// The place in the key's scale of the chord that was tried, which the next click places
    /// wherever it is. Without one, the row that is clicked says which.
    pub tried: Option<usize>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            size: 3,
            inversion: 0,
            spread: Spread::Close,
            tried: None,
        }
    }
}

/// The height of the row of chords to try, over the top of the grid.
const ROW_HEIGHT: f32 = 18.0;

/// A change to a chord that is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordChange {
    Kind(ChordKind),
    Inversion(u8),
    /// Spreads it out, or packs it together if it is spread.
    Spread,
}

/// The name above the notes of a chord.
pub(super) struct Label {
    pub ids: Vec<NoteId>,
    start: i64,
    /// The highest of its notes, which the name goes above.
    top: u8,
    text: TextLayout,
}

/// A chord that is there, read from its notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub chord: Chord,
    pub inversion: u8,
    pub spread: Spread,
}

/// Reads the chord that these notes make, if it is clear which.
pub fn read(notes: &[Note]) -> Option<Found> {
    let pitches = notes.iter().map(|note| note.pitch);
    let chord = Chord::of(pitches.clone())?;
    let lowest = pitches.clone().min()?;
    let highest = pitches.max()?;
    let above = (lowest % 12 + 12 - chord.root) % 12;
    let intervals = chord.kind.intervals();
    let inversion = intervals.iter().position(|step| step % 12 == above);
    let widest = intervals.last().copied().unwrap_or(0);
    // Packed together, a chord spans less than the octave above its own width.
    let spread = if highest - lowest > widest.max(12) {
        Spread::Open
    } else {
        Spread::Close
    };
    Some(Found {
        chord,
        inversion: inversion.unwrap_or(0) as u8,
        spread,
    })
}

impl PianoRoll {
    pub fn places_chords(&self) -> bool {
        self.chord_mode && !self.is_drums()
    }

    /// The chord whose root is at this pitch: the key's own there, or else a major one.
    fn chord_at(&self, pitch: u8) -> Chord {
        let size = usize::from(self.shape.size);
        if let (Some(key), Some(degree)) = (self.scale_key, self.shape.tried) {
            return Chord::on_degree(key, degree, size);
        }
        let of_key = self
            .scale_key
            .and_then(|key| Chord::in_key(key, pitch, size));
        of_key.unwrap_or_else(|| {
            let kind = match size {
                3 => ChordKind::Major,
                4 => ChordKind::Seventh,
                _ => ChordKind::Ninth,
            };
            Chord::new(pitch % 12, kind)
        })
    }

    /// The key's seven chords, where they show to be tried: over the top of the grid.
    pub(super) fn chord_row(&self, grid: Rect) -> Vec<(usize, Rect)> {
        if !self.places_chords() || self.scale_key.is_none() || self.shows_steps() {
            return Vec::new();
        }
        let width = grid.w / 7.0;
        let chip = |degree: usize| {
            let x = grid.x + width * degree as f32;
            (
                degree,
                Rect::new(x + 1.0, grid.y, width - 2.0, ROW_HEIGHT.min(grid.h)),
            )
        };
        (0..7).map(chip).collect()
    }

    /// Hears the chord of this place in the key, and places it from now on. Choosing it again
    /// goes back to the chord of the row that is clicked.
    pub(super) fn try_chord(&mut self, degree: usize) {
        if self.shape.tried == Some(degree) {
            self.shape.tried = None;
            return;
        }
        self.shape.tried = Some(degree);
        let (Some(key), velocity) = (self.scale_key, self.last.1) else {
            return;
        };
        let chord = Chord::on_degree(key, degree, usize::from(self.shape.size));
        let shape = self.shape;
        let voicing = chord.voicing(MIDDLE_C, usize::from(shape.inversion), shape.spread);
        for &pitch in voicing.unwrap_or_default().pitches() {
            self.heard.push((pitch, velocity));
        }
    }

    /// The same for the chord after the one that is being tried, by keyboard.
    pub(super) fn try_next_chord(&mut self) {
        let next = self.shape.tried.map_or(0, |degree| (degree + 1) % 7);
        self.try_chord(next);
    }

    /// The notes that placing a chord here would add. None if it cannot go here.
    pub(super) fn chord_notes(&self, pitch: u8, tick: i64) -> Vec<(NoteId, Note)> {
        if !(0..self.length).contains(&tick) {
            return Vec::new();
        }
        let start = if self.snap {
            self.grid.before(tick)
        } else {
            tick
        };
        let (length, velocity) = self.last;
        let length = length.max(self.grid.ticks()).min(self.length - start);
        let shape = self.shape;
        let voicing =
            self.chord_at(pitch)
                .voicing(pitch, usize::from(shape.inversion), shape.spread);
        let pitches = voicing.unwrap_or_default();
        let notes = pitches.pitches().iter().map(|&pitch| Note {
            pitch,
            start,
            length,
            velocity,
        });
        let ids = (self.new_id.number()..).map(NoteId::new);
        ids.zip(notes).collect()
    }

    /// Adds and chooses a chord, as one step. Returns whether it did.
    pub(super) fn place_chord(&mut self, pitch: u8, tick: i64) -> bool {
        let placed = self.chord_notes(pitch, tick);
        let commands = self.place_notes(&placed);
        if placed.is_empty() || !self.has_room(&commands) {
            return false;
        }
        self.commands.extend(commands);
        self.chosen = placed.iter().map(|(id, _)| *id).collect();
        for (_, note) in placed {
            self.hear(note);
        }
        true
    }

    /// The notes among these that are still in the clip.
    fn still_there(&self, ids: &[NoteId]) -> Vec<(NoteId, Note)> {
        let there = self.notes.iter().filter(|(id, _)| ids.contains(id));
        there.copied().collect()
    }

    /// The chord that these notes make now.
    pub fn chord_of(&self, ids: &[NoteId]) -> Option<Found> {
        let notes: Vec<_> = self
            .still_there(ids)
            .iter()
            .map(|(_, note)| *note)
            .collect();
        read(&notes)
    }

    /// Changes the chord that these notes make, as one step. The notes keep their times.
    pub fn change_chord(&mut self, ids: &[NoteId], change: ChordChange) {
        let old = self.still_there(ids);
        let Some(mut found) = self.chord_of(ids) else {
            return;
        };
        match change {
            ChordChange::Kind(kind) => found.chord.kind = kind,
            ChordChange::Inversion(inversion) => found.inversion = inversion,
            ChordChange::Spread => {
                found.spread = match found.spread {
                    Spread::Close => Spread::Open,
                    Spread::Open => Spread::Close,
                };
            }
        }
        let Some(lowest) = old.iter().map(|(_, note)| note.pitch).min() else {
            return;
        };
        // The root at or below the lowest note that there was.
        let below = (lowest % 12 + 12 - found.chord.root) % 12;
        let root = lowest.checked_sub(below).unwrap_or(lowest);
        let inversion = usize::from(found.inversion);
        let Some(voicing) = found.chord.voicing(root, inversion, found.spread) else {
            return;
        };
        let mut old = old;
        old.sort_by_key(|(_, note)| note.pitch);
        let Some((_, model)) = old.first().copied() else {
            return;
        };
        let new_ids = (self.new_id.number()..).map(NoteId::new);
        let ids = old.iter().map(|(id, _)| *id).chain(new_ids);
        let notes = voicing
            .pitches()
            .iter()
            .map(|&pitch| Note { pitch, ..model });
        let placed: Vec<_> = ids.zip(notes).collect();
        let gone: BTreeSet<_> = old.iter().skip(placed.len()).map(|(id, _)| *id).collect();
        let rest = self.notes.iter().filter(|(id, _)| !gone.contains(id));
        let rest: Vec<_> = rest.copied().collect();
        let mut commands: Vec<_> = gone.iter().map(|id| Command::RemoveNote(*id)).collect();
        let Some(clip) = self.clip else {
            return;
        };
        commands.extend(note_edits::place(clip, &rest, self.length, &placed));
        if !self.has_room(&commands) {
            return;
        }
        self.commands.extend(commands);
        self.chosen = placed.iter().map(|(id, _)| *id).collect();
        for (_, note) in placed {
            self.hear(note);
        }
    }

    /// Names the chords of the row. They change with the key and with how many notes.
    fn shape_row(&mut self, text: &mut TextSystem) {
        let size = usize::from(self.shape.size);
        let wanted = self.scale_key.map(|key| (key, size));
        if self.row_of == wanted {
            return;
        }
        self.row_of = wanted;
        self.row_names = wanted.map_or_else(Vec::new, |(key, size)| {
            let named = (0..7).map(|degree| {
                let name = Chord::on_degree(key, degree, size).name(Some(key), None);
                text.layout(&name, look::TINY_TEXT, None)
            });
            named.collect()
        });
    }

    /// Names every chord whose notes start together.
    pub(super) fn shape_chord_names(&mut self, text: &mut TextSystem) {
        self.shape_row(text);
        if !self.chords_stale {
            return;
        }
        self.chords_stale = false;
        self.chord_labels.clear();
        if self.is_drums() {
            return;
        }
        let mut starting: BTreeMap<i64, Vec<(NoteId, Note)>> = BTreeMap::new();
        for (id, note) in self.reachable() {
            starting.entry(note.start).or_default().push((*id, *note));
        }
        for (start, group) in starting {
            let notes: Vec<_> = group.iter().map(|(_, note)| *note).collect();
            let Some(found) = read(&notes) else {
                continue;
            };
            let bass = notes.iter().map(|note| note.pitch).min();
            let name = found.chord.name(self.scale_key, bass);
            self.chord_labels.push(Label {
                ids: group.iter().map(|(id, _)| *id).collect(),
                start,
                top: notes.iter().map(|note| note.pitch).max().unwrap_or(0),
                text: text.layout(&name, look::TINY_TEXT, None),
            });
        }
    }

    /// Where a name is shown: above its notes, or at the top of the grid if they are there.
    fn label_area(&self, grid: Rect, label: &Label) -> Option<Rect> {
        let row = self.rows.row(label.top)?;
        let (w, h) = (label.text.width() + 4.0, label.text.height());
        let x = self.x(grid, label.start);
        let y = (self.y(grid, row) - h).max(grid.y);
        let area = Rect::new(x, y, w, h);
        (!area.intersect(grid).is_empty()).then_some(area)
    }

    /// The chord whose name is at a point of the roll.
    pub(super) fn chord_name_at(&self, roll: Rect, point: [f32; 2]) -> Option<Vec<NoteId>> {
        let grid = self.grid(roll);
        if !grid.contains(point) || self.shows_steps() {
            return None;
        }
        let under = |label: &&Label| {
            let area = self.label_area(grid, label);
            area.is_some_and(|area| area.contains(point))
        };
        self.chord_labels
            .iter()
            .find(under)
            .map(|label| label.ids.clone())
    }

    /// Asks for the menu of a chord, which its name and "More" open.
    pub(super) fn ask_about(&mut self, ids: Vec<NoteId>, at: [f32; 2]) {
        self.chosen = ids.iter().copied().collect();
        self.asked_chord = Some((ids, at));
    }

    /// The chord whose menu was asked for, and where in the roll.
    pub fn take_asked_chord(&mut self) -> Option<(Vec<NoteId>, [f32; 2])> {
        self.asked_chord.take()
    }

    pub(super) fn paint_chords(
        &self,
        grid: Rect,
        preview: &[(NoteId, Note)],
        theme: Theme,
        scene: &mut Scene,
    ) {
        for (_, note) in preview {
            if self.rows.row(note.pitch).is_some() {
                let color = theme.track_note(self.color, note.velocity);
                self.paint_hollow(grid, *note, color, scene);
            }
        }
        for label in &self.chord_labels {
            let Some(area) = self.label_area(grid, label) else {
                continue;
            };
            scene.fill(area, 2.0, theme.panel());
            scene.push(Primitive::Text {
                layout: label.text.clone(),
                origin: [area.x + 2.0, area.y],
                color: theme.text(),
            });
        }
        for ((degree, chip), name) in self.chord_row(grid).into_iter().zip(&self.row_names) {
            let tried = self.shape.tried == Some(degree);
            let (fill, ink) = if tried {
                (theme.accent(), theme.on_accent())
            } else {
                (theme.control(), theme.text())
            };
            scene.fill(chip, 3.0, fill);
            scene.push(Primitive::Text {
                layout: name.clone(),
                origin: [
                    chip.x + (chip.w - name.width()) / 2.0,
                    chip.y + (chip.h - name.height()) / 2.0,
                ],
                color: ink,
            });
        }
    }

    /// The chord to show faintly: under the pointer, or at the keyboard's place.
    pub(super) fn chord_preview(
        &self,
        size: Size,
        hovered: bool,
        ring: bool,
    ) -> Vec<(NoteId, Note)> {
        if !self.places_chords() || self.shows_steps() || self.is_dragging() {
            return Vec::new();
        }
        if hovered {
            let target = self.target(size, self.pointer, false);
            let new = target.filter(|target| target.kind == DragKind::Draw);
            return new.map_or_else(Vec::new, |target| {
                self.chord_notes(target.note.pitch, target.note.start)
            });
        }
        if ring && self.note_here().is_none() {
            return self.chord_notes(self.pitch, self.tick);
        }
        Vec::new()
    }
}

#[cfg(test)]
impl PianoRoll {
    /// The names shown, each with the middle of where it is, in a roll.
    pub fn chord_names(&self, roll: Rect) -> Vec<(String, [f32; 2])> {
        let grid = self.grid(roll);
        let named = self.chord_labels.iter().filter_map(|label| {
            let area = self.label_area(grid, label)?;
            let notes: Vec<_> = self.still_there(&label.ids);
            let notes: Vec<_> = notes.iter().map(|(_, note)| *note).collect();
            let bass = notes.iter().map(|note| note.pitch).min();
            let name = read(&notes)?.chord.name(self.scale_key, bass);
            Some((name, [area.x + area.w / 2.0, area.y + area.h / 2.0]))
        });
        named.collect()
    }
}
