//! What the three dials of a whole drum kit do to one pad. The pad's own settings are not
//! changed: these are the values that are heard instead of them.

use crate::{drum, one_drum, sampler};

/// The controls of one drum that the dials move.
const PITCH: u32 = 1;
const LENGTH: u32 = 2;
const ATTACK: u32 = 3;
/// The sampler's Tune.
const TUNE: u32 = 2;

/// The controls of a pad's instrument that the dials move, each with the value that is heard.
/// `own` is what the pad has set, or `None` for the usual value. Punch only changes drums.
pub fn turned(
    kind: &str,
    own: impl Fn(u32) -> Option<f32>,
    (pitch, length, punch): (f32, f32, f32),
) -> impl Iterator<Item = (u32, f32)> {
    let value = |id, usual| own(id).filter(|v| v.is_finite()).unwrap_or(usual);
    let clamped = |value: f32, (low, high): (f32, f32)| value.clamp(low, high);
    let moved = if one_drum::IDS.iter().any(|(_, id)| *id == kind) {
        let (short, long) = drum::LENGTH;
        [
            Some((PITCH, clamped(value(PITCH, 0.0) + pitch, drum::PITCH))),
            // A drum's length is a percentage.
            Some((
                LENGTH,
                clamped(value(LENGTH, 100.0) * length, (short * 100.0, long * 100.0)),
            )),
            // Attack is a percentage both ways, and Punch is a share of that.
            Some((
                ATTACK,
                clamped(value(ATTACK, 0.0) + punch * 100.0, (-100.0, 100.0)),
            )),
        ]
    } else if kind == sampler::ID {
        let tune = clamped(value(TUNE, 0.0) + pitch, sampler::TUNE);
        [Some((TUNE, tune)), None, None]
    } else {
        [None; 3]
    };
    moved.into_iter().flatten()
}

/// Where the part of a sound file ends that a pad plays, when the kit is this many times
/// longer. It can get no longer than the file.
pub fn turned_end(start: u64, end: u64, frames: u64, length: f32, shortest: u64) -> u64 {
    // The middle leaves it exactly as it is.
    if length == 1.0 {
        return end;
    }
    let part = end.saturating_sub(start);
    let turned = (part as f64 * f64::from(length)).round() as u64;
    let least = part.min(shortest);
    start.saturating_add(turned.max(least)).min(frames.max(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(
        kind: &str,
        own: impl Fn(u32) -> Option<f32>,
        dials: (f32, f32, f32),
    ) -> Vec<(u32, f32)> {
        turned(kind, own, dials).collect()
    }

    #[test]
    fn a_drum_moves_from_its_own_values_and_stays_inside_its_limits() {
        let kick = "freequency.kick";
        let own = |id| match id {
            1 => Some(10.0),
            2 => Some(200.0),
            _ => None,
        };
        let middle = all(kick, own, (0.0, 1.0, 0.0));
        assert_eq!(middle, [(1, 10.0), (2, 200.0), (3, 0.0)]);
        let down = all(kick, own, (-3.0, 0.5, 0.5));
        assert_eq!(down, [(1, 7.0), (2, 100.0), (3, 50.0)]);
        let up = all(kick, own, (12.0, 4.0, 1.0));
        assert_eq!(up, [(1, 12.0), (2, 400.0), (3, 100.0)]);
        let least = all(kick, |_| None, (-12.0, 0.25, -1.0));
        assert_eq!(least, [(1, -12.0), (2, 25.0), (3, -100.0)]);
    }

    #[test]
    fn a_sampler_only_changes_its_tune_and_other_instruments_nothing() {
        let tune = all(sampler::ID, |_| Some(20.0), (12.0, 0.5, 1.0));
        assert_eq!(tune, [(2, 24.0)]);
        assert!(all(crate::synth::ID, |_| None, (5.0, 2.0, 1.0)).is_empty());
    }

    #[test]
    fn a_sound_ends_sooner_or_later_within_its_file() {
        assert_eq!(turned_end(100, 1_100, 2_000, 1.0, 64), 1_100);
        assert_eq!(turned_end(100, 1_100, 2_000, 0.5, 64), 600);
        assert_eq!(turned_end(100, 1_100, 2_000, 1.5, 64), 1_600);
        assert_eq!(turned_end(100, 1_100, 2_000, 4.0, 64), 2_000);
        assert_eq!(turned_end(0, 100, 100, 0.25, 64), 64);
        // A part shorter than the shortest stays as it is.
        assert_eq!(turned_end(0, 40, 100, 0.25, 64), 40);
    }
}
