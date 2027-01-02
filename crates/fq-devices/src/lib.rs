//! Built-in instruments and effects. They also build for WebAssembly.

pub mod arpeggiator;
pub mod click;
pub mod cloud;
pub mod compressor;
pub mod controls;
pub mod crush;
pub mod drive;
pub mod drum;
pub mod drum_kit;
pub mod echo;
mod effect;
pub mod effect_presets;
pub mod equaliser;
pub mod filter;
pub mod halo;
mod level;
pub mod limiter;
mod lines;
pub mod make_way;
pub mod metal;
pub mod motion;
pub mod one_drum;
mod percussion;
pub mod phrases;
pub mod presets;
pub mod pulse;
pub mod recorded;
pub mod reverb;
pub mod sampler;
pub mod silent;
pub mod smear;
pub mod soften_s;
pub mod sound_track;
pub mod synth;
mod timed;
pub mod tone;
pub mod utility;
pub mod voices;

use fq_engine::device::Device;

/// A device of this type, or `None` if this version has none. Not for the audio thread.
pub fn create(kind: &str) -> Option<Box<dyn Device>> {
    Some(match kind {
        synth::ID => Box::new(synth::Synth::new()),
        drum_kit::ID => Box::new(drum_kit::DrumKit::new()),
        sampler::ID => Box::new(sampler::Sampler::new()),
        recorded::ID => Box::new(recorded::Recorded::new()),
        sound_track::ID => Box::new(sound_track::SoundTrack::new()),
        echo::ID => Box::new(echo::Echo::new()),
        filter::ID => Box::new(filter::Filter::new()),
        utility::ID => Box::new(utility::Utility::new()),
        tone::ID => Box::new(tone::Tone::new()),
        equaliser::ID => Box::new(equaliser::Equaliser::new()),
        drive::ID => Box::new(drive::Drive::new()),
        compressor::ID => Box::new(compressor::Compressor::new()),
        soften_s::ID => Box::new(soften_s::SoftenS::new()),
        limiter::ID => Box::new(limiter::Limiter::new()),
        reverb::ID => Box::new(reverb::Reverb::new()),
        crush::ID => Box::new(crush::Crush::new()),
        cloud::ID => Box::new(cloud::Cloud::new()),
        halo::ID => Box::new(halo::Halo::new()),
        smear::ID => Box::new(smear::Smear::new()),
        motion::ID => Box::new(motion::Motion::new()),
        pulse::ID => Box::new(pulse::Pulse::new()),
        metal::ID => Box::new(metal::Metal::new()),
        arpeggiator::ID => Box::new(arpeggiator::Arpeggiator::new()),
        _ => Box::new(one_drum::OneDrum::with_id(kind)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_id_makes_its_own_device() {
        for id in [
            synth::ID,
            drum_kit::ID,
            sampler::ID,
            recorded::ID,
            sound_track::ID,
            echo::ID,
            filter::ID,
            utility::ID,
            tone::ID,
            equaliser::ID,
            drive::ID,
            compressor::ID,
            soften_s::ID,
            limiter::ID,
            reverb::ID,
            crush::ID,
            cloud::ID,
            halo::ID,
            smear::ID,
            arpeggiator::ID,
            motion::ID,
            pulse::ID,
            metal::ID,
        ] {
            let device = create(id).unwrap_or_else(|| panic!("{id} makes nothing"));
            assert_eq!(device.descriptor().id, id);
        }
        for (_, id) in one_drum::IDS {
            assert_eq!(create(id).unwrap().descriptor().id, id);
        }
    }

    #[test]
    fn an_unknown_id_makes_nothing() {
        for id in ["", "freequency.organ", "freequency.synth ", "Echea.Synth"] {
            assert!(create(id).is_none(), "{id:?}");
        }
    }
}
