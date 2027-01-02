//! The ready-made settings that come with the effects. Every effect has them.
//!
//! They are original work, released under CC0 1.0: anyone may use them for
//! anything, without asking.

use fq_engine::device::ParameterId;

use crate::equaliser::{self, frequency, gain, on, shape, width};
use crate::presets::PresetId;
use crate::{
    chop, cloud, compressor, crush, drive, echo, filter, halo, limiter, punch, reverb, shift,
    smear, soften_s, tone, utility,
};

#[derive(Debug)]
pub struct EffectPreset {
    /// Its number among those of the same effect. **Permanent**, because songs store it.
    pub id: PresetId,
    pub name: &'static str,
    /// Only what differs from the defaults.
    pub values: &'static [(ParameterId, f32)],
}

const fn preset(
    id: u32,
    name: &'static str,
    values: &'static [(ParameterId, f32)],
) -> EffectPreset {
    EffectPreset {
        id: PresetId(id),
        name,
        values,
    }
}

/// Time is a place in its list: 1/16, 1/8, 1/8 dotted, 1/4, 1/4 dotted, 1/2.
const ECHO: &[EffectPreset] = &[
    preset(1, "Dotted", &[]),
    preset(
        2,
        "Slapback",
        &[
            (echo::TIME, 0.0),
            (echo::REPEATS, 5.0),
            (echo::AMOUNT, 45.0),
            (echo::TONE, 7_000.0),
        ],
    ),
    preset(3, "On the beat", &[(echo::TIME, 3.0), (echo::AMOUNT, 25.0)]),
    preset(
        4,
        "Ping-pong",
        &[
            (echo::TIME, 1.0),
            (echo::REPEATS, 55.0),
            (echo::AMOUNT, 35.0),
            (echo::SIDE_TO_SIDE, 1.0),
        ],
    ),
    preset(
        5,
        "Long and dark",
        &[
            (echo::TIME, 4.0),
            (echo::REPEATS, 70.0),
            (echo::AMOUNT, 28.0),
            (echo::TONE, 1_800.0),
        ],
    ),
];

/// Type is Cut highs, Cut lows or Keep middle.
const FILTER: &[EffectPreset] = &[
    preset(1, "Muffled", &[]),
    preset(2, "Next room", &[(filter::CUTOFF, 320.0)]),
    preset(
        3,
        "Telephone",
        &[
            (filter::TYPE, 2.0),
            (filter::CUTOFF, 1_600.0),
            (filter::RESONANCE, 3.0),
        ],
    ),
    preset(4, "Thin", &[(filter::TYPE, 1.0), (filter::CUTOFF, 700.0)]),
    preset(
        5,
        "No rumble",
        &[(filter::TYPE, 1.0), (filter::CUTOFF, 60.0)],
    ),
];

const UTILITY: &[EffectPreset] = &[
    preset(1, "No change", &[]),
    preset(2, "Mono", &[(utility::WIDTH, 0.0)]),
    preset(
        3,
        "Wide",
        &[(utility::WIDTH, 150.0), (utility::BASS_IN_MIDDLE, 1.0)],
    ),
    preset(4, "Solid bass", &[(utility::BASS_IN_MIDDLE, 1.0)]),
    preset(5, "Quieter", &[(utility::LEVEL, -6.0)]),
];

const TONE: &[EffectPreset] = &[
    preset(1, "Flat", &[]),
    preset(
        2,
        "Warmer",
        &[(tone::LOW, 3.0), (tone::HIGH, -4.0), (tone::LEVEL, -1.0)],
    ),
    preset(3, "Brighter", &[(tone::HIGH, 4.0), (tone::LEVEL, -2.0)]),
    preset(4, "Less mud", &[(tone::MID, -4.0), (tone::MID_AT, 300.0)]),
    preset(
        5,
        "Clear bass",
        &[
            (tone::LOW, 3.0),
            (tone::MID, -3.0),
            (tone::MID_AT, 400.0),
            (tone::RUMBLE, 1.0),
            (tone::LEVEL, -1.0),
        ],
    ),
];

/// Shape is Warm, Strong or Fuzz.
const DRIVE: &[EffectPreset] = &[
    preset(1, "A little warmth", &[]),
    preset(
        2,
        "Fuller bass",
        &[
            (drive::SHAPE, 1.0),
            (drive::DRIVE, 45.0),
            (drive::TONE, -20.0),
            (drive::CLEAN_BASS, 1.0),
        ],
    ),
    preset(
        3,
        "Weighty drums",
        &[
            (drive::SHAPE, 1.0),
            (drive::DRIVE, 60.0),
            (drive::MIX, 50.0),
        ],
    ),
    preset(4, "Thick and warm", &[(drive::DRIVE, 70.0)]),
    preset(
        5,
        "Ragged lead",
        &[
            (drive::SHAPE, 2.0),
            (drive::DRIVE, 55.0),
            (drive::TONE, -30.0),
            (drive::LEVEL, -2.0),
        ],
    ),
    preset(
        6,
        "Snarling bass",
        &[
            (drive::SHAPE, 1.0),
            (drive::DRIVE, 50.0),
            (drive::TONE, -40.0),
            (drive::GROWL, 65.0),
            (drive::CLEAN_BASS, 1.0),
            (drive::MIX, 80.0),
        ],
    ),
];

/// Type is Bell, Low shelf, High shelf, Cut lows, Cut highs or Notch.
const EQUALISER: &[EffectPreset] = &[
    preset(1, "Flat", &[]),
    preset(
        2,
        "Clear the mud",
        &[
            (on(0), 1.0),
            (frequency(0), 300.0),
            (gain(0), -4.0),
            (width(0), 1.5),
        ],
    ),
    preset(
        3,
        "Make room for the bass",
        &[
            (on(0), 1.0),
            (shape(0), 3.0),
            (frequency(0), 120.0),
            (on(1), 1.0),
            (frequency(1), 250.0),
            (gain(1), -3.0),
        ],
    ),
    preset(
        4,
        "Add air",
        &[
            (on(0), 1.0),
            (shape(0), 2.0),
            (frequency(0), 10_000.0),
            (gain(0), 3.0),
            (equaliser::LEVEL, -1.0),
        ],
    ),
    preset(
        5,
        "Less harsh",
        &[(on(0), 1.0), (frequency(0), 3_000.0), (gain(0), -3.0)],
    ),
    preset(
        6,
        "Gentle master",
        &[
            (on(0), 1.0),
            (shape(0), 3.0),
            (frequency(0), 30.0),
            (on(1), 1.0),
            (frequency(1), 300.0),
            (gain(1), -1.5),
            (width(1), 1.5),
            (on(2), 1.0),
            (shape(2), 2.0),
            (frequency(2), 8_000.0),
            (gain(2), 1.5),
            (equaliser::LEVEL, -1.0),
        ],
    ),
];

const REVERB: &[EffectPreset] = &[
    preset(1, "Room", &[]),
    preset(
        2,
        "Tight drums",
        &[
            (reverb::SIZE, 10.0),
            (reverb::LENGTH, 0.5),
            (reverb::TONE, 6_000.0),
            (reverb::WAIT, 0.0),
            (reverb::AMOUNT, 16.0),
        ],
    ),
    preset(
        3,
        "Clear melody",
        &[
            (reverb::SIZE, 60.0),
            (reverb::LENGTH, 2.2),
            (reverb::TONE, 6_000.0),
            (reverb::WAIT, 40.0),
            (reverb::AMOUNT, 17.0),
        ],
    ),
    preset(
        4,
        "Hall",
        &[
            (reverb::SIZE, 75.0),
            (reverb::LENGTH, 2.8),
            (reverb::TONE, 4_500.0),
            (reverb::WAIT, 25.0),
            (reverb::AMOUNT, 17.0),
        ],
    ),
    preset(
        5,
        "Dark and far",
        &[
            (reverb::SIZE, 90.0),
            (reverb::LENGTH, 5.0),
            (reverb::TONE, 1_800.0),
            (reverb::WAIT, 30.0),
            (reverb::AMOUNT, 17.0),
        ],
    ),
    preset(
        6,
        "Endless pad",
        &[
            (reverb::SIZE, 100.0),
            (reverb::LENGTH, 10.0),
            (reverb::TONE, 4_000.0),
            (reverb::WAIT, 20.0),
            (reverb::AMOUNT, 25.0),
        ],
    ),
];

const CRUSH: &[EffectPreset] = &[
    preset(1, "Crunchy", &[]),
    preset(
        2,
        "Old sampler",
        &[
            (crush::RATE, 22_000.0),
            (crush::BITS, 12.0),
            (crush::SMOOTH, 1.0),
        ],
    ),
    preset(
        3,
        "Toy keyboard",
        &[(crush::RATE, 8_000.0), (crush::BITS, 7.0)],
    ),
    preset(
        4,
        "Gravel",
        &[
            (crush::RATE, 6_000.0),
            (crush::JITTER, 70.0),
            (crush::MIX, 60.0),
        ],
    ),
    preset(
        5,
        "Broken radio",
        &[
            (crush::RATE, 2_500.0),
            (crush::BITS, 5.0),
            (crush::JITTER, 20.0),
            (crush::SMOOTH, 1.0),
        ],
    ),
];

const CLOUD: &[EffectPreset] = &[
    preset(1, "Soft haze", &[]),
    preset(
        2,
        "Glass dust",
        &[
            (cloud::SIZE, 50.0),
            (cloud::REACH, 0.6),
            (cloud::AMOUNT, 55.0),
            (cloud::OCTAVES, 75.0),
            (cloud::WIDTH, 100.0),
            (cloud::MIX, 50.0),
        ],
    ),
    preset(
        3,
        "Deep fog",
        &[
            (cloud::SIZE, 400.0),
            (cloud::REACH, 2.0),
            (cloud::AMOUNT, 30.0),
            (cloud::OCTAVES, 15.0),
            (cloud::BACKWARDS, 40.0),
            (cloud::MIX, 75.0),
        ],
    ),
    preset(
        4,
        "Broken up",
        &[
            (cloud::SIZE, 90.0),
            (cloud::REACH, 0.4),
            (cloud::AMOUNT, 9.0),
            (cloud::OCTAVES, 0.0),
            (cloud::BACKWARDS, 25.0),
            (cloud::MIX, 85.0),
        ],
    ),
];

/// Direction is Up, Down or Both.
const HALO: &[EffectPreset] = &[
    preset(1, "Gentle glow", &[]),
    preset(
        2,
        "Long ascent",
        &[
            (halo::LENGTH, 11.0),
            (halo::CLIMB, 80.0),
            (halo::TONE, 9_000.0),
            (halo::MIX, 38.0),
        ],
    ),
    preset(
        3,
        "Deep shadow",
        &[
            (halo::LENGTH, 8.0),
            (halo::CLIMB, 60.0),
            (halo::DIRECTION, halo::DOWN),
            (halo::TONE, 2_500.0),
            (halo::LEAVE_BASS, 50.0),
            (halo::MIX, 32.0),
        ],
    ),
    preset(
        4,
        "Plain hall",
        &[(halo::LENGTH, 3.0), (halo::CLIMB, 0.0), (halo::MIX, 30.0)],
    ),
];

const SMEAR: &[EffectPreset] = &[
    preset(1, "Soft edges", &[]),
    preset(
        2,
        "Bowed",
        &[
            (smear::SPREAD, 650.0),
            (smear::MOVEMENT, 45.0),
            (smear::TONE, 5_000.0),
            (smear::WIDTH, 50.0),
            (smear::MIX, 100.0),
        ],
    ),
    preset(
        3,
        "Under water",
        &[
            (smear::SPREAD, 250.0),
            (smear::MOVEMENT, 100.0),
            (smear::TONE, 700.0),
            (smear::WIDTH, 80.0),
            (smear::MIX, 100.0),
        ],
    ),
    preset(
        4,
        "Far behind",
        &[
            (smear::SPREAD, 1_200.0),
            (smear::TONE, 2_500.0),
            (smear::WIDTH, 100.0),
            (smear::MIX, 95.0),
        ],
    ),
];

/// Auto release is on unless a setting names it.
const COMPRESSOR: &[EffectPreset] = &[
    preset(1, "Steady", &[]),
    preset(
        2,
        "Punch",
        &[
            (compressor::STRENGTH, 4.0),
            (compressor::ATTACK, 30.0),
            (compressor::AUTO_RELEASE, 0.0),
            (compressor::RELEASE, 80.0),
            (compressor::LEVEL, 3.0),
        ],
    ),
    preset(
        3,
        "Glue the mix",
        &[
            (compressor::STARTS_AT, -14.0),
            (compressor::STRENGTH, 2.0),
            (compressor::ATTACK, 30.0),
            (compressor::KEEP_BASS_OUT, 100.0),
            (compressor::LEVEL, 1.0),
        ],
    ),
    preset(
        4,
        "Up close",
        &[
            (compressor::STARTS_AT, -26.0),
            (compressor::STRENGTH, 4.0),
            (compressor::ATTACK, 3.0),
            (compressor::LEVEL, 5.0),
        ],
    ),
    preset(
        5,
        "Even bass",
        &[
            (compressor::STARTS_AT, -22.0),
            (compressor::STRENGTH, 4.0),
            (compressor::ATTACK, 20.0),
            (compressor::AUTO_RELEASE, 0.0),
            (compressor::RELEASE, 200.0),
            (compressor::LEVEL, 3.0),
        ],
    ),
    preset(
        6,
        "Thicker drums",
        &[
            (compressor::STARTS_AT, -40.0),
            (compressor::STRENGTH, 10.0),
            (compressor::ATTACK, 5.0),
            (compressor::AUTO_RELEASE, 0.0),
            (compressor::BLEND, 40.0),
            (compressor::LEVEL, 3.0),
        ],
    ),
];

const SOFTEN_S: &[EffectPreset] = &[
    preset(1, "High voice", &[]),
    preset(2, "Low voice", &[(soften_s::WHERE, 4_500.0)]),
    preset(
        3,
        "Cymbals",
        &[
            (soften_s::AMOUNT, 4.0),
            (soften_s::WHERE, 8_000.0),
            (soften_s::SENSITIVE, 60.0),
        ],
    ),
];

const LIMITER: &[EffectPreset] = &[
    preset(1, "Catch peaks", &[]),
    preset(2, "Gentle", &[(limiter::LOUDER, 4.0)]),
    preset(3, "Loud", &[(limiter::LOUDER, 8.0)]),
];

const PUNCH: &[EffectPreset] = &[
    preset(1, "Weight", &[]),
    preset(
        2,
        "Tight kick",
        &[
            (punch::DRIVE, 40.0),
            (punch::SNAP, 15.0),
            (punch::TAIL, -35.0),
            (punch::NOTE, 31.0),
            (punch::RING, 160.0),
        ],
    ),
    preset(
        3,
        "Big room",
        &[
            (punch::DRIVE, 40.0),
            (punch::SHAPE, 1.0),
            (punch::GLUE, 1.0),
            (punch::TAIL, 45.0),
            (punch::THUMP, 40.0),
            (punch::RING, 400.0),
        ],
    ),
    preset(
        4,
        "Dusty",
        &[
            (punch::DRIVE, 55.0),
            (punch::SHAPE, 1.0),
            (punch::CRUNCH, 40.0),
            (punch::SOFTEN, 45.0),
            (punch::THUMP, 20.0),
        ],
    ),
    preset(
        5,
        "Hit harder",
        &[
            (punch::DRIVE, 45.0),
            (punch::SHAPE, 2.0),
            (punch::GLUE, 1.0),
            (punch::SNAP, 35.0),
            (punch::THUMP, 45.0),
            (punch::MIX, 70.0),
        ],
    ),
    preset(
        6,
        "Soft touch",
        &[
            (punch::DRIVE, 10.0),
            (punch::SNAP, -40.0),
            (punch::SOFTEN, 30.0),
            (punch::THUMP, 20.0),
        ],
    ),
];

const CHOP: &[EffectPreset] = &[
    preset(1, "All play", &[]),
    preset(
        2,
        "Stutter end",
        &[
            (chop::step_id(12), 1.0),
            (chop::step_id(13), 1.0),
            (chop::step_id(14), 1.0),
            (chop::step_id(15), 1.0),
        ],
    ),
    preset(
        3,
        "Double take",
        &[
            (chop::step_id(4), 1.0),
            (chop::step_id(5), 1.0),
            (chop::step_id(12), 1.0),
            (chop::step_id(13), 1.0),
        ],
    ),
    preset(
        4,
        "Rewind",
        &[
            (chop::step_id(12), 2.0),
            (chop::step_id(13), 2.0),
            (chop::step_id(14), 2.0),
            (chop::step_id(15), 2.0),
        ],
    ),
    preset(
        5,
        "Half time",
        &[
            (chop::step_id(0), 3.0),
            (chop::step_id(1), 3.0),
            (chop::step_id(2), 3.0),
            (chop::step_id(3), 3.0),
            (chop::step_id(4), 3.0),
            (chop::step_id(5), 3.0),
            (chop::step_id(6), 3.0),
            (chop::step_id(7), 3.0),
            (chop::step_id(8), 3.0),
            (chop::step_id(9), 3.0),
            (chop::step_id(10), 3.0),
            (chop::step_id(11), 3.0),
            (chop::step_id(12), 3.0),
            (chop::step_id(13), 3.0),
            (chop::step_id(14), 3.0),
            (chop::step_id(15), 3.0),
        ],
    ),
    preset(
        6,
        "Tape stop",
        &[
            (chop::step_id(8), 4.0),
            (chop::step_id(9), 4.0),
            (chop::step_id(10), 4.0),
            (chop::step_id(11), 4.0),
            (chop::step_id(12), 4.0),
            (chop::step_id(13), 4.0),
            (chop::step_id(14), 4.0),
            (chop::step_id(15), 4.0),
        ],
    ),
    preset(
        7,
        "Gaps",
        &[
            (chop::step_id(3), 5.0),
            (chop::step_id(7), 5.0),
            (chop::step_id(11), 5.0),
            (chop::step_id(14), 5.0),
            (chop::step_id(15), 5.0),
        ],
    ),
    preset(
        8,
        "Backwards beats",
        &[
            (chop::step_id(4), 2.0),
            (chop::step_id(5), 2.0),
            (chop::step_id(6), 2.0),
            (chop::step_id(7), 2.0),
            (chop::step_id(12), 2.0),
            (chop::step_id(13), 2.0),
            (chop::step_id(14), 2.0),
            (chop::step_id(15), 2.0),
        ],
    ),
    preset(
        9,
        "Machine stutter",
        &[
            (chop::step_id(2), 1.0),
            (chop::step_id(3), 1.0),
            (chop::step_id(5), 1.0),
            (chop::step_id(6), 1.0),
            (chop::step_id(7), 1.0),
            (chop::step_id(10), 1.0),
            (chop::step_id(11), 1.0),
            (chop::step_id(12), 1.0),
            (chop::step_id(13), 1.0),
            (chop::step_id(14), 1.0),
            (chop::step_id(15), 1.0),
        ],
    ),
    preset(
        10,
        "Slow ending",
        &[
            (chop::step_id(8), 3.0),
            (chop::step_id(9), 3.0),
            (chop::step_id(10), 3.0),
            (chop::step_id(11), 3.0),
            (chop::step_id(12), 3.0),
            (chop::step_id(13), 3.0),
            (chop::step_id(14), 3.0),
            (chop::step_id(15), 3.0),
        ],
    ),
    preset(
        11,
        "Drop out",
        &[
            (chop::step_id(8), 5.0),
            (chop::step_id(9), 5.0),
            (chop::step_id(10), 5.0),
            (chop::step_id(11), 5.0),
        ],
    ),
    preset(
        12,
        "Off beats",
        &[
            (chop::step_id(1), 1.0),
            (chop::step_id(3), 1.0),
            (chop::step_id(5), 1.0),
            (chop::step_id(7), 1.0),
            (chop::step_id(9), 1.0),
            (chop::step_id(11), 1.0),
            (chop::step_id(13), 1.0),
            (chop::step_id(15), 1.0),
        ],
    ),
    preset(
        13,
        "Stop and go",
        &[
            (chop::step_id(6), 4.0),
            (chop::step_id(7), 4.0),
            (chop::step_id(14), 4.0),
            (chop::step_id(15), 4.0),
        ],
    ),
    preset(
        14,
        "Answer back",
        &[
            (chop::BARS, 1.0),
            (chop::step_id(20), 2.0),
            (chop::step_id(21), 2.0),
            (chop::step_id(22), 2.0),
            (chop::step_id(23), 2.0),
            (chop::step_id(28), 1.0),
            (chop::step_id(29), 1.0),
            (chop::step_id(30), 1.0),
            (chop::step_id(31), 1.0),
        ],
    ),
    preset(
        15,
        "Turnaround",
        &[
            (chop::BARS, 1.0),
            (chop::step_id(24), 1.0),
            (chop::step_id(25), 1.0),
            (chop::step_id(26), 1.0),
            (chop::step_id(27), 1.0),
            (chop::step_id(28), 4.0),
            (chop::step_id(29), 4.0),
            (chop::step_id(30), 4.0),
            (chop::step_id(31), 4.0),
        ],
    ),
    preset(
        16,
        "Long build",
        &[
            (chop::BARS, 2.0),
            (chop::step_id(36), 1.0),
            (chop::step_id(37), 1.0),
            (chop::step_id(44), 1.0),
            (chop::step_id(45), 1.0),
            (chop::step_id(52), 1.0),
            (chop::step_id(53), 1.0),
            (chop::step_id(54), 1.0),
            (chop::step_id(55), 1.0),
            (chop::step_id(57), 1.0),
            (chop::step_id(58), 1.0),
            (chop::step_id(59), 1.0),
            (chop::step_id(60), 2.0),
            (chop::step_id(61), 2.0),
            (chop::step_id(62), 2.0),
            (chop::step_id(63), 2.0),
        ],
    ),
];

const SHIFT: &[EffectPreset] = &[
    preset(1, "Octave above", &[]),
    preset(
        2,
        "Octave below",
        &[
            (shift::SEMITONES, -12.0),
            (shift::TONE, 60.0),
            (shift::MIX, 45.0),
        ],
    ),
    preset(
        3,
        "Fifth above",
        &[(shift::SEMITONES, 7.0), (shift::MIX, 40.0)],
    ),
    preset(4, "Wide", &[(shift::SEMITONES, 0.0), (shift::SPREAD, 80.0)]),
    preset(
        5,
        "Two octaves up",
        &[
            (shift::SEMITONES, 24.0),
            (shift::TONE, 65.0),
            (shift::MIX, 25.0),
        ],
    ),
];

/// The settings of this type of effect, in the order to show them. The first is how a new one
/// starts. Empty for anything that is not an effect of this version.
pub fn effect_presets(kind: &str) -> &'static [EffectPreset] {
    match kind {
        echo::ID => ECHO,
        filter::ID => FILTER,
        utility::ID => UTILITY,
        tone::ID => TONE,
        equaliser::ID => EQUALISER,
        reverb::ID => REVERB,
        crush::ID => CRUSH,
        drive::ID => DRIVE,
        compressor::ID => COMPRESSOR,
        soften_s::ID => SOFTEN_S,
        cloud::ID => CLOUD,
        halo::ID => HALO,
        smear::ID => SMEAR,
        limiter::ID => LIMITER,
        punch::ID => PUNCH,
        chop::ID => CHOP,
        shift::ID => SHIFT,
        _ => &[],
    }
}
