//! The start of a recording that waited for its first note. That note goes on the place where
//! the recording was to start, and a chord that is rolled onto it keeps its spacing.
//!
//! The engine starts the song when it gets the note, so it says nothing useful about where that
//! note was. What is played later is placed as usual.

use fq_engine::player::{LiveAction, LiveKey, LiveNote, Place};

/// Notes that start this soon after the first are placed by when they were played.
const ROLL_NANOS: u64 = 50_000_000;

pub(super) struct Opening {
    /// Where the song starts.
    from: i64,
    /// When the first note started.
    first: Option<u64>,
    /// The keys of the chord that are down, with when each started and where, from `from`.
    keys: Vec<(LiveKey, u64, i64)>,
    /// Where the last note of the chord started, from `from`.
    last: i64,
}

impl Opening {
    pub(super) fn new(from: i64) -> Self {
        Self {
            from,
            first: None,
            keys: Vec::new(),
            last: 0,
        }
    }

    /// Where this was played. `place` is what the engine says.
    pub(super) fn place(
        &mut self,
        note: LiveNote,
        place: Option<Place>,
        nanos_per_tick: f64,
    ) -> Option<Place> {
        let ticks = |nanos: u64| (nanos as f64 / nanos_per_tick).round() as i64;
        let at = |total: i64| Place {
            tick: self.from + total,
            total,
            pass: 0,
        };
        match (note.action, self.first) {
            (LiveAction::Start { .. }, _) => {
                let first = *self.first.get_or_insert(note.time_nanos);
                let since = note.time_nanos.saturating_sub(first);
                if since <= ROLL_NANOS {
                    let total = ticks(since);
                    self.keys.push((note.key, note.time_nanos, total));
                    self.last = self.last.max(total);
                    return Some(at(total));
                }
            }
            (LiveAction::End, Some(_)) => {
                let held = self.keys.iter().position(|(key, ..)| *key == note.key);
                if let Some((_, began, total)) = held.map(|held| self.keys.remove(held)) {
                    let end = total + ticks(note.time_nanos.saturating_sub(began));
                    return Some(at(end.max(self.last)));
                }
            }
            // Before the first note, the song has no places yet.
            (_, None) => return place,
            (LiveAction::Move(_) | LiveAction::Press(_), Some(_)) => {}
        }
        // Nothing after the chord goes back before it.
        match place {
            Some(place) if place.total >= self.last => Some(place),
            _ => Some(at(self.last)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: LiveAction = LiveAction::Start {
        pitch: 60,
        velocity: 100,
    };
    /// A tick lasts a microsecond here.
    const NPT: f64 = 1_000.0;

    fn note(key: u64, millis: u64, action: LiveAction) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos: millis * 1_000_000,
            action,
        }
    }

    #[test]
    fn a_rolled_chord_starts_on_the_place_and_keeps_its_spacing() {
        let mut opening = Opening::new(500);
        let early = Some(Place {
            tick: 500,
            total: -9_000,
            pass: 0,
        });
        let mut place = |key, millis, action| {
            let place = opening.place(note(key, millis, action), early, NPT);
            place.map(|place| (place.tick, place.total))
        };
        assert_eq!(place(1, 1_000, START), Some((500, 0)));
        assert_eq!(place(2, 1_030, START), Some((30_500, 30_000)));
        assert_eq!(place(3, 1_050, START), Some((50_500, 50_000)));
        // Let go after 200 ms, so it lasts that long.
        assert_eq!(place(1, 1_200, LiveAction::End), Some((200_500, 200_000)));
        // A later one is where the engine says, but not before the chord.
        assert_eq!(place(4, 1_400, START), Some((50_500, 50_000)));
    }
}
