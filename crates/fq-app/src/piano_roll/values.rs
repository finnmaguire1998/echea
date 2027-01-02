//! Typing the start, length, pitch and loudness of the chosen notes.

use super::*;
use crate::note_values::{self, Typed};

/// One of the boxes above the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Start,
    Length,
    Pitch,
    Loudness,
}

impl Value {
    /// In the order of the boxes.
    pub const ALL: [Self; 4] = [Self::Start, Self::Length, Self::Pitch, Self::Loudness];

    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Length => "Length",
            Self::Pitch => "Pitch",
            Self::Loudness => "Loudness",
        }
    }

    /// What to say about something that cannot be.
    fn takes(self) -> &'static str {
        match self {
            Self::Start => "Start takes a bar, beat and step, such as 2.3.1.",
            Self::Length => "Length takes a number of steps, such as 4 or 0.5.",
            Self::Pitch => "Pitch takes a name such as C#3, 0 to 127, or a change such as +5.",
            Self::Loudness => "Loudness takes 1 to 127, or a change such as -5.",
        }
    }
}

const PAST_END: &str = "Nothing changed: a note would run past the end of the part.";
const TOGETHER: &str = "Nothing changed: two notes of one pitch cannot be in one place.";
const IN_THE_WAY: &str = "Nothing changed: another note is in the way.";
const TOO_FAR: &str = "Nothing changed: not every note can go that far.";
const NO_DRUM: &str = "Nothing changed: there is no drum at that pitch.";

impl PianoRoll {
    /// What each box shows: what all the chosen notes share, or `None` if they differ.
    /// Nothing if none are chosen.
    pub fn values(&self) -> Option<[Option<String>; 4]> {
        let group = self.group();
        let (_, first) = group.first()?;
        let shared = |of: fn(&Note) -> i64| {
            let value = of(first);
            group
                .iter()
                .all(|(_, note)| of(note) == value)
                .then_some(())
        };
        Some([
            shared(|note| note.start).map(|()| note_values::start_text(first.start)),
            shared(|note| note.length).map(|()| note_values::steps_text(first.length)),
            shared(|note| note.pitch.into())
                .map(|()| note_values::pitch_text(first.pitch, self.scale_key)),
            shared(|note| note.velocity.into()).map(|()| first.velocity.to_string()),
        ])
    }

    /// Gives the chosen notes what was typed into a box. Nothing changes, and the message
    /// says why, unless every one of them can have it.
    pub fn set_value(&mut self, value: Value, typed: &str) {
        if self.is_dragging() {
            return;
        }
        if let Err(why) = self.typed_value(value, typed) {
            self.message = Some(why.into());
        }
    }

    fn typed_value(&mut self, value: Value, typed: &str) -> Result<(), &'static str> {
        let group = self.group();
        let Some((id, first)) = earliest(&group) else {
            return Ok(());
        };
        let takes = value.takes();
        let mut placed = group.clone();
        match value {
            Value::Start => {
                let start = note_values::parse_start(typed).ok_or(takes)?;
                for (_, note) in &mut placed {
                    note.start = start;
                }
                if placed.iter().any(|(_, note)| note.end() > self.length) {
                    return Err(PAST_END);
                }
            }
            Value::Length => {
                let length = note_values::parse_length(typed).ok_or(takes)?;
                for (id, note) in &mut placed {
                    note.length = length;
                    if note.end() > self.length {
                        return Err(PAST_END);
                    }
                    // Longer, it must not swallow the note after it.
                    let in_the_way = self.notes.iter().any(|(other, next)| {
                        other != id
                            && next.pitch == note.pitch
                            && next.start > note.start
                            && next.start < note.end()
                    });
                    if in_the_way {
                        return Err(IN_THE_WAY);
                    }
                }
            }
            Value::Pitch => {
                let typed = note_values::parse_pitch(typed).ok_or(takes)?;
                for (_, note) in &mut placed {
                    let to = match typed {
                        Typed::Same(pitch) => i32::from(pitch),
                        Typed::By(by) => i32::from(note.pitch) + by,
                    };
                    let to = u8::try_from(to).ok().filter(|to| *to <= MIDI_MAX);
                    note.pitch = to.ok_or(TOO_FAR)?;
                    if self.is_drums() && self.rows.row(note.pitch).is_none() {
                        return Err(NO_DRUM);
                    }
                }
            }
            Value::Loudness => {
                let typed = note_values::parse_loudness(typed).ok_or(takes)?;
                let mut commands = Vec::new();
                for (id, note) in &group {
                    let to = match typed {
                        Typed::Same(loud) => i32::from(loud),
                        Typed::By(by) => i32::from(note.velocity) + by,
                    };
                    let to = u8::try_from(to).ok();
                    let to = to.filter(|to| (1..=MIDI_MAX).contains(to));
                    let velocity = to.ok_or(TOO_FAR)?;
                    if velocity != note.velocity {
                        let louder = Note { velocity, ..*note };
                        commands.push(Command::ChangeNote(*id, louder));
                    }
                }
                self.commands.extend(commands);
                return Ok(());
            }
        }
        let mut places: Vec<_> = placed.iter().map(|(_, note)| *note).collect();
        places.sort_by_key(|note| (note.pitch, note.start));
        let mut pairs = places.windows(2);
        if pairs.any(|pair| pair[0].pitch == pair[1].pitch && pair[0].end() > pair[1].start) {
            return Err(TOGETHER);
        }
        if placed != group {
            self.put_and_hear(&placed, id, first.pitch);
        }
        Ok(())
    }
}
