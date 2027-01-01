use fq_media::read;

use crate::files::{
    DECIMAL, aifc, aiff, aiff_format, aiff_sound, form, largest_first, riff, wav, wav_format,
    whole_numbers,
};

/// Silence, half, the lowest and the highest number, then some with every byte different.
fn whole_samples(bits: u16) -> [u32; 6] {
    let lowest = 1 << (bits - 1);
    let other = 0x1234_5678 >> (32 - bits);
    [0, lowest / 2, lowest, lowest - 1, other, !other]
}

#[test]
fn an_aiff_is_the_same_as_a_wav() {
    for bits in [8, 16, 24, 32] {
        let samples = whole_samples(bits);
        // 8 bits have no sign in a WAV: they are higher by 128.
        let in_wav = samples.map(|s| if bits == 8 { s ^ 0x80 } else { s });
        for channels in [1, 2] {
            for rate in [8_000, 11_025, 44_100, 48_000, 192_000] {
                let audio = read(&aiff(rate, channels, bits, &samples)).unwrap();
                assert_eq!(audio.sample_rate, rate);
                assert_eq!(audio.left[..1], [0.0]);
                assert_eq!(audio.right.is_some(), channels == 2);
                let same = read(&wav(rate, channels, bits, &in_wav)).unwrap();
                assert_eq!(audio, same, "{bits} bits, {channels} channels");
            }
        }
    }
}

#[test]
fn an_8_bit_aiff_has_a_sign() {
    let audio = read(&aiff(44_100, 1, 8, &[0, 0x40, 0x80, 0x7F])).unwrap();
    assert_eq!(audio.left, [0.0, 0.5, -1.0, 127.0 / 128.0]);
}

#[test]
fn an_aifc_holds_whole_numbers_in_both_orders() {
    for bits in [8, 16, 24, 32] {
        let samples = whole_samples(bits);
        let small = whole_numbers(bits, &samples);
        let large = largest_first(bits, &small);
        for channels in [1, 2] {
            let expected = read(&aiff(48_000, channels, bits, &samples)).unwrap();
            for (kind, sound) in [(b"NONE", &large), (b"twos", &large), (b"sowt", &small)] {
                let audio = read(&aifc(kind, 48_000, channels, bits, sound)).unwrap();
                assert_eq!(audio, expected, "{bits} bits, {channels} channels");
            }
        }
    }
}

#[test]
fn an_aifc_from_a_mac_names_the_size_of_its_numbers() {
    for (kind, bits) in [(b"in24", 24), (b"in32", 32)] {
        let samples = whole_samples(bits);
        let sound = largest_first(bits, &whole_numbers(bits, &samples));
        for channels in [1, 2] {
            let expected = read(&aiff(48_000, channels, bits, &samples)).unwrap();
            let audio = read(&aifc(kind, 48_000, channels, bits, &sound)).unwrap();
            assert_eq!(audio, expected, "{bits} bits, {channels} channels");
        }
    }
}

#[test]
fn an_aifc_holds_decimals() {
    let samples = [0.0, 0.1, -1.0, 3.5, f32::NAN, f32::INFINITY];
    let short = samples.map(f32::to_le_bytes).concat();
    let long = samples.map(|s| f64::from(s).to_le_bytes()).concat();
    for (kinds, bits, sound) in [
        ([b"fl32", b"FL32"], 32, short),
        ([b"fl64", b"FL64"], 64, long),
    ] {
        for channels in [1, 2] {
            let format = wav_format(DECIMAL, 48_000, channels, bits);
            let expected = read(&riff(&[(b"fmt ", &format), (b"data", &sound)])).unwrap();
            for kind in kinds {
                let sound = largest_first(bits, &sound);
                let audio = read(&aifc(kind, 48_000, channels, bits, &sound)).unwrap();
                assert_eq!(audio, expected);
            }
        }
    }
}

#[test]
fn a_sample_rate_that_is_not_whole_is_rounded() {
    let mut file = aiff(44_100, 1, 16, &[0]);
    // The last of the 64 digits that matter here are worth less than one.
    let rate = 12 + 8 + 8 + 2..12 + 8 + 8 + 10;
    let digits = u64::from_be_bytes(file[rate.clone()].try_into().unwrap());
    let one = 1_u64 << (63 - 44_100_u32.ilog2());
    for (added, expected) in [(one / 4, 44_100), (one / 2, 44_101), (one / 4 * 3, 44_101)] {
        file[rate.clone()].copy_from_slice(&(digits + added).to_be_bytes());
        assert_eq!(read(&file).unwrap().sample_rate, expected);
    }
}

#[test]
fn other_parts_are_skipped_in_any_order() {
    let format = aiff_format(48_000, 1, 8, 3);
    let sound = aiff_sound(&[0x40, 0, 0x80]);
    let expected = [0.5, 0.0, -1.0];
    let file = form(
        b"AIFF",
        &[
            (b"NAME", b"odd"),
            (b"COMM", &format),
            (b"SSND", &sound),
            (b"ANNO", b"note"),
        ],
    );
    assert_eq!(read(&file).unwrap().left, expected);
    let file = form(
        b"AIFF",
        &[(b"SSND", &sound), (b"NAME", b"odd"), (b"COMM", &format)],
    );
    assert_eq!(read(&file).unwrap().left, expected);
}

#[test]
fn the_sound_may_start_later_and_end_earlier() {
    let format = aiff_format(48_000, 1, 8, 2);
    // It starts after three more bytes, and one more follows its two samples.
    let sound = [0, 0, 0, 3, 0, 0, 0, 0, 1, 1, 1, 0x40, 0x80, 1];
    let file = form(b"AIFF", &[(b"COMM", &format), (b"SSND", &sound)]);
    assert_eq!(read(&file).unwrap().left, [0.5, -1.0]);
}

#[test]
fn wrong_lengths_give_what_is_there() {
    let good = aiff(48_000, 1, 16, &[0x4000, 0x8000]);
    // The parts are the format, of 18 bytes, and then the sound.
    let frames = 22..26;
    let length = 42..46;
    let mut file = good.clone();
    for (says_frames, says_length) in [(1_000, 5_000), (u32::MAX, u32::MAX)] {
        file[frames.clone()].copy_from_slice(&says_frames.to_be_bytes());
        file[length.clone()].copy_from_slice(&says_length.to_be_bytes());
        assert_eq!(read(&file).unwrap().left, [0.5, -1.0]);
    }
    // Never filled in: nothing, or just the two numbers before the sound.
    file[frames].fill(0);
    for says_length in [0, 8_u32] {
        file[length.clone()].copy_from_slice(&says_length.to_be_bytes());
        for whole in [0, u32::MAX, 38 + says_length] {
            file[4..8].copy_from_slice(&whole.to_be_bytes());
            assert_eq!(read(&file).unwrap().left, [0.5, -1.0], "{whole}");
        }
    }
}

#[test]
fn half_a_sample_at_the_end_is_left_out() {
    let format = aiff_format(48_000, 2, 16, 2);
    let sound = aiff_sound(&[0x40, 0, 0x80, 0, 0x40, 0, 0x40]);
    let audio = read(&form(b"AIFF", &[(b"COMM", &format), (b"SSND", &sound)])).unwrap();
    assert_eq!(audio.left, [0.5]);
    assert_eq!(audio.right, Some(vec![-1.0]));
}

#[test]
fn an_aiff_never_names_a_way_of_storing() {
    let mut format = aiff_format(48_000, 1, 16, 1);
    format.extend(b"fl32");
    let sound = aiff_sound(&[0x40, 0]);
    let file = form(b"AIFF", &[(b"COMM", &format), (b"SSND", &sound)]);
    assert_eq!(read(&file).unwrap().left, [0.5]);
}
