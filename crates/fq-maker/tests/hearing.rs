//! Listens to tones that are worked out here.

use std::f64::consts::{PI, TAU};

use fq_maker::{Heard, Named, Placed, hear, place};
use fq_media::{Audio, Refused};

const RATE: u32 = 48_000;

fn hertz(key: f64) -> f64 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

fn mono(sample_rate: u32, samples: impl Iterator<Item = f64>) -> Audio {
    Audio {
        sample_rate,
        left: samples.map(|sample| sample as f32).collect(),
        right: None,
    }
}

/// The harmonics of a tone, from the fundamental up.
type Harmonics = fn(usize) -> f64;
const SINE: Harmonics = |n| if n == 1 { 1.0 } else { 0.0 };
const SAW: Harmonics = |n| 1.0 / n as f64;
const SQUARE: Harmonics = |n| if n % 2 == 1 { 1.0 / n as f64 } else { 0.0 };
/// The second harmonic is the strongest, as in many low notes.
const HOLLOW: Harmonics = |n| {
    [0.0, 0.3, 1.0, 0.6, 0.4, 0.2, 0.1]
        .get(n)
        .copied()
        .unwrap_or(0.0)
};

fn tone(sample_rate: u32, key: f64, seconds: f64, harmonics: Harmonics) -> Audio {
    let (rate, hertz) = (f64::from(sample_rate), hertz(key));
    let sizes: Vec<_> = (1..=40)
        .take_while(|n| *n as f64 * hertz < rate / 2.0)
        .map(|n| (n as f64, harmonics(n)))
        .filter(|(_, size)| *size != 0.0)
        .collect();
    let sample = |i: usize| {
        let turns = hertz * i as f64 / rate;
        let sum: f64 = sizes
            .iter()
            .map(|(n, size)| size * (TAU * n * turns).sin())
            .sum();
        0.2 * sum
    };
    mono(sample_rate, (0..(seconds * rate) as usize).map(sample))
}

fn noise(seed: u32) -> impl Iterator<Item = f64> {
    std::iter::successors(Some(seed), |x| {
        let x = x ^ (x << 13);
        let x = x ^ (x >> 17);
        Some(x ^ (x << 5))
    })
    .map(|x| f64::from(x) / f64::from(u32::MAX) * 2.0 - 1.0)
}

/// How far what was heard is from a key with a fraction, in cents.
fn off(heard: &Heard, key: f64) -> f64 {
    (f64::from(heard.key) - key) * 100.0 + f64::from(heard.cents)
}

/// Listens to a tone on every key of a piano, in tune and out of tune both ways.
fn listen_to_every_key(harmonics: Harmonics) {
    let mut worst = 0.0_f64;
    for key in 21..=108 {
        let pitch = f64::from(key) + [0.0, 0.31, -0.42][key as usize % 3];
        let heard = hear(&tone(RATE, pitch, 1.2, harmonics)).unwrap();
        assert_eq!(i32::from(heard.key), key, "{pitch} {heard:?}");
        assert!(heard.clear, "{pitch} {heard:?}");
        worst = worst.max(off(&heard, pitch).abs());
    }
    println!("at most {worst:.2} cents out");
    assert!(worst <= 3.0, "{worst}");
}

#[test]
fn every_key_is_found_within_3_cents_for_a_pure_tone() {
    listen_to_every_key(SINE);
}

#[test]
fn every_key_is_found_within_3_cents_for_a_saw() {
    listen_to_every_key(SAW);
}

#[test]
fn every_key_is_found_within_3_cents_for_a_square() {
    listen_to_every_key(SQUARE);
}

#[test]
fn every_key_is_found_within_3_cents_for_a_weak_fundamental() {
    listen_to_every_key(HOLLOW);
}

#[test]
fn any_sample_rate_and_short_notes_work() {
    for rate in [8_000, 22_050, 44_100, 96_000, 192_000] {
        for key in [33.0, 60.0, 84.0] {
            let heard = hear(&tone(rate, key, 0.4, SAW)).unwrap();
            assert!(
                heard.clear && off(&heard, key).abs() < 5.0,
                "{rate} {key} {heard:?}"
            );
        }
    }
}

#[test]
fn a_note_that_fades_is_found_under_hiss_and_off_the_centre_line() {
    let rate = f64::from(RATE);
    for key in [28.0, 45.0, 67.0, 90.0] {
        let note = tone(RATE, key, 3.0, SAW);
        let samples = note.left.iter().zip(noise(7)).enumerate();
        let sound = mono(
            RATE,
            samples.map(|(i, (sample, hiss))| {
                f64::from(*sample) * (-3.0 * i as f64 / rate).exp() + 0.002 * hiss + 0.1
            }),
        );
        let heard = hear(&sound).unwrap();
        assert!(
            heard.clear && off(&heard, key).abs() < 3.0,
            "{key} {heard:?}"
        );
    }
}

#[test]
fn sides_that_are_opposite_do_not_cancel_out() {
    let mut sound = tone(RATE, 50.0, 1.0, SAW);
    sound.right = Some(sound.left.iter().map(|sample| -sample).collect());
    let heard = hear(&sound).unwrap();
    assert!(heard.clear && heard.key == 50, "{heard:?}");
}

#[test]
fn the_silence_around_a_sound_is_left_out_with_or_without_hiss() {
    let tone = tone(RATE, 57.0, 1.0, SAW).left;
    for hiss in [0.0, 0.0005] {
        let quiet = |count| std::iter::repeat_n(0.0, count);
        let sound = tone.iter().map(|s| f64::from(*s));
        let sound = quiet(24_000).chain(sound).chain(quiet(30_000));
        let sound = sound
            .zip(noise(3))
            .map(|(sample, noise)| sample + hiss * noise);
        let heard = hear(&mono(RATE, sound)).unwrap();
        let (start, end) = (heard.sound.start, heard.sound.end);
        // Within 15 ms, and never cut off.
        assert!((23_280..=24_000).contains(&start), "{hiss} {start}");
        assert!((72_000..=72_720).contains(&end), "{hiss} {end}");
        assert!(heard.clear && heard.key == 57);
    }
    // A steady sound that fills its file stays whole.
    let heard = hear(&mono(RATE, tone.iter().map(|s| f64::from(*s)))).unwrap();
    assert_eq!(heard.sound, 0..48_000);
}

#[test]
fn loudness_is_that_of_the_loudest_part() {
    let sine =
        |size: f64| (0..RATE).map(move |i| size * (TAU * 500.0 * f64::from(i) / 48_000.0).sin());
    let loudness = |size| hear(&mono(RATE, sine(size))).unwrap().loudness_db;
    assert!((loudness(1.0) - -3.01).abs() < 0.05);
    assert!((loudness(0.1) - -23.01).abs() < 0.05);
    let fades = sine(1.0)
        .enumerate()
        .map(|(i, s)| if i < 20_000 { s } else { s * 0.01 });
    assert!((hear(&mono(RATE, fades)).unwrap().loudness_db - -3.01).abs() < 0.05);
}

#[test]
fn silence_is_refused() {
    let sounds = [
        mono(RATE, std::iter::empty()),
        mono(RATE, std::iter::repeat_n(0.0, 48_000)),
        // Away from the centre line, but still.
        mono(RATE, std::iter::repeat_n(0.5, 48_000)),
        mono(RATE, noise(1).take(48_000).map(|n| n * 0.000_05)),
        mono(RATE, std::iter::repeat_n(f64::NAN, 48_000)),
    ];
    for sound in sounds {
        assert_eq!(hear(&sound), Err(Refused::Empty));
    }
}

#[test]
fn noise_and_very_short_sounds_are_not_clear() {
    for seed in 1..=40 {
        for seconds in [0.1, 0.5, 2.0] {
            let count = (seconds * f64::from(RATE)) as usize;
            let heard = hear(&mono(RATE, noise(seed).take(count).map(|n| n * 0.5))).unwrap();
            assert!(!heard.clear, "{seed} {seconds} {heard:?}");
        }
    }
    for count in [1, 2, 3, 5, 100, 1_000] {
        let mut sound = tone(RATE, 90.0, 1.0, SAW);
        sound.left.truncate(count);
        sound.left[0] = 0.5;
        if let Ok(heard) = hear(&sound) {
            assert!(!heard.clear, "{count} {heard:?}");
        }
    }
}

#[test]
fn odd_sounds_do_no_harm() {
    let values = [
        f32::MAX,
        f32::MIN,
        f32::NAN,
        f32::INFINITY,
        1e-40,
        0.3,
        -0.2,
    ];
    for sample_rate in [0, 1, 99, 1_000, RATE, u32::MAX] {
        for count in [1, 4, 777, 20_000] {
            let left: Vec<f32> = values.iter().copied().cycle().take(count).collect();
            // A side that is too short.
            let right = Some(left[count / 3..].to_vec());
            let sound = Audio {
                sample_rate,
                left,
                right,
            };
            if let Ok(heard) = hear(&sound) {
                assert!(heard.key <= 127 && heard.cents.abs() <= 51.0, "{heard:?}");
                assert!(heard.sound.end <= count);
            }
        }
    }
}

#[test]
fn a_damaged_file_is_refused_or_heard_but_never_a_crash() {
    let tone = tone(8_000, 60.0, 0.3, SAW);
    let data: Vec<u8> = tone
        .left
        .iter()
        .flat_map(|s| ((s * 32_767.0) as i16).to_le_bytes())
        .collect();
    let mut file = b"RIFF".to_vec();
    file.extend((data.len() as u32 + 36).to_le_bytes());
    file.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    file.extend(8_000_u32.to_le_bytes());
    file.extend(16_000_u32.to_le_bytes());
    file.extend(b"\x02\0\x10\0data");
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(data);
    let heard = hear(&fq_media::read(&file).unwrap()).unwrap();
    assert!(heard.clear && heard.key == 60);

    for at in 0..44 {
        for bits in [0x01, 0x80, 0xFF] {
            let mut damaged = file.clone();
            damaged[at] ^= bits;
            _ = fq_media::read(&damaged).map(|audio| hear(&audio));
        }
        _ = fq_media::read(&file[..at * 20]).map(|audio| hear(&audio));
    }
}

fn heard(key: u8, cents: f32, clear: bool, loudness_db: f32) -> Heard {
    Heard {
        key,
        cents,
        clear,
        loudness_db,
        sound: 0..1,
    }
}

fn put(recordings: &[(Heard, &str)]) -> Vec<Placed> {
    let read = |(heard, name): &(Heard, &str)| (heard.clone(), Named::read(name));
    place(&recordings.iter().map(read).collect::<Vec<_>>())
}

fn put_one(heard: Heard, name: &str) -> (u8, f32, bool) {
    let placed = put(&[(heard, name)])[0];
    (placed.key, placed.cents, placed.sure)
}

#[test]
fn the_name_and_the_sound_decide_together() {
    let clear = |key| heard(key, 10.0, true, -20.0);
    let unclear = |key| heard(key, 10.0, false, -20.0);
    // No note in the name.
    assert_eq!(put_one(clear(61), "Piano.wav"), (61, 10.0, true));
    assert_eq!(put_one(unclear(61), "Piano.wav"), (61, 10.0, false));
    // They agree.
    assert_eq!(put_one(clear(49), "Piano C#3 soft.wav"), (49, 10.0, true));
    assert_eq!(put_one(unclear(49), "Piano C#3 soft.wav"), (49, 10.0, true));
    // The sound is unclear, so its tuning means nothing either.
    assert_eq!(put_one(unclear(80), "Piano C#3 soft.wav"), (49, 0.0, true));
    // A clear sound disagrees, also by one octave or one key.
    for key in [80, 61, 50] {
        assert_eq!(
            put_one(clear(key), "Piano C#3 soft.wav"),
            (key, 10.0, false)
        );
    }
    // Far out of tune, so that the next key is a little nearer.
    let (key, cents, sure) = put_one(heard(50, -46.0, true, -20.0), "C#3.wav");
    assert!(key == 49 && (cents - 54.0).abs() < 0.01 && sure);
}

#[test]
fn names_that_count_octaves_from_another_number_are_understood() {
    // Middle C is C3 here.
    let mut all = vec![
        (heard(60, 0.0, true, -20.0), "C3.wav"),
        (heard(64, 0.0, true, -20.0), "E3.wav"),
        (heard(67, 0.0, true, -20.0), "G3.wav"),
        (heard(20, 0.0, false, -20.0), "C4.wav"),
    ];
    let found: Vec<_> = put(&all).iter().map(|p| (p.key, p.sure)).collect();
    assert_eq!(found, [(60, true), (64, true), (67, true), (72, true)]);
    // Two are not enough to tell, nor are three of six.
    let found: Vec<_> = put(&all[1..]).iter().map(|p| (p.key, p.sure)).collect();
    assert_eq!(found, [(64, false), (67, false), (60, true)]);
    all.extend([
        (heard(48, 0.0, true, -20.0), "C3 b.wav"),
        (heard(52, 0.0, true, -20.0), "E3 b.wav"),
        (heard(55, 0.0, true, -20.0), "G3 b.wav"),
    ]);
    let sure = put(&all).iter().filter(|placed| placed.sure).count();
    assert_eq!(sure, 4);
}

#[test]
fn recordings_of_one_note_are_soft_or_loud() {
    let soft = |all: &[(Heard, &str)]| -> Vec<bool> { put(all).iter().map(|p| p.soft).collect() };
    let at = |loudness| heard(60, 0.0, true, loudness);
    assert_eq!(soft(&[(at(-30.0), "a"), (at(-18.0), "b")]), [true, false]);
    assert_eq!(
        soft(&[(at(-18.0), "a"), (at(-28.0), "b"), (at(-20.0), "c")]),
        [false, true, false]
    );
    // One alone is loud, and so are two that are equally loud.
    assert_eq!(soft(&[(at(-40.0), "a")]), [false]);
    assert_eq!(soft(&[(at(-20.0), "a"), (at(-20.5), "b")]), [false, false]);
    // Another note does not matter.
    assert_eq!(
        soft(&[(at(-40.0), "a"), (heard(62, 0.0, true, -10.0), "b")]),
        [false, false]
    );
    // A name decides.
    assert_eq!(
        soft(&[(at(-18.0), "a soft"), (at(-30.0), "b loud")]),
        [true, false]
    );
}

#[test]
fn names_are_read() {
    let key = |name: &str| Named::read(name).key;
    for (name, expected) in [
        ("Piano C#3 soft.wav", 49),
        ("C4", 60),
        ("c4.WAV", 60),
        ("Bb2.aif", 46),
        ("bb2.aif", 46),
        ("A♭5.flac", 80),
        ("F♯1.mp3", 30),
        ("Ds5.ogg", 75),
        ("violin_G3_v2_rr1.wav", 55),
        ("GrandPianoA0v12.wav", 21),
        ("E2rr3.wav", 40),
        ("Sax-C-1.wav", 0),
        ("G9.wav", 127),
        ("C3 and C3 again.wav", 48),
        ("E Piano 2 (D3).wav", 50),
    ] {
        assert_eq!(key(name), Some(expected), "{name}");
    }
    for name in [
        "",
        ".wav",
        "Piano.wav",
        "Take 3.wav",
        "Track3.wav",
        "A440.wav",
        "G#9.wav",
        "Cb-1.wav",
        "C3 to E3.wav",
        "C-3.wav",
        "3C4.wav",
        "Take B12.wav",
        "C3PO.wav",
        "sound.C4.mp3x3a",
        "É3",
    ] {
        let expected = (name == "sound.C4.mp3x3a").then_some(60);
        assert_eq!(key(name), expected, "{name}");
    }
    let soft = |name: &str| Named::read(name).soft;
    assert_eq!(soft("Piano C#3 soft.wav"), Some(true));
    assert_eq!(soft("LOUD2_C3.wav"), Some(false));
    assert_eq!(soft("Soft piano, loud C3.wav"), None);
    assert_eq!(soft("Software C3.wav"), None);
}

#[test]
fn a_tone_with_a_bend_in_the_wave_is_no_trouble() {
    // A wave that turns round at its ends has gaps in its harmonics.
    let sound = (0..RATE).map(|i| {
        let turns = hertz(40.0) * f64::from(i) / f64::from(RATE);
        0.5 * (PI * turns).sin().abs()
    });
    let heard = hear(&mono(RATE, sound)).unwrap();
    assert!(heard.clear && heard.key == 40, "{heard:?}");
}
