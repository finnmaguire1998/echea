//! The ready-made settings that come with the effects. Every effect has them.
//!
//! They are original work, released under CC0 1.0: anyone may use them for
//! anything, without asking.

use fq_engine::device::ParameterId;

use crate::equaliser::{self, frequency, gain, on, shape, width};
use crate::presets::PresetId;
use crate::{
    cloud, compressor, crush, drive, echo, filter, halo, limiter, metal, motion, pulse, reverb,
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

const MOTION: &[EffectPreset] = &[
    preset(1, "Soft chorus", &[]),
    preset(
        2,
        "Thick ensemble",
        &[(motion::MODE, motion::ENSEMBLE), (motion::DEPTH, 60.0)],
    ),
    preset(
        3,
        "Gentle vibrato",
        &[
            (motion::MODE, motion::VIBRATO),
            (motion::SPEED, 5.0),
            (motion::DEPTH, 25.0),
            (motion::MIX, 100.0),
        ],
    ),
    preset(
        4,
        "Jet flanger",
        &[
            (motion::MODE, motion::FLANGER),
            (motion::SPEED, 0.15),
            (motion::DEPTH, 90.0),
            (motion::FEEDBACK, 70.0),
        ],
    ),
    preset(
        5,
        "Slow phaser",
        &[
            (motion::MODE, motion::PHASER),
            (motion::SPEED, 0.25),
            (motion::DEPTH, 80.0),
            (motion::FEEDBACK, 45.0),
        ],
    ),
];

const PULSE: &[EffectPreset] = &[
    preset(1, "Gentle throb", &[]),
    preset(
        2,
        "Slow drift",
        &[
            (pulse::WHAT, pulse::SIDE_TO_SIDE),
            (pulse::TIME, 16.0),
            (pulse::DEPTH, 60.0),
        ],
    ),
    preset(
        3,
        "Hard chop",
        &[
            (pulse::TIME, 3.0),
            (pulse::DEPTH, 100.0),
            (pulse::SHAPE, 100.0),
        ],
    ),
    preset(
        4,
        "Pumping",
        &[(pulse::TIME, 9.0), (pulse::DEPTH, 85.0), (pulse::PUMP, 1.0)],
    ),
    preset(
        5,
        "Nervous flutter",
        &[
            (pulse::TIME, 0.0),
            (pulse::SPEED, 9.0),
            (pulse::DEPTH, 40.0),
        ],
    ),
    preset(
        6,
        "Wandering hat",
        &[
            (pulse::WHAT, pulse::SIDE_TO_SIDE),
            (pulse::TIME, 15.0),
            (pulse::DEPTH, 70.0),
            (pulse::KEEP_HITS, 1.0),
        ],
    ),
];

const METAL: &[EffectPreset] = &[
    preset(1, "Robot voice", &[]),
    preset(2, "Bell", &[(metal::PITCH, 587.33), (metal::MIX, 70.0)]),
    preset(
        3,
        "Follow along",
        &[(metal::FOLLOW, 1.0), (metal::MIX, 60.0)],
    ),
    preset(
        4,
        "Slow detune",
        &[
            (metal::WHAT, metal::SHIFT),
            (metal::PITCH, 1.5),
            (metal::WIDTH, 60.0),
            (metal::MIX, 50.0),
        ],
    ),
    preset(
        5,
        "Climbing echoes",
        &[
            (metal::WHAT, metal::SHIFT),
            (metal::PITCH, 70.0),
            (metal::ECHO, 60.0),
            (metal::MIX, 45.0),
        ],
    ),
    preset(
        6,
        "Falling echoes",
        &[
            (metal::WHAT, metal::SHIFT),
            (metal::PITCH, 45.0),
            (metal::DOWN, 1.0),
            (metal::ECHO, 65.0),
            (metal::ECHO_TIME, 380.0),
            (metal::MIX, 45.0),
        ],
    ),
    preset(
        7,
        "Broken receiver",
        &[
            (metal::PITCH, 900.0),
            (metal::DRIFT, 45.0),
            (metal::DRIFT_SPEED, 2.0),
        ],
    ),
    preset(
        8,
        "Wide shimmer",
        &[
            (metal::WHAT, metal::SHIFT),
            (metal::PITCH, 5.0),
            (metal::WIDTH, 100.0),
            (metal::ECHO, 40.0),
            (metal::ECHO_TIME, 60.0),
            (metal::MIX, 40.0),
        ],
    ),
];

const LIMITER: &[EffectPreset] = &[
    preset(1, "Catch peaks", &[]),
    preset(2, "Gentle", &[(limiter::LOUDER, 4.0)]),
    preset(3, "Loud", &[(limiter::LOUDER, 8.0)]),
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
        motion::ID => MOTION,
        pulse::ID => PULSE,
        metal::ID => METAL,
        _ => &[],
    }
}
