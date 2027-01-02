use fq_media::{Audio, read};

use crate::files::{DECIMAL, WHOLE, extensible, riff, wav, wav_format, whole_numbers};

#[test]
fn an_8_bit_wav_is_read_exactly() {
    // These have no sign: silence is in the middle.
    let audio = read(&wav(8_000, 1, 8, &[0x80, 0xC0, 0x00, 0xFF])).unwrap();
    assert_eq!(audio.sample_rate, 8_000);
    assert_eq!(audio.left, [0.0, 0.5, -1.0, 127.0 / 128.0]);
    assert_eq!(audio.right, None);
}

#[test]
fn a_16_bit_wav_is_read_exactly() {
    let file = wav(44_100, 1, 16, &[0x0000, 0x4000, 0x8000, 0x7FFF]);
    let audio = read(&file).unwrap();
    assert_eq!(audio.sample_rate, 44_100);
    assert_eq!(audio.left, [0.0, 0.5, -1.0, 32_767.0 / 32_768.0]);
    assert_eq!(audio.right, None);
}

#[test]
fn a_24_bit_wav_is_read_exactly() {
    let samples = [0, 0x40_0000, 0x80_0000, 0x7F_FFFF, 1, 0xFF_FFFF];
    let audio = read(&wav(96_000, 1, 24, &samples)).unwrap();
    let full = 8_388_608.0;
    let expected = [0.0, 0.5, -1.0, 8_388_607.0 / full, 1.0 / full, -1.0 / full];
    assert_eq!(audio.sample_rate, 96_000);
    assert_eq!(audio.left, expected);
}

#[test]
fn a_32_bit_wav_is_read_exactly() {
    let samples = [0, 0x4000_0000, 0x8000_0000, 0xC000_0000, 0x0000_0100];
    let audio = read(&wav(192_000, 1, 32, &samples)).unwrap();
    assert_eq!(audio.sample_rate, 192_000);
    assert_eq!(audio.left, [0.0, 0.5, -1.0, -0.5, 1.0 / 8_388_608.0]);
}

#[test]
fn left_and_right_are_told_apart() {
    for (bits, half) in [(8, 0xC0), (16, 0x4000), (24, 0x40_0000), (32, 0x4000_0000)] {
        // Silence and the lowest number.
        let (none, low) = if bits == 8 {
            (0x80, 0)
        } else {
            (0, 1 << (bits - 1))
        };
        let audio = read(&wav(48_000, 2, bits, &[half, low, none, half])).unwrap();
        assert_eq!(audio.left, [0.5, 0.0], "{bits} bits");
        assert_eq!(audio.right, Some(vec![-1.0, 0.5]), "{bits} bits");
    }
}

fn decimals<const N: usize>(bits: u16, channels: u16, samples: &[[u8; N]]) -> Audio {
    let format = wav_format(DECIMAL, 48_000, channels, bits);
    read(&riff(&[(b"fmt ", &format), (b"data", &samples.concat())])).unwrap()
}

#[test]
fn decimals_are_read_exactly_even_above_full_level() {
    let samples = [0.0, 0.1, -1.0, 3.5];
    let audio = decimals(32, 1, &samples.map(f32::to_le_bytes));
    assert_eq!(audio.left, samples);
    let audio = decimals(64, 1, &samples.map(|s| f64::from(s).to_le_bytes()));
    assert_eq!(audio.left, samples);

    let audio = decimals(32, 2, &samples.map(f32::to_le_bytes));
    assert_eq!(audio.left, [0.0, -1.0]);
    assert_eq!(audio.right, Some(vec![0.1, 3.5]));
    let audio = decimals(64, 2, &samples.map(|s| f64::from(s).to_le_bytes()));
    assert_eq!(audio.left, [0.0, -1.0]);
    assert_eq!(audio.right, Some(vec![0.1, 3.5]));
}

#[test]
fn what_is_not_a_finite_number_becomes_silence() {
    let samples = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5];
    let audio = decimals(32, 1, &samples.map(f32::to_le_bytes));
    assert_eq!(audio.left, [0.0, 0.0, 0.0, 0.5]);
    // The last one is finite, but too large for 32 bits.
    let samples = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300];
    let audio = decimals(64, 1, &samples.map(f64::to_le_bytes));
    assert_eq!(audio.left, [0.0; 4]);
}

#[test]
fn the_extensible_form_is_the_same_sound() {
    for (kind, bits) in [
        (WHOLE, 8),
        (WHOLE, 16),
        (WHOLE, 24),
        (WHOLE, 32),
        (DECIMAL, 32),
        (DECIMAL, 64),
    ] {
        // 48 bytes make a whole number of frames of every size here.
        let data: Vec<u8> = (0..48).collect();
        for channels in [1, 2] {
            let plain = wav_format(kind, 48_000, channels, bits);
            let plain = read(&riff(&[(b"fmt ", &plain), (b"data", &data)])).unwrap();
            let longer = extensible(kind, 48_000, channels, bits);
            let longer = read(&riff(&[(b"fmt ", &longer), (b"data", &data)])).unwrap();
            assert_eq!(longer, plain, "kind {kind}, {bits} bits");
        }
    }
}

#[test]
fn other_parts_are_skipped_in_any_order() {
    let format = wav_format(WHOLE, 48_000, 1, 8);
    // Three bytes, so a spare one follows.
    let sound = [0xC0, 0x80, 0x00];
    let expected = [0.5, 0.0, -1.0];
    let file = riff(&[
        (b"LIST", b"odd"),
        (b"fmt ", &format),
        (b"junk", b""),
        (b"data", &sound),
        (b"id3 ", b"name"),
    ]);
    assert_eq!(read(&file).unwrap().left, expected);
    let file = riff(&[(b"data", &sound), (b"LIST", b"odd"), (b"fmt ", &format)]);
    assert_eq!(read(&file).unwrap().left, expected);
}

/// Where the length of the sound is, in a file from `wav`.
const LENGTH: std::ops::Range<usize> = 40..44;

#[test]
fn a_length_that_is_too_large_gives_what_is_there() {
    let mut file = wav(48_000, 1, 16, &[0x4000, 0x8000]);
    for length in [5, 1_000, u32::MAX - 1, u32::MAX] {
        file[LENGTH].copy_from_slice(&length.to_le_bytes());
        assert_eq!(read(&file).unwrap().left, [0.5, -1.0], "{length}");
    }
}

#[test]
fn a_length_that_was_never_filled_in_gives_what_is_there() {
    let mut file = wav(48_000, 1, 16, &[0x4000, 0x8000]);
    file[LENGTH].fill(0);
    // What recorders leave for the whole file: nothing, everything, or just the start.
    for whole in [0, u32::MAX, 36] {
        file[4..8].copy_from_slice(&whole.to_le_bytes());
        assert_eq!(read(&file).unwrap().left, [0.5, -1.0], "{whole}");
    }
}

#[test]
fn half_a_sample_at_the_end_is_left_out() {
    let format = wav_format(WHOLE, 48_000, 2, 16);
    let mut sound = whole_numbers(16, &[0x4000, 0x8000]);
    // One more for the left, but only half of the one for the right.
    sound.extend([0, 0x40, 0]);
    let audio = read(&riff(&[(b"fmt ", &format), (b"data", &sound)])).unwrap();
    assert_eq!(audio.left, [0.5]);
    assert_eq!(audio.right, Some(vec![-1.0]));
}

#[test]
fn the_form_for_long_files_is_the_same_sound() {
    let mut file = wav(48_000, 1, 24, &[0, 0x40_0000, 0x80_0000]);
    let ordinary = read(&file).unwrap();
    // The real lengths are in a part of their own, and these only say so.
    file[..8].copy_from_slice(b"RF64\xFF\xFF\xFF\xFF");
    // Three samples and a spare byte.
    let length = file.len() - 10 - 4;
    assert_eq!(file[length - 4..length], *b"data");
    file[length..length + 4].fill(0xFF);
    assert_eq!(read(&file).unwrap(), ordinary);
}
