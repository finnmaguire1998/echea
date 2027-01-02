use std::ops::Range;

use fq_media::{LongAudio, MOST_FRAMES, MOST_LONG_FRAMES, Overview, Refused, Samples};
use fq_media::{read, read_long};

use crate::files::{WHOLE, riff, wav_format};

/// Numbers that look like noise, and are the same each time.
fn noise(count: usize) -> Vec<i32> {
    let mut state = 0x2545_F491_u32;
    let next = |_| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as i32
    };
    (0..count).map(next).collect()
}

fn wav(sample_rate: u32, channels: u16, bits: u16, sound: &[u8]) -> Vec<u8> {
    let format = wav_format(WHOLE, sample_rate, channels, bits);
    riff(&[(b"fmt ", &format), (b"data", sound)])
}

fn whole(samples: &Samples) -> &[i16] {
    match samples {
        Samples::Whole(samples) => samples,
        Samples::Decimal(_) => panic!("it takes twice the memory"),
    }
}

#[test]
fn sixteen_bits_stay_sixteen_bits() {
    let samples: Vec<_> = noise(2_000).iter().map(|n| (n >> 16) as i16).collect();
    let bytes: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let sound = read_long(&wav(48_000, 2, 16, &bytes)).unwrap();
    assert_eq!(sound.sample_rate, 48_000);
    let left: Vec<_> = samples.iter().step_by(2).copied().collect();
    let right: Vec<_> = samples.iter().skip(1).step_by(2).copied().collect();
    assert_eq!(whole(&sound.left), left);
    assert_eq!(whole(sound.right.as_ref().unwrap()), right);
}

#[test]
fn a_long_sound_has_the_same_samples_as_a_short_one() {
    for bits in [8, 16, 24, 32] {
        for channels in [1, 2] {
            let count = 1_200 * usize::from(bits / 8);
            let bytes: Vec<_> = noise(count).iter().map(|n| (n >> 24) as u8).collect();
            let file = wav(44_100, channels, bits, &bytes);
            let (short, long) = (read(&file).unwrap(), read_long(&file).unwrap());
            assert_eq!(long.left.into_decimals(), short.left, "{bits} bits");
            let right = long.right.map(Samples::into_decimals);
            assert_eq!(right, short.right, "{bits} bits");
        }
    }
}

#[test]
fn a_sound_takes_no_more_memory_than_it_needs() {
    // 24 bits, of which only 16 are used, and the same on both sides.
    let bytes: Vec<_> = noise(500)
        .iter()
        .flat_map(|n| {
            let [.., a, b] = n.to_le_bytes();
            [0, a, b, 0, a, b]
        })
        .collect();
    let sound = read_long(&wav(48_000, 2, 24, &bytes)).unwrap();
    assert_eq!(whole(&sound.left).len(), 500);
    assert_eq!(sound.right, None);
    // One that needs all 24 on one side keeps them on both.
    let mut bytes = bytes;
    bytes[3] = 1;
    let sound = read_long(&wav(48_000, 2, 24, &bytes)).unwrap();
    assert!(matches!(sound.left, Samples::Decimal(_)));
    assert!(matches!(sound.right, Some(Samples::Decimal(_))));
}

#[test]
fn a_long_sound_can_have_ten_minutes() {
    let file = |frames: usize| {
        let format = wav_format(WHOLE, 48_000, 1, 8);
        riff(&[(b"fmt ", &format), (b"data", &vec![0x80; frames])])
    };
    let longest = file(MOST_LONG_FRAMES);
    assert_eq!(read_long(&longest).unwrap().left.len(), 600 * 48_000);
    let too_long = Refused::TooLong {
        seconds: 600,
        most: 300,
    };
    assert_eq!(read(&longest).unwrap_err(), too_long);
    let too_long = Refused::TooLong {
        seconds: 601,
        most: 600,
    };
    assert_eq!(
        read_long(&file(MOST_LONG_FRAMES + 1)).unwrap_err(),
        too_long
    );
    const { assert!(MOST_LONG_FRAMES == 2 * MOST_FRAMES) };
}

/// The same, one sample at a time.
fn slowly(sound: &LongAudio, part: Range<usize>) -> (f32, f32) {
    let left = sound.left.clone().into_decimals();
    let right = sound.right.clone().map(Samples::into_decimals);
    let sides = left[part.clone()]
        .iter()
        .chain(right.iter().flat_map(|right| &right[part.clone()]));
    sides.fold((f32::MAX, f32::MIN), |(low, high), sample| {
        (low.min(*sample), high.max(*sample))
    })
}

#[test]
fn an_overview_shows_the_lowest_and_the_highest_sample() {
    // It gets louder, so that each part has other edges.
    let count = 300_000;
    let side = |sign: f32| -> Vec<f32> {
        let noise = noise(count).into_iter().enumerate();
        let sample = |(i, n): (usize, i32)| {
            let wave = n as f32 / 2_147_483_648.0;
            // One side goes higher, the other lower.
            sign * wave.abs() * i as f32 / count as f32
        };
        noise.map(sample).collect()
    };
    let sound = LongAudio {
        sample_rate: 48_000,
        left: side(1.0).into(),
        right: Some(side(-0.5).into()),
    };
    let overview = Overview::new(&sound);
    assert_eq!(overview.frames(), count);
    for part in [
        0..256,
        256..4_096,
        0..count,
        4_096..65_536,
        1_024..count,
        70_144..270_080,
    ] {
        let (low, high) = overview.edges(part.clone()).unwrap();
        let (least, most) = slowly(&sound, part.clone());
        assert!((low - least).abs() < 1e-4, "{part:?}: {low} {least}");
        assert!((high - most).abs() < 1e-4, "{part:?}: {high} {most}");
    }
    // A part that no step fits exactly shows at least what is in it.
    let (low, high) = overview.edges(1_000..1_010).unwrap();
    let (least, most) = slowly(&sound, 1_000..1_010);
    assert!(low <= least && high >= most);
    assert_eq!(overview.edges(count..count + 5), None);
    assert_eq!(overview.edges(5..5), None);
    assert!(overview.edges(count - 1..usize::MAX).is_some());
}

#[test]
fn an_overview_keeps_full_level_within_1() {
    let sound = LongAudio {
        sample_rate: 48_000,
        left: vec![i16::MIN, i16::MAX].into(),
        right: None,
    };
    let (low, high) = Overview::new(&sound).edges(0..2).unwrap();
    assert_eq!(low, -1.0);
    assert!((0.9999..=1.0).contains(&high), "{high}");
}
