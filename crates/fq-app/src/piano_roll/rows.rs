//! Which row shows which pitch or drum.

use super::*;

/// Which row shows each pitch, counted from the top. Everything that draws or clicks goes
/// through this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rows {
    /// All 128.
    Pitches,
    /// Only the pitches whose bits are set, while the others are of no use.
    Some(u128),
    /// One for each of [`PLACES`], with the first at the bottom.
    Drums,
    /// One for each pad of a rack, with the highest note at the top. One bit for each pitch
    /// that a pad has.
    Pads(u128),
}

impl PianoRoll {
    /// The drums of a drum part, as pitch and name, from the top row down.
    pub fn drums(&self) -> Vec<(u8, String)> {
        let rows = (0..self.rows.len()).filter(|_| self.is_drums());
        let drum = |row| Some((self.rows.pitch(row)?, self.row_name(row)));
        rows.filter_map(drum).collect()
    }

    /// The drum that is meant, if none is named: that of the chosen hits if they are all of
    /// one, or else the one where the keyboard is.
    pub fn meant_drum(&self) -> Option<u8> {
        if !self.is_drums() {
            return None;
        }
        let chosen = self.notes.iter().filter(|(id, _)| self.chosen.contains(id));
        let mut pitches = chosen.map(|(_, note)| note.pitch);
        let first = pitches.next();
        let one = first.filter(|first| pitches.all(|pitch| pitch == *first));
        let here = Some(self.pitch).filter(|pitch| self.rows.row(*pitch).is_some());
        one.or(here)
            .or_else(|| self.rows.pitch(self.rows.len() - 1))
    }
}

/// The pitch of the pad in this row, counted from the top.
pub(super) fn pad_pitch(mut pads: u128, row: usize) -> Option<u8> {
    for _ in 0..row {
        pads &= !(1 << (127 - pads.leading_zeros().min(127)));
    }
    (pads != 0).then(|| 127 - pads.leading_zeros() as u8)
}

impl Rows {
    /// What an instrument needs.
    pub(super) fn of(track: &Track) -> Self {
        if track.kind() == drum_kit::ID {
            Self::Drums
        } else if track.kind() == Track::RACK {
            let pads = track.pads().map(|(_, pad)| pad.info().note);
            Self::Pads(pads.fold(0, |bits, note| bits | 1 << (note & 127)))
        } else {
            Self::Pitches
        }
    }

    pub(super) fn len(self) -> usize {
        match self {
            Self::Pitches => usize::from(MIDI_MAX) + 1,
            Self::Some(shown) => shown.count_ones() as usize,
            Self::Drums => PLACES.len(),
            // Never none, so that there is always a row to measure with.
            Self::Pads(pads) => pads.count_ones().max(1) as usize,
        }
    }

    pub(super) fn row(self, pitch: u8) -> Option<usize> {
        match self {
            Self::Pitches => MIDI_MAX.checked_sub(pitch).map(usize::from),
            Self::Some(shown) => (pitch <= MIDI_MAX && shown >> pitch & 1 == 1)
                .then(|| (shown >> pitch >> 1).count_ones() as usize),
            Self::Drums => PLACES.iter().rev().position(|place| place.pitch == pitch),
            Self::Pads(pads) => (pitch < 128 && pads & (1 << pitch) != 0).then(|| {
                pads.checked_shr(u32::from(pitch) + 1)
                    .unwrap_or(0)
                    .count_ones() as usize
            }),
        }
    }

    pub(super) fn pitch(self, row: usize) -> Option<u8> {
        match self {
            Self::Pitches => MIDI_MAX.checked_sub(u8::try_from(row).ok()?),
            Self::Some(shown) => (0..=MIDI_MAX)
                .rev()
                .filter(|pitch| shown >> pitch & 1 == 1)
                .nth(row),
            Self::Drums => PLACES.iter().rev().nth(row).map(|place| place.pitch),
            Self::Pads(pads) => pad_pitch(pads, row),
        }
    }

    pub(super) fn name(self, row: usize) -> String {
        match self {
            Self::Pitches | Self::Some(_) => self.pitch(row).map(name).unwrap_or_default(),
            Self::Drums => {
                let place = PLACES.iter().rev().nth(row);
                place.map_or("", |place| place.name).into()
            }
            // The roll knows what its pads are called.
            Self::Pads(_) => String::new(),
        }
    }

    /// Drawn darker, like the black keys of a piano. Every other drum is, to tell them apart.
    pub(super) fn is_dark(self, row: usize) -> bool {
        match self {
            Self::Pitches | Self::Some(_) => self.pitch(row).is_some_and(is_black),
            Self::Drums | Self::Pads(_) => row % 2 == 1,
        }
    }

    /// The width of the names.
    pub(super) fn names(self) -> f32 {
        match self {
            Self::Pitches | Self::Some(_) => NAMES,
            Self::Drums | Self::Pads(_) => DRUM_NAMES,
        }
    }

    pub(super) fn are_drums(self) -> bool {
        matches!(self, Self::Drums | Self::Pads(_))
    }

    pub(super) fn is_c(self, row: usize) -> bool {
        !self.are_drums() && self.pitch(row).is_some_and(|pitch| pitch % 12 == 0)
    }

    /// Whether a row of this height always shows its name.
    pub(super) fn is_named(self, row: usize, height: f64) -> bool {
        match self {
            Self::Pitches | Self::Some(_) => {
                let is_e_or_g = self.pitch(row).is_some_and(|p| matches!(p % 12, 4 | 7));
                self.is_c(row) || is_e_or_g && height >= NAMED_ROW
            }
            Self::Drums | Self::Pads(_) => true,
        }
    }

    /// Where the keyboard starts.
    pub(super) fn first(self) -> u8 {
        match self {
            Self::Pitches | Self::Some(_) => MIDDLE_C,
            Self::Drums => PLACES[0].pitch,
            Self::Pads(pads) => pads.trailing_zeros().min(127) as u8,
        }
    }

    /// The drums share the height, so that all of them show. `steps` is whether that is where
    /// drums are shown, which gives them more of it.
    pub(super) fn axis(self, steps: bool) -> Axis {
        let limits = match self {
            Self::Pitches | Self::Some(_) => LOWEST_ROW..=HIGHEST_ROW,
            Self::Drums | Self::Pads(_) if steps => ROW..=steps::HIGHEST_ROW,
            Self::Drums | Self::Pads(_) => ROW..=HIGHEST_ROW,
        };
        Axis::new(self.len() as f64, limits)
    }
}

/// The closest pitch that has a row, the lower of two.
pub(super) fn near_pitch(rows: Rows, pitch: u8) -> u8 {
    let below = (0..=pitch).rev().find(|p| rows.row(*p).is_some());
    let above = || (pitch..=MIDI_MAX).find(|p| rows.row(*p).is_some());
    below.or_else(above).unwrap_or(pitch)
}
