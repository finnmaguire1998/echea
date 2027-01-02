//! Each way of listening is about as loud as Normal, apart from Quiet, which is meant not
//! to be. Measured here as "Check the song" measures loudness.

use fq_dsp::loudness::Loudness;
use fq_engine::channel::MainOutput;
use fq_engine::listen::Listening;
use fq_engine::plan::{Node, Stereo, StereoMut};

const RATE: u32 = 48_000;

/// Noise with as much in each octave as in the next, which is roughly how music is spread.
fn pink(frames: usize) -> Vec<f32> {
    let mut state = 7_u32;
    let mut rows = [0.0_f32; 3];
    (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let white = state as f32 / u32::MAX as f32 * 2.0 - 1.0;
            rows[0] = 0.99765 * rows[0] + white * 0.099046;
            rows[1] = 0.963 * rows[1] + white * 0.296_516_4;
            rows[2] = 0.57 * rows[2] + white * 1.052_691_3;
            (rows[0] + rows[1] + rows[2] + white * 0.1848) * 0.05
        })
        .collect()
}

/// How loud the noise is when listened to like this, in LUFS.
fn loudness(listening: Listening) -> f32 {
    let (mut main, controls) = MainOutput::new(RATE.into(), 1.0);
    controls.set_listening(listening);
    let noise = pink(RATE as usize * 8);
    let mut meter = Loudness::new(RATE as f32);
    for (place, block) in noise.chunks(512).enumerate() {
        let mut out = [vec![0.0; block.len()], vec![0.0; block.len()]];
        let input = Stereo {
            left: block,
            right: block,
        };
        let [left, right] = &mut out;
        main.process(&[input], StereoMut { left, right });
        // The change from Normal is over by then.
        if place > 8 {
            meter.add(left, right);
        }
    }
    meter.whole().unwrap()
}

#[test]
fn every_choice_but_quiet_is_about_as_loud_as_normal() {
    let normal = loudness(Listening::Normal);
    for listening in Listening::ALL {
        let off = loudness(listening) - normal;
        match listening {
            Listening::Quiet => assert!((off + 24.0).abs() < 0.5, "{off}"),
            _ => assert!(off.abs() < 0.5, "{listening:?} is off by {off} LU"),
        }
    }
}
