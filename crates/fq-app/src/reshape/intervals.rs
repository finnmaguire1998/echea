//! Add notes, which copies notes a set distance above or below.

use std::collections::BTreeMap;

use fq_model::{Key, MIDI_MAX, Note, NoteId};

use super::{Change, Chosen, steps_from};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddNotes {
    /// Semitones, or steps of the key. Without one, it is an octave up.
    pub distance: Option<i32>,
    /// In percent of the first note's.
    pub loudness: u32,
}

impl Default for AddNotes {
    fn default() -> Self {
        Self {
            distance: None,
            loudness: 80,
        }
    }
}

/// How many steps make an octave: 12 semitones, or the notes that the key has in one.
pub fn octave(key: Option<Key>) -> i32 {
    key.map_or(12, |key| key.steps_between(0, 12) as i32)
}

/// The furthest that a copy can be, either way: two octaves.
pub fn furthest(octave: i32) -> i32 {
    2 * octave
}

/// A copy of each note, unless it would leave the pitches or cover a note.
pub(super) fn add_notes(notes: &[(NoteId, Note)], chosen: &Chosen, add: AddNotes) -> Change {
    let mut change = Change::default();
    let octave = octave(chosen.key);
    // A key can be chosen after the distance was.
    let most = furthest(octave);
    let distance = add.distance.unwrap_or(octave).clamp(-most, most);
    // Where each note starts and ends, by pitch. No two of one pitch overlap.
    let every = chosen.notes.iter().chain(chosen.others);
    let mut taken: BTreeMap<_, _> = every
        .map(|(_, note)| ((note.pitch, note.start), note.end()))
        .collect();
    for (id, note) in notes {
        // Whole octaves go by semitones, so that a note outside the key keeps its name.
        let pitch = if distance % octave == 0 {
            steps_from(None, note.pitch, distance / octave * 12)
        } else {
            steps_from(chosen.key, note.pitch, distance)
        };
        // The last to start before this one would end is the one that could reach it.
        let free = pitch.filter(|pitch| {
            let mut before = taken.range((*pitch, i64::MIN)..(*pitch, note.end()));
            before.next_back().is_none_or(|(_, end)| *end <= note.start)
        });
        let Some(pitch) = free.filter(|pitch| *pitch <= MIDI_MAX) else {
            change.left_out += 1;
            continue;
        };
        taken.insert((pitch, note.start), note.end());
        let velocity = u32::from(note.velocity) * add.loudness / 100;
        change.copied_from.push(*id);
        change.added.push(Note {
            pitch,
            velocity: velocity.clamp(1, 127) as u8,
            ..*note
        });
    }
    change
}

/// The usual name of a distance, such as "A fifth up". `octave` is as [`octave`] gives it.
/// Two intervals together are written shorter, to fit beside the grid.
pub fn name(distance: i32, octave: i32) -> String {
    if distance == 0 {
        return "The same note".into();
    }
    let way = if distance > 0 { "up" } else { "down" };
    let far = distance.unsigned_abs();
    let octave = octave.unsigned_abs();
    let (octaves, rest) = (far / octave, far % octave);
    let place = rest.saturating_sub(1) as usize;
    // The one interval on its own, and after an octave.
    let (alone, after) = match octave {
        _ if rest == 0 => (String::new(), String::new()),
        12 => {
            let (alone, after) = SEMITONES[place];
            (alone.into(), after.into())
        }
        7 => {
            let (alone, after) = STEPS[place];
            (alone.into(), after.into())
        }
        _ => {
            let steps = if rest == 1 { "step" } else { "steps" };
            (format!("{rest} {steps}"), format!("{rest} {steps}"))
        }
    };
    let whole = match octaves {
        1 => "Octave".into(),
        more => format!("{more} octaves"),
    };
    match (octaves, rest) {
        (0, _) => format!("{alone} {way}"),
        (1, 0) => format!("An octave {way}"),
        (_, 0) => format!("{whole} {way}"),
        _ => format!("{whole} + {after} {way}"),
    }
}

const SEMITONES: [(&str, &str); 11] = [
    ("A semitone", "semitone"),
    ("A major second", "major 2nd"),
    ("A minor third", "minor 3rd"),
    ("A major third", "major 3rd"),
    ("A fourth", "fourth"),
    ("A tritone", "tritone"),
    ("A fifth", "fifth"),
    ("A minor sixth", "minor 6th"),
    ("A major sixth", "major 6th"),
    ("A minor seventh", "minor 7th"),
    ("A major seventh", "major 7th"),
];
/// In a scale of seven notes.
const STEPS: [(&str, &str); 6] = [
    ("A second", "second"),
    ("A third", "third"),
    ("A fourth", "fourth"),
    ("A fifth", "fifth"),
    ("A sixth", "sixth"),
    ("A seventh", "seventh"),
];
