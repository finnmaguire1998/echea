//! How single notes bend, brighten and swell by themselves, for any instrument.
//!
//! Times count samples on a clock that never goes back, so that a line does not depend on
//! which voice plays the note, or on whether any does.

use fq_engine::device::{NoteControl, NoteKey};

use crate::voices::KEYS;

/// How long the brightness and the loudness of a note take from rest to one of their ends, at
/// least. A steeper line is followed at this speed, because it would click.
pub const LEAST_SECONDS: f32 = 0.005;

/// A straight line that starts on a sample. After its end, the value stays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    from: f32,
    to: f32,
    since: u64,
    samples: f32,
}

impl Line {
    /// No bend at all.
    pub const ZERO: Self = Self {
        from: 0.0,
        to: 0.0,
        since: 0,
        samples: 0.0,
    };

    /// What [`DeviceEvent::MoveNote`](fq_engine::device::DeviceEvent::MoveNote) says, on this
    /// sample. `None` if it makes no sense. Values are limited to what the control allows.
    pub fn new(control: NoteControl, from: f32, to: f32, samples: f32, now: u64) -> Option<Self> {
        let (low, high) = control.values().into_inner();
        let is_sensible = from.is_finite() && to.is_finite() && (0.0..f32::MAX).contains(&samples);
        is_sensible.then(|| Self {
            from: from.clamp(low, high),
            to: to.clamp(low, high),
            since: now,
            samples,
        })
    }

    pub fn at(&self, now: u64) -> f32 {
        let past = now.saturating_sub(self.since) as f64;
        let samples = f64::from(self.samples);
        if past >= samples {
            return self.to;
        }
        let from = f64::from(self.from);
        (from + (f64::from(self.to) - from) * (past / samples)) as f32
    }

    /// How many samples there are until it stays.
    pub fn left(&self, now: u64) -> u64 {
        let end = self.samples.ceil() as u64;
        end.saturating_sub(now.saturating_sub(self.since))
    }

    /// How far it moves with each sample, before its end.
    pub fn slope(&self) -> f32 {
        if self.samples > 0.0 {
            (self.to - self.from) / self.samples
        } else {
            0.0
        }
    }
}

/// One line for each control of a note.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lines {
    pub pitch: Line,
    pub brightness: Line,
    pub loudness: Line,
}

impl Lines {
    pub fn set(&mut self, control: NoteControl, line: Line) {
        match control {
            NoteControl::Pitch => self.pitch = line,
            NoteControl::Brightness => self.brightness = line,
            NoteControl::Loudness => self.loudness = line,
        }
    }

    /// Everything stays where it is now.
    pub fn stop(&mut self, now: u64) {
        for line in [&mut self.pitch, &mut self.brightness, &mut self.loudness] {
            let at = line.at(now);
            *line = Line {
                from: at,
                to: at,
                since: now,
                samples: 0.0,
            };
        }
    }
}

/// How much louder a note gets. Silent at -1, and 6 dB louder at 1.
pub fn gain(loudness: f32) -> f32 {
    1.0 + loudness
}

/// Goes from here towards a value, but no further than this at once.
pub fn towards(here: f32, to: f32, most: f32) -> f32 {
    if (to - here).abs() <= most {
        to
    } else {
        here + most.copysign(to - here)
    }
}

/// The lines of the keys that are down, so that a voice which goes back to a key also goes back
/// to how that key moves. Only [`new`](Self::new) allocates.
pub struct KeyLines(Vec<(NoteKey, Lines)>);

impl KeyLines {
    pub fn new() -> Self {
        Self(Vec::with_capacity(KEYS))
    }

    /// Call this only for a key that is down. If there is no room, the key is left out.
    pub fn set(&mut self, key: NoteKey, control: NoteControl, line: Line) {
        if let Some((_, lines)) = self.0.iter_mut().find(|(down, _)| *down == key) {
            lines.set(control, line);
        } else if self.0.len() < KEYS {
            // There is room, so this never allocates.
            let mut lines = Lines::default();
            lines.set(control, line);
            self.0.push((key, lines));
        }
    }

    /// At rest if the key never moved.
    pub fn get(&self, key: NoteKey) -> Lines {
        let of_key = self.0.iter().find(|(down, _)| *down == key);
        of_key.map(|(_, lines)| *lines).unwrap_or_default()
    }

    pub fn remove(&mut self, key: NoteKey) {
        if let Some(place) = self.0.iter().position(|(down, _)| *down == key) {
            self.0.swap_remove(place);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_goes_straight_to_its_end_and_stays() {
        let line = Line::new(NoteControl::Pitch, 1.0, 3.0, 9.5, 100).unwrap();
        for (now, value, left) in [
            (100, 1.0, 10),
            (109, 1.0 + 18.0 / 9.5, 1),
            (110, 3.0, 0),
            (5_000, 3.0, 0),
        ] {
            assert_eq!((line.at(now), line.left(now)), (value, left), "{now}");
        }
        let mut lines = Lines::default();
        lines.set(NoteControl::Pitch, line);
        lines.stop(109);
        assert_eq!(lines.pitch.at(110), 1.0 + 18.0 / 9.5);
        assert_eq!(lines.loudness.at(110), 0.0);
        assert_eq!(Line::default().at(0), 0.0);
        assert_eq!(Line::default().slope(), 0.0);
    }

    #[test]
    fn senseless_lines_are_refused_and_far_ones_limited() {
        let new = |from, to, samples| Line::new(NoteControl::Loudness, from, to, samples, 0);
        for (from, to, samples) in [
            (f32::NAN, 0.0, 1.0),
            (0.0, f32::INFINITY, 1.0),
            (0.0, 0.0, f32::NAN),
            (0.0, 0.0, f32::INFINITY),
            (0.0, 0.0, -1.0),
        ] {
            assert_eq!(new(from, to, samples), None);
        }
        let line = new(-7.0, 7.0, 2.0).unwrap();
        assert_eq!([0, 1, 2].map(|now| line.at(now)), [-1.0, 0.0, 1.0]);
    }

    #[test]
    fn only_so_many_keys_are_remembered() {
        let mut keys = KeyLines::new();
        let line = Line::new(NoteControl::Pitch, 1.0, 1.0, 0.0, 0).unwrap();
        for key in 0..KEYS as u32 + 9 {
            keys.set(NoteKey(key), NoteControl::Pitch, line);
        }
        assert_eq!(keys.0.len(), KEYS);
        keys.remove(NoteKey(3));
        assert_eq!(keys.get(NoteKey(3)), Lines::default());
        assert_eq!(keys.get(NoteKey(4)).pitch, line);
        keys.clear();
        assert_eq!(keys.get(NoteKey(4)), Lines::default());
    }
}
