//! What the Halo effect does to a sound.

// Only some of what the tests of the effects share is needed here.
#[allow(dead_code)]
mod common;

use std::f64::consts::TAU;
use std::thread;

use common::{RATE, Sound, check_safety, noise, prepare, run, set, sine};
use fq_devices::halo::{
    BOTH, CLIMB, DIRECTION, DOWN, Halo, LEAVE_BASS, LENGTH, MIX, TONE, UP, layers,
};
use fq_engine::device::{Device, ParameterId, Tail, TimedEvent};

fn both(sound: Vec<f32>) -> Sound {
    (sound.clone(), sound)
}

fn halo(values: &[(ParameterId, f32)], rate: f64) -> Halo {
    let mut device = Halo::with_values(values);
    prepare(&mut device, rate, 1_000);
    device
}

/// Only the tail, with these controls.
fn wet(values: &[(ParameterId, f32)], sound: &Sound) -> Sound {
    let values: Vec<_> = [(MIX, 100.0)].iter().chain(values).copied().collect();
    run(&mut halo(&values, RATE), sound, &[], &[256])
}

fn energy(sound: &[f32]) -> f64 {
    sound.iter().map(|s| f64::from(*s).powi(2)).sum()
}

/// A tone that swells and dies away within half a second, and then silence.
fn short_tone(hertz: f64, seconds: f64) -> Sound {
    let mut sound = sine((seconds * RATE) as usize, hertz, RATE);
    let end = RATE / 2.0;
    for (i, sample) in sound.iter_mut().enumerate() {
        let part = (i as f64 / end).min(1.0);
        *sample *= ((1.0 - (TAU * part).cos()) / 2.0) as f32;
    }
    both(sound)
}

/// What is near this frequency, moved to around 0 Hz.
fn around(sound: &[f32], hertz: f64) -> Vec<[f64; 2]> {
    within(sound, hertz, hertz / 15.0)
}

/// The same, with about how many hertz of it to keep on each side.
fn within(sound: &[f32], hertz: f64, width: f64) -> Vec<[f64; 2]> {
    let keep = TAU * width / RATE;
    let turn = hertz / RATE * TAU;
    let mut low = [[0.0_f64; 2]; 3];
    let moved = sound.iter().enumerate().map(|(i, sample)| {
        let (sin, cos) = (i as f64 * turn).sin_cos();
        let mut now = [f64::from(*sample) * cos, -f64::from(*sample) * sin];
        for stage in &mut low {
            for (kept, now) in stage.iter_mut().zip(&mut now) {
                *kept += (*now - *kept) * keep;
                *now = *kept;
            }
        }
        now
    });
    moved.collect()
}

fn loudness(sound: &[f32], hertz: f64) -> f64 {
    let all = around(sound, hertz);
    10.0 * all.iter().map(|[a, b]| a * a + b * b).sum::<f64>().log10()
}

/// The average frequency of what is near this one, as cents from it.
fn cents_from(sound: &[f32], hertz: f64) -> f64 {
    let turns = around(sound, hertz).windows(2).fold([0.0; 2], |sum, two| {
        let ([a, b], [c, d]) = (two[0], two[1]);
        [sum[0] + a * c + b * d, sum[1] + a * d - b * c]
    });
    let found = hertz + turns[1].atan2(turns[0]) / TAU * RATE;
    1_200.0 * (found / hertz).log2()
}

#[test]
fn it_is_safe_at_any_setting() {
    check_safety(|| Box::new(Halo::new()), 12.5);
}

#[test]
fn without_mix_the_sound_stays_exactly_as_it_is() {
    let sound = (noise(48_000, 1), noise(48_000, 2));
    let mut device = halo(&[(MIX, 0.0)], RATE);
    assert!(run(&mut device, &sound, &[], &[256]) == sound);
    assert_eq!(device.latency_samples(), 0);
    assert_eq!(device.tail(), Tail::Samples(0));
}

#[test]
fn blocks_of_any_size_sound_the_same() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let play = |block| run(&mut halo(&[], RATE), &sound, &[], &[block]);
    let whole = play(1_000);
    assert!(whole != sound);
    for size in [1, 7, 64] {
        assert!(play(size) == whole, "{size}");
    }
}

#[test]
fn a_short_tone_comes_back_in_octaves() {
    for (direction, octaves, name) in [
        (UP, [440.0, 880.0], "up"),
        (DOWN, [110.0, 55.0], "down"),
        (BOTH, [440.0, 110.0], "both"),
    ] {
        let values = [(CLIMB, 50.0), (DIRECTION, direction), (LEAVE_BASS, 20.0)];
        let out = wet(&values, &short_tone(220.0, 6.0));
        let tail = &out.0[24_000..];
        let own = loudness(tail, 220.0);
        for hertz in octaves {
            let (level, cents) = (loudness(tail, hertz), cents_from(tail, hertz));
            // Between the octaves, there is next to nothing.
            let nothing = loudness(tail, hertz * 0.75);
            println!(
                "{name}: {hertz} Hz is {:.1} dB, {cents:.2} cents, and {:.1} dB above what is between",
                level - own,
                level - nothing
            );
            assert!(level > own - 20.0, "{name}: {hertz} Hz {level} {own}");
            assert!(
                level > nothing + 15.0,
                "{name}: {hertz} Hz {level} {nothing}"
            );
            // A room rings on tones of its own, 1 or 2 Hz apart, so the pitch of a very low note
            // can't be told any more closely than half a hertz.
            let most = f64::max(5.0, 1_200.0 * (1.0 + 0.5 / hertz).log2());
            assert!(cents.abs() < most, "{name}: {hertz} Hz {cents}");
        }
    }
}

#[test]
fn without_climb_it_is_a_plain_reverb() {
    let out = wet(&[(CLIMB, 0.0), (LEAVE_BASS, 20.0)], &short_tone(220.0, 4.0));
    let tail = &out.0;
    let loudness = |hertz| {
        let all = within(tail, hertz, 4.0);
        10.0 * all.iter().map(|[a, b]| a * a + b * b).sum::<f64>().log10()
    };
    let own = loudness(220.0);
    for hertz in [110.0, 440.0, 880.0] {
        let level = loudness(hertz) - own;
        assert!(level < -50.0, "{hertz}: {level}");
    }
}

#[test]
fn without_climb_it_lasts_as_long_as_it_says() {
    for length in [1.0, 2.0, 5.0, 12.0] {
        let burst = RATE as usize / 10;
        let mut sound = noise(burst, 3);
        sound.resize(burst + (1.5 * length * RATE) as usize, 0.0);
        // What is well below Tone, which fades the highest sounds sooner.
        let values = [
            (CLIMB, 0.0),
            (LENGTH, length as f32),
            (TONE, 18_000.0),
            (LEAVE_BASS, 20.0),
        ];
        let out = wet(&values, &both(sound)).0;
        let low: Vec<f64> = around(&out, 500.0)
            .iter()
            .map(|[a, b]| a * a + b * b)
            .collect();
        let mut left: f64 = low[burst..].iter().sum();
        let least = left * 1e-6;
        let mut seconds = 0.0;
        for energy in &low[burst..] {
            left -= energy;
            if left <= least {
                break;
            }
            seconds += 1.0 / RATE;
        }
        println!("Length {length} s: 60 dB in {seconds:.2} s");
        assert!((seconds / length - 1.0).abs() < 0.1, "{length}: {seconds}");
    }
}

#[test]
fn each_second_of_the_tail_is_quieter_than_the_one_before() {
    let second = RATE as usize;
    let chord = [220.0, 277.2, 329.6, 440.0]
        .map(|hertz| sine(second, hertz, RATE))
        .into_iter()
        .reduce(|all, one| all.iter().zip(one).map(|(a, b)| a + b).collect());
    let sounds = [
        ("noise", noise(second, 5)),
        ("a chord", chord.unwrap()),
        ("a tone", sine(second, 220.0, RATE)),
    ];
    thread::scope(|scope| {
        for (name, mut sound) in sounds {
            scope.spawn(move || {
                sound.resize(7 * second, 0.0);
                check_it_falls(name, &both(sound));
            });
        }
    });
}

/// The sound is a second long, and then there is silence.
fn check_it_falls(name: &str, sound: &Sound) {
    let second = RATE as usize;
    for length in [1.0, 5.0, 12.0] {
        for climb in [0.0, 50.0, 100.0] {
            for direction in [UP, DOWN, BOTH] {
                for (tone, bass) in [(18_000.0, 20.0), (6_000.0, 200.0)] {
                    let values = [
                        (LENGTH, length),
                        (CLIMB, climb),
                        (DIRECTION, direction),
                        (TONE, tone),
                        (LEAVE_BASS, bass),
                    ];
                    let out = wet(&values, sound);
                    let seconds: Vec<_> = (1..sound.0.len() / second)
                        .map(|i| {
                            let part = i * second..(i + 1) * second;
                            energy(&out.0[part.clone()]) + energy(&out.1[part])
                        })
                        .collect();
                    for two in seconds.windows(2) {
                        assert!(
                            two[1] < two[0] || two[0] < 1e-12,
                            "{name}, {values:?}: {seconds:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_bass_stays_out_of_the_tail() {
    let level = |bass| {
        let out = wet(&[(LEAVE_BASS, bass), (CLIMB, 0.0)], &short_tone(60.0, 3.0));
        loudness(&out.0[24_000..], 60.0)
    };
    let quieter = level(20.0) - level(200.0);
    println!("60 Hz is {quieter:.1} dB quieter");
    assert!(quieter >= 18.0, "{quieter}");
}

/// The furthest that the sound bends from a straight line between three samples.
fn bend((left, right): &Sound) -> f32 {
    let bend = |side: &[f32]| {
        let bends = side.windows(3).map(|s| (s[0] - 2.0 * s[1] + s[2]).abs());
        bends.fold(0.0, f32::max)
    };
    bend(left).max(bend(right))
}

#[test]
fn nothing_clicks_while_a_control_moves() {
    // A low note has no high sound of its own. Two octaves higher it bends 16 times as far.
    let tone = both(sine(4 * RATE as usize, 200.0, RATE));
    // What the same sound two octaves higher does by itself.
    let highest = bend(&both(sine(4_800, 800.0, RATE)));
    let still = bend(&run(&mut halo(&[], RATE), &tone, &[], &[256]));
    let highest = highest.max(still);
    let parameters = Halo::new().descriptor().parameters.clone();
    for parameter in &parameters {
        let [low, high] = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        let drag = (0..800).map(|i| {
            let part = (i as f32 / 40.0).sin() * 0.5 + 0.5;
            set(i * 240, parameter.id, low + (high - low) * part)
        });
        let jump = (0..8).map(|i| set(i * 24_000, parameter.id, [low, high][i % 2]));
        for events in [drag.collect::<Vec<TimedEvent>>(), jump.collect()] {
            let bend = bend(&run(&mut halo(&[], RATE), &tone, &events, &[256]));
            println!("{}: {bend:.5}, {highest:.5}", parameter.name);
            assert!(
                bend < 2.0 * highest,
                "{}: {bend}, {highest}",
                parameter.name
            );
        }
    }
}

#[test]
fn each_control_is_heard_when_it_alone_is_turned() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let plain = run(&mut halo(&[], RATE), &sound, &[], &[256]);
    for parameter in &Halo::new().descriptor().parameters {
        for value in [f32::MIN, f32::MAX] {
            let value = parameter.limit(value).unwrap();
            if value != parameter.default_value() {
                let events = [set(1_000, parameter.id, value)];
                let out = run(&mut halo(&[], RATE), &sound, &events, &[256]);
                assert!(out != plain, "{} to {value}", parameter.name);
            }
        }
    }
}

#[test]
fn a_new_direction_is_heard() {
    let out = {
        let events = [set(96_000, DIRECTION, DOWN)];
        let values = [
            (MIX, 100.0),
            (CLIMB, 100.0),
            (LENGTH, 1.0),
            (LEAVE_BASS, 20.0),
        ];
        let tone = both(sine(6 * RATE as usize, 400.0, RATE));
        run(&mut halo(&values, RATE), &tone, &events, &[256]).0
    };
    let (before, after) = (&out[48_000..96_000], &out[192_000..]);
    assert!(loudness(before, 1_600.0) > loudness(before, 100.0) + 20.0);
    assert!(loudness(after, 100.0) > loudness(after, 1_600.0) + 20.0);
}

#[test]
fn it_is_about_as_loud_at_every_length() {
    let sound = (noise(12 * RATE as usize, 1), noise(12 * RATE as usize, 2));
    let input = energy(&sound.0[480_000..]);
    for length in [1.0, 5.0, 12.0] {
        for climb in [0.0, 50.0, 100.0] {
            let values = [(LENGTH, length), (CLIMB, climb), (TONE, 18_000.0)];
            let out = wet(&values, &sound);
            let change = 10.0 * (energy(&out.0[480_000..]) / input).log10();
            println!("{length} s, {climb}%: {change:.1} dB");
            // An octave higher, half of this noise would be too high to hear, and is left out.
            assert!((-13.0..1.5).contains(&change), "{length} {climb}: {change}");
        }
    }
}

#[test]
fn two_exports_are_the_same() {
    let sound = (noise(96_000, 1), noise(96_000, 2));
    let mut device = halo(&[(DIRECTION, BOTH)], RATE);
    let first = run(&mut device, &sound, &[], &[512]);
    device.reset();
    assert!(run(&mut device, &sound, &[], &[512]) == first);
    assert!(run(&mut halo(&[(DIRECTION, BOTH)], RATE), &sound, &[], &[512]) == first);
}

#[test]
fn the_tail_is_honest() {
    for (length, direction) in [(1.0, UP), (3.0, BOTH)] {
        let burst = RATE as usize;
        let mut sound = noise(burst, 7);
        sound.resize(burst * 8, 0.0);
        let values = [
            (MIX, 100.0),
            (LENGTH, length),
            (DIRECTION, direction),
            (TONE, 18_000.0),
        ];
        let mut device = halo(&values, RATE);
        let out = run(&mut device, &both(sound), &[], &[256]).0;
        let Tail::Samples(tail) = device.tail() else {
            panic!("it ends");
        };
        let start = energy(&out[burst..burst + 4_800]);
        let end = burst + tail as usize;
        assert!(energy(&out[end..end + 4_800]) < start * 2e-6, "{length}");
    }
}

#[test]
fn the_picture_has_the_energy_of_the_tail() {
    let start = layers(5.0, 0.5, false, 0.0);
    assert!(start[0] == 1.0 && start[1] == 0.0 && start[2] == 0.0);
    for climb in [0.0, 0.5, 1.0] {
        for both in [false, true] {
            let mut before = f32::MAX;
            for i in 0..50 {
                let now = layers(5.0, climb, both, i as f32 / 10.0);
                let all: f32 = now.iter().map(|level| level * level).sum();
                assert!(all < before && all.is_finite());
                assert!(climb > 0.0 || now[1] + now[2] == 0.0);
                before = all;
            }
            // 60 dB is a thousandth.
            assert!(before.sqrt() < 0.003);
        }
    }
}

#[test]
fn it_keeps_its_ids_and_ranges() {
    let device = Halo::new().descriptor();
    assert_eq!(&*device.id, "freequency.halo");
    let expected = [
        (1, "Length", 1.0, 12.0, 5.0),
        (2, "Climb", 0.0, 100.0, 50.0),
        (3, "Direction", 0.0, 2.0, 0.0),
        (4, "Tone", 500.0, 18_000.0, 6_000.0),
        (5, "Leave bass alone below", 20.0, 500.0, 200.0),
        (6, "Mix", 0.0, 100.0, 35.0),
    ];
    assert_eq!(device.parameters.len(), expected.len());
    for (parameter, (id, name, low, high, default)) in device.parameters.iter().zip(expected) {
        assert_eq!((parameter.id.0, &*parameter.name), (id, name));
        let ends = [f32::MIN, f32::MAX].map(|value| parameter.limit(value).unwrap());
        assert_eq!((ends, parameter.default_value()), ([low, high], default));
    }
}
