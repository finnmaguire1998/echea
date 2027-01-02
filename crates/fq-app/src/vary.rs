//! "Surprise me": versions of a sound that keep what is locked, and blends between two.
//!
//! Each control moves along its own travel, by the range and curve in its descriptor, so a
//! step is as big to the ear at one end as at the other. A version is only offered if it has
//! been rendered and is about as loud as the sound that it came from.

use std::collections::BTreeSet;

use fq_engine::device::{Curve, ParameterDescriptor, ParameterKind};
use fq_model::{ControlId, Sound};

/// How many versions there are at a time.
pub const VERSIONS: usize = 8;
/// A version may be this much louder or quieter than the sound that it came from, in dB.
const LOUDNESS: f32 = 3.0;
/// Below this nothing is heard, in dB.
const SILENT: f32 = -60.0;
/// How many tries each version gets before the amount is made smaller.
const TRIES: usize = 24;

/// How loud a rendering was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// The loudest part, as a level in dB.
    pub level: f32,
    /// The highest sample, where 1 is full scale.
    pub peak: f32,
}

impl Loudness {
    /// Whether a version that sounds like this can be offered for a sound like `from`.
    pub fn suits(self, from: Self) -> bool {
        self.level > SILENT
            && self.peak <= from.peak.max(1.0)
            && (self.level - from.level).abs() <= LOUDNESS
    }
}

/// Numbers that a seed gives again.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        value ^ (value >> 31)
    }

    /// From 0 up to 1.
    fn part(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1_u64 << 24) as f32
    }
}

/// How far a control may move at the most, as a part of its travel, and 0 for one that stays.
/// Levels stay, and so does how the instrument is played.
fn reach(parameter: &ParameterDescriptor) -> f32 {
    let name = parameter.name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&[
        "level", "volume", "output", "bend", "glide", "voices", "tempo", "root",
    ]) {
        0.0
    } else if has(&["release", "fine", "length", "delay"]) {
        0.3
    } else if has(&["spread", "width", "thickness", "pan"]) {
        0.4
    } else if parameter.group == "Simple" {
        0.5
    } else {
        0.7
    }
}

/// Whether a version may change this control.
pub fn can_move(parameter: &ParameterDescriptor) -> bool {
    let waves = parameter.name == "Wave" && matches!(parameter.kind, ParameterKind::Choice { .. });
    reach(parameter) > 0.0 && (waves || matches!(parameter.kind, ParameterKind::Number { .. }))
}

/// Where a value is along the control's travel, from 0 to 1.
fn place(parameter: &ParameterDescriptor, value: f32) -> f32 {
    let ParameterKind::Number {
        min, max, curve, ..
    } = parameter.kind
    else {
        return 0.0;
    };
    let at = match curve {
        Curve::Exponential if min > 0.0 => (value / min).ln() / (max / min).ln(),
        _ => (value - min) / (max - min),
    };
    at.clamp(0.0, 1.0)
}

/// The value at a place along the travel.
fn value_at(parameter: &ParameterDescriptor, place: f32) -> f32 {
    let ParameterKind::Number {
        min, max, curve, ..
    } = parameter.kind
    else {
        return parameter.default_value();
    };
    let value = match curve {
        Curve::Exponential if min > 0.0 => min * (max / min).powf(place),
        _ => min + (max - min) * place,
    };
    parameter.limit(value).unwrap_or(parameter.default_value())
}

fn value_of(parameter: &ParameterDescriptor, sound: &Sound) -> f32 {
    let set = sound.control(ControlId(parameter.id.0));
    set.unwrap_or(parameter.default_value())
}

/// Sets a control, leaving it unset when it is where it was.
fn set(sound: &mut Sound, parameter: &ParameterDescriptor, value: f32) {
    if value != value_of(parameter, sound) {
        let _ = sound.set_control(ControlId(parameter.id.0), Some(value));
    }
}

/// One try at a version. `amount` is from 0, a little, to 1, a lot.
fn varied(
    parameters: &[ParameterDescriptor],
    from: &Sound,
    locked: &BTreeSet<String>,
    amount: f32,
    numbers: &mut Numbers,
) -> Sound {
    let mut sound = from.clone();
    for parameter in parameters {
        // Every control takes its numbers, so that a lock changes nothing else.
        let (chance, roll, step) = (numbers.part(), numbers.part(), numbers.part());
        let reach = reach(parameter);
        if reach == 0.0 || locked.contains(parameter.group.as_ref()) {
            continue;
        }
        let value = value_of(parameter, from);
        match &parameter.kind {
            ParameterKind::Number { .. } if parameter.name == "Tuning" => {
                // A new tuning is a big change, so it is seldom, and always musical.
                if amount > 0.5 && chance < (amount - 0.5) * 0.3 {
                    let by = [-12.0, -7.0, 7.0, 12.0][(roll * 4.0) as usize % 4];
                    let value = parameter.limit(value + by).unwrap_or(value);
                    set(&mut sound, parameter, value);
                }
            }
            ParameterKind::Number { .. } => {
                // Fewer controls move at a small amount.
                if chance < 0.35 + 0.65 * amount {
                    let by = (step * 2.0 - 1.0) * amount * reach;
                    let value = value_at(parameter, (place(parameter, value) + by).clamp(0.0, 1.0));
                    set(&mut sound, parameter, value);
                }
            }
            ParameterKind::Choice { names, .. }
                if parameter.name == "Wave" && chance < amount * 0.4 =>
            {
                let value = (roll * names.len() as f32) as usize % names.len().max(1);
                set(&mut sound, parameter, value as f32);
            }
            // What is switched on, and what shape a wobble has, stay.
            _ => {}
        }
    }
    sound
}

/// Eight versions of a sound, or as many as can be made. The same numbers give the same ones.
/// `measure` renders a sound.
pub fn versions(
    parameters: &[ParameterDescriptor],
    from: &Sound,
    locked: &BTreeSet<String>,
    amount: f32,
    seed: u64,
    measure: &mut dyn FnMut(&Sound) -> Loudness,
) -> Vec<Sound> {
    let start = measure(from);
    let mut numbers = Numbers(seed);
    let mut amount = amount.clamp(0.02, 1.0);
    let mut versions: Vec<Sound> = Vec::new();
    // A sound can have so little that may change that there are not eight of it.
    for _ in 0..4 {
        for _ in 0..TRIES * VERSIONS {
            if versions.len() == VERSIONS {
                return versions;
            }
            let version = varied(parameters, from, locked, amount, &mut numbers);
            if version != *from && !versions.contains(&version) && measure(&version).suits(start) {
                versions.push(version);
            }
        }
        amount /= 2.0;
    }
    versions
}

/// Between two sounds: 0 is `from` and 1 is `to`. Choices and switches turn over half way.
pub fn blend(parameters: &[ParameterDescriptor], from: &Sound, to: &Sound, at: f32) -> Sound {
    let mut sound = from.clone();
    for parameter in parameters {
        let (a, b) = (value_of(parameter, from), value_of(parameter, to));
        if a == b {
            continue;
        }
        let value = match parameter.kind {
            _ if at >= 1.0 => b,
            _ if at <= 0.0 => a,
            ParameterKind::Number { .. } => {
                let (a, b) = (place(parameter, a), place(parameter, b));
                value_at(parameter, a + (b - a) * at)
            }
            _ if at >= 0.5 => b,
            _ => a,
        };
        set(&mut sound, parameter, value);
    }
    sound
}

#[cfg(test)]
mod tests {
    use fq_devices::synth::Synth;
    use fq_engine::device::Device;

    use super::*;

    fn parameters() -> Vec<ParameterDescriptor> {
        Synth::new().descriptor().parameters.clone()
    }

    const FINE: Loudness = Loudness {
        level: -12.0,
        peak: 0.5,
    };

    fn make(locked: &[&str], amount: f32, seed: u64) -> Vec<Sound> {
        let locked = locked.iter().map(|group| group.to_string()).collect();
        let parameters = parameters();
        versions(
            &parameters,
            &Sound::default(),
            &locked,
            amount,
            seed,
            &mut |_| FINE,
        )
    }

    #[test]
    fn the_same_number_gives_the_same_eight_and_another_gives_others() {
        let first = make(&[], 0.5, 7);
        assert_eq!(first.len(), VERSIONS);
        assert_eq!(make(&[], 0.5, 7), first);
        assert_ne!(make(&[], 0.5, 8), first);
    }

    #[test]
    fn a_locked_group_never_changes_and_levels_stay() {
        let parameters = parameters();
        let locked = ["Wave 1", "Filter"];
        for version in make(&locked, 1.0, 3) {
            for parameter in &parameters {
                let changed = value_of(parameter, &version) != parameter.default_value();
                if locked.contains(&parameter.group.as_ref()) || parameter.name == "Level" {
                    assert!(!changed, "{} {}", parameter.group, parameter.name);
                }
                let value = value_of(parameter, &version);
                assert_eq!(parameter.limit(value), Some(value));
            }
        }
    }

    #[test]
    fn a_little_moves_less_than_a_lot() {
        let parameters = parameters();
        let moved = |amount| {
            let all = make(&[], amount, 11).into_iter().map(|version| {
                let moves = parameters.iter().map(|parameter| {
                    let there = value_of(parameter, &version);
                    (place(parameter, there) - place(parameter, parameter.default_value())).abs()
                });
                moves.sum::<f32>()
            });
            all.sum::<f32>()
        };
        assert!(moved(0.1) * 3.0 < moved(1.0));
    }

    #[test]
    fn what_is_too_loud_too_quiet_silent_or_clipped_is_not_offered() {
        let parameters = parameters();
        let mut tried = 0;
        let mut measure = |sound: &Sound| {
            tried += 1;
            match tried % 5 {
                _ if *sound == Sound::default() => FINE,
                0 => Loudness {
                    level: -8.0,
                    ..FINE
                },
                1 => Loudness {
                    level: -16.0,
                    ..FINE
                },
                2 => Loudness {
                    level: -90.0,
                    ..FINE
                },
                3 => Loudness { peak: 1.2, ..FINE },
                _ => Loudness {
                    level: -10.0,
                    ..FINE
                },
            }
        };
        let none = BTreeSet::new();
        let found = versions(&parameters, &Sound::default(), &none, 0.5, 1, &mut measure);
        assert_eq!(found.len(), VERSIONS);
        assert!(tried > 4 * VERSIONS);
    }

    #[test]
    fn nothing_to_change_gives_no_versions() {
        let parameters = parameters();
        let locked = parameters.iter().map(|p| p.group.to_string()).collect();
        let found = versions(&parameters, &Sound::default(), &locked, 1.0, 1, &mut |_| {
            FINE
        });
        assert!(found.is_empty());
    }

    #[test]
    fn a_blend_goes_from_one_to_the_other_along_each_travel() {
        let parameters = parameters();
        let from = Sound::default();
        let to = make(&[], 1.0, 5).remove(0);
        assert_eq!(blend(&parameters, &from, &to, 0.0), from);
        let all = blend(&parameters, &from, &to, 1.0);
        let half = blend(&parameters, &from, &to, 0.5);
        for parameter in &parameters {
            let [a, b, h, e] = [&from, &to, &half, &all].map(|s| value_of(parameter, s));
            assert_eq!(e, b);
            assert!(
                h >= a.min(b) - 1e-3 && h <= a.max(b) + 1e-3,
                "{}",
                parameter.name
            );
        }
    }
}
