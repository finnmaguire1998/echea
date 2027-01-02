//! What an instrument or effect is set to. The song does not know any of them, so this
//! only stores numbers.

use std::collections::BTreeMap;

use crate::EditError;
use crate::automation::Lines;

/// Identifies an instrument or effect for as long as the song exists. Ids are never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceId(pub(crate) u64);

impl DeviceId {
    /// The id with this number, for reading a saved song.
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    pub fn number(self) -> u64 {
        self.0
    }
}

/// A control of an instrument or effect, by its permanent number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ControlId(pub u32);

/// A preset, by its permanent number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PresetId(pub u32);

/// Every control that has been set, and the preset they came from. A song's own
/// sounds change only through its commands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    controls: BTreeMap<ControlId, f32>,
    preset: Option<PresetId>,
    /// How its controls move by themselves.
    lines: Lines,
}

impl Sound {
    pub const MOST_CONTROLS: usize = 1_024;

    /// In its real unit. `None` if it has the instrument's default.
    pub fn control(&self, id: ControlId) -> Option<f32> {
        self.controls.get(&id).copied()
    }

    /// Every control that has been set, in order of its number.
    pub fn controls(&self) -> impl Iterator<Item = (ControlId, f32)> + '_ {
        self.controls.iter().map(|(id, value)| (*id, *value))
    }

    /// `None` is the one that new songs start with. This only names it.
    pub fn preset(&self) -> Option<PresetId> {
        self.preset
    }

    /// Sets a control, or goes back to the instrument's default. Returns what it
    /// was before.
    pub fn set_control(
        &mut self,
        id: ControlId,
        value: Option<f32>,
    ) -> Result<Option<f32>, EditError> {
        let Some(value) = value else {
            return Ok(self.controls.remove(&id));
        };
        if !value.is_finite() {
            return Err(EditError::NotANumber);
        }
        let is_new = !self.controls.contains_key(&id);
        if is_new && self.controls.len() >= Self::MOST_CONTROLS {
            return Err(EditError::TooManyControls);
        }
        // Adding zero turns -0.0 into 0.0, so that equal songs are saved alike.
        Ok(self.controls.insert(id, value + 0.0))
    }

    /// How its controls move by themselves.
    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    pub(crate) fn lines_mut(&mut self) -> &mut Lines {
        &mut self.lines
    }

    /// For reading a saved song.
    pub fn with_lines(mut self, lines: Lines) -> Self {
        self.lines = lines;
        self
    }

    /// Returns the preset it named before.
    pub fn set_preset(&mut self, preset: Option<PresetId>) -> Option<PresetId> {
        std::mem::replace(&mut self.preset, preset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUTOFF: ControlId = ControlId(30);

    #[test]
    fn a_control_goes_back_to_having_no_value() {
        let mut sound = Sound::default();
        assert_eq!(sound.set_control(CUTOFF, Some(800.0)), Ok(None));
        assert_eq!(sound.control(CUTOFF), Some(800.0));
        assert_eq!(sound.set_control(CUTOFF, Some(900.0)), Ok(Some(800.0)));
        assert_eq!(sound.set_control(CUTOFF, None), Ok(Some(900.0)));
        assert_eq!(sound.set_control(CUTOFF, None), Ok(None));
        assert_eq!(sound, Sound::default());
    }

    #[test]
    fn a_value_that_is_not_a_finite_number_is_refused() {
        let mut sound = Sound::default();
        sound.set_control(CUTOFF, Some(800.0)).unwrap();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let result = sound.set_control(CUTOFF, Some(bad));
            assert_eq!(result, Err(EditError::NotANumber));
        }
        assert_eq!(sound.control(CUTOFF), Some(800.0));
    }

    #[test]
    fn zero_never_has_a_minus_sign() {
        let mut sound = Sound::default();
        sound.set_control(CUTOFF, Some(-0.0)).unwrap();
        assert!(sound.control(CUTOFF).unwrap().is_sign_positive());
    }

    #[test]
    fn a_full_sound_refuses_only_more_controls() {
        let mut sound = Sound::default();
        for id in 0..Sound::MOST_CONTROLS as u32 {
            sound.set_control(ControlId(id), Some(1.0)).unwrap();
        }
        let more = ControlId(u32::MAX);
        let result = sound.set_control(more, Some(1.0));
        assert_eq!(result, Err(EditError::TooManyControls));
        assert_eq!(sound.set_control(CUTOFF, Some(2.0)), Ok(Some(1.0)));
        sound.set_control(CUTOFF, None).unwrap();
        assert_eq!(sound.set_control(more, Some(1.0)), Ok(None));
        let ids: Vec<_> = sound.controls().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), Sound::MOST_CONTROLS);
        assert!(ids.is_sorted());
    }

    #[test]
    fn naming_a_preset_changes_no_control() {
        let mut sound = Sound::default();
        sound.set_control(CUTOFF, Some(800.0)).unwrap();
        assert_eq!(sound.set_preset(Some(PresetId(2))), None);
        assert_eq!(sound.preset(), Some(PresetId(2)));
        assert_eq!(sound.control(CUTOFF), Some(800.0));
        assert_eq!(sound.set_preset(None), Some(PresetId(2)));
    }
}
