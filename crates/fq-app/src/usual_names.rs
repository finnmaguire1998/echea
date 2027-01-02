//! What producers usually call the controls whose names here are plainer. The box that shows
//! while the pointer rests on one says so. Controls are found by device and permanent number,
//! so that renaming one, or its group, changes nothing here.

use fq_devices::{
    arpeggiator, cloud, compressor,
    controls::{
        FILTER_ATTACK, FILTER_DECAY, FILTER_RELEASE, FILTER_SUSTAIN, FOLLOW_PITCH, GLIDE,
        LFO_SPEED, LFO_WAVE, PRESSURE_CHANGES, SWEEP_SPEED, SWEEP_WAVE, VOLUME_ATTACK,
        VOLUME_DECAY, VOLUME_RELEASE, VOLUME_SUSTAIN, WAVE_1, WAVE_2, WAVE_3, WAVE_4,
    },
    drive, drum_kit, echo, filter, halo, limiter, reverb, sampler, synth, utility,
};
use fq_engine::device::ParameterId;

use crate::rack;

/// For the list below the notes, which is not a control of a device.
pub const LANE: &str = "Also called velocity, for loudness.";

const DIRT: &str = "Also called drive or saturation.";
const MIX: &str = "Also called mix, or wet and dry.";
const DUCKING: &str = "Also called ducking.";
/// A drum's controls are Pitch, Length, Attack, Tone, Dirt and its own, counted from 1. A kit
/// numbers them from ten times the drum's place.
const DIRT_CONTROL: u32 = 5;
/// The sampler's controls have no names in the code, only these numbers.
const OWN_PITCH: ParameterId = ParameterId(6);
const PLAY: ParameterId = ParameterId(7);

/// A device, some of its controls, and what their boxes say.
const NAMES: [(&str, &[ParameterId], &str); 31] = [
    (arpeggiator::ID, &[arpeggiator::LENGTH], "Also called gate."),
    (
        arpeggiator::ID,
        &[arpeggiator::KEEP_GOING],
        "Also called latch or hold.",
    ),
    (
        synth::ID,
        &[LFO_WAVE, LFO_SPEED, SWEEP_WAVE, SWEEP_SPEED],
        "Also called an LFO.",
    ),
    (
        synth::ID,
        &[FILTER_ATTACK, FILTER_DECAY, FILTER_SUSTAIN, FILTER_RELEASE],
        "Also called the filter envelope, or ADSR.",
    ),
    (
        synth::ID,
        &[VOLUME_ATTACK, VOLUME_DECAY, VOLUME_SUSTAIN, VOLUME_RELEASE],
        "Also called the amp envelope, or ADSR.",
    ),
    (synth::ID, &[FOLLOW_PITCH], "Also called key tracking."),
    (synth::ID, &[GLIDE], "Also called portamento."),
    (synth::ID, &[PRESSURE_CHANGES], "Also called aftertouch."),
    (
        synth::ID,
        &[WAVE_1, WAVE_2, WAVE_3, WAVE_4],
        "Also called an oscillator.",
    ),
    (sampler::ID, &[OWN_PITCH], "Also called the root note."),
    (
        sampler::ID,
        &[PLAY],
        "Also called one-shot (Hit) and gate (Hold).",
    ),
    (echo::ID, &[echo::REPEATS], "Also called feedback."),
    (echo::ID, &[echo::SIDE_TO_SIDE], "Also called ping-pong."),
    (echo::ID, &[echo::AMOUNT], MIX),
    (echo::ID, &[echo::MAKE_WAY], DUCKING),
    (reverb::ID, &[reverb::AMOUNT], MIX),
    (reverb::ID, &[reverb::LENGTH], "Also called decay."),
    (reverb::ID, &[reverb::WAIT], "Also called pre-delay."),
    (cloud::ID, &[cloud::SIZE], "Also called grain size."),
    (cloud::ID, &[cloud::AMOUNT], "Also called density."),
    (halo::ID, &[halo::LENGTH], "Also called decay."),
    (reverb::ID, &[reverb::MAKE_WAY], DUCKING),
    (drive::ID, &[drive::GROWL], "Also called feedback."),
    (
        compressor::ID,
        &[compressor::STARTS_AT],
        "Also called threshold.",
    ),
    (
        compressor::ID,
        &[compressor::STRENGTH],
        "Also called ratio.",
    ),
    (
        compressor::ID,
        &[compressor::KEEP_BASS_OUT],
        "Also called a sidechain filter.",
    ),
    (compressor::ID, &[compressor::BLEND], MIX),
    (
        compressor::ID,
        &[compressor::LEVEL],
        "Also called make-up gain.",
    ),
    (
        utility::ID,
        &[utility::FLIP],
        "Also called phase invert or polarity.",
    ),
    (limiter::ID, &[limiter::LOUDER], "Also called input gain."),
    (limiter::ID, &[limiter::RECOVER], "Also called release."),
];
const FILTER_TYPES: &str = "Also called low-pass, high-pass and band-pass.";

/// What producers usually call a control, such as "Also called feedback.". `None` if our name
/// is the usual one.
pub fn also_called(device: &str, control: ParameterId) -> Option<&'static str> {
    let ParameterId(number) = control;
    if device == drum_kit::ID {
        let is_dirt = drum_kit::place_of(control).is_some() && number % 10 == DIRT_CONTROL;
        return is_dirt.then_some(DIRT);
    }
    if rack::drum_of(device).is_some() {
        return (number == DIRT_CONTROL).then_some(DIRT);
    }
    if device == filter::ID && control == filter::TYPE {
        return Some(FILTER_TYPES);
    }
    let mut all = NAMES.iter();
    all.find(|(other, controls, _)| *other == device && controls.contains(&control))
        .map(|(.., line)| *line)
}

#[cfg(test)]
mod tests {
    use fq_devices::{
        cloud, compressor, drive, drum_kit, echo, filter, halo, limiter, one_drum, reverb, sampler,
        synth, utility,
    };

    use super::*;
    use crate::{effect_row::EFFECTS, track_list::INSTRUMENTS};

    /// Every control that has a line, as the ticket lists them: the device, the control's
    /// group, its name and what the line says. A drum's group is its name.
    fn expected() -> Vec<(&'static str, String, &'static str, &'static str)> {
        const LFO: &str = "Also called an LFO.";
        const FILTER_ENVELOPE: &str = "Also called the filter envelope, or ADSR.";
        const AMP_ENVELOPE: &str = "Also called the amp envelope, or ADSR.";
        const OSCILLATOR: &str = "Also called an oscillator.";
        const DIRT: &str = "Also called drive or saturation.";
        const MIX: &str = "Also called mix, or wet and dry.";
        let mut rows = vec![
            (synth::ID, "Movement", "Wave", LFO),
            (synth::ID, "Movement", "Speed", LFO),
            (synth::ID, "Filter sweep", "Wave", LFO),
            (synth::ID, "Filter sweep", "Speed", LFO),
        ];
        for name in ["Attack", "Decay", "Sustain", "Release"] {
            rows.push((synth::ID, "Filter shape", name, FILTER_ENVELOPE));
            rows.push((synth::ID, "Volume shape", name, AMP_ENVELOPE));
        }
        rows.extend([
            (
                synth::ID,
                "Filter",
                "Follow pitch",
                "Also called key tracking.",
            ),
            (synth::ID, "Playing", "Glide", "Also called portamento."),
            (
                synth::ID,
                "Touch",
                "Pressure changes",
                "Also called aftertouch.",
            ),
            (synth::ID, "Wave 1", "Wave", OSCILLATOR),
            (synth::ID, "Wave 2", "Wave", OSCILLATOR),
            (synth::ID, "Wave 3", "Wave", OSCILLATOR),
            (synth::ID, "Wave 4", "Wave", OSCILLATOR),
            (
                sampler::ID,
                "Pitch",
                "Own pitch",
                "Also called the root note.",
            ),
            (
                sampler::ID,
                "Playing",
                "Play",
                "Also called one-shot (Hit) and gate (Hold).",
            ),
            (arpeggiator::ID, "", "Note length", "Also called gate."),
            (
                arpeggiator::ID,
                "",
                "Keep going",
                "Also called latch or hold.",
            ),
            (echo::ID, "", "Repeats", "Also called feedback."),
            (echo::ID, "", "Side to side", "Also called ping-pong."),
            (echo::ID, "", "Amount", MIX),
            (echo::ID, "", "Make way", "Also called ducking."),
            (reverb::ID, "", "Amount", MIX),
            (reverb::ID, "", "Length", "Also called decay."),
            (reverb::ID, "", "Wait", "Also called pre-delay."),
            (cloud::ID, "", "Size", "Also called grain size."),
            (cloud::ID, "", "Amount", "Also called density."),
            (halo::ID, "", "Length", "Also called decay."),
            (reverb::ID, "", "Make way", "Also called ducking."),
            (drive::ID, "", "Growl", "Also called feedback."),
            (compressor::ID, "", "Starts at", "Also called threshold."),
            (compressor::ID, "", "Strength", "Also called ratio."),
            (
                compressor::ID,
                "",
                "Keep bass out",
                "Also called a sidechain filter.",
            ),
            (compressor::ID, "", "Blend", MIX),
            (compressor::ID, "", "Level", "Also called make-up gain."),
            (limiter::ID, "", "Louder", "Also called input gain."),
            (limiter::ID, "", "Recover", "Also called release."),
            (
                utility::ID,
                "",
                "Flip",
                "Also called phase invert or polarity.",
            ),
            (
                filter::ID,
                "",
                "Type",
                "Also called low-pass, high-pass and band-pass.",
            ),
        ]);
        let mut rows: Vec<_> = rows
            .into_iter()
            .map(|(device, group, name, line)| (device, group.to_owned(), name, line))
            .collect();
        for place in &drum_kit::PLACES {
            rows.push((drum_kit::ID, place.name.to_owned(), "Dirt", DIRT));
        }
        for (_, id) in one_drum::IDS {
            rows.push((id, String::new(), "Dirt", DIRT));
        }
        rows
    }

    fn every_device() -> Vec<&'static str> {
        let instruments = INSTRUMENTS.map(|(_, kind)| kind);
        let effects = EFFECTS.map(|(_, kind)| kind);
        let drums = one_drum::IDS.map(|(_, id)| id);
        let all = instruments.into_iter().chain(effects).chain(drums);
        let all = all.chain([arpeggiator::ID]);
        // The synth is listed by the name of its track.
        let mut all: Vec<_> = all.chain([synth::ID, sampler::ID]).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// Every row names a control that exists, so a removed one fails here, and no other
    /// control has a line.
    #[test]
    fn the_controls_in_the_table_have_their_line_and_no_other_does() {
        let mut unseen = expected();
        for kind in every_device() {
            let device = fq_devices::create(kind).expect("the app can make it");
            for parameter in &device.descriptor().parameters {
                // Only the groups that the ticket tells apart.
                let group = &parameter.group;
                let found = unseen.iter().position(|(id, in_group, name, _)| {
                    *id == kind
                        && *name == parameter.name
                        && (in_group.is_empty() || in_group == group)
                });
                let line = found.map(|place| unseen.remove(place).3);
                assert_eq!(
                    also_called(kind, parameter.id),
                    line,
                    "{kind} {group} {}",
                    parameter.name
                );
            }
        }
        assert!(unseen.is_empty(), "{unseen:?}");
    }

    #[test]
    fn a_number_that_a_device_does_not_have_has_no_line() {
        for kind in every_device().into_iter().chain(["org.example.other"]) {
            for id in [0, 99, 200] {
                assert_eq!(also_called(kind, ParameterId(id)), None, "{kind} {id}");
            }
        }
        assert_eq!(LANE, "Also called velocity, for loudness.");
    }
}
